use super::*;
use serde_json::json;

#[test]
fn inventory_matches_protocol() {
    let inventory: Value = serde_json::from_str(METHODS_JSON).unwrap();
    assert_eq!(inventory["methods"], json!(Host::method_names()));
    assert_eq!(inventory["events"], json!(Host::event_names()));
}

#[tokio::test]
async fn dispatch_checks_methods_params_and_paths() {
    let data = tempfile::tempdir().unwrap();
    let allowed = tempfile::tempdir().unwrap();
    let denied = tempfile::tempdir().unwrap();
    let host = Host::new(HostConfig {
        launch_path: None,
        data_dir: data.path().into(),
        allowed_roots: Some(vec![allowed.path().into()]),
        remote: Default::default(),
        host_version: "test".into(),
    })
    .unwrap();
    for (method, params, code) in [
        ("none", json!({}), ErrorCode::MethodNotFound),
        ("fs.readDir", json!({}), ErrorCode::InvalidParams),
        ("host.hello", json!([]), ErrorCode::InvalidParams),
        (
            "settings.getAll",
            json!({"scope":"bad"}),
            ErrorCode::InvalidParams,
        ),
        (
            "fs.readDir",
            json!({"path":allowed.path()}),
            ErrorCode::PathOutsideWorkspace,
        ),
        (
            "workspace.open",
            json!({"path":denied.path()}),
            ErrorCode::PathOutsideWorkspace,
        ),
    ] {
        assert_eq!(host.dispatch(method, params).await.unwrap_err().code, code);
    }
    let workspace = host
        .dispatch("workspace.open", json!({"path":allowed.path()}))
        .await
        .unwrap();
    assert_eq!(
        workspace["rootPath"],
        json!(vc_platform::canonicalize(allowed.path()).unwrap())
    );
    assert_eq!(
        host.dispatch("fs.readDir", json!({"path":allowed.path()}))
            .await
            .unwrap(),
        json!({"entries":[]})
    );
}

#[tokio::test]
async fn setting_mutations_emit() {
    let data = tempfile::tempdir().unwrap();
    let host = Host::new(HostConfig {
        launch_path: None,
        data_dir: data.path().into(),
        allowed_roots: None,
        remote: Default::default(),
        host_version: "test".into(),
    })
    .unwrap();
    let mut events = host.subscribe();
    host.dispatch("settings.set", json!({"scope":"user","key":"a","value":1}))
        .await
        .unwrap();
    let event = events.try_recv().unwrap();
    assert_eq!(event.event, SETTINGS_CHANGED);
    assert_eq!(event.payload, json!({"scope":"user","key":"a","value":1}));
    host.dispatch("settings.remove", json!({"scope":"user","key":"a"}))
        .await
        .unwrap();
    assert_eq!(
        events.try_recv().unwrap().payload,
        json!({"scope":"user","key":"a","value":null})
    );
}

#[tokio::test]
async fn read_overrides_and_byte_limits() {
    let data = tempfile::tempdir().unwrap();
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("a");
    std::fs::write(&path, b"\xff\xfeA\x00").unwrap();
    let host = Host::new(HostConfig {
        launch_path: None,
        data_dir: data.path().into(),
        allowed_roots: None,
        remote: Default::default(),
        host_version: "test".into(),
    })
    .unwrap();
    host.dispatch("workspace.open", json!({"path":root.path()}))
        .await
        .unwrap();
    let explicit = host
        .dispatch("fs.readFile", json!({"path":path, "encoding":"utf-16le"}))
        .await
        .unwrap();
    assert_eq!(explicit["content"], "A");
    assert_eq!(explicit["hasBom"], true);
    let explicit = host
        .dispatch(
            "fs.readFile",
            json!({"path":path, "encoding":"windows-1252"}),
        )
        .await
        .unwrap();
    assert_eq!(explicit["content"], "ÿþA\0");
    assert_eq!(explicit["hasBom"], false);
    for (method, params, code) in [
        (
            "fs.readFile",
            json!({"path":path,"encoding":"unknown"}),
            ErrorCode::Unsupported,
        ),
        (
            "fs.readFile",
            json!({"path":path,"maxBytes":64*1024*1024+1}),
            ErrorCode::InvalidParams,
        ),
        (
            "fs.readBinary",
            json!({"path":path,"maxBytes":64*1024*1024+1}),
            ErrorCode::InvalidParams,
        ),
        (
            "fs.readBinary",
            json!({"path":path,"maxBytes":3}),
            ErrorCode::TooLarge,
        ),
    ] {
        assert_eq!(host.dispatch(method, params).await.unwrap_err().code, code);
    }
    let binary = host
        .dispatch("fs.readBinary", json!({"path":path}))
        .await
        .unwrap();
    assert_eq!(binary["dataBase64"], "//5BAA==");
    assert_eq!(binary["size"], 4);
    assert!(binary["mtimeMs"].is_number());
}

