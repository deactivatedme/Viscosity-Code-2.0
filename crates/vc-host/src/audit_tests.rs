//! The audit record end to end through the host: permission answers by the user and by the
//! host, destructive Git confirmation, retention settings, and the owned process trees of a
//! stand-in agent after cancel, crash and shutdown.

use super::*;
use serde_json::json;
use std::{os::unix::fs::PermissionsExt, time::Duration};

const SCRIPTS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../viscosityd/tests/fixtures");

async fn audit(host: &Host, query: Value) -> Vec<AuditEntry> {
    serde_json::from_value::<AuditResult>(host.dispatch("audit.query", query).await.unwrap())
        .unwrap()
        .entries
}

/// Sends a prompt to the stand-in ACP agent and answers its permission request with
/// `decision`, or cancels the turn while the request is open when `decision` is `None`.
async fn permission_turn(host: &Host, session: &str, prompt: &str, decision: Option<&str>) {
    let mut events = host.subscribe();
    host.dispatch("agents.send", json!({"sessionId":session,"text":prompt}))
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            let envelope = events.recv().await.unwrap();
            let payload = &envelope.payload;
            if envelope.event == "agents.event"
                && payload["sessionId"] == session
                && payload["event"]["type"] == "permissionRequested"
            {
                assert_eq!(payload["event"]["title"], "rm -rf build");
                match decision {
                    Some(decision) => host
                        .dispatch(
                            "agents.respondPermission",
                            json!({"sessionId":session,"requestId":payload["event"]["requestId"],"decision":decision}),
                        )
                        .await
                        .unwrap(),
                    None => host
                        .dispatch("agents.cancel", json!({"sessionId":session}))
                        .await
                        .unwrap(),
                };
            } else if envelope.event == "agents.sessionChanged"
                && payload["session"]["id"] == session
                && matches!(payload["session"]["status"].as_str(), Some("idle" | "error"))
            {
                return;
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("turn {prompt:?} did not end"));
}

#[tokio::test]
async fn permission_answers_are_audited_with_the_user_or_the_host_as_actor() {
    let fixture = crate::share_tests::unshared_fixture().await;
    let host = &fixture.host;
    host.dispatch(
        "settings.set",
        json!({"scope":"user","key":"agents.acp.custom","value":[{"id":"audit-acp","name":"Audit ACP",
            "command":"python3","args":[format!("{SCRIPTS}/acp_agent.py")]}]}),
    )
    .await
    .unwrap();
    let session = host
        .dispatch(
            "agents.createSession",
            json!({"workspaceId":fixture.workspace_id,"adapterId":"audit-acp"}),
        )
        .await
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    permission_turn(host, &session, "destructive reject", Some("deny")).await;
    permission_turn(host, &session, "destructive", Some("allow")).await;
    permission_turn(host, &session, "destructive cancel", None).await;
    let entries = audit(
        host,
        json!({"sessionId":session,"actions":["agent.permission"]}),
    )
    .await;
    assert_eq!(
        entries
            .iter()
            .map(|entry| (entry.actor.as_str(), entry.decision.as_str()))
            .collect::<Vec<_>>(),
        [("host", "deny"), ("user", "allow"), ("user", "deny")]
    );
    for entry in &entries {
        assert_eq!(entry.detail["tool"], "Run command");
        assert_eq!(entry.detail["request"], json!({"command":"rm -rf build"}));
        assert_eq!(
            entry.workspace_id.as_deref(),
            Some(fixture.workspace_id.as_str())
        );
    }
    // Deleting the session keeps its decisions.
    host.dispatch("agents.deleteSession", json!({"sessionId":session}))
        .await
        .unwrap();
    assert_eq!(
        audit(
            host,
            json!({"sessionId":session,"actor":"host","actions":["agent.permission"]})
        )
        .await
        .len(),
        1
    );
}

