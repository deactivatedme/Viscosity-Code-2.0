use super::*;
use crate::{
    adapters::{claude_code::ClaudeParser, codex::CodexParser},
    process::Parser,
};
use std::path::Path;
#[cfg(unix)]
use std::time::Duration;
use vc_protocol::*;

fn read(mut parser: impl Parser, file: &str) -> Vec<AgentEvent> {
    file.lines().flat_map(|line| parser.parse(line)).collect()
}
fn kinds(events: &[AgentEvent]) -> Vec<&'static str> {
    events.iter().map(AgentEvent::kind).collect()
}

#[test]
fn claude_fixtures_and_unknown_lines() {
    let events = read(
        ClaudeParser::default(),
        include_str!("../../../fixtures/agent-streams/claude-stream.ndjson"),
    );
    assert_eq!(
        kinds(&events),
        [
            "rateLimit",
            "sessionStarted",
            "diagnostic",
            "assistantDelta",
            "assistantMessage",
            "usage",
            "turnCompleted"
        ]
    );
    assert!(
        matches!(&events[3],AgentEvent::AssistantDelta{message_id,text} if message_id=="id-0001" && text=="ok")
    );
    assert!(matches!(
        &events[5],
        AgentEvent::Usage {
            cost_usd: Some(_),
            context_window: Some(1_000_000),
            ..
        }
    ));
    let events = read(
        ClaudeParser::default(),
        include_str!("../../../fixtures/agent-streams/claude-multi.ndjson"),
    );
    assert_eq!(
        kinds(&events),
        [
            "sessionStarted",
            "rateLimit",
            "diagnostic",
            "diagnostic",
            "thinking",
            "toolStarted",
            "toolFinished",
            "toolStarted",
            "toolFinished",
            "assistantMessage",
            "usage",
            "turnCompleted",
            "sessionStarted",
            "assistantMessage",
            "usage",
            "turnCompleted"
        ]
    );
    assert!(
        matches!(&events[6],AgentEvent::ToolFinished{file_changes,..} if file_changes[0].path=="/workspace/probe.txt" && file_changes[0].kind==AgentChangeKind::Create)
    );
    let events = read(
        ClaudeParser::default(),
        "oops\n{\"type\":\"unknown\"}\n{\"type\":\"result\",\"is_error\":false}",
    );
    assert_eq!(
        kinds(&events),
        ["diagnostic", "diagnostic", "usage", "turnCompleted"]
    );
}

#[test]
fn codex_captured_turns() {
    let parser = || CodexParser {
        mode: "workspace-write".into(),
        model: None,
    };
    let events = read(
        parser(),
        include_str!("../../../fixtures/agent-streams/codex-stream.ndjson"),
    );
    assert_eq!(
        kinds(&events),
        [
            "sessionStarted",
            "assistantMessage",
            "usage",
            "turnCompleted"
        ]
    );
    assert!(matches!(
        &events[2],
        AgentEvent::Usage {
            input_tokens: Some(17253),
            cost_usd: None,
            ..
        }
    ));
    let events = read(
        parser(),
        include_str!("../../../fixtures/agent-streams/codex-tool.ndjson"),
    );
    assert_eq!(
        kinds(&events),
        [
            "sessionStarted",
            "assistantMessage",
            "toolStarted",
            "toolFinished",
            "assistantMessage",
            "usage",
            "turnCompleted"
        ]
    );
    assert!(
        matches!(&events[3],AgentEvent::ToolFinished{status:ToolStatus::Error,file_changes,..} if file_changes[0].path=="/workspace/probe2.txt")
    );
}

#[test]
fn delimited_context_and_output_cap() {
    let prompt = sessions::format_prompt(
        "hello",
        &[
            ContextItem::File {
                path: "/workspace/file".into(),
            },
            ContextItem::Selection {
                path: "/workspace/sel".into(),
                start_line: 3,
                end_line: 8,
                text: "```\nhello".into(),
            },
        ],
        Path::new("/workspace"),
    );
    assert!(prompt.contains("File: file"));
    assert!(prompt.contains("Selection from sel:3-8\n````"));
    let text = process::filtered(&"é".repeat(40_000));
    assert!(text.len() <= 64 * 1024 && text.ends_with("[truncated]"));
}

