//! The capability manifest of every registered adapter, held against what the adapter does.
//!
//! Each adapter runs three turns against a stand-in: the two native CLIs replay lines of
//! their captured streams (`fixtures/agent-streams`), the ACP agents talk to the scripted
//! ACP agents of the daemon tests, and the API account talks to a loopback provider. No
//! vendor binary is involved. `remoteExecution`, `subagents`, `mcpSupport` and
//! `terminalCommands` are checked for their value only: nothing in one process can show
//! the first three, and no stand-in runs a command tool.

use super::*;
use serde_json::json;
use std::{os::unix::fs::PermissionsExt, time::Duration};

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/agent-streams");
const SCRIPTS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../viscosityd/tests/fixtures");

fn executable(dir: &Path, name: &str, body: &str) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

/// One turn: every event of the session (deltas included) until the turn is over. Permission
/// requests are allowed, or the turn is cancelled once it waits or has run for a moment.
async fn turn(host: &Host, session: &str, text: &str, cancel: bool) -> Vec<Value> {
    let mut events = host.subscribe();
    host.dispatch("agents.send", json!({"sessionId":session,"text":text}))
        .await
        .unwrap();
    let stop = || host.dispatch("agents.cancel", json!({"sessionId":session}));
    let mut seen = Vec::new();
    let mut pending = cancel;
    let moment = tokio::time::sleep(Duration::from_millis(500));
    tokio::pin!(moment);
    tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            let envelope = tokio::select! {
                () = &mut moment, if pending => {
                    pending = false;
                    stop().await.unwrap();
                    continue;
                }
                envelope = events.recv() => envelope.unwrap(),
            };
            let payload = &envelope.payload;
            if envelope.event == "agents.event" && payload["sessionId"] == session {
                let event = payload["event"].clone();
                if event["type"] == "permissionRequested" {
                    if cancel {
                        if std::mem::take(&mut pending) {
                            stop().await.unwrap();
                        }
                    } else {
                        host.dispatch(
                            "agents.respondPermission",
                            json!({"sessionId":session,"requestId":event["requestId"],"decision":"allow"}),
                        )
                        .await
                        .unwrap();
                    }
                }
                seen.push(event);
            } else if envelope.event == "agents.sessionChanged"
                && payload["session"]["id"] == session
                && !seen.is_empty()
                && matches!(payload["session"]["status"].as_str(), Some("idle" | "error"))
            {
                return;
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("turn {text:?} did not end: {seen:?}"));
    seen
}

fn has(events: &[Value], kind: &str) -> bool {
    events.iter().any(|event| event["type"] == kind)
}

