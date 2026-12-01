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