#[tokio::test]
async fn terminal_requires_workspace_and_streams_through_dispatch() {
    let data = tempfile::tempdir().unwrap();
    let root = tempfile::tempdir().unwrap();
    let host = Host::new(HostConfig {
        launch_path: None,
        data_dir: data.path().into(),
        allowed_roots: None,
        remote: Default::default(),
        host_version: "test".into(),
    })
    .unwrap();
    host.dispatch("workspace.open", json!({"path":root.path()}))
        .await
        .unwrap();
    #[cfg(unix)]
    let (program, args, requested_cols, expected_cols) = (
        "/bin/sh",
        vec!["-c", r#"read word; printf 'result:%s' "$word"; exit 7"#],
        0,
        2,
    );
    #[cfg(windows)]
    let (program, args, requested_cols, expected_cols) = (
        "cmd.exe",
        vec!["/d", "/s", "/c", "echo result:roundtrip & exit /b 7"],
        80,
        80,
    );
    let error = host
        .dispatch(
            "pty.spawn",
            json!({"program":program,"cwd":data.path(),"cols":80,"rows":24}),
        )
        .await
        .unwrap_err();
    assert_eq!(error.code, ErrorCode::PathOutsideWorkspace);
    let mut events = host.subscribe();
    let rows = if cfg!(windows) { 24 } else { 1001 };
    let session = host
        .dispatch(
            "pty.spawn",
            json!({
                "program":program,"args":args,
                "cwd":root.path(),"cols":requested_cols,"rows":rows
            }),
        )
        .await
        .unwrap();
    assert_eq!(
        (session["cols"].as_u64(), session["rows"].as_u64()),
        (Some(expected_cols), Some(rows.min(1000)))
    );
    let id = &session["ptyId"];
    #[cfg(unix)]
    host.dispatch("pty.write", json!({"ptyId":id,"data":"roundtrip\n"}))
        .await
        .unwrap();
    let mut output = Vec::new();
    loop {
        let frame = tokio::time::timeout(std::time::Duration::from_secs(20), events.recv())
            .await
            .unwrap()
            .unwrap();
        if !frame.event.starts_with("pty.") {
            continue;
        }
        assert_eq!(&frame.payload["ptyId"], id);
        if frame.event == "pty.exit" {
            assert_eq!(frame.payload["exitCode"], 7);
            assert!(frame.payload["signal"].is_null());
            break;
        }
        assert_eq!(frame.event, "pty.data");
        assert_eq!(frame.payload["offset"], output.len() as u64);
        output.extend(
            STANDARD
                .decode(frame.payload["dataBase64"].as_str().unwrap())
                .unwrap(),
        );
    }
    assert!(String::from_utf8_lossy(&output).contains("result:roundtrip"));
    let attach = host
        .dispatch("pty.attach", json!({"ptyId":id}))
        .await
        .unwrap();
    assert!(attach["nextOffset"].as_u64().unwrap() > 0);
    host.dispatch("pty.close", json!({"ptyId":id}))
        .await
        .unwrap();
    assert_eq!(
        host.dispatch("pty.list", json!({})).await.unwrap()["sessions"],
        json!([])
    );
}

#[tokio::test]
async fn hello_reports_launch_path_or_null() {
    let data = tempfile::tempdir().unwrap();
    let root = tempfile::tempdir().unwrap();
    let path = vc_platform::canonicalize(root.path()).unwrap();
    for launch_path in [None, Some(path)] {
        let host = Host::new(HostConfig {
            launch_path: launch_path.clone(),
            data_dir: data.path().to_owned(),
            allowed_roots: None,
            remote: Default::default(),
            host_version: "test".into(),
        })
        .unwrap();
        let response = host.dispatch("host.hello", json!({})).await.unwrap();
        assert_eq!(response["launchPath"], json!(launch_path));
    }
}

#[tokio::test]
async fn search_streams_matches_and_done_through_host_subscription() {
    let data = tempfile::tempdir().unwrap();
    let root = tempfile::tempdir().unwrap();
    const COUNT: usize = 300;
    for index in 0..COUNT {
        std::fs::write(
            root.path().join(format!("test-{index}.txt")),
            "content needle",
        )
        .unwrap();
    }
    let host = Host::new(HostConfig {
        launch_path: None,
        data_dir: data.path().to_owned(),
        allowed_roots: None,
        remote: Default::default(),
        host_version: "test".into(),
    })
    .unwrap();
    let mut events = host.subscribe_search();
    let paused = host.subscribe_search();
    let params = json!({ "root":root.path(),"query":"needle","isRegex":false,"caseSensitive":true,"wholeWord":false,"include":[],"exclude":[],"useIgnoreFiles":false });
    assert_eq!(
        host.dispatch("search.start", params.clone())
            .await
            .unwrap_err()
            .code,
        ErrorCode::PathOutsideWorkspace
    );
    host.dispatch("workspace.open", json!({"path":root.path()}))
        .await
        .unwrap();
    let started = host.dispatch("search.start", params).await.unwrap();
    let capacity = paused.max_capacity();
    let mut paused = Some(paused);
    let mut paths = BTreeSet::new();
    tokio::time::timeout(std::time::Duration::from_secs(3), async {
        loop {
            let event = events.recv().await.unwrap();
            assert_eq!(event.payload["searchId"], started["searchId"]);
            if event.event == "search.done" {
                assert_eq!(event.payload["matchCount"], COUNT);
                break;
            }
            assert_eq!(event.event, "search.matches");
            assert_eq!(event.payload["matches"][0]["startColumn"], 9);
            assert!(paths.insert(event.payload["relativePath"].as_str().unwrap().to_owned()));
            // The worker delivers to the fast subscriber first. At capacity + 1
            // it can only continue once the paused subscriber drains or drops.
            if paths.len() == capacity + 1 {
                let receiver = paused.take().unwrap();
                assert_eq!(receiver.len(), capacity);
                drop(receiver);
            }
        }
    })
    .await
    .unwrap();
    assert_eq!(paths.len(), COUNT);
}

#[tokio::test]
async fn background_roundtrip_rejects_text_and_enforces_size_and_count() {
    let data = tempfile::tempdir().unwrap();
    let host = Host::new(HostConfig {
        launch_path: None,
        data_dir: data.path().into(),
        allowed_roots: None,
        remote: Default::default(),
        host_version: "test".into(),
    })
    .unwrap();
    let bytes = b"\x89PNG\r\n\x1a\nimage fixture";
    let encoded = STANDARD.encode(bytes);
    let item = host
        .dispatch(
            "backgrounds.add",
            json!({"name":format!("  {}  ","x".repeat(130)), "dataBase64":encoded}),
        )
        .await
        .unwrap();
    assert_eq!(item["name"].as_str().unwrap().len(), 120);
    assert_eq!(item["mime"], "image/png");
    assert_eq!(item["size"], bytes.len());
    let id = item["id"].as_str().unwrap();
    let path = data.path().join("backgrounds").join(format!("{id}.png"));
    assert!(path.is_file());
    assert_eq!(
        host.dispatch("backgrounds.list", json!({})).await.unwrap()["items"],
        json!([item])
    );
    let image = host
        .dispatch("backgrounds.get", json!({"id":id}))
        .await
        .unwrap();
    assert_eq!(image["dataBase64"], encoded);
    assert_eq!(image["mime"], "image/png");
    host.dispatch("backgrounds.remove", json!({"id":id}))
        .await
        .unwrap();
    assert!(!path.exists());
    assert_eq!(
        host.dispatch("backgrounds.get", json!({"id":id}))
            .await
            .unwrap_err()
            .code,
        ErrorCode::NotFound
    );
    assert_eq!(
        host.dispatch("backgrounds.remove", json!({"id":"../../state.db"}))
            .await
            .unwrap_err()
            .code,
        ErrorCode::NotFound
    );
    assert_eq!(
        host.dispatch(
            "backgrounds.add",
            json!({"name":"fake.png","dataBase64":STANDARD.encode("text")})
        )
        .await
        .unwrap_err()
        .code,
        ErrorCode::Unsupported
    );
    assert_eq!(
        host.dispatch(
            "backgrounds.add",
            json!({"name":"huge.png","dataBase64":"A".repeat(22_369_624)})
        )
        .await
        .unwrap_err()
        .code,
        ErrorCode::TooLarge
    );
    for i in 0..100 {
        assert!(
            lock(&host.store)
                .unwrap()
                .add_background(format!("{i}"), "name".into(), "image/png".into(), 1)
                .unwrap()
                .is_some()
        );
    }
    assert_eq!(
        host.dispatch(
            "backgrounds.add",
            json!({"name":"over limit","dataBase64":encoded})
        )
        .await
        .unwrap_err()
        .code,
        ErrorCode::InvalidParams
    );
}

#[tokio::test]
async fn restarting_an_agent_host_interrupts_running_sessions() {
    let dir = tempfile::tempdir().unwrap();
    let config = || HostConfig {
        data_dir: dir.path().to_owned(),
        launch_path: None,
        allowed_roots: None,
        remote: Default::default(),
        host_version: "test".into(),
    };
    let host = Host::new(config()).unwrap();
    let workspace = host
        .dispatch("workspace.open", json!({"path":dir.path()}))
        .await
        .unwrap();
    let created = host
        .dispatch(
            "agents.createSession",
            json!({"workspaceId":workspace["id"],"adapterId":"claude-code"}),
        )
        .await
        .unwrap();
    let id = created["id"].as_str().unwrap();
    {
        // The host stops while the agent waits for an answer to a permission request.
        let mut session = host.agents.session(id).unwrap();
        let mut store = lock(&host.store).unwrap();
        session.status = AgentStatus::Running;
        store
            .agent_append(
                &mut session,
                &AgentEvent::UserMessage {
                    text: "Edit the file".into(),
                    context: vec![],
                    proposed_by: None,
                },
            )
            .unwrap();
        session.status = AgentStatus::AwaitingPermission;
        store
            .agent_append(
                &mut session,
                &AgentEvent::PermissionRequested {
                    request_id: "open".into(),
                    tool_name: "Edit".into(),
                    title: "Edit".into(),
                    input: json!({}),
                    options: vec![],
                },
            )
            .unwrap();
    }
    drop(host);
    let host = Host::new(config()).unwrap();
    let session = host
        .dispatch("agents.getSession", json!({"sessionId":id}))
        .await
        .unwrap();
    assert_eq!(session["session"]["status"], "interrupted");
    assert_eq!(session["session"]["lifecycle"], "interrupted");
    assert_eq!(
        session["session"]["lastError"],
        "The host stopped while this turn was running."
    );
    // The request nobody can answer any more is closed, and the record says by whom.
    let events = session["events"].as_array().unwrap();
    assert_eq!(
        events[2]["event"],
        json!({"type":"permissionResolved","requestId":"open","decision":"deny","resolvedBy":"host"})
    );
    assert_eq!(events[3]["event"]["code"], "process_exit");
    assert_eq!(events.len(), 4);
    // A second restart finds nothing left to close.
    drop(host);
    let host = Host::new(config()).unwrap();
    let session = host
        .dispatch("agents.getSession", json!({"sessionId":id}))
        .await
        .unwrap();
    assert_eq!(session["events"].as_array().unwrap().len(), 4);
}

#[test]
fn checkpoints_answer_after_a_restart_ran_their_startup_cleanup() {
    let data = tempfile::tempdir().unwrap();
    let root = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("file.txt"), "content").unwrap();
    let config = || HostConfig {
        data_dir: data.path().to_owned(),
        launch_path: None,
        allowed_roots: None,
        remote: Default::default(),
        host_version: "test".into(),
    };
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let answered = runtime.block_on(async {
        let host = Host::new(config()).unwrap();
        let workspace = host
            .dispatch("workspace.open", json!({"path":root.path()}))
            .await
            .unwrap();
        let create = json!({"workspaceId":workspace["id"],"reason":"manual"});
        host.dispatch("checkpoints.create", create.clone())
            .await
            .unwrap();
        drop(host);
        // The restarted host prunes the shadow repository on a thread of its own, holding
        // the engine's lock. A cleanup that never finishes blocks every later checkpoint.
        let host = Host::new(config()).unwrap();
        host.dispatch("workspace.open", json!({"path":root.path()}))
            .await
            .unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        tokio::time::timeout(
            std::time::Duration::from_secs(20),
            host.dispatch("checkpoints.create", create),
        )
        .await
    });
    // A call stuck behind that lock would otherwise keep this test from ending.
    runtime.shutdown_background();
    answered
        .expect("checkpoints.create did not answer after a restart")
        .unwrap();
}