#[cfg(unix)]
#[tokio::test]
async fn subprocess_cancellation_crash_and_resume_argv() {
    use std::{fs, os::unix::fs::PermissionsExt};
    use tokio::sync::mpsc;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cli");
    std::fs::write(&path, "#!/bin/sh\nprintf '%s\\n' \"$@\" > argv\nIFS= read -r prompt\nif [ \"$prompt\" = hang ]; then exec sleep 30; fi\nif [ \"$prompt\" = crash ]; then echo 'vendor stderr' >&2; exit 2; fi\nprintf '%s\\n' '{\"type\":\"system\",\"subtype\":\"init\",\"session_id\":\"fixture\"}' '{\"type\":\"result\",\"is_error\":false}'\n").unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    let tool = adapters::claude_code::ClaudeCode {
        executable_override: None,
    };
    for (prompt, expected) in [
        ("ok", Outcome::Completed),
        ("crash", Outcome::Error),
        ("hang", Outcome::Cancelled),
    ] {
        let (tx, mut rx) = mpsc::unbounded_channel();
        let other = tx.clone();
        let sink = EventSink::new(
            move |event| {
                let _ = tx.send((Some(event), None));
            },
            move |outcome| {
                let _ = other.send((None, Some(outcome)));
            },
        );
        let handle = tool
            .start_turn(
                TurnRequest {
                    session_id: "test".into(),
                    cwd: dir.path().into(),
                    prompt: format!("{prompt}\n"),
                    model: None,
                    permission_mode: "acceptEdits".into(),
                    instructions: None,
                    vendor_session_id: Some("fixture".into()),
                    first_turn: false,
                    executable_override: Some(path.clone()),
                    permission_endpoint: None,
                    session_options: None,
                    env: Default::default(),
                    memory_limit: None,
                    effort: None,
                },
                sink,
            )
            .await
            .unwrap();
        if expected == Outcome::Cancelled {
            handle.cancel();
        }
        let mut events = vec![];
        loop {
            let (event, done) = tokio::time::timeout(Duration::from_secs(6), rx.recv())
                .await
                .unwrap()
                .unwrap();
            if let Some(event) = event {
                events.push(event);
            }
            if let Some(done) = done {
                assert_eq!(done, expected);
                break;
            }
        }
        match expected {
            Outcome::Completed => {
                assert_eq!(kinds(&events), ["sessionStarted", "usage", "turnCompleted"]);
                assert!(
                    fs::read_to_string(dir.path().join("argv"))
                        .unwrap()
                        .contains("--resume\nfixture\n")
                );
            }
            Outcome::Cancelled => assert!(
                matches!(events.last(),Some(AgentEvent::TurnCompleted{stop_reason:Some(reason),..})if reason=="cancelled")
            ),
            Outcome::Error => assert!(
                matches!(events.last(),Some(AgentEvent::Error{code:AgentErrorCode::ProcessExit,message,..})if message=="vendor stderr")
            ),
        }
    }
}

