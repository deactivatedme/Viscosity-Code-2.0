//! Agent event retention through the host: settings, bounded passes, the archive, and the
//! data that must survive.
use super::*;
use serde_json::json;

fn host(data: &Path) -> Arc<Host> {
    Host::new(HostConfig {
        launch_path: None,
        data_dir: data.into(),
        allowed_roots: None,
        remote: Default::default(),
        host_version: "test".into(),
    })
    .unwrap()
}

async fn session(host: &Host, workspace: &Value, status: AgentStatus) -> String {
    let created = host
        .dispatch(
            "agents.createSession",
            json!({"workspaceId":workspace["id"],"adapterId":"claude-code"}),
        )
        .await
        .unwrap();
    let id = created["id"].as_str().unwrap().to_owned();
    let mut session = host.agents.session(&id).unwrap();
    let mut store = lock(&host.store).unwrap();
    let prompt = |text: &str| AgentEvent::UserMessage {
        text: text.into(),
        context: vec![],
        proposed_by: None,
    };
    // seq 1 prompt, 2..=1005 thinking, 1006 answer, 1007 permission request, 1008 its
    // answer, 1009 tool result, then the newest turn: 1010 prompt, 1011 thinking.
    store.agent_append(&mut session, &prompt("first")).unwrap();
    for index in 0..1004 {
        let thought = AgentEvent::Thinking {
            message_id: "m".into(),
            text: Some(format!("thought {index}")),
        };
        store.agent_append(&mut session, &thought).unwrap();
    }
    for event in [
        AgentEvent::AssistantMessage {
            message_id: "m".into(),
            text: "the answer".into(),
        },
        AgentEvent::PermissionRequested {
            request_id: "r".into(),
            tool_name: "Bash".into(),
            title: "ls".into(),
            input: json!({}),
            options: vec![],
        },
        AgentEvent::PermissionResolved {
            request_id: "r".into(),
            decision: Decision::Allow,
            resolved_by: None,
        },
        AgentEvent::ToolFinished {
            tool_call_id: "t".into(),
            status: ToolStatus::Ok,
            output: Some("file.txt".into()),
            file_changes: vec![],
            exit_code: Some(0),
        },
        prompt("second"),
        AgentEvent::Thinking {
            message_id: "n".into(),
            text: Some("newest".into()),
        },
    ] {
        store.agent_append(&mut session, &event).unwrap();
    }
    session.status = status;
    store.agent_update(&mut session).unwrap();
    id
}