#[tokio::test]
async fn destructive_git_needs_confirm_and_is_recorded() {
    let fixture = crate::share_tests::unshared_fixture().await;
    let host = &fixture.host;
    let root = &fixture.other;
    let git = |args: &[&str]| {
        let status = vc_platform::raw_command("git")
            .args(args)
            .current_dir(root)
            .env("GIT_AUTHOR_NAME", "Fixture")
            .env("GIT_AUTHOR_EMAIL", "fixture@example.invalid")
            .env("GIT_COMMITTER_NAME", "Fixture")
            .env("GIT_COMMITTER_EMAIL", "fixture@example.invalid")
            .status()
            .unwrap();
        assert!(status.success());
    };
    git(&["init", "-q"]);
    git(&["add", "."]);
    git(&["commit", "-qm", "base"]);
    std::fs::write(root.join("b.txt"), "unsaved work\n").unwrap();
    let discard = |confirm: Option<bool>| {
        host.dispatch(
            "git.discard",
            json!({"root":root,"paths":["b.txt"],"confirm":confirm}),
        )
    };
    let refused = discard(None).await.unwrap_err();
    assert_eq!(refused.code, ErrorCode::InvalidParams);
    assert_eq!(refused.details.unwrap()["kind"], "confirm_required");
    assert_eq!(
        std::fs::read_to_string(root.join("b.txt")).unwrap(),
        "unsaved work\n"
    );
    discard(Some(true)).await.unwrap();
    assert_eq!(
        std::fs::read_to_string(root.join("b.txt")).unwrap(),
        "private\n"
    );
    let amend = host
        .dispatch(
            "git.commit",
            json!({"root":root,"message":"rewritten","amend":true}),
        )
        .await
        .unwrap_err();
    assert_eq!(amend.details.unwrap()["kind"], "confirm_required");
    let merge = host
        .dispatch("git.merge", json!({"root":root,"branch":"main"}))
        .await
        .unwrap_err();
    assert_eq!(merge.details.unwrap()["kind"], "confirm_required");
    let entries = audit(host, json!({"actions":["git.discard"]})).await;
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].actor, "user");
    assert_eq!(entries[0].decision, "executed");
    assert_eq!(entries[0].detail["paths"], json!(["b.txt"]));
    // Text search reaches the detail; the time range excludes what is outside it.
    assert_eq!(audit(host, json!({"text":"B.TXT"})).await.len(), 1);
    assert!(
        audit(host, json!({"to":"2000-01-01T00:00:00Z"}))
            .await
            .is_empty()
    );
    let exported: AuditExport =
        serde_json::from_value(host.dispatch("audit.export", json!({})).await.unwrap()).unwrap();
    assert_eq!(exported.count, 1);
    assert!(!exported.truncated);
    assert!(exported.content.contains("git.discard"));
    // An export is bounded (3 rows under test) and says when it left rows out.
    for n in 0..3 {
        host.record(vc_store::AuditRecord::new(
            "user",
            "test.bulk",
            "x",
            "allow",
            json!({"n": n}),
        ))
        .unwrap();
    }
    let exported: AuditExport =
        serde_json::from_value(host.dispatch("audit.export", json!({})).await.unwrap()).unwrap();
    assert_eq!((exported.count, exported.truncated), (3, true));
    // A bound that does not parse is refused instead of widening the query to every row.
    for method in ["audit.query", "audit.export"] {
        let error = host
            .dispatch(method, json!({"to":"2026-13-01"}))
            .await
            .unwrap_err();
        assert_eq!(error.code, ErrorCode::InvalidParams, "{method}");
    }
}

#[tokio::test]
async fn retention_has_floors_and_reports_the_log() {
    let fixture = crate::share_tests::unshared_fixture().await;
    let host = &fixture.host;
    let set = |key: &str, scope: &str, value: Value| {
        host.dispatch(
            "settings.set",
            json!({"scope":scope,"key":key,"value":value}),
        )
    };
    for (key, scope, value) in [
        (AUDIT_RETENTION_DAYS, "user", json!(29)),
        (AUDIT_MAX_ROWS, "user", json!(9_999)),
        (AUDIT_RETENTION_DAYS, "user", json!("90")),
        (
            AUDIT_RETENTION_DAYS,
            &format!("workspace:{}", fixture.workspace_id),
            json!(90),
        ),
    ] {
        assert_eq!(
            set(key, scope, value).await.unwrap_err().code,
            ErrorCode::InvalidParams
        );
    }
    set(AUDIT_RETENTION_DAYS, "user", json!(30)).await.unwrap();
    let retention: AuditRetention =
        serde_json::from_value(host.dispatch("audit.retention", json!({})).await.unwrap()).unwrap();
    assert_eq!(retention.retention_days, 30);
    assert_eq!(retention.max_rows, AUDIT_MAX_ROWS_DEFAULT);
    assert_eq!(
        (retention.min_retention_days, retention.min_rows),
        (30, 10_000)
    );
    assert_eq!(host.audit_prune().unwrap(), 0);
}

/// Whether a process is still running (a zombie waiting for its reaper is not).
fn alive(pid: u32) -> bool {
    std::fs::read_to_string(format!("/proc/{pid}/stat"))
        .ok()
        .and_then(|stat| {
            stat.rsplit_once(')')
                .and_then(|(_, rest)| rest.split_whitespace().next().map(str::to_owned))
        })
        .is_some_and(|state| state != "Z")
}