/// The captured Codex turn reports `input_tokens` 17253 of which 13952 were cached; the
/// stored total is input plus output (17258), not input plus cache again (31210).
#[test]
fn codex_cached_input_is_counted_once_in_the_stored_total() {
    let temp = tempfile::tempdir().unwrap();
    let mut store = vc_store::Store::open(temp.path().join("state.db")).unwrap();
    let workspace = store.upsert_by_root(temp.path()).unwrap();
    let mut session: AgentSession = serde_json::from_value(serde_json::json!({
        "id":"codex","workspaceId":workspace.id,"adapterId":"codex","title":"t",
        "permissionMode":"workspace-write","cwd":"/","status":"idle","createdAt":"x","updatedAt":"x","lastSeq":0
    }))
    .unwrap();
    store.agent_insert(&session).unwrap();
    let events = read(
        CodexParser {
            mode: "workspace-write".into(),
            model: None,
        },
        include_str!("../../../fixtures/agent-streams/codex-stream.ndjson"),
    );
    for event in &events {
        store.agent_append(&mut session, event).unwrap();
    }
    let summary = store
        .usage_summary(UsageSummaryParams {
            range: UsageRange::All,
            workspace_id: None,
        })
        .unwrap();
    assert_eq!(summary.total_tokens, Some(17258));
    let row = &summary.rows[0];
    assert_eq!(
        (row.turns, row.input_tokens, row.cache_read_tokens),
        (1, Some(17253), Some(13952))
    );
    let today = store.usage_daily(1).unwrap().days.remove(0);
    assert_eq!(today.per_adapter[0].tokens, Some(17258));
}

#[test]
fn claude_rate_limit_snapshot_window_reset_and_utilisation() {
    let events = read(
        ClaudeParser::default(),
        include_str!("../../../fixtures/agent-streams/claude-stream.ndjson"),
    );
    let AgentEvent::RateLimit {
        provenance,
        status,
        window,
        resets_at,
        utilization,
    } = &events[0]
    else {
        panic!("{:?}", events[0]);
    };
    assert_eq!(*provenance, Provenance::Reported);
    assert_eq!(status, "allowed");
    assert_eq!(window.as_deref(), Some("seven_day"));
    assert_eq!(*resets_at, Some(1_800_000_000.0));
    assert_eq!(*utilization, Some(0.25));
    // The CLI's own cost figure is an estimate from its price list, never a charge.
    assert!(events.iter().any(|event| matches!(
        event,
        AgentEvent::Usage {
            cost_usd: Some(_),
            cost_provenance: Some(Provenance::Estimated),
            ..
        }
    )));
}