#[tokio::test]
async fn managed_git_worktree_is_registered_revoked_and_restored_only_for_owner() {
    use std::process::Command;
    let root = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let git = |args: &[&str]| {
        let result = Command::new("git")
            .arg("-C")
            .arg(root.path())
            .args(args)
            .env(
                "GIT_CONFIG_GLOBAL",
                if cfg!(windows) { "NUL" } else { "/dev/null" },
            )
            .env(
                "GIT_CONFIG_SYSTEM",
                if cfg!(windows) { "NUL" } else { "/dev/null" },
            )
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
    };
    git(&["init", "-b", "main"]);
    git(&["config", "--local", "user.name", "Fixture"]);
    git(&["config", "--local", "user.email", "fixture@example.test"]);
    std::fs::write(root.path().join("note.txt"), "note\n").unwrap();
    git(&["add", "--", "note.txt"]);
    git(&["commit", "-m", "Initial"]);
    let host = || {
        Host::new(HostConfig {
            data_dir: state.path().into(),
            launch_path: None,
            allowed_roots: Some(vec![root.path().into()]),
            remote: Default::default(),
            host_version: "test".into(),
        })
        .unwrap()
    };
    let first = host();
    let opened = first
        .dispatch("workspace.open", json!({"path":root.path()}))
        .await
        .unwrap();
    assert_eq!(
        first
            .dispatch("git.commitAll", json!({"root":root.path(),"message":"No"}))
            .await
            .unwrap_err()
            .code,
        ErrorCode::PermissionDenied
    );
    let worktree = first
        .dispatch("git.worktreeAdd", json!({"root":root.path(),"name":"job"}))
        .await
        .unwrap();
    let path = worktree["path"].as_str().unwrap().to_owned();
    assert!(
        std::path::Path::new(&path).ends_with(
            std::path::Path::new("worktrees")
                .join(opened["id"].as_str().unwrap())
                .join("job")
        )
    );
    let file = std::path::Path::new(&path).join("note.txt");
    assert!(
        first
            .dispatch("fs.stat", json!({"path":file}))
            .await
            .is_ok()
    );
    std::fs::write(
        std::path::Path::new(&path).join("worktree-only.txt"),
        "isolated",
    )
    .unwrap();
    assert!(
        first
            .dispatch(
                "git.commitAll",
                json!({"root":path,"message":"Worktree change"})
            )
            .await
            .unwrap()["sha"]
            .is_string()
    );
    assert!(!root.path().join("worktree-only.txt").exists());
    drop(first);
    let second = host();
    assert!(
        second
            .dispatch("fs.stat", json!({"path":file}))
            .await
            .is_err()
    );
    second
        .dispatch("workspace.open", json!({"path":root.path()}))
        .await
        .unwrap();
    assert!(
        second
            .dispatch("fs.stat", json!({"path":file}))
            .await
            .is_ok()
    );
    let refused = second
        .dispatch(
            "git.worktreeRemove",
            json!({"root":root.path(),"path":path,"deleteBranch":true}),
        )
        .await
        .unwrap_err();
    assert_eq!(refused.details.unwrap()["kind"], "confirm_required");
    second
        .dispatch(
            "git.worktreeRemove",
            json!({"root":root.path(),"path":path,"deleteBranch":true,"confirm":true}),
        )
        .await
        .unwrap();
    assert_eq!(
        second
            .dispatch("fs.stat", json!({"path":file}))
            .await
            .unwrap_err()
            .code,
        ErrorCode::PathOutsideWorkspace
    );
}