#[tokio::test]
async fn every_registered_adapter_does_what_its_manifest_says() {
    let fixture = crate::share_tests::unshared_fixture().await;
    let host = &fixture.host;
    let bin = tempfile::tempdir().unwrap();
    let native = |name: &str, sign_in: &str, stream: &str| {
        executable(
            bin.path(),
            name,
            &format!(
                "case \"$1\" in --version) echo 'stand-in 1.0'; exit 0;; auth|login) echo '{sign_in}'; exit 0;; esac\n\
                 printf '%s\\n' \"$@\" > {name}-argv\n\
                 case \"$(cat)\" in *hang*) exec sleep 60;; esac\n{stream}"
            ),
        )
    };
    // Captured lines: the partial-message deltas of one turn, then a turn that uses tools.
    let claude = native(
        "claude",
        r#"{"loggedIn":true,"authMethod":"claude.ai","subscriptionType":"max"}"#,
        &format!(
            "grep '\"type\":\"stream_event\"' {FIXTURES}/claude-stream.ndjson\n\
             sed '/\"type\":\"result\"/q' {FIXTURES}/claude-multi.ndjson"
        ),
    );
    let codex = native(
        "codex",
        "Logged in using ChatGPT",
        &format!("cat {FIXTURES}/codex-tool.ndjson"),
    );
    let acp = |name: &str, script: &str| {
        executable(
            bin.path(),
            name,
            &format!(
                "case \"$1\" in --version) echo 'stand-in 1.0'; exit 0;; status|auth) echo 'Logged in as stand-in'; exit 0;; esac\n\
                 exec python3 {SCRIPTS}/{script}"
            ),
        )
    };
    let generic = acp("acp-agent", "acp_agent.py normal");
    let opencode = acp("opencode", "opencode_agent.py \"$@\"");
    let grok = acp("grok", "grok_agent.py \"$@\"");
    for (key, value) in [
        ("agents.claude.executable", json!(claude)),
        ("agents.codex.executable", json!(codex)),
        (
            "agents.acp.overrides",
            json!({"cursor-acp":generic,"antigravity-acp":generic,"devin-acp":generic,
                   "claude-acp":generic,"codex-acp":generic,"opencode-acp":opencode,"grok-acp":grok}),
        ),
        (
            "agents.acp.custom",
            json!([{"id":"contract-custom","name":"Custom agent","command":generic,"args":[]}]),
        ),
    ] {
        host.dispatch(
            "settings.set",
            json!({"scope":"user","key":key,"value":value}),
        )
        .await
        .unwrap();
    }
    let account = host
        .dispatch(
            "accounts.create",
            json!({"provider":"openai-compatible","alias":"Contract API","authMethod":"api_key",
                   "secret":"sk-test-fixture","baseUrl":crate::share_agents_tests::provider().await,
                   "metered":true,"allowPlainHttp":true}),
        )
        .await
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    for method in ["accounts.check", "accounts.models"] {
        host.dispatch(method, json!({"id":account})).await.unwrap();
    }
    let api = format!("api:{account}");

    let adapters = host.dispatch("agents.adapters", json!({})).await.unwrap();
    let adapters = adapters["adapters"].as_array().unwrap();
    let ids: Vec<_> = adapters
        .iter()
        .map(|info| info["descriptor"]["id"].as_str().unwrap())
        .collect();
    // Every adapter the host registers: one that is added must meet the contract too.
    assert_eq!(
        ids,
        [
            "claude-code",
            "codex",
            "cursor-acp",
            "antigravity-acp",
            "devin-acp",
            "claude-acp",
            "codex-acp",
            "opencode-acp",
            "grok-acp",
            "contract-custom",
            api.as_str(),
        ]
    );
    for info in adapters {
        let descriptor = &info["descriptor"];
        let (id, kind) = (
            descriptor["id"].as_str().unwrap(),
            descriptor["kind"].as_str().unwrap(),
        );
        let manifest = descriptor["capabilities"]["manifest"].as_object().unwrap();
        assert_eq!(manifest.len(), 15, "{id}");
        assert_eq!(info["status"]["installed"], true, "{id}");

        let session = host
            .dispatch(
                "agents.createSession",
                json!({"workspaceId":fixture.workspace_id,"adapterId":id,"confirmMetered":true,
                       "model": (kind == "http-api").then_some("priced-model")}),
            )
            .await
            .unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let first = turn(host, &session, "contract edit", false).await;
        let started = host
            .dispatch("agents.getSession", json!({"sessionId":session}))
            .await
            .unwrap();
        let second = turn(host, &session, "resume", false).await;
        let cancelled = turn(host, &session, "cancel hang contract-hang", true).await;
        let state = host
            .dispatch(
                "agents.getSession",
                json!({"sessionId":session,"limit":1000}),
            )
            .await
            .unwrap();
        let stored: Vec<Value> = state["events"]
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| entry["event"].clone())
            .collect();
        let argv = std::fs::read_to_string(fixture.shared.join(format!("{id}-argv")).as_path())
            .unwrap_or_default();
        let argv = if id == "claude-code" {
            std::fs::read_to_string(fixture.shared.join("claude-argv")).unwrap()
        } else {
            argv
        };

        // What the session settled for the capabilities the manifest left to it.
        let settled = |name: &str| {
            let declared = manifest[name].as_str().unwrap();
            let settled = state["options"]["capabilities"][name].as_str();
            match declared {
                "per-session" => {
                    let settled = settled.unwrap_or_else(|| panic!("{id}: {name} never settled"));
                    assert_ne!(settled, "per-session", "{id}: {name}");
                    settled == "supported"
                }
                "supported" | "unsupported" => {
                    assert!(
                        settled.is_none_or(|value| value == declared),
                        "{id}: {name}"
                    );
                    declared == "supported"
                }
                other => panic!("{id}: {name} is {other}"),
            }
        };
        let signed_in = info["status"]["auth"]["state"].as_str().unwrap();
        // Authentication: either the probe told, or only the session could.
        if manifest["authentication"] == "per-session" {
            assert_eq!(signed_in, "unknown", "{id}");
            assert!(settled("authentication"), "{id}");
        } else {
            assert!(settled("authentication"), "{id}");
            assert_eq!(signed_in, "authenticated", "{id}");
        }
        // Model discovery: a list the agent or provider reported, never the suggestions.
        let listed = state["options"]["models"]
            .as_array()
            .is_some_and(|models| !models.is_empty())
            || (kind == "http-api"
                && descriptor["modelSuggestions"]
                    .as_array()
                    .is_some_and(|models| models.iter().any(|model| model == "priced-model")));
        assert_eq!(settled("modelDiscovery"), listed, "{id}");
        assert!(
            settled("sessionCreation") && has(&first, "userMessage"),
            "{id}"
        );
        // Resumption: the second turn continued the vendor's session.
        assert!(settled("sessionResumption"), "{id}");
        assert_eq!(
            started["session"]["vendorSessionId"], state["session"]["vendorSessionId"],
            "{id}"
        );
        assert!(started["session"]["vendorSessionId"].is_string(), "{id}");
        match kind {
            "native-cli" => assert!(
                argv.lines().any(|arg| arg.contains("resume")),
                "{id}: {argv}"
            ),
            "acp" => assert!(
                !format!("{second:?}").contains("agent cannot resume"),
                "{id}: {second:?}"
            ),
            _ => assert!(has(&second, "assistantMessage"), "{id}"),
        }
        assert_eq!(
            settled("streamingResponses"),
            has(&first, "assistantDelta"),
            "{id}: {first:?}"
        );
        assert_eq!(
            settled("toolExecutionEvents"),
            has(&first, "toolStarted"),
            "{id}"
        );
        // Files: where the capability is declared, a tool of the turn reported a file
        // change; where it is not, none did and the only mode is a chat.
        let changed_a_file = first.iter().any(|event| {
            event["type"] == "toolFinished"
                && event["fileChanges"]
                    .as_array()
                    .is_some_and(|changes| !changes.is_empty())
        });
        assert_eq!(
            settled("filesystemOperations"),
            changed_a_file,
            "{id}: {first:?}"
        );
        // Commands are checked for their value only (no stand-in runs a command tool):
        // declared exactly where the agent is a process with its own tools.
        assert_eq!(
            settled("terminalCommands"),
            descriptor["defaultMode"] != "chat-only",
            "{id}"
        );
        // Approval: a request reached this host, or (Claude Code) the CLI was handed the
        // host's approval tool. No stand-in exists for the CLI calling that tool.
        let asked = has(&first, "permissionRequested")
            || argv.lines().any(|arg| arg == "--permission-prompt-tool");
        assert_eq!(settled("approvalRequests"), asked, "{id}: {argv}");
        assert!(settled("cancellation"), "{id}");
        assert!(
            cancelled
                .iter()
                .any(|event| event["type"] == "turnCompleted" && event["stopReason"] == "cancelled"),
            "{id}: {cancelled:?}"
        );
        assert_eq!(state["session"]["lifecycle"], "cancelled", "{id}");
        assert!(settled("conversationHistory"), "{id}");
        assert!(
            has(&stored, "userMessage") && has(&stored, "assistantMessage"),
            "{id}"
        );
        assert!(!has(&stored, "assistantDelta"), "{id}");
        assert_eq!(
            settled("usageReporting"),
            has(&first, "usage"),
            "{id}: {first:?}"
        );
        assert!(settled("remoteExecution"), "{id}");
        assert!(!settled("subagents") && !settled("mcpSupport"), "{id}");
        // The legacy flags agree with the manifest.
        let flags = &descriptor["capabilities"];
        assert_eq!(flags["streaming"], settled("streamingResponses"), "{id}");
        assert_eq!(
            flags["permissionPrompts"],
            settled("approvalRequests"),
            "{id}"
        );
        assert_eq!(flags["resume"], settled("sessionResumption"), "{id}");
    }
}