#[test]
fn sign_in_status_parsers_report_state_method_and_plan() {
    // Output shapes as the adapters read them; written for this test, not captured.
    let claude = crate::adapters::claude_code::auth(
        r#"{"loggedIn":true,"authMethod":"claude.ai","apiProvider":"firstParty","subscriptionType":"max"}"#,
        true,
    );
    assert_eq!(claude.state, AuthState::Authenticated);
    assert_eq!(claude.method.as_deref(), Some("claude.ai"));
    assert_eq!(claude.plan.as_deref(), Some("max"));
    let out = crate::adapters::claude_code::auth(r#"{"loggedIn":false}"#, false);
    assert_eq!(
        (out.state, out.method, out.plan),
        (AuthState::Unauthenticated, None, None)
    );
    assert_eq!(
        crate::adapters::claude_code::auth("not json", true).state,
        AuthState::Unknown
    );
    let codex = crate::adapters::codex::auth("Logged in using ChatGPT\n", true);
    assert_eq!(
        (codex.state, codex.method.as_deref(), codex.plan),
        (AuthState::Authenticated, Some("ChatGPT"), None)
    );
    let key = crate::adapters::codex::auth("Logged in using an API key - sk-proj-***\n", true);
    assert_eq!(key.method.as_deref(), Some("API key"));
    assert_eq!(
        crate::adapters::codex::auth("Not logged in\n", false).state,
        AuthState::Unauthenticated
    );
    assert_eq!(
        crate::adapters::codex::auth("something else", true).state,
        AuthState::Unknown
    );
}

/// `codex app-server` against the scripted stand-in (no Codex binary was available).
#[cfg(unix)]
mod codex_app_server_standin {
    use crate::adapters::codex_app_server::{SHAPE, read};
    use std::{path::PathBuf, time::Duration};

    struct Standin {
        _dir: tempfile::TempDir,
        path: PathBuf,
        log: PathBuf,
    }
    fn standin(mode: &str) -> Standin {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("codex");
        let log = dir.path().join("wire.jsonl");
        let fixture = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/codex_app_server.py"
        );
        // A link, not a written script: executing a file just written races with forks in
        // other test threads (ETXTBSY).
        std::os::unix::fs::symlink(fixture, &path).unwrap();
        std::fs::write(dir.path().join("mode"), mode).unwrap();
        Standin {
            _dir: dir,
            path,
            log,
        }
    }
    fn wire(standin: &Standin) -> Vec<serde_json::Value> {
        std::fs::read_to_string(&standin.log)
            .unwrap_or_default()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }

    #[tokio::test]
    async fn handshake_account_and_rate_limit_read() {
        let codex = standin("chatgpt");
        let result = read(&codex.path, Duration::from_secs(10), "2026-12-01T00:00:00Z").await;
        assert_eq!(result.problem, None);
        assert_eq!(result.signed_in, Some(true));
        assert_eq!(result.method.as_deref(), Some("ChatGPT"));
        assert_eq!(result.plan.as_deref(), Some("pro"));
        let windows = result
            .limits
            .iter()
            .map(|l| {
                (
                    l.window.as_str(),
                    l.utilization,
                    l.current,
                    l.status.clone(),
                )
            })
            .collect::<Vec<_>>();
        assert_eq!(
            windows,
            [
                ("primary (5h)", Some(0.42), true, None),
                ("secondary (7d)", Some(0.07), true, None)
            ]
        );
        let sent = wire(&codex);
        let methods = sent
            .iter()
            .map(|m| m["method"].as_str().unwrap_or_default())
            .collect::<Vec<_>>();
        assert_eq!(
            methods,
            [
                "initialize",
                "initialized",
                "account/read",
                "account/rateLimits/read"
            ]
        );
        assert!(sent.iter().all(|m| m.get("jsonrpc").is_none()));
        assert_eq!(sent[0]["params"]["clientInfo"]["name"], "viscosity-code");
        assert!(sent[1].get("id").is_none(), "initialized is a notification");
    }

    #[tokio::test]
    async fn an_unknown_server_request_is_refused_and_the_read_goes_on() {
        let codex = standin("unknown-request");
        let result = read(&codex.path, Duration::from_secs(10), "now").await;
        assert_eq!(result.problem, None);
        assert_eq!(result.limits.len(), 2);
        let reply = wire(&codex)
            .into_iter()
            .find(|m| m["id"] == "srv-1")
            .unwrap();
        assert_eq!(reply["error"]["code"], -32601);
        assert!(reply.get("result").is_none());
    }

    #[tokio::test]
    async fn a_malformed_limit_answer_is_reported_not_guessed() {
        let codex = standin("malformed");
        let result = read(&codex.path, Duration::from_secs(10), "now").await;
        assert_eq!(result.problem.as_deref(), Some(SHAPE));
        assert!(result.limits.is_empty());
        assert!(
            !result.complete,
            "a malformed answer replaces no stored report"
        );
        assert_eq!(result.method.as_deref(), Some("ChatGPT"));
    }

    #[tokio::test]
    async fn api_key_and_signed_out_accounts_are_reported_plainly() {
        let codex = standin("apikey");
        let result = read(&codex.path, Duration::from_secs(10), "now").await;
        assert_eq!(result.method.as_deref(), Some("API key"));
        assert!(result.problem.unwrap().contains("ChatGPT sign-in"));
        assert!(result.limits.is_empty());
        assert!(
            !wire(&codex)
                .iter()
                .any(|m| m["method"] == "account/rateLimits/read")
        );
        let codex = standin("signedout");
        let result = read(&codex.path, Duration::from_secs(10), "now").await;
        assert_eq!(result.signed_in, Some(false));
        assert!(result.limits.is_empty());
        assert!(
            result.complete,
            "signed out is a complete report: no limits"
        );
    }

    #[tokio::test]
    async fn a_server_that_never_answers_is_stopped_at_the_timeout() {
        let codex = standin("hang");
        let started = std::time::Instant::now();
        let result = read(&codex.path, Duration::from_secs(1), "now").await;
        assert_eq!(
            result.problem.as_deref(),
            Some("Codex app-server did not answer within 1 s")
        );
        assert!(started.elapsed() < Duration::from_secs(6));
        assert_eq!(result.signed_in, None);
        assert!(!result.complete, "a failed read replaces no stored report");
    }

    #[tokio::test]
    async fn a_line_without_end_is_cut_at_the_cap_and_reported_as_a_shape_failure() {
        let codex = standin("longline");
        let started = std::time::Instant::now();
        let result = read(&codex.path, Duration::from_secs(20), "now").await;
        assert_eq!(result.problem.as_deref(), Some(SHAPE));
        assert!(!result.complete);
        assert!(started.elapsed() < Duration::from_secs(10));
    }
}