#[tokio::test]
async fn confirmed_privacy_actions_respect_scope_and_cascade() {
    let data = tempfile::tempdir().unwrap();
    let host = Host::new(HostConfig {
        launch_path: None,
        data_dir: data.path().to_owned(),
        allowed_roots: None,
        remote: Default::default(),
        host_version: "test".into(),
    })
    .unwrap();
    let mut ids = Vec::new();
    for name in ["first", "second"] {
        let root = data.path().join(name);
        std::fs::create_dir(&root).unwrap();
        std::fs::write(root.join("project.txt"), "keep").unwrap();
        let workspace = host
            .dispatch("workspace.open", json!({"path":root}))
            .await
            .unwrap();
        let id = workspace["id"].as_str().unwrap();
        host.dispatch(
            "agents.createSession",
            json!({"workspaceId":id,"adapterId":"claude-code","title":name}),
        )
        .await
        .unwrap();
        ids.push(id.to_owned());
    }
    assert_eq!(
        host.dispatch("host.hello", json!({})).await.unwrap()["dataDir"],
        json!(data.path())
    );
    for method in ["agents.deleteAllSessions", "workspace.forgetAll"] {
        assert_eq!(
            host.dispatch(method, json!({"confirm":false}))
                .await
                .unwrap_err()
                .code,
            ErrorCode::InvalidParams
        );
    }
    let mut events = host.subscribe();
    host.dispatch(
        "agents.deleteAllSessions",
        json!({"workspaceId":ids[0],"confirm":true}),
    )
    .await
    .unwrap();
    let cleared = loop {
        let event = events.try_recv().unwrap();
        if event.event == "agents.sessionsCleared" {
            break event;
        }
    };
    assert_eq!(cleared.event, "agents.sessionsCleared");
    assert_eq!(cleared.payload["workspaceId"], ids[0]);
    for (index, id) in ids.iter().enumerate() {
        let sessions = host
            .dispatch("agents.listSessions", json!({"workspaceId":id}))
            .await
            .unwrap();
        assert_eq!(sessions["sessions"].as_array().unwrap().len(), index);
    }
    host.dispatch("agents.deleteAllSessions", json!({"confirm":true}))
        .await
        .unwrap();
    let sessions = host
        .dispatch("agents.listSessions", json!({"workspaceId":ids[1]}))
        .await
        .unwrap();
    assert_eq!(sessions["sessions"], json!([]));
    host.dispatch(
        "settings.set",
        json!({"scope":"user","key":"lastWorkspaceId","value":ids[1]}),
    )
    .await
    .unwrap();
    host.dispatch("workspace.forgetAll", json!({"confirm":true}))
        .await
        .unwrap();
    assert_eq!(
        host.dispatch("workspace.recent", json!({})).await.unwrap()["workspaces"],
        json!([])
    );
    assert!(
        host.dispatch("settings.getAll", json!({"scope":"user"}))
            .await
            .unwrap()["values"]
            .get("lastWorkspaceId")
            .is_none()
    );
    assert_eq!(
        std::fs::read_to_string(data.path().join("first/project.txt")).unwrap(),
        "keep"
    );
}