fn descriptor(id: &str, host: &Host) -> AdapterDescriptor {
    host.agents.descriptor(id).unwrap()
}

#[tokio::test]
async fn a_role_is_refused_to_an_adapter_that_cannot_fill_it() {
    use vc_orchestrator::{RoleKind, role_gap};
    let fixture = crate::share_tests::unshared_fixture().await;
    let host = &fixture.host;
    let account = host
        .dispatch(
            "accounts.create",
            json!({"provider":"openai-compatible","alias":"Chat API","authMethod":"api_key",
                   "secret":"sk-test-fixture","baseUrl":"http://127.0.0.1:9/v1","allowPlainHttp":true}),
        )
        .await
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let (claude, codex, acp, chat) = (
        descriptor("claude-code", host),
        descriptor("codex", host),
        descriptor("grok-acp", host),
        descriptor(&format!("api:{account}"), host),
    );
    // An implementer changes files: a chat over an API cannot.
    assert_eq!(
        role_gap(&chat, RoleKind::Implementer, "chat-only").as_deref(),
        Some("Chat API cannot be an implementer: it has no filesystem operations.")
    );
    assert_eq!(
        role_gap(&codex, RoleKind::Implementer, "workspace-write"),
        None
    );
    assert_eq!(role_gap(&chat, RoleKind::Planner, "chat-only"), None);
    // A reviewer cannot write (chat), runs read-only, or asks before each change. The
    // last pair is accepted on trust, not proven: an ACP agent supports approval
    // requests, but nothing here shows that its own configuration asks every time.
    for (adapter, mode) in [
        (&chat, "chat-only"),
        (&codex, "read-only"),
        (&claude, "plan"),
        (&claude, "manual"),
        (&acp, "agent-managed"),
    ] {
        assert_eq!(role_gap(adapter, RoleKind::Reviewer, mode), None, "{mode}");
    }
    // Codex's CLI never asks, so only its read-only mode will do; nor do modes that
    // let Claude Code edit without asking.
    for (adapter, mode) in [
        (&codex, "workspace-write"),
        (&codex, "danger-full-access"),
        (&claude, "acceptEdits"),
        (&claude, "bypassPermissions"),
    ] {
        let gap = role_gap(adapter, RoleKind::Reviewer, mode).unwrap();
        assert!(
            gap.contains("cannot be a reviewer") && gap.contains(mode),
            "{gap}"
        );
    }
}