#[tokio::test]
async fn retention_archives_bounded_passes_and_keeps_what_matters() {
    let data = tempfile::tempdir().unwrap();
    let root = tempfile::tempdir().unwrap();
    let host = host(data.path());
    let workspace = host
        .dispatch("workspace.open", json!({"path":root.path()}))
        .await
        .unwrap();
    let idle = session(&host, &workspace, AgentStatus::Idle).await;
    let running = session(&host, &workspace, AgentStatus::Running).await;
    let interrupted = session(&host, &workspace, AgentStatus::Interrupted).await;

    // Keep everything by default.
    assert_eq!(
        host.event_retention_pass().unwrap(),
        retention::Pass::default()
    );
    let set = |key: &str, scope: &str, value: Value| {
        host.dispatch(
            "settings.set",
            json!({"scope":scope,"key":key,"value":value}),
        )
    };
    for (key, scope, value) in [
        (AGENT_EVENTS_PER_SESSION, "user", json!(999)),
        (AGENT_EVENTS_PER_SESSION, "user", json!(-1)),
        (AGENT_EVENTS_PER_SESSION, "user", json!("1000")),
        (AGENT_EVENT_RETENTION_DAYS, "user", json!(3651)),
        (
            AGENT_EVENT_RETENTION_DAYS,
            &format!("workspace:{}", workspace["id"].as_str().unwrap()),
            json!(30),
        ),
    ] {
        assert_eq!(
            set(key, scope, value).await.unwrap_err().code,
            ErrorCode::InvalidParams
        );
    }
    set(AGENT_EVENT_RETENTION_DAYS, "user", json!(0))
        .await
        .unwrap();
    set(AGENT_EVENTS_PER_SESSION, "user", json!(1000))
        .await
        .unwrap();

    // 1011 events, at most 1000: eleven thinking events go, in passes of at most four.
    let mut passes = Vec::new();
    loop {
        let pass = host.event_retention_pass().unwrap();
        if pass.events == 0 {
            break;
        }
        assert!(pass.events <= retention::PASS_BUDGET);
        passes.push(pass.events);
    }
    assert_eq!(passes, [4, 4, 3]);

    let read = |id: &str| {
        let id = id.to_owned();
        let host = host.clone();
        async move {
            host.dispatch("agents.getSession", json!({"sessionId":id,"limit":2000}))
                .await
                .unwrap()
        }
    };
    let stored = read(&idle).await;
    assert_eq!(stored["session"]["archivedEvents"], 11);
    assert_eq!(stored["session"]["lifecycle"], "completed");
    let events = stored["events"].as_array().unwrap();
    assert_eq!(events.len(), 1000);
    // The oldest thinking events went; prompts, the answer, the permission request and
    // its decision, the tool result and the newest turn are all still there.
    assert_eq!(events[0]["seq"], 1);
    assert_eq!(events[1]["seq"], 13);
    let kinds: Vec<&str> = events
        .iter()
        .filter_map(|entry| entry["event"]["type"].as_str())
        .filter(|kind| *kind != "thinking")
        .collect();
    assert_eq!(
        kinds,
        [
            "userMessage",
            "assistantMessage",
            "permissionRequested",
            "permissionResolved",
            "toolFinished",
            "userMessage"
        ]
    );
    assert_eq!(events.last().unwrap()["event"]["text"], "newest");
    // Working and interrupted sessions are untouched.
    for id in [&running, &interrupted] {
        let stored = read(id).await;
        assert_eq!(stored["session"]["archivedEvents"], 0);
        assert_eq!(stored["events"].as_array().unwrap().len(), 1011);
    }

    // The archive holds exactly what left the store, oldest first, compressed.
    let path = retention::archive_path(data.path(), &idle);
    assert_eq!(&std::fs::read(&path).unwrap()[..2], [0x1f, 0x8b]);
    let archive = host
        .dispatch("agents.archive", json!({"sessionId":idle}))
        .await
        .unwrap();
    assert_eq!(archive["count"], 11);
    assert_eq!(archive["truncated"], false);
    let lines: Vec<Value> = archive["content"]
        .as_str()
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(
        lines
            .iter()
            .map(|line| line["seq"].as_u64().unwrap())
            .collect::<Vec<_>>(),
        (2..=12).collect::<Vec<_>>()
    );
    assert_eq!(lines[0]["event"]["text"], "thought 0");
    assert!(lines[0]["ts"].is_string());
    let empty = host
        .dispatch("agents.archive", json!({"sessionId":running}))
        .await
        .unwrap();
    assert_eq!(
        (empty["count"].as_u64(), empty["content"].as_str()),
        (Some(0), Some(""))
    );

    // Deleting the session removes its archive on the next pass.
    host.dispatch("agents.deleteSession", json!({"sessionId":idle}))
        .await
        .unwrap();
    assert!(path.exists());
    host.event_retention_pass().unwrap();
    assert!(!path.exists());
}

#[tokio::test]
async fn a_pass_stopped_between_archive_and_delete_loses_nothing() {
    let data = tempfile::tempdir().unwrap();
    let root = tempfile::tempdir().unwrap();
    let host = host(data.path());
    let workspace = host
        .dispatch("workspace.open", json!({"path":root.path()}))
        .await
        .unwrap();
    let idle = session(&host, &workspace, AgentStatus::Idle).await;
    host.dispatch(
        "settings.set",
        json!({"scope":"user","key":AGENT_EVENTS_PER_SESSION,"value":1000}),
    )
    .await
    .unwrap();
    // The archive was written and synced, then the host stopped before the delete: the
    // same events are archived again by the next pass, and read back once.
    let found = lock(&host.store)
        .unwrap()
        .retention_candidates(vc_store::RetentionPolicy {
            before: None,
            max_events: Some(1000),
            budget: retention::PASS_BUDGET,
        })
        .unwrap();
    retention::append_for_test(&retention::archive_path(data.path(), &idle), &found[0].1);
    while host.event_retention_pass().unwrap().events > 0 {}
    let archive = host
        .dispatch("agents.archive", json!({"sessionId":idle}))
        .await
        .unwrap();
    assert_eq!(archive["count"], 11);
    assert_eq!(archive["content"].as_str().unwrap().lines().count(), 11);
    let stored = host
        .dispatch("agents.getSession", json!({"sessionId":idle,"limit":2000}))
        .await
        .unwrap();
    assert_eq!(stored["events"].as_array().unwrap().len(), 1000);
}