#[tokio::test]
async fn tasks_stream_output_and_health_records_the_exit() {
    if std::process::Command::new("node")
        .arg("--version")
        .output()
        .is_err()
    {
        eprintln!(
            "SKIPPED tasks_stream_output_and_health_records_the_exit: Node.js is not installed"
        );
        return;
    }
    let data = tempfile::tempdir().unwrap();
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir(root.path().join("nested")).unwrap();
    let host = Host::new(HostConfig {
        data_dir: data.path().into(),
        launch_path: None,
        allowed_roots: None,
        host_version: "test".into(),
        remote: Default::default(),
    })
    .unwrap();
    let workspace = host
        .dispatch("workspace.open", json!({"path":root.path()}))
        .await
        .unwrap();
    let id = workspace["id"].as_str().unwrap();
    let mut events = host.subscribe();
    let argv = json!(["node", "-e", "console.log('task-ok'); process.exit(3)"]);
    let task = host
        .dispatch(
            "tasks.run",
            json!({"workspaceId":id,"argv":argv,"cwd":"nested"}),
        )
        .await
        .unwrap();
    let message = tokio::time::timeout(std::time::Duration::from_secs(8), async {
        let mut output = String::new();
        loop {
            let event = events.recv().await.unwrap();
            if event.payload["taskRunId"] != task["taskRunId"] {
                continue;
            }
            match event.event.as_str() {
                "tasks.output" => output.push_str(event.payload["text"].as_str().unwrap()),
                "tasks.exit" => {
                    assert_eq!(event.payload["exitCode"], 3);
                    return output;
                }
                _ => {}
            }
        }
    })
    .await
    .unwrap();
    assert!(message.contains("task-ok"));
    host.dispatch("settings.set", json!({"scope":"user","key":"environments.profiles","value":[
        {"id":"fixture","name":"Fixture","cwd":"nested","tasks":[{"id":"probe","label":"Probe","argv":argv,"kind":"test"}]}
    ]})).await.unwrap();
    host.dispatch(
        "settings.set",
        json!({"scope":"user","key":"environments.active","value":"fixture"}),
    )
    .await
    .unwrap();
    let checks = host
        .dispatch("health.run", json!({"workspaceId":id}))
        .await
        .unwrap();
    assert_eq!(checks[0]["exitCode"], 3);
    assert_eq!(checks[0]["trigger"], "manual");
    assert!(
        checks[0]["outputTail"]
            .as_str()
            .unwrap()
            .contains("task-ok")
    );
    let history = host
        .dispatch("health.history", json!({"workspaceId":id}))
        .await
        .unwrap();
    assert_eq!(history, checks);
    let latest = host
        .dispatch("health.latest", json!({"workspaceId":id}))
        .await
        .unwrap();
    assert_eq!(latest["results"], checks);
    let outside = host
        .dispatch(
            "tasks.run",
            json!({"workspaceId":id,"argv":argv,"cwd":"../"}),
        )
        .await
        .unwrap_err();
    assert_eq!(outside.code, ErrorCode::InvalidParams);
}

