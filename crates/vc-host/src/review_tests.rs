// This suite uses executable POSIX shell fixtures. Its process lifecycle remains
// unverified on Windows. The product and portable unit tests still build there.
#![cfg(unix)]
use super::*;
use serde_json::json;
use std::{fs, os::unix::fs::PermissionsExt, time::Duration};

fn script(path: &Path, contents: &str) {
    fs::write(path, contents).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

#[tokio::test]
async fn shadow_reviews_use_a_different_adapter_and_retry_bad_contracts_once() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path();
    let root = path.join("workspace");
    fs::create_dir(&root).unwrap();
    fs::write(root.join("a.txt"), "before\n").unwrap();
    let editor = path.join("claude");
    script(
        &editor,
        r#"#!/bin/sh
cat >/dev/null
printf 'after\n' > a.txt
printf '%s\n' '{"type":"system","subtype":"init","session_id":"source-fixture"}' '{"type":"assistant","message":{"id":"answer","content":[{"type":"text","text":"Updated a.txt"}]}}' '{"type":"result","subtype":"success","is_error":false,"usage":{}}'
"#,
    );
    let reviewer = path.join("codex");
    script(
        &reviewer,
        r#"#!/bin/sh
prompt=$(cat)
case "$prompt" in
  *approve-case*) answer='{"verdict":"approve","findings":[]}' ;;
  *findings-case*) answer='{"verdict":"request_changes","findings":[{"severity":"major","file":"a.txt","line":1,"message":"Add coverage"}]}' ;;
  *) answer=unparseable ;;
esac
printf '%s\n' '{"type":"thread.started","thread_id":"review-fixture"}'
if [ "$answer" = unparseable ]; then
  printf '%s\n' '{"type":"item.completed","item":{"id":"reply","type":"agent_message","text":"raw invalid reply"}}'
else
  python3 -c 'import json,sys; print(json.dumps({"type":"item.completed","item":{"id":"reply","type":"agent_message","text":"```json\n"+sys.argv[1]+"\n```"}}))' "$answer"
fi
printf '%s\n' '{"type":"turn.completed","usage":{"input_tokens":5,"output_tokens":1}}'
"#,
    );
    let host = Host::new(HostConfig {
        data_dir: path.join("profile"),
        launch_path: None,
        allowed_roots: None,
        host_version: "test".into(),
        remote: Default::default(),
    })
    .unwrap();
    for (key, value) in [
        ("agents.claude.executable", editor),
        ("agents.codex.executable", reviewer),
    ] {
        host.dispatch(
            "settings.set",
            json!({"scope":"user","key":key,"value":value}),
        )
        .await
        .unwrap();
    }
    let workspace = host
        .dispatch("workspace.open", json!({"path":root}))
        .await
        .unwrap();
    let source=host.dispatch("agents.createSession",json!({"workspaceId":workspace["id"],"adapterId":"claude-code","permissionMode":"acceptEdits"})).await.unwrap();
    let source_id = source["id"].as_str().unwrap();
    let result = host
        .agents
        .run_turn(
            AgentSendParams {
                session_id: source_id.into(),
                text: "Change a.txt".into(),
                context: None,
                override_spending_limit: None,
                proposed_by: None,
            },
            host.subscribe(),
        )
        .await
        .unwrap();
    assert_eq!(result.session.status, AgentStatus::Idle);
    let checkpoints = host
        .dispatch("checkpoints.turns", json!({"sessionId":source_id}))
        .await
        .unwrap();
    assert_eq!(checkpoints[0]["seq"], 1);
    let checkpoint = checkpoints[0]["checkpointId"].as_str().unwrap();
    let mut events = host.subscribe();
    for (note, expected) in [
        ("approve-case", "approve"),
        ("findings-case", "request_changes"),
        ("invalid-case", "invalid"),
    ] {
        let review = host
            .dispatch(
                "review.start",
                json!({"sessionId":source_id,"turnCheckpointId":checkpoint,
            "reviewerAdapterId":"codex","note":note}),
            )
            .await
            .unwrap();
        let review_id = review["reviewSessionId"].as_str().unwrap();
        let result = tokio::time::timeout(Duration::from_secs(15), async {
            loop {
                let envelope = events.recv().await.unwrap();
                let event = &envelope.payload["event"];
                if envelope.event == "agents.event"
                    && envelope.payload["sessionId"] == source_id
                    && matches!(
                        event["type"].as_str(),
                        Some("reviewCompleted" | "reviewFailed")
                    )
                {
                    break event.clone();
                }
            }
        })
        .await
        .unwrap();
        let saved = host
            .dispatch("agents.getSession", json!({"sessionId":review_id}))
            .await
            .unwrap();
        assert_eq!(saved["session"]["reviewOf"], source_id);
        assert_eq!(saved["session"]["permissionMode"], "read-only");
        if expected == "invalid" {
            assert_eq!(result["type"], "reviewFailed");
            assert_eq!(result["rawAnswer"], "raw invalid reply");
            let requests = saved["events"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|entry| entry["event"]["type"] == "userMessage")
                .count();
            assert_eq!(requests, 2);
        } else {
            assert_eq!(result["verdict"], expected);
            assert_eq!(result["reviewSessionId"], review_id);
        }
    }
}