async fn wait_for_file(path: &Path) -> u32 {
    for _ in 0..200 {
        if let Ok(text) = std::fs::read_to_string(path)
            && let Ok(pid) = text.trim().parse()
        {
            return pid;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("{} was not written", path.display());
}

async fn gone(pid: u32) -> bool {
    for _ in 0..100 {
        if !alive(pid) {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    false
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn no_child_of_the_agent_tree_survives_cancel_or_crash() {
    let fixture = crate::share_tests::unshared_fixture().await;
    let host = &fixture.host;
    let bin = tempfile::tempdir().unwrap();
    let claude = bin.path().join("claude");
    // The stand-in starts a grandchild that ignores SIGINT and SIGTERM, records its pid,
    // then crashes or hangs. Shutdown (which ends every tree of the process) is covered by
    // the daemon test `daemon_shutdown_ends_agent_trees`.
    std::fs::write(
        &claude,
        "#!/bin/sh\n\
         case \"$1\" in --version) echo 'stand-in 1.0'; exit 0;; auth) echo '{}'; exit 0;; esac\n\
         input=$(cat)\n\
         (trap '' INT TERM; exec sleep 300) &\n\
         echo $! > \"grandchild-$input\"\n\
         case \"$input\" in crash) exit 3;; esac\n\
         exec sleep 300\n",
    )
    .unwrap();
    std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).unwrap();
    host.dispatch(
        "settings.set",
        json!({"scope":"user","key":"agents.claude.executable","value":claude}),
    )
    .await
    .unwrap();
    for input in ["cancel", "crash"] {
        let session = host
            .dispatch(
                "agents.createSession",
                json!({"workspaceId":fixture.workspace_id,"adapterId":"claude-code","permissionMode":"plan"}),
            )
            .await
            .unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned();
        host.dispatch("agents.send", json!({"sessionId":session,"text":input}))
            .await
            .unwrap();
        let pid = wait_for_file(&fixture.shared.join(format!("grandchild-{input}"))).await;
        // After a crash the tree may already be gone: the host ends it as the agent exits.
        if input == "cancel" {
            assert!(alive(pid));
            host.dispatch("agents.cancel", json!({"sessionId":session}))
                .await
                .unwrap();
        }
        assert!(gone(pid).await, "{input}: grandchild {pid} survived");
    }
    // The host's ceiling counted these standalone turns and released them.
    assert!(host.missions.slots().try_acquire().is_some());
}

/// A key pasted into the alias is refused by the provider layer before it is stored or
/// remembered for redaction: the audit row of the failed attempt must not carry it.
#[tokio::test]
async fn a_refused_credential_leaves_no_key_in_the_audit_log() {
    let fixture = crate::share_tests::unshared_fixture().await;
    let host = &fixture.host;
    // Shaped like no pattern the redactor knows, so only leaving it out keeps it out.
    let key = "AIzaFixtureKeyNotAPattern0123456789abcd";
    let refused = host
        .dispatch(
            "accounts.create",
            json!({"provider":"gemini","alias":key,"authMethod":"api_key","secret":key}),
        )
        .await
        .unwrap_err();
    assert_eq!(refused.code, ErrorCode::InvalidParams, "{refused:?}");
    let rows = audit(host, json!({"actions":["credential.create"]})).await;
    assert_eq!(rows.len(), 1);
    assert_eq!(
        (rows[0].decision.as_str(), rows[0].subject.as_str()),
        ("failed", "gemini")
    );
    assert!(
        !serde_json::to_string(&rows)
            .unwrap()
            .contains("AIzaFixtureKey")
    );
    let export = host.dispatch("audit.export", json!({})).await.unwrap();
    assert!(!export.to_string().contains("AIzaFixtureKey"));
}

/// A task the host starts on its own after an agent turn runs agent-written code: it gets the
/// agent environment. A task the user starts keeps the user's environment.
#[tokio::test]
async fn automatic_tasks_get_the_agent_environment() {
    let root = tempfile::tempdir().unwrap();
    let (events, _) = tokio::sync::broadcast::channel(16);
    let tasks = crate::tasks::Tasks::new(events);
    // Cargo sets this for the test process; the agent environment does not list it.
    let run = |protected| {
        let (_, done) = tasks
            .start(
                TaskRun {
                    workspace_id: "w".into(),
                    argv: ["sh", "-c", "printf %s \"${CARGO_PKG_NAME:-withheld}\""]
                        .map(String::from)
                        .to_vec(),
                    cwd: None,
                    env: None,
                },
                root.path().to_path_buf(),
                protected,
            )
            .unwrap();
        done
    };
    let user = run(false).await.unwrap();
    let automatic = run(true).await.unwrap();
    assert_eq!(user.tail.trim(), "vc-host");
    assert_eq!(automatic.tail.trim(), "withheld");
}