#[test]
fn host_initializes_before_entering_tokio() {
    let data = tempfile::tempdir().unwrap();
    let host = Host::new(HostConfig {
        data_dir: data.path().into(),
        launch_path: None,
        allowed_roots: None,
        host_version: "test".into(),
        remote: Default::default(),
    })
    .unwrap();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let result = runtime
        .block_on(host.dispatch("host.hello", json!({})))
        .unwrap();
    assert!(
        result["capabilities"]
            .as_array()
            .unwrap()
            .contains(&json!("health"))
    );
}

#[tokio::test]
async fn project_memory_crud_and_prompt_preserve_the_visible_attachment() {
    let root = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    let host = Host::new(HostConfig {
        data_dir: data.path().into(),
        launch_path: None,
        allowed_roots: None,
        host_version: "test".into(),
        remote: Default::default(),
    })
    .unwrap();
    let workspace = host
        .dispatch("workspace.open", json!({"path":root.path()}))
        .await
        .unwrap();
    let id = workspace["id"].as_str().unwrap();
    let item = host.dispatch("memory.save", json!({"workspaceId":id,"title":"Style","body":"Keep notes local","category":"convention","source":"user","enabled":true})).await.unwrap();
    let saved = host
        .dispatch("memory.list", json!({"workspaceId":id}))
        .await
        .unwrap();
    assert_eq!(saved, json!([item.clone()]));
    let updated = host.dispatch("memory.save", json!({
        "workspaceId":id,"id":item["id"],"title":"Revised","body":"🌸".repeat(9000),"category":"constraint","source":"user","enabled":true
    })).await.unwrap();
    let memory: MemoryItem = serde_json::from_value(updated).unwrap();
    let output = render_memory(std::slice::from_ref(&memory)).unwrap();
    assert!(output.starts_with("### Revised\n\n"));
    assert!(
        output.len() <= 16 * 1024 && output.ends_with("[Project memory truncated at 16 KiB]\n")
    );
    let prompt = vc_agents::sessions::format_prompt(
        "Example",
        &[ContextItem::ProjectMemory {
            item_ids: vec![memory.id],
            text: output.clone(),
        }],
        root.path(),
    );
    assert!(prompt.contains(&output));
    assert!(
        host.dispatch("memory.clear", json!({"workspaceId":id,"confirm":false}))
            .await
            .is_err()
    );
    host.dispatch("memory.delete", json!({"workspaceId":id,"id":item["id"]}))
        .await
        .unwrap();
    assert_eq!(
        host.dispatch("memory.list", json!({"workspaceId":id}))
            .await
            .unwrap(),
        json!([])
    );
}