/// The sign-in mapping, on the scripted fixtures with the status or message changed: an HTTP 401
/// or 403 result from Claude Code, and a Codex failure whose text says it is not logged in, are
/// authentication errors. Neither text is a vendor capture.
#[test]
fn cli_sign_in_failures_are_auth_errors() {
    let code = |events: Vec<AgentEvent>| {
        events.into_iter().find_map(|event| match event {
            AgentEvent::Error { code, .. } => Some(code),
            _ => None,
        })
    };
    let failed = include_str!("../tests/fixtures/claude-api-500.ndjson");
    for status in ["401", "403"] {
        let file = failed.replace(
            "\"api_error_status\":500",
            &format!("\"api_error_status\":{status}"),
        );
        assert_ne!(file, failed);
        assert_eq!(
            code(read(ClaudeParser::default(), &file)),
            Some(AgentErrorCode::Auth),
            "{status}"
        );
    }
    let codex = include_str!("../tests/fixtures/codex-turn-failed.ndjson").replace(
        "Scripted stand-in failure text",
        "Not logged in. Run codex login.",
    );
    assert_eq!(
        code(read(
            CodexParser {
                mode: "workspace-write".into(),
                model: None,
            },
            &codex
        )),
        Some(AgentErrorCode::Auth)
    );
}

/// Scripted fixtures (see `tests/fixtures/README.md`): a refused limit report or an HTTP 429
/// is a rate limit; any other failed result stays a vendor error, and so does a Codex turn
/// failure, whose text names no limit.
#[test]
fn limit_failures_are_rate_limit_errors_and_others_stay_vendor_errors() {
    let code = |events: &[AgentEvent]| {
        events.iter().find_map(|event| match event {
            AgentEvent::Error { code, .. } => Some(*code),
            _ => None,
        })
    };
    for (file, expected) in [
        (
            include_str!("../tests/fixtures/claude-limit-rejected.ndjson"),
            AgentErrorCode::RateLimit,
        ),
        (
            include_str!("../tests/fixtures/claude-api-429.ndjson"),
            AgentErrorCode::RateLimit,
        ),
        (
            include_str!("../tests/fixtures/claude-api-500.ndjson"),
            AgentErrorCode::VendorError,
        ),
    ] {
        assert_eq!(code(&read(ClaudeParser::default(), file)), Some(expected));
    }
    // A refused report is remembered for its own turn only.
    let mut parser = ClaudeParser::default();
    let twice = format!(
        "{}{}",
        include_str!("../tests/fixtures/claude-limit-rejected.ndjson"),
        include_str!("../tests/fixtures/claude-api-500.ndjson")
            .lines()
            .last()
            .unwrap()
    );
    let codes = twice
        .lines()
        .flat_map(|line| parser.parse(line))
        .filter_map(|event| match event {
            AgentEvent::Error { code, .. } => Some(code),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(
        codes,
        [AgentErrorCode::RateLimit, AgentErrorCode::VendorError]
    );
    assert_eq!(
        code(&read(
            CodexParser {
                mode: "workspace-write".into(),
                model: None,
            },
            include_str!("../tests/fixtures/codex-turn-failed.ndjson")
        )),
        Some(AgentErrorCode::VendorError)
    );
}