#[tokio::test]
async fn a_handoff_after_retention_still_lists_earlier_commands_and_the_plan() {
    let data = tempfile::tempdir().unwrap();
    let root = tempfile::tempdir().unwrap();
    let host = host(data.path());
    let workspace = host
        .dispatch("workspace.open", json!({"path":root.path()}))
        .await
        .unwrap();
    let created = host
        .dispatch(
            "agents.createSession",
            json!({"workspaceId":workspace["id"],"adapterId":"claude-code"}),
        )
        .await
        .unwrap();
    let id = created["id"].as_str().unwrap().to_owned();
    {
        let mut session = host.agents.session(&id).unwrap();
        let mut store = lock(&host.store).unwrap();
        let prompt = |text: &str| AgentEvent::UserMessage {
            text: text.into(),
            context: vec![],
            proposed_by: None,
        };
        // A first turn that planned, ran a failing test command, then thought at length.
        for event in [
            prompt("first"),
            AgentEvent::PlanUpdated {
                entries: vec![AgentPlanEntry {
                    content: "Write the parser".into(),
                    status: AgentPlanStatus::Completed,
                    priority: None,
                }],
            },
            AgentEvent::ToolStarted {
                tool_call_id: "t".into(),
                name: "Bash".into(),
                title: "Run tests".into(),
                input: json!({"command":"cargo test"}),
            },
            AgentEvent::ToolFinished {
                tool_call_id: "t".into(),
                status: ToolStatus::Error,
                output: Some("test parser ... FAILED".into()),
                file_changes: vec![],
                exit_code: Some(101),
            },
        ] {
            store.agent_append(&mut session, &event).unwrap();
        }
        for index in 0..1000 {
            let thought = AgentEvent::Thinking {
                message_id: "m".into(),
                text: Some(format!("thought {index}")),
            };
            store.agent_append(&mut session, &thought).unwrap();
        }
        store.agent_append(&mut session, &prompt("second")).unwrap();
        session.status = AgentStatus::Idle;
        store.agent_update(&mut session).unwrap();
    }
    host.dispatch(
        "settings.set",
        json!({"scope":"user","key":AGENT_EVENTS_PER_SESSION,"value":1000}),
    )
    .await
    .unwrap();
    while host.event_retention_pass().unwrap().events > 0 {}
    let stored = host
        .dispatch("agents.getSession", json!({"sessionId":id,"limit":2000}))
        .await
        .unwrap();
    assert_eq!(stored["session"]["archivedEvents"], 5);

    let package: HandoffPackage = serde_json::from_value(
        host.dispatch("agents.handoffPreview", json!({"sessionId":id}))
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(package.completed_steps, ["Write the parser"]);
    assert_eq!(package.tests.len(), 1);
    assert_eq!(package.tests[0].command, "cargo test");
    assert_eq!(package.tests[0].exit_code, Some(101));
    assert!(
        package
            .known_failures
            .iter()
            .any(|failure| failure == "`cargo test` failed (exit 101)"),
        "{:?}",
        package.known_failures
    );
}

#[tokio::test]
async fn an_archive_reply_is_bounded_in_bytes() {
    let data = tempfile::tempdir().unwrap();
    let root = tempfile::tempdir().unwrap();
    let host = host(data.path());
    let workspace = host
        .dispatch("workspace.open", json!({"path":root.path()}))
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
    let path = retention::archive_path(data.path(), id);
    // Two passes' members: the second is appended after the first, streamed.
    for members in [1..=50u64, 51..=100] {
        let events: Vec<_> = members
            .map(|seq| vc_store::StoredEvent {
                seq,
                ts: "2026-01-01T00:00:00Z".into(),
                payload: json!({"type":"thinking","messageId":"m","text":"x".repeat(100)})
                    .to_string(),
            })
            .collect();
        retention::append_for_test(&path, &events);
    }
    let archive = host
        .dispatch("agents.archive", json!({"sessionId":id}))
        .await
        .unwrap();
    let content = archive["content"].as_str().unwrap();
    assert_eq!(archive["truncated"], true);
    assert!(content.len() <= 4096, "{}", content.len());
    let count = archive["count"].as_u64().unwrap();
    assert_eq!(content.lines().count() as u64, count);
    assert!(count > 10 && count < 50, "{count}");
    assert!(content.starts_with("{\"seq\":1,"));
}