#[tokio::test]
async fn extension_install_requires_permission_and_preserves_verified_contributions() {
    let root = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    let source = root.path().join("template");
    std::fs::create_dir(&source).unwrap();
    let template =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../extensions/template");
    for file in std::fs::read_dir(template).unwrap() {
        let file = file.unwrap();
        std::fs::copy(file.path(), source.join(file.file_name())).unwrap();
    }
    let host = Host::new(HostConfig {
        data_dir: data.path().into(),
        launch_path: None,
        allowed_roots: None,
        host_version: "test".into(),
        remote: Default::default(),
    })
    .unwrap();
    host.dispatch("workspace.open", json!({"path":root.path()}))
        .await
        .unwrap();
    let review = host
        .dispatch("extensions.inspect", json!({"path":source}))
        .await
        .unwrap();
    assert_eq!(review["errors"], json!([]));
    let fail = host
        .dispatch(
            "extensions.install",
            json!({"path":source,"grantedPermissions":[]}),
        )
        .await
        .unwrap_err();
    assert_eq!(fail.code, ErrorCode::PermissionDenied);
    let install =
        json!({"path":source,"grantedPermissions":["process"],"fingerprint":review["fingerprint"]});
    let installed = host
        .dispatch("extensions.install", install.clone())
        .await
        .unwrap();
    assert_eq!(installed["enabled"], true);
    assert!(
        data.path()
            .join("extensions/example.workbench/theme.json")
            .is_file()
    );
    let duplicate = host
        .dispatch("extensions.install", install.clone())
        .await
        .unwrap_err();
    assert_eq!(duplicate.code, ErrorCode::AlreadyExists);
    let merged = host
        .dispatch("extensions.contributions", json!({}))
        .await
        .unwrap();
    assert_eq!(
        merged[0]["contributes"]["themes"][0]["name"],
        "Workbench Blue"
    );
    host.dispatch(
        "extensions.setEnabled",
        json!({"id":"example.workbench","enabled":false}),
    )
    .await
    .unwrap();
    assert_eq!(
        host.dispatch("extensions.contributions", json!({}))
            .await
            .unwrap(),
        json!([])
    );
    let mut replace = install;
    replace["replace"] = true.into();
    host.dispatch("extensions.install", replace).await.unwrap();
    host.dispatch("extensions.uninstall", json!({"id":"example.workbench"}))
        .await
        .unwrap();
    assert_eq!(
        host.dispatch("extensions.list", json!({})).await.unwrap(),
        json!([])
    );
    assert!(!data.path().join("extensions/example.workbench").exists());
}

#[tokio::test]
async fn live_project_index_updates_a_changed_file_without_an_explorer_watch() {
    let root = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    let source = root.path().join("project.ts");
    std::fs::write(&source, "export function BeforeEdit() {}").unwrap();
    let host = Host::new(HostConfig {
        data_dir: data.path().into(),
        launch_path: None,
        allowed_roots: None,
        host_version: "test".into(),
        remote: Default::default(),
    })
    .unwrap();
    let workspace = host
        .dispatch("workspace.open", json!({"path":root.path()}))
        .await
        .unwrap();
    let id = workspace["id"].as_str().unwrap();
    let wait_symbol = |symbol: &'static str| {
        let host = host.clone();
        async move {
            tokio::time::timeout(std::time::Duration::from_secs(8), async {
                loop {
                    let result = host
                        .dispatch("index.symbols", json!({"workspaceId":id,"query":symbol}))
                        .await;
                    if result.is_ok_and(|items| {
                        items
                            .as_array()
                            .unwrap()
                            .iter()
                            .any(|item| item["name"] == symbol)
                    }) {
                        break;
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(40)).await;
                }
            })
            .await
            .unwrap();
        }
    };
    wait_symbol("BeforeEdit").await;
    std::fs::write(&source, "export function AfterEdit() {}").unwrap();
    wait_symbol("AfterEdit").await;
    assert_eq!(
        host.dispatch(
            "index.symbols",
            json!({"workspaceId":id,"query":"BeforeEdit"})
        )
        .await
        .unwrap(),
        json!([])
    );
}

#[tokio::test]
async fn new_server_profiles_are_persistent_and_each_host_start_has_its_own_instance() {
    let data = tempfile::tempdir().unwrap();
    let config = || HostConfig {
        launch_path: None,
        data_dir: data.path().into(),
        allowed_roots: None,
        remote: Default::default(),
        host_version: "test".into(),
    };
    let host = Host::new_with_memory_secrets(config()).unwrap();
    let hello = host.dispatch("host.hello", json!({})).await.unwrap();
    assert_eq!(hello["instanceId"], host.instance_id());
    let options = json!({"name":"Build box","host":"build.invalid","port":22,"username":"dev",
        "authMethod":"agent","keyPath":null,"jumpServerId":null,"defaultDir":null,
        "connectTimeoutSecs":15,"keepaliveSecs":30,"autoReconnect":false});
    // A client that does not send the field gets the default for new profiles.
    let created = host
        .dispatch("servers.create", options.clone())
        .await
        .unwrap();
    assert_eq!(created["options"]["helperMode"], "persistent");
    let mut session = options.clone();
    session["helperMode"] = json!("session");
    let id = created["id"].clone();
    let updated = host
        .dispatch("servers.update", json!({"serverId":id,"options":session}))
        .await
        .unwrap();
    assert_eq!(updated["options"]["helperMode"], "session");
    // Omitting the field on update keeps what is stored.
    let kept = host
        .dispatch("servers.update", json!({"serverId":id,"options":options}))
        .await
        .unwrap();
    assert_eq!(kept["options"]["helperMode"], "session");
    let refused = host
        .dispatch(
            "servers.daemonStop",
            json!({"connectionId":"none","confirm":false}),
        )
        .await
        .unwrap_err();
    assert_eq!(refused.code, ErrorCode::InvalidParams);
    drop(host);
    let restarted = Host::new_with_memory_secrets(config()).unwrap();
    assert_ne!(
        restarted.dispatch("host.hello", json!({})).await.unwrap()["instanceId"],
        hello["instanceId"]
    );
}