/// Settings stored by a build before OpenCode was built in: a custom agent and an
/// extension's agent that took the ID `opencode-acp`. The adapter list must survive.
#[tokio::test]
async fn a_stored_agent_with_a_builtin_id_is_skipped_and_reported() {
    let fixture = crate::share_tests::unshared_fixture().await;
    let host = &fixture.host;
    let before = host.dispatch("agents.adapters", json!({})).await.unwrap();
    let custom = json!([
        {"id":"opencode-acp","name":"My OpenCode","command":"opencode","args":["acp"]},
        {"id":"kept-agent","name":"Kept","command":"/bin/sh","args":[]},
    ]);
    // `settings.set` refuses the ID now; the stored value is written as the old build left it.
    let refused = host
        .dispatch(
            "settings.set",
            json!({"scope":"user","key":"agents.acp.custom","value":custom}),
        )
        .await
        .unwrap_err();
    assert_eq!(refused.code, ErrorCode::InvalidParams);
    {
        let store = lock(&host.store).unwrap();
        store.set("user", "agents.acp.custom", &custom).unwrap();
        store
            .set(
                "user",
                "extensions.registry",
                &json!({"old.extension":{"enabled":true,"grantedPermissions":["process"],
                    "acpAgents":[{"id":"grok-acp","name":"Ext Grok","command":"grok","args":[]}]}}),
            )
            .unwrap();
    }
    let after = host.dispatch("agents.adapters", json!({})).await.unwrap();
    let ids = |listing: &Value| -> Vec<String> {
        listing["adapters"]
            .as_array()
            .unwrap()
            .iter()
            .map(|info| info["descriptor"]["id"].as_str().unwrap().to_owned())
            .collect()
    };
    let mut expected = ids(&before);
    expected.push("kept-agent".into());
    assert_eq!(ids(&after), expected);
    let info = |id: &str| {
        after["adapters"]
            .as_array()
            .unwrap()
            .iter()
            .find(|info| info["descriptor"]["id"] == id)
            .cloned()
            .unwrap()
    };
    // The built-in keeps its own definition and names the entry that was left out.
    assert_eq!(info("opencode-acp")["descriptor"]["name"], "OpenCode");
    let problems = info("opencode-acp")["status"]["problems"].to_string();
    assert!(
        problems.contains(
            "The custom agent list in Settings also defines an ACP agent with the ID opencode-acp"
        ),
        "{problems}"
    );
    let problems = info("grok-acp")["status"]["problems"].to_string();
    assert!(
        problems.contains("An enabled extension also defines"),
        "{problems}"
    );
    assert_eq!(info("kept-agent")["status"]["problems"], json!([]));
    // Sessions of other adapters are created as before.
    for adapter in ["claude-acp", "kept-agent"] {
        host.dispatch(
            "agents.createSession",
            json!({"workspaceId":fixture.workspace_id,"adapterId":adapter}),
        )
        .await
        .unwrap();
    }
}