#[cfg(unix)]
#[tokio::test]
async fn owned_processes_are_listed_and_only_they_can_be_stopped() {
    let data = tempfile::tempdir().unwrap();
    let root = tempfile::tempdir().unwrap();
    let host = Host::new(HostConfig {
        launch_path: None,
        data_dir: data.path().into(),
        allowed_roots: None,
        remote: Default::default(),
        host_version: "test".into(),
    })
    .unwrap();
    let workspace = host
        .dispatch("workspace.open", json!({"path":root.path()}))
        .await
        .unwrap();
    let list = || async { host.dispatch("host.processes", json!({})).await.unwrap() };
    assert_eq!(list().await, json!([]));
    let terminal = host
        .dispatch(
            "pty.spawn",
            json!({"program":"/bin/sh","cwd":root.path(),"cols":80,"rows":24}),
        )
        .await
        .unwrap();
    let task = host
        .dispatch(
            "tasks.run",
            json!({"workspaceId":workspace["id"],"argv":["/bin/sh","-c","sleep 60"]}),
        )
        .await
        .unwrap();
    let owned = list().await;
    let owned = owned.as_array().unwrap();
    assert_eq!(owned.len(), 2, "{owned:?}");
    let of = |kind: &str| {
        owned
            .iter()
            .find(|process| process["kind"] == kind)
            .unwrap()
    };
    let shell = of("terminal");
    assert_eq!(shell["pid"], terminal["pid"]);
    assert_eq!(shell["owner"], terminal["ptyId"]);
    assert_eq!(shell["startedAt"], terminal["createdAt"]);
    assert_eq!(shell["label"], "/bin/sh");
    let sleeper = of("task");
    assert_eq!(sleeper["owner"], task["taskRunId"]);
    assert_eq!(sleeper["label"], "/bin/sh");
    assert!(sleeper["startedAt"].is_string());
    for process in owned {
        // Measured on Linux; unknown, not invented, elsewhere.
        if cfg!(target_os = "linux") {
            assert!(process["rssKib"].as_u64().unwrap() > 0, "{process}");
            assert!(process["cpuMs"].is_u64(), "{process}");
        } else {
            assert!(process["rssKib"].is_null() && process["cpuMs"].is_null());
        }
    }
    // This test process and init are running, but this host did not start them.
    for foreign in [std::process::id(), 1] {
        for method in ["host.processStop", "host.processRestart"] {
            let error = host
                .dispatch(method, json!({ "pid": foreign }))
                .await
                .unwrap_err();
            assert_eq!(
                error.code,
                ErrorCode::PermissionDenied,
                "{method} {foreign}"
            );
        }
    }
    // Only an agent turn has a prompt to send again.
    let error = host
        .dispatch("host.processRestart", json!({ "pid": shell["pid"] }))
        .await
        .unwrap_err();
    assert_eq!(error.code, ErrorCode::Unsupported);
    for process in owned {
        host.dispatch("host.processStop", json!({ "pid": process["pid"] }))
            .await
            .unwrap();
    }
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        while list().await != json!([]) {
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("stopped processes are still listed");
    // Once it has exited, the pid is no longer this host's to signal.
    let error = host
        .dispatch("host.processStop", json!({ "pid": sleeper["pid"] }))
        .await
        .unwrap_err();
    assert_eq!(error.code, ErrorCode::PermissionDenied);

    // A language server, with the scripted stand-in of the vc-lsp tests.
    if vc_lsp::executable("python3").is_none() {
        eprintln!(
            "SKIPPED owned_processes_are_listed_and_only_they_can_be_stopped (language-server part): python3 is not on PATH"
        );
        return;
    }
    let script = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../vc-lsp/tests/fake_server.py"
    );
    host.dispatch(
        "settings.set",
        json!({"scope":"user","key":"lsp.servers","value":{"demo":{"command":"python3","args":[script]}}}),
    )
    .await
    .unwrap();
    let file = root.path().join("file.demo");
    std::fs::write(&file, "one").unwrap();
    let document = |version: u32, text: &str| json!({"workspaceId":workspace["id"],"path":file,"languageId":"demo","version":version,"text":text});
    host.dispatch("lsp.open", document(1, "one")).await.unwrap();
    // The one owned process, once the server has started.
    let language_server = || async {
        tokio::time::timeout(std::time::Duration::from_secs(20), async {
            loop {
                if let Some(process) = list().await.as_array().unwrap().first() {
                    return process.clone();
                }
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            }
        })
        .await
        .expect("no language server was listed")
    };
    let first = language_server().await;
    assert_eq!(first["kind"], "language_server");
    assert_eq!(first["owner"], workspace["id"]);
    assert_eq!(first["label"], "python3");
    if cfg!(target_os = "linux") {
        assert!(first["startedAt"].is_string(), "{first}");
        assert!(first["rssKib"].as_u64().unwrap() > 0, "{first}");
    }
    let error = host
        .dispatch("host.processRestart", json!({ "pid": first["pid"] }))
        .await
        .unwrap_err();
    assert_eq!(error.code, ErrorCode::Unsupported);
    host.dispatch("host.processStop", json!({ "pid": first["pid"] }))
        .await
        .unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        while list().await != json!([]) {
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("the stopped language server is still listed");
    // The document is still open in the editor: its next edit starts the server again.
    host.dispatch("lsp.change", document(2, "two"))
        .await
        .unwrap();
    let second = language_server().await;
    assert_eq!(second["kind"], "language_server");
    assert_ne!(second["pid"], first["pid"]);
}
