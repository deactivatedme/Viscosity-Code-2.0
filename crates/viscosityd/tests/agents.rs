#[path = "support/wire.rs"]
mod wire;

use anyhow::{Context, Result, anyhow, ensure};
use futures_util::SinkExt;
use serde_json::{Value, json};
use std::{collections::VecDeque, path::Path, process::Stdio, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::TcpStream,
    process::{Child, Command},
    sync::mpsc,
};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async, tungstenite::Message};
use vc_agents::{EventSink, permission_mcp::Bridge};
use vc_protocol::{AgentEvent, Decision};

const BINARY: &str = env!("CARGO_BIN_EXE_viscosityd");
const TOKEN: &str = "p2a-tests-local-only-token-0000000";
/// Not a key: a marker the agent stand-ins inherit and the client must never send anywhere.
const STAND_IN_KEY: &str = "stand-in-xai-key-never-sent";
const CLAUDE_STAND_IN_KEY: &str = "stand-in-anthropic-key";
/// A secret-named variable of the daemon's environment that no agent may see.
const GITHUB_FIXTURE: &str = "github-fixture-value-not-for-agents";

struct Wire {
    socket: WebSocketStream<MaybeTlsStream<TcpStream>>,
    id: u64,
    events: VecDeque<Value>,
}
impl Wire {
    async fn recv(&mut self) -> Result<Value> {
        tokio::time::timeout(Duration::from_secs(65), wire::json(&mut self.socket)).await?
    }
    async fn send(&mut self, value: Value) -> Result<()> {
        self.socket
            .send(Message::Text(value.to_string().into()))
            .await?;
        Ok(())
    }
    async fn call(&mut self, method: &str, params: Value) -> Result<Value> {
        self.id += 1;
        let id = self.id;
        self.send(json!({"id":id,"method":method,"params":params}))
            .await?;
        loop {
            let value = self.recv().await?;
            if value["id"] == id {
                if value["ok"] == true {
                    return Ok(value["result"].clone());
                }
                return Err(anyhow!("{method}: {}", value["error"]));
            }
            self.events.push_back(value);
        }
    }
    async fn event(&mut self) -> Result<Value> {
        if let Some(event) = self.events.pop_front() {
            Ok(event)
        } else {
            self.recv().await
        }
    }
}

struct Fixture {
    daemon: Child,
    _data: tempfile::TempDir,
    root: tempfile::TempDir,
    workspace: String,
    wire: Wire,
}
impl Fixture {
    async fn start() -> Result<Self> {
        let root = tempfile::tempdir()?;
        let data = tempfile::tempdir()?;
        let mut daemon = Command::new(BINARY)
            .arg("--data-dir")
            .arg(data.path())
            .arg("--root")
            .arg(root.path())
            .env("VISCOSITYD_TOKEN", TOKEN)
            .env("VC_ENV_PASSTHROUGH_TEST", "1")
            .env("XAI_API_KEY", STAND_IN_KEY)
            .env("ANTHROPIC_API_KEY", CLAUDE_STAND_IN_KEY)
            .env("GITHUB_TOKEN", GITHUB_FIXTURE)
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .kill_on_drop(true)
            .spawn()?;
        let mut lines = BufReader::new(daemon.stdout.take().context("daemon stdout")?).lines();
        let first = tokio::time::timeout(Duration::from_secs(5), lines.next_line())
            .await??
            .context("daemon stopped")?;
        let port = serde_json::from_str::<Value>(&first)?["port"]
            .as_u64()
            .context("daemon port")?;
        let socket = connect_async(format!("ws://127.0.0.1:{port}/rpc")).await?.0;
        let mut wire = Wire {
            socket,
            id: 0,
            events: VecDeque::new(),
        };
        wire.send(json!({"type":"auth","token":TOKEN})).await?;
        ensure!(wire.recv().await?["type"] == "ready", "daemon auth failed");
        let opened = wire
            .call("workspace.open", json!({"path":root.path()}))
            .await?;
        let workspace = opened["id"].as_str().context("workspace id")?.into();
        Ok(Self {
            daemon,
            _data: data,
            root,
            workspace,
            wire,
        })
    }
    async fn session(&mut self, adapter: &str, mode: &str, model: Option<&str>) -> Result<String> {
        let result = self
            .wire
            .call(
                "agents.createSession",
                json!({"workspaceId":self.workspace,"adapterId":adapter,
            "permissionMode":mode,"model":model}),
            )
            .await?;
        Ok(result["id"].as_str().context("agent session id")?.into())
    }
    /// How many checkpoints the workspace has.
    async fn checkpoints(&mut self) -> Result<usize> {
        let list = self
            .wire
            .call("checkpoints.list", json!({"workspaceId":self.workspace}))
            .await?;
        Ok(list.as_array().context("checkpoint list")?.len())
    }
    async fn turn(&mut self, id: &str, prompt: &str, decision: Option<&str>) -> Result<Vec<Value>> {
        self.wire
            .call("agents.send", json!({"sessionId":id,"text":prompt}))
            .await?;
        let mut events = vec![];
        let mut started = false;
        loop {
            let message = self.wire.event().await?;
            let payload = &message["payload"];
            if message["event"] == "agents.event" && payload["sessionId"] == id {
                let agent = payload["event"].clone();
                if agent["type"] == "permissionRequested" {
                    self.wire
                        .call(
                            "agents.respondPermission",
                            json!({"sessionId":id,
                        "requestId":agent["requestId"],"decision":decision.unwrap_or("deny")}),
                        )
                        .await?;
                }
                if agent["type"] == "userMessage" {
                    started = true;
                }
                events.push(agent);
            }
            if started
                && message["event"] == "agents.sessionChanged"
                && payload["session"]["id"] == id
                && matches!(
                    payload["session"]["status"].as_str(),
                    Some("idle" | "error")
                )
            {
                return Ok(events);
            }
        }
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = self.daemon.start_kill();
    }
}

#[tokio::test]
async fn permission_bridge_drops_wrong_token_and_answers_spawned_mcp() -> Result<()> {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let bridge = Bridge::start(EventSink::new(
        move |event| {
            let _ = tx.send(event);
        },
        |_| {},
    ))
    .await?;
    let mut wrong = TcpStream::connect(&bridge.endpoint.addr).await?;
    wrong.write_all(b"wrong\n").await?;
    let mut discarded = String::new();
    assert_eq!(BufReader::new(wrong).read_line(&mut discarded).await?, 0);
    let mut mcp = Command::new(BINARY)
        .arg("permission-mcp")
        .env("VISCOSITY_PERMISSION_ADDR", &bridge.endpoint.addr)
        .env("VISCOSITY_PERMISSION_TOKEN", bridge.endpoint.token.expose())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()?;
    let mut input = mcp.stdin.take().context("MCP stdin")?;
    let mut lines = BufReader::new(mcp.stdout.take().context("MCP stdout")?).lines();
    for (invoke, decision) in [
        (1, Decision::Allow),
        (2, Decision::Deny),
        (3, Decision::Deny),
    ] {
        input.write_all(format!("{}\n",json!({"jsonrpc":"2.0","id":invoke,"method":"tools/call","params":{
            "name":"approve","arguments":{"tool_name":"Bash","input":{"command":"echo vc-perm"},"tool_use_id":"test"}
        }})).as_bytes()).await?;
        let event = tokio::time::timeout(Duration::from_secs(5), rx.recv())
            .await?
            .context("permission request")?;
        let AgentEvent::PermissionRequested { request_id, .. } = event else {
            return Err(anyhow!("Expected permission request"));
        };
        if invoke == 3 {
            bridge.cancel();
        } else {
            bridge.respond(&request_id, decision, None)?;
        }
        let response =
            serde_json::from_str::<Value>(&lines.next_line().await?.context("MCP reply")?)?;
        let answer = serde_json::from_str::<Value>(
            response["result"]["content"][0]["text"]
                .as_str()
                .context("Reply content")?,
        )?;
        assert_eq!(
            answer["behavior"],
            if decision == Decision::Allow {
                "allow"
            } else {
                "deny"
            }
        );
        assert!(
            matches!(rx.recv().await,Some(AgentEvent::PermissionResolved{decision:value,..}) if value==decision)
        );
    }
    drop(input);
    ensure!(mcp.wait().await?.success(), "MCP exit was unsuccessful");
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
#[ignore = "real vendor CLI, opt in: VISCOSITY_REAL_AGENTS=1 cargo test -p viscosityd --test agents -- --ignored --test-threads=1"]
async fn real_claude_and_codex_cli() -> Result<()> {
    real_agents()?;
    let mut fixture = Fixture::start().await?;
    std::fs::create_dir(fixture.root.path().join(".claude"))?;
    std::fs::write(
        fixture.root.path().join(".claude/settings.json"),
        json!({"permissions":{"ask":["Bash(echo vc-perm)"]}}).to_string(),
    )?;
    let claude = fixture
        .session("claude-code", "acceptEdits", Some("haiku"))
        .await?;
    let events=fixture.turn(&claude,"Create hello.txt using Write with exactly the two characters hi and no newline. Do not run other tools or agents.",None).await?;
    ensure!(
        events.iter().any(|e| e["type"] == "toolStarted"),
        "Claude create events {events:?}"
    );
    ensure!(
        events.iter().any(|e| e["type"] == "toolFinished"),
        "Claude completion events {events:?}"
    );
    ensure!(
        events
            .iter()
            .any(|e| e["type"] == "turnCompleted" && e["isError"] == false),
        "Claude failed {events:?}"
    );
    assert_eq!(
        std::fs::read_to_string(fixture.root.path().join("hello.txt"))?,
        "hi"
    );
    let resumed = fixture
        .turn(
            &claude,
            "Without running any tools, what file did you just create?",
            None,
        )
        .await?;
    ensure!(
        resumed
            .iter()
            .any(|e| e["text"].as_str().is_some_and(|s| s.contains("hello.txt"))),
        "Claude resume {resumed:?}"
    );
    eprintln!("PASS real Claude haiku Write and resume");
    for decision in ["allow", "deny"] {
        let id = fixture
            .session("claude-code", "manual", Some("haiku"))
            .await?;
        let events=fixture.turn(&id,"Use Bash to run exactly echo vc-perm. If denied, stop. Do not use any other tools or agents.",Some(decision)).await?;
        ensure!(
            events.iter().any(|e| e["type"] == "permissionRequested"),
            "Claude did not prompt: {events:?}"
        );
        ensure!(
            events.iter().any(|e| e["type"] == "toolFinished"
                && if decision == "allow" {
                    e["output"].as_str().is_some_and(|v| v.contains("vc-perm"))
                } else {
                    e["status"] == "denied"
                }),
            "Claude {decision} failed: {events:?}"
        );
        eprintln!("PASS real Claude MCP {decision}");
    }
    let codex = fixture.session("codex", "workspace-write", None).await?;
    let text = fixture
        .turn(
            &codex,
            "Reply with exactly vc-codex-ok without running any tools or agents.",
            None,
        )
        .await?;
    ensure!(
        text.iter().any(|e| e["type"] == "assistantMessage"
            && e["text"]
                .as_str()
                .is_some_and(|s| s.contains("vc-codex-ok"))),
        "Codex text events: {text:?}"
    );
    eprintln!("PASS real Codex text");
    let prompt = "Create hello-codex.txt containing exactly hi, without a trailing newline. Do not use agents or read other files.";
    let events = fixture.turn(&codex, prompt, None).await?;
    let file = fixture.root.path().join("hello-codex.txt");
    if !file.is_file() {
        eprintln!(
            "Codex workspace-write failure: {}",
            serde_json::to_string(&events)?
        );
        let fallback = fixture.session("codex", "danger-full-access", None).await?;
        let events = fixture.turn(&fallback, prompt, None).await?;
        ensure!(file.is_file(), "Codex full-access events: {events:?}");
        eprintln!("PASS real Codex file turn in full access");
    } else {
        eprintln!("PASS real Codex file turn in workspace-write");
    }
    assert_eq!(std::fs::read_to_string(file)?, "hi");
    let _ = fixture.daemon.start_kill();
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn scripted_agent_persists_sessions_but_not_deltas() -> Result<()> {
    use std::os::unix::fs::PermissionsExt;

    let mut fixture = Fixture::start().await?;
    let executable = fixture.root.path().join("agent-fixture");
    std::fs::write(
        &executable,
        r#"#!/bin/sh
printf '%s\n' "$@" > argv
printf "%s" "$VC_ENV_PASSTHROUGH_TEST" > inherited-env
env > agent-env
ulimit -v > agent-ulimit
input=$(cat)
if [ "$input" = "crash" ]; then printf 'fixture stderr' >&2; exit 2; fi
if [ "$input" = "hang" ]; then exec sleep 60; fi
printf '%s\n' '{"type":"system","subtype":"init","session_id":"fixture-session"}' \
'{"type":"stream_event","event":{"type":"message_start","message":{"id":"fixture-message"}}}' \
'{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"live"}}}' \
'{"type":"assistant","message":{"id":"fixture-message","content":[{"type":"text","text":"final"}]}}' \
'{"type":"result","is_error":false}'
if [ "$input" = "settle" ]; then
    while [ ! -f allow-process-exit ]; do sleep 0.02; done
    touch process-exited
    printf 'fixture late exit' >&2
    exit 2
fi
"#,
    )?;
    std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o755))?;
    fixture
        .wire
        .call(
            "settings.set",
            json!({"scope":"user","key":"agents.claude.executable","value":executable}),
        )
        .await?;
    fixture
        .wire
        .call(
            "settings.set",
            json!({"scope":"user","key":"agents.memoryLimitMiB","value":4096}),
        )
        .await?;
    let id = fixture.session("claude-code", "plan", None).await?;
    let first = fixture.turn(&id, "first", None).await?;
    // agents.memoryLimitMiB reaches the agent as its address-space ceiling (KiB here).
    if cfg!(target_os = "linux") {
        assert_eq!(
            std::fs::read_to_string(fixture.root.path().join("agent-ulimit"))?.trim(),
            "4194304"
        );
    }
    // The agent environment policy: what tools need and the vendor's own variables pass;
    // the daemon token, another vendor's key, secret-named and unlisted variables do not.
    let env = std::fs::read_to_string(fixture.root.path().join("agent-env"))?;
    let names = env
        .lines()
        .filter_map(|line| line.split_once('=').map(|(name, _)| name))
        .collect::<Vec<_>>();
    assert!(names.contains(&"PATH"), "{names:?}");
    assert!(env.contains(&format!("ANTHROPIC_API_KEY={CLAUDE_STAND_IN_KEY}")));
    for withheld in [
        "XAI_API_KEY",
        "VISCOSITYD_TOKEN",
        "GITHUB_TOKEN",
        "VC_ENV_PASSTHROUGH_TEST",
    ] {
        assert!(!names.contains(&withheld), "{withheld} reached the agent");
    }
    assert!(!env.contains(TOKEN) && !env.contains(GITHUB_FIXTURE));
    let audit = fixture
        .wire
        .call("audit.query", json!({"actions":["agent.environment"]}))
        .await?;
    let decision = &audit["entries"][0];
    assert_eq!(decision["actor"], "host");
    let withheld = decision["detail"]["withheld"].to_string();
    assert!(withheld.contains("\"GITHUB_TOKEN\"") && withheld.contains("\"VISCOSITYD_TOKEN\""));
    assert!(!audit.to_string().contains(GITHUB_FIXTURE) && !audit.to_string().contains(TOKEN));
    assert_eq!(
        first
            .iter()
            .map(|event| event["type"].as_str().unwrap())
            .collect::<Vec<_>>(),
        [
            "userMessage",
            "sessionStarted",
            "assistantDelta",
            "assistantMessage",
            "usage",
            "turnCompleted"
        ]
    );
    let stored = fixture
        .wire
        .call("agents.getSession", json!({"sessionId":id}))
        .await?;
    assert_eq!(stored["session"]["status"], "idle");
    assert_eq!(stored["events"].as_array().unwrap().len(), 5);
    assert!(
        !stored["events"]
            .as_array()
            .unwrap()
            .iter()
            .any(|event| event["event"]["type"] == "assistantDelta")
    );
    fixture.turn(&id, "second", None).await?;
    assert!(
        std::fs::read_to_string(fixture.root.path().join("argv"))?
            .contains("--resume\nfixture-session\n")
    );
    let failed = fixture.turn(&id, "crash", None).await?;
    assert!(
        failed
            .iter()
            .any(|event| event["code"] == "process_exit" && event["message"] == "fixture stderr")
    );
    assert_eq!(
        fixture
            .wire
            .call("agents.getSession", json!({"sessionId":id}))
            .await?["session"]["status"],
        "error"
    );

    // The workspace's active environment profile is applied on top of the policy.
    let scope = format!("workspace:{}", fixture.workspace);
    for (key, value) in [
        (
            "environments.profiles",
            json!([{"id":"p","name":"Profile","env":{"VC_ENV_PASSTHROUGH_TEST":"from-profile"}}]),
        ),
        ("environments.active", json!("p")),
    ] {
        fixture
            .wire
            .call(
                "settings.set",
                json!({"scope":scope,"key":key,"value":value}),
            )
            .await?;
    }
    fixture.turn(&id, "settle", None).await?;
    assert_eq!(
        std::fs::read_to_string(fixture.root.path().join("inherited-env"))?,
        "from-profile"
    );
    assert!(!fixture.root.path().join("process-exited").exists());
    assert_eq!(
        fixture
            .wire
            .call("agents.getSession", json!({"sessionId":id}))
            .await?["session"]["status"],
        "idle"
    );
    fixture.turn(&id, "next during cleanup", None).await?;
    std::fs::File::create(fixture.root.path().join("allow-process-exit"))?;
    loop {
        let message = fixture.wire.event().await?;
        let event = &message["payload"]["event"];
        if event["type"] == "diagnostic"
            && event["message"]
                .as_str()
                .is_some_and(|text| text.contains("fixture late exit"))
        {
            break;
        }
    }
    assert_eq!(
        fixture
            .wire
            .call("agents.getSession", json!({"sessionId":id}))
            .await?["session"]["status"],
        "idle"
    );

    fixture
        .wire
        .call("agents.send", json!({"sessionId":id,"text":"hang"}))
        .await?;
    fixture
        .wire
        .call("agents.cancel", json!({"sessionId":id}))
        .await?;
    let mut cancelled = false;
    loop {
        let entry = fixture.wire.event().await?;
        let payload = &entry["payload"];
        if entry["event"] == "agents.event"
            && payload["sessionId"] == id
            && payload["event"]["stopReason"] == "cancelled"
        {
            cancelled = true;
        }
        if cancelled
            && entry["event"] == "agents.sessionChanged"
            && payload["session"]["id"] == id
            && payload["session"]["status"] == "idle"
        {
            break;
        }
    }
    let _ = fixture.daemon.start_kill();
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn scripted_acp_turns_permissions_cancel_and_failures() -> Result<()> {
    let mut fixture = Fixture::start().await?;
    let script = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/acp_agent.py");
    let agents: Vec<_> = ["normal", "mismatch", "auth", "no-resume", "no-modes"].into_iter()
        .map(|variant| json!({"id":format!("fixture-{variant}"),"name":format!("Fixture {variant}"),"command":"python3","args":[script,variant]}))
        .collect();
    assert!(fixture.wire.call("settings.set", json!({"scope":"user","key":"agents.acp.custom","value":[{"id":"cursor-acp","name":"bad","command":"python3","args":[]}]})).await.is_err());
    fixture
        .wire
        .call(
            "settings.set",
            json!({"scope":"user","key":"agents.acp.custom","value":agents}),
        )
        .await?;
    let listing = fixture.wire.call("agents.adapters", json!({})).await?;
    assert!(
        listing["adapters"]
            .as_array()
            .unwrap()
            .iter()
            .any(|info| info["descriptor"]["id"] == "fixture-normal"
                && info["status"]["installed"] == true)
    );
    let id = fixture
        .session("fixture-normal", "agent-managed", None)
        .await?;
    fixture
        .wire
        .call(
            "agents.updateSession",
            json!({"sessionId":id,"instructions":"style text"}),
        )
        .await?;
    let first = fixture.turn(&id, "with persona", Some("allow")).await?;
    let kinds: Vec<_> = first.iter().map(|e| e["type"].as_str().unwrap()).collect();
    assert_eq!(
        kinds,
        [
            "userMessage",
            "sessionStarted",
            "sessionOptions",
            "diagnostic",
            "assistantDelta",
            "assistantDelta",
            "thinking",
            "planUpdated",
            "assistantMessage",
            "toolStarted",
            "permissionRequested",
            "permissionResolved",
            "toolFinished",
            "planUpdated",
            "turnCompleted",
        ]
    );
    assert_eq!(first[8]["text"], "ACP streamed text");
    assert_eq!(first[10]["options"][0]["name"], "Approve this edit");
    assert!(
        first[12]["fileChanges"][0]["patch"]
            .as_str()
            .unwrap()
            .contains("-before\n+after")
    );
    assert_eq!(first[14]["stopReason"], "end_turn");
    assert!(
        fixture
            .turn(&id, "reject edit", Some("deny"))
            .await?
            .iter()
            .any(|event| event["type"] == "permissionResolved" && event["decision"] == "deny")
    );
    // The agent switched to its plan mode during that turn: the session follows it.
    let followed = fixture
        .wire
        .call("agents.getSession", json!({"sessionId":id}))
        .await?;
    assert_eq!(followed["session"]["permissionMode"], "plan");
    fixture
        .wire
        .call(
            "agents.updateSession",
            json!({"sessionId":id,"model":"model-b"}),
        )
        .await?;
    let resumed = fixture.turn(&id, "resume", None).await?;
    assert!(
        resumed
            .iter()
            .any(|event| event["text"] == "ACP streamed text plan model-b")
    );
    assert!(
        !resumed
            .iter()
            .any(|event| event.to_string().contains("DISCARD REPLAY"))
    );

    for (case, command, arguments) in [
        (
            "always",
            "agents.respondPermission",
            json!({"decision":"allow","optionId":"always"}),
        ),
        ("cancel", "agents.cancel", json!({})),
    ] {
        fixture
            .wire
            .call("agents.send", json!({"sessionId":id,"text":case}))
            .await?;
        loop {
            let entry = fixture.wire.event().await?;
            let event = &entry["payload"]["event"];
            if entry["payload"]["sessionId"] != id {
                continue;
            }
            if event["type"] == "permissionRequested" {
                let mut payload = arguments.clone();
                payload["sessionId"] = json!(id);
                if case != "cancel" {
                    payload["requestId"] = event["requestId"].clone();
                }
                fixture.wire.call(command, payload).await?;
            }
            if event["type"] == "turnCompleted" {
                assert_eq!(
                    event["stopReason"],
                    if case == "cancel" {
                        "cancelled"
                    } else {
                        "end_turn"
                    }
                );
                break;
            }
        }
    }
    let crash = fixture.turn(&id, "crash now", None).await?;
    assert!(
        crash
            .iter()
            .any(|e| e["type"] == "assistantMessage" && e["text"] == "ACP streamed text")
    );
    assert!(
        crash
            .iter()
            .any(|e| e["code"] == "process_exit" && e["message"] == "fixture ACP crash")
    );
    for (adapter, error, message) in [
        (
            "fixture-mismatch",
            "protocol",
            "ACP protocol version mismatch: client 1, Fixture mismatch 2",
        ),
        (
            "fixture-auth",
            "auth",
            "Fixture auth is not signed in. Sign in with its own CLI.",
        ),
    ] {
        let id = fixture.session(adapter, "agent-managed", None).await?;
        assert!(
            fixture
                .turn(&id, "should fail", None)
                .await?
                .iter()
                .any(|e| e["code"] == error && e["message"] == message)
        );
    }
    // An agent that advertised no modes names `plan` and a model in its updates: the
    // session keeps its own values, and every writing turn still gets its checkpoint.
    let unnamed = fixture
        .session("fixture-no-modes", "agent-managed", None)
        .await?;
    // A checkpoint of an unchanged tree is reused, so the count grows from the second
    // turn on: each turn's checkpoint holds what the turn before it wrote.
    let mut counts = Vec::new();
    for turn in ["one", "two", "three"] {
        let events = fixture.turn(&unnamed, turn, None).await?;
        assert_eq!(of(&events, "sessionStarted").len(), 1, "{events:?}");
        let state = fixture
            .wire
            .call("agents.getSession", json!({"sessionId":unnamed}))
            .await?;
        assert_eq!(state["session"]["permissionMode"], "agent-managed");
        assert_eq!(state["session"]["model"], Value::Null);
        assert_eq!(
            state["options"]["permissionModes"][0]["id"],
            "agent-managed"
        );
        counts.push(fixture.checkpoints().await?);
    }
    assert_eq!(counts, [counts[0], counts[0] + 1, counts[0] + 2]);
    assert_eq!(
        std::fs::read_to_string(fixture.root.path().join("written.txt"))?,
        "one\ntwo\nthree\n"
    );
    // A mode the user chose from the agent's own list (`plan` on the first session) does
    // not skip the checkpoint either: an ACP mode id says nothing the host can rely on.
    fixture.turn(&id, "resume", None).await?;
    assert_eq!(fixture.checkpoints().await?, counts[0] + 3);
    let new_id = fixture
        .session("fixture-no-resume", "agent-managed", None)
        .await?;
    fixture.turn(&new_id, "first turn", Some("allow")).await?;
    let no_resume = fixture.turn(&new_id, "resume", None).await?;
    assert!(
        no_resume
            .iter()
            .any(|e| e["message"] == "agent cannot resume; started a new session")
    );

    Ok(())
}

/// An executable that starts a scripted stand-in the way the vendor's binary is started.
/// Opted-in real-agent tests fail rather than pass when the opt-in is missing.
fn real_agents() -> Result<()> {
    ensure!(
        std::env::var("VISCOSITY_REAL_AGENTS").as_deref() == Ok("1"),
        "real-agent test run without VISCOSITY_REAL_AGENTS=1"
    );
    Ok(())
}

fn stand_in(dir: &Path, name: &str, script: &str) -> Result<std::path::PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join(name);
    std::fs::write(
        &path,
        format!(
            "#!/bin/sh\nexec python3 '{}/tests/fixtures/{script}' \"$@\"\n",
            env!("CARGO_MANIFEST_DIR")
        ),
    )?;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))?;
    Ok(path)
}

/// The frames the client sent to a stand-in, from the log it keeps in the workspace.
fn sent(root: &Path, log: &str) -> Result<Vec<Value>> {
    std::fs::read_to_string(root.join(log))?
        .lines()
        .map(|line| Ok(serde_json::from_str(line)?))
        .collect()
}

fn of<'a>(events: &'a [Value], kind: &str) -> Vec<&'a Value> {
    events
        .iter()
        .filter(|event| event["type"] == kind)
        .collect()
}

/// OpenCode and Grok Build as built-in ACP agents, against scripted stand-ins that
/// reproduce the exchange read in the vendors' repositories. No OpenCode or Grok binary
/// exists on the machines these tests run on.
#[tokio::test]
async fn scripted_opencode_and_grok_follow_the_researched_wire() -> Result<()> {
    let mut fixture = Fixture::start().await?;
    let bin = tempfile::tempdir()?;
    let opencode = stand_in(bin.path(), "opencode", "opencode_agent.py")?;
    let grok = stand_in(bin.path(), "grok", "grok_agent.py")?;
    fixture
        .wire
        .call(
            "settings.set",
            json!({"scope":"user","key":"agents.acp.overrides",
                   "value":{"opencode-acp":opencode,"grok-acp":grok}}),
        )
        .await?;
    let listing = fixture.wire.call("agents.adapters", json!({})).await?;
    let adapter = |id: &str| {
        listing["adapters"]
            .as_array()
            .unwrap()
            .iter()
            .find(|info| info["descriptor"]["id"] == id)
            .cloned()
            .unwrap()
    };
    for (id, name, version) in [
        ("opencode-acp", "OpenCode", "2.4.3"),
        ("grok-acp", "Grok Build", "grok 1.0.96"),
    ] {
        let info = adapter(id);
        assert_eq!(info["descriptor"]["name"], name);
        assert_eq!(info["descriptor"]["kind"], "acp");
        assert_eq!(info["status"]["installed"], true);
        assert_eq!(info["status"]["version"], version);
        // Sign-in is only known once a session starts; usage is in a verified field.
        let manifest = &info["descriptor"]["capabilities"]["manifest"];
        assert_eq!(manifest["authentication"], "per-session");
        assert_eq!(manifest["sessionResumption"], "per-session");
        assert_eq!(manifest["modelDiscovery"], "per-session");
        assert_eq!(manifest["usageReporting"], "supported");
    }
    let root = fixture.root.path().to_owned();

    // OpenCode: config options for model, effort and agent, permission, usage on the response.
    let id = fixture
        .session("opencode-acp", "agent-managed", None)
        .await?;
    let first = fixture.turn(&id, "edit and switch", Some("allow")).await?;
    assert!(of(&first, "diagnostic").is_empty(), "{first:?}");
    assert_eq!(
        of(&first, "assistantMessage")[0]["text"],
        "OpenCode build anthropic/claude-sonnet-5-5 medium"
    );
    let names: Vec<_> = of(&first, "permissionRequested")[0]["options"]
        .as_array()
        .unwrap()
        .iter()
        .map(|option| option["optionId"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["once", "always", "reject"]);
    assert!(
        of(&first, "toolFinished")
            .iter()
            .any(|tool| tool["fileChanges"][0]["kind"] == "create")
    );
    let usage = of(&first, "usage");
    assert_eq!(usage.len(), 1);
    assert_eq!(usage[0]["provenance"], "reported");
    assert_eq!(usage[0]["inputTokens"], 1200);
    assert_eq!(usage[0]["outputTokens"], 340);
    // The session cost in `usage_update` is cumulative, not this turn's: it is not stored.
    assert_eq!(usage[0]["costUsd"], Value::Null);
    assert_eq!(of(&first, "turnCompleted")[0]["stopReason"], "end_turn");
    let state = fixture
        .wire
        .call("agents.getSession", json!({"sessionId":id}))
        .await?;
    // The agent switched itself to its plan agent during the turn. A child session's
    // agent, model and reply text are not the session's; its tool call is shown.
    assert_eq!(state["session"]["permissionMode"], "plan");
    assert_eq!(state["session"]["model"], "anthropic/claude-sonnet-5-5");
    assert!(!format!("{first:?}").contains("CHILD REPLY"));
    assert!(
        of(&first, "toolStarted")
            .iter()
            .any(|tool| tool["toolCallId"] == "ses_child:call_2")
    );
    assert_eq!(state["session"]["lifecycle"], "completed");
    assert_eq!(state["session"]["task"], "edit and switch");
    let options = &state["options"];
    assert_eq!(options["models"].as_array().unwrap().len(), 2);
    assert_eq!(options["efforts"].as_array().unwrap().len(), 3);
    assert_eq!(options["effort"], "medium");
    assert_eq!(options["permissionModes"][1]["id"], "plan");
    for capability in ["authentication", "sessionResumption", "modelDiscovery"] {
        assert_eq!(options["capabilities"][capability], "supported");
    }
    assert!(
        fixture
            .wire
            .call(
                "agents.updateSession",
                json!({"sessionId":id,"effort":"extreme"})
            )
            .await
            .is_err()
    );
    fixture
        .wire
        .call(
            "agents.updateSession",
            json!({"sessionId":id,"model":"opencode-go/kimi-k3","effort":"high"}),
        )
        .await?;
    let second = fixture.turn(&id, "again", None).await?;
    assert_eq!(
        of(&second, "assistantMessage")[0]["text"],
        "OpenCode plan opencode-go/kimi-k3 high"
    );
    assert!(!format!("{second:?}").contains("REPLAYED HISTORY"));
    let wire = sent(&root, "opencode-wire.jsonl")?;
    assert!(wire.iter().any(|frame| frame["method"] == "session/load"));
    let set: Vec<_> = wire
        .iter()
        .filter(|frame| frame["method"] == "session/set_config_option")
        .map(|frame| frame["params"].clone())
        .collect();
    assert_eq!(
        set,
        [
            json!({"sessionId":"ses_123","configId":"model","value":"opencode-go/kimi-k3"}),
            // A loaded session starts in the agent's default mode; the session's is set again.
            json!({"sessionId":"ses_123","configId":"mode","value":"plan"}),
            json!({"sessionId":"ses_123","configId":"effort","value":"high"}),
        ]
    );
    let summary = fixture
        .wire
        .call("usage.summary", json!({"range":"all"}))
        .await?;
    let row = summary["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["adapterId"] == "opencode-acp")
        .context("OpenCode usage row")?;
    assert_eq!(row["adapterName"], "OpenCode");
    assert_eq!(row["inputTokens"], 2400);
    assert_eq!(row["tokenProvenance"], json!(["reported"]));
    assert_eq!(row["costReportedUsd"], Value::Null);
    std::fs::write(root.join("opencode-signed-out"), "")?;
    assert!(
        fixture
            .turn(&id, "no provider", None)
            .await?
            .iter()
            .any(|event| event["code"] == "auth"
                && event["message"] == "OpenCode is not signed in. Sign in with its own CLI.")
    );
    std::fs::write(root.join("opencode-v1"), "")?;
    assert!(
        fixture
            .turn(&id, "legacy", None)
            .await?
            .iter()
            .any(|event| event["code"] == "protocol"
                && event["message"]
                    == "OpenCode 1.19.6 is not supported. Install OpenCode 2 or newer.")
    );

    // Grok Build: stray messages outside ACP, flat config values, usage in `_meta.usage`.
    let id = fixture.session("grok-acp", "agent-managed", None).await?;
    let first = fixture.turn(&id, "edit", Some("allow")).await?;
    assert!(of(&first, "diagnostic").is_empty(), "{first:?}");
    assert!(of(&first, "error").is_empty(), "{first:?}");
    assert_eq!(
        of(&first, "assistantMessage")[0]["text"],
        "Grok grok-4.6 medium"
    );
    assert_eq!(of(&first, "thinking")[0]["text"], "Considering");
    assert_eq!(
        of(&first, "permissionRequested")[0]["options"][0]["optionId"],
        "allow-once"
    );
    assert_eq!(of(&first, "planUpdated").len(), 1);
    let usage = of(&first, "usage");
    assert_eq!(usage.len(), 1);
    assert_eq!(usage[0]["provenance"], "reported");
    // The whole prompt (`usage`), not the last model call beside it.
    assert_eq!(usage[0]["inputTokens"], 5000);
    assert_eq!(usage[0]["outputTokens"], 800);
    assert_eq!(usage[0]["cacheReadTokens"], 3000);
    assert_eq!(usage[0]["inputTokensIncludeCache"], true);
    assert_eq!(usage[0]["costUsd"], 0.01234);
    let state = fixture
        .wire
        .call("agents.getSession", json!({"sessionId":id}))
        .await?;
    assert_eq!(state["session"]["model"], "grok-4.6");
    assert_eq!(state["session"]["permissionMode"], "agent-managed");
    assert_eq!(state["options"]["efforts"].as_array().unwrap().len(), 5);
    fixture
        .wire
        .call(
            "agents.updateSession",
            json!({"sessionId":id,"effort":"high","model":"grok-build"}),
        )
        .await?;
    let partial = fixture.turn(&id, "partial cost", None).await?;
    assert_eq!(
        of(&partial, "assistantMessage")[0]["text"],
        "Grok grok-build high"
    );
    let usage = of(&partial, "usage");
    assert_eq!(usage[0]["inputTokens"], 5000);
    assert_eq!(usage[0]["costUsd"], Value::Null);
    // The value is a plain string: the nested form of the vendor's docs does not parse.
    let values: Vec<_> = sent(&root, "grok-wire.jsonl")?
        .iter()
        .filter(|frame| frame["method"] == "session/set_config_option")
        .map(|frame| frame["params"]["value"].clone())
        .collect();
    assert_eq!(values, [json!("grok-build"), json!("high")]);
    let incomplete = fixture.turn(&id, "incomplete totals", None).await?;
    assert!(of(&incomplete, "usage").is_empty());
    assert_eq!(
        of(&incomplete, "turnCompleted")[0]["stopReason"],
        "end_turn"
    );
    // Cancelling while the agent waits for an answer closes the request for the host.
    fixture
        .wire
        .call("agents.send", json!({"sessionId":id,"text":"cancel"}))
        .await?;
    let mut closed = None;
    loop {
        let entry = fixture.wire.event().await?;
        let event = &entry["payload"]["event"];
        if entry["event"] != "agents.event" || entry["payload"]["sessionId"] != id {
            continue;
        }
        match event["type"].as_str() {
            Some("permissionRequested") => {
                fixture
                    .wire
                    .call("agents.cancel", json!({"sessionId":id}))
                    .await?;
            }
            Some("permissionResolved") => closed = Some(event.clone()),
            Some("turnCompleted") => {
                assert_eq!(event["stopReason"], "cancelled");
                break;
            }
            _ => {}
        }
    }
    let closed = closed.context("the pending request was closed")?;
    assert_eq!(closed["decision"], "deny");
    assert_eq!(closed["resolvedBy"], "host");
    let state = fixture
        .wire
        .call("agents.getSession", json!({"sessionId":id}))
        .await?;
    assert_eq!(state["session"]["lifecycle"], "cancelled");

    // Not signed in: `session/new` answers auth_required. The agent offers an API-key
    // method; the client must report the state and never call `authenticate`.
    std::fs::write(root.join("grok-signed-out"), "")?;
    let id = fixture.session("grok-acp", "agent-managed", None).await?;
    let refused = fixture.turn(&id, "hello", None).await?;
    let errors = of(&refused, "error");
    assert_eq!(errors.len(), 1);
    assert_eq!(errors[0]["code"], "auth");
    assert_eq!(
        errors[0]["message"],
        "Grok Build is not signed in. Sign in with its own CLI."
    );
    let state = fixture
        .wire
        .call("agents.getSession", json!({"sessionId":id}))
        .await?;
    assert_eq!(state["session"]["lifecycle"], "failed");
    assert_eq!(
        state["session"]["lastError"],
        "Grok Build is not signed in. Sign in with its own CLI."
    );
    for log in ["grok-wire.jsonl", "opencode-wire.jsonl"] {
        let wire = sent(&root, log)?;
        assert!(wire.iter().any(|frame| frame["method"] == "initialize"));
        assert!(
            !wire.iter().any(|frame| frame["method"] == "authenticate"),
            "{log}: authenticate was called"
        );
        assert!(
            !std::fs::read_to_string(root.join(log))?.contains(STAND_IN_KEY),
            "{log}: a key was sent"
        );
    }
    Ok(())
}

async fn real_acp(adapter: &str, file: &str) -> Result<()> {
    real_agents()?;
    let mut fixture = Fixture::start().await?;
    let id = fixture.session(adapter, "agent-managed", None).await?;
    for (phase, prompt, expected) in [
        ("text", "Reply with exactly: acp-ok".into(), "acp-ok"),
        ("file", format!("Create {file} in the current workspace containing exactly two bytes: hi. Do not modify other files."), ""),
        ("resume", "Without tools, reply with the exact name of the file I asked you to create in the previous turn.".into(), file),
    ] {
        let events = fixture.turn(&id, &prompt, Some("allow")).await?;
        for event in &events {
            if event["type"] == "sessionOptions" {
                let options = &event["options"];
                println!("{adapter} {phase}: loadSession={}, modes={}, models={}",
                    options["resume"], options["permissionModes"].as_array().unwrap().iter().filter_map(|mode| mode["id"].as_str()).collect::<Vec<_>>().join(","),
                    options["models"].as_array().unwrap().len());
            }
            if event["type"] == "error" {
                return Err(anyhow!("{adapter} {phase}: {}", event["message"].as_str().unwrap()));
            }
        }
        let answer = events.iter().filter(|event| event["type"] == "assistantMessage")
            .filter_map(|event| event["text"].as_str()).collect::<Vec<_>>().join("");
        let stop_reason = events.iter().find(|event| event["type"] == "turnCompleted")
            .map(|event| &event["stopReason"]);
        ensure!(stop_reason.is_some_and(|reason| reason == "end_turn"),
            "{adapter} {phase}: stop={stop_reason:?} answer={answer:?}");
        if phase == "file" {
            let bytes = std::fs::read(fixture.root.path().join(file))
                .with_context(|| format!("{adapter} {phase}: answer={answer:?}"))?;
            assert_eq!(bytes, b"hi");
        } else if phase == "text" {
            assert_eq!(answer.trim(), expected);
        } else {
            ensure!(answer.contains(expected), "{adapter} {phase}: {answer:?}");
        }
        println!("{adapter} {phase}: stop=end_turn, answer={answer:?}");
    }
    Ok(())
}

#[tokio::test]
#[ignore = "real vendor CLI, opt in: VISCOSITY_REAL_AGENTS=1 cargo test -p viscosityd --test agents -- --ignored --test-threads=1"]
async fn real_cursor_acp() -> Result<()> {
    real_acp("cursor-acp", "acp-cursor.txt").await
}

#[tokio::test]
#[ignore = "real vendor CLI, opt in: VISCOSITY_REAL_AGENTS=1 cargo test -p viscosityd --test agents -- --ignored --test-threads=1"]
async fn real_antigravity_acp() -> Result<()> {
    real_acp("antigravity-acp", "acp-agy.txt").await
}

#[tokio::test]
#[ignore = "real vendor CLI, opt in: VISCOSITY_REAL_AGENTS=1 cargo test -p viscosityd --test agents -- --ignored --test-threads=1"]
async fn real_mission_node_project_over_daemon() -> Result<()> {
    use std::{fs, process::Command as Cli, time::Instant};
    real_agents()?;
    let mut f = Fixture::start().await?;
    let repo = f.root.path();
    let git = |args: &[&str]| -> Result<String> {
        let output = Cli::new("git").arg("-C").arg(repo).args(args).output()?;
        ensure!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        Ok(String::from_utf8(output.stdout)?)
    };
    git(&["init", "-b", "main"])?;
    git(&["config", "--local", "user.name", "Mission Fixture"])?;
    git(&["config", "--local", "user.email", "fixture@example.test"])?;
    git(&["config", "--local", "commit.gpgsign", "false"])?;
    fs::write(repo.join("math.js"), "exports.add = (a, b) => a + b;\n")?;
    fs::write(
        repo.join("math.test.js"),
        "const test = require('node:test');\nconst assert = require('node:assert/strict');\nconst {add} = require('./math');\ntest('adds', () => assert.equal(add(2,3),5));\n",
    )?;
    fs::write(repo.join("README.md"), "Tiny math project.\n")?;
    git(&["add", "-A", "--"])?;
    git(&["commit", "-m", "Initial fixture"])?;
    let head = git(&["rev-parse", "HEAD"])?;
    let index = fs::read(repo.join(".git/index"))?;
    let start = Instant::now();
    let mission=f.wire.call("missions.create",json!({
        "workspaceId":f.workspace,"goal":"Add a `double(n)` function to math.js with a test in math.test.js, and document both functions in README.md.",
        "crew":{"planner":{"adapterId":"claude-code","model":"haiku","permissionMode":"plan"},
            "implementers":[{"adapterId":"claude-code","model":"haiku","permissionMode":"acceptEdits"},
                            {"adapterId":"codex","permissionMode":"danger-full-access"}],
            "reviewer":{"adapterId":"claude-code","model":"haiku","permissionMode":"plan"}
        },"options":{"approvePlan":false,"approveMerges":false,"maxParallel":2,"validation":{"argv":["node","--test"]}}
    })).await?;
    let id = mission["id"].as_str().context("mission ID")?;
    let names = ["README.md", "math.js", "math.test.js"];
    let initial_files = names
        .map(|name| fs::read(repo.join(name)))
        .into_iter()
        .collect::<std::io::Result<Vec<_>>>()?;
    let mut approvals = Vec::new();
    let mut sessions = std::collections::HashSet::new();
    let mut last_check = Instant::now() - Duration::from_secs(1);
    let (output, stopped) = loop {
        if last_check.elapsed() >= Duration::from_secs(1) {
            let result = f.wire.call("missions.get", json!({"missionId":id})).await?;
            last_check = Instant::now();
            let status = result["mission"]["status"].as_str().unwrap_or_default();
            if matches!(
                status,
                "completed" | "needs_attention" | "failed" | "cancelled"
            ) {
                break (result, None);
            }
            let tasks = result["tasks"].as_array().context("mission tasks")?;
            if tasks
                .iter()
                .any(|task| task["status"] == "awaiting_merge_approval")
                && tasks.iter().all(|task| {
                    matches!(
                        task["status"].as_str(),
                        Some(
                            "awaiting_merge_approval"
                                | "pending"
                                | "merged"
                                | "conflict"
                                | "failed"
                                | "interrupted"
                                | "cancelled"
                        )
                    )
                })
            {
                break (result, Some("Mission reached a merge approval gate"));
            }
            if start.elapsed() >= Duration::from_secs(15 * 60) {
                break (result, Some("Live mission exceeded 15 minutes"));
            }
        }
        let event = match tokio::time::timeout(Duration::from_millis(400), f.wire.event()).await {
            Ok(event) => event?,
            Err(_) => continue,
        };
        let payload = &event["payload"];
        if event["event"] == "agents.sessionChanged"
            && payload["session"]["missionId"] == id
            && let Some(session) = payload["session"]["id"].as_str()
        {
            sessions.insert(session.to_owned());
        }
        let request = &payload["event"];
        if event["event"] != "agents.event" || request["type"] != "permissionRequested" {
            continue;
        }
        let session = payload["sessionId"]
            .as_str()
            .context("permission session")?;
        if !sessions.contains(session) {
            let details = f
                .wire
                .call("agents.getSession", json!({"sessionId":session,"limit":1}))
                .await?;
            if details["session"]["missionId"] != id {
                continue;
            }
            sessions.insert(session.to_owned());
        }
        let tool = request["toolName"].as_str().context("permission tool")?;
        let title = request["title"].as_str().context("permission title")?;
        let label = format!("{tool}: {title}");
        f.wire
            .call(
                "agents.respondPermission",
                json!({
                    "sessionId":session,"requestId":request["requestId"],"decision":"allow"
                }),
            )
            .await?;
        println!("Permission allowed: {label}");
        approvals.push(label);
    };
    let elapsed = start.elapsed().as_secs_f64();
    if stopped.is_some() {
        f.wire
            .call("missions.cancel", json!({"missionId":id}))
            .await?;
    }
    let status = &output["mission"]["status"];
    println!(
        "Mission duration {elapsed:.2}s, state {status}\nPlan: {}",
        output["mission"]["planRaw"].as_str().unwrap_or_default()
    );
    println!(
        "Permissions requested (all allowed): {}",
        serde_json::to_string(&approvals)?
    );
    println!("Mission error: {}", output["mission"]["error"]);
    let tasks = output["tasks"].as_array().context("mission tasks")?;
    for task in tasks {
        let adapter = task["implementerIndex"]
            .as_u64()
            .and_then(|index| mission["crew"]["implementers"].get(index as usize))
            .and_then(|role| role["adapterId"].as_str());
        println!(
            "Task {}: adapter={}, status={}, rounds={}, validation exit={}, review={}, merge sha={}, failure={}, conflicts={}",
            task["key"],
            adapter.unwrap_or("unassigned"),
            task["status"],
            task["round"],
            task["validation"]["exitCode"],
            task["review"]["verdict"],
            task["mergeSha"],
            task["error"],
            task["conflicts"]
        );
    }

    let main_unchanged = git(&["rev-parse", "HEAD"])? == head
        && fs::read(repo.join(".git/index"))? == index
        && git(&["status", "--porcelain"])?.is_empty()
        && names
            .iter()
            .zip(&initial_files)
            .all(|(name, before)| fs::read(repo.join(name)).is_ok_and(|bytes| bytes == *before));
    println!("Main worktree untouched (HEAD, index, status, and file bytes): {main_unchanged}");
    let tests = Cli::new("node")
        .arg("--test")
        .current_dir(
            mission["integrationWorktree"]
                .as_str()
                .context("worktree")?,
        )
        .output()?;
    println!(
        "Integration branch node --test exit {:?}:\n{}{}",
        tests.status.code(),
        String::from_utf8_lossy(&tests.stdout),
        String::from_utf8_lossy(&tests.stderr)
    );
    ensure!(main_unchanged, "Main worktree changed");
    if let Some(reason) = stopped {
        return Err(anyhow!("{reason} (last status {status})"));
    }
    ensure!(
        status == "completed",
        "Mission ended in {status} with error {}",
        output["mission"]["error"]
    );
    ensure!(
        !tasks.is_empty() && output["mission"]["merged"].as_u64() == Some(tasks.len() as u64),
        "Expected every planned task to merge"
    );
    for task in tasks {
        ensure!(
            task["implementerIndex"].is_u64()
                && task["round"].is_u64()
                && task["validation"]["exitCode"] == 0
                && task["review"]["verdict"] == "approve"
                && task["mergeSha"].as_str().is_some_and(|sha| !sha.is_empty()),
            "Incomplete result for {}",
            task["key"]
        );
    }
    ensure!(tests.status.success(), "Integration node --test failed");
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
#[ignore = "real vendor CLI, opt in: VISCOSITY_REAL_AGENTS=1 cargo test -p viscosityd --test agents -- --ignored --test-threads=1"]
async fn live_arena_compares_claude_and_codex() -> Result<()> {
    use std::{fs, process::Command as Cli, time::Instant};
    real_agents()?;
    let mut fixture = Fixture::start().await?;
    let repo = fixture.root.path();
    let git = |args: &[&str]| -> Result<Vec<u8>> {
        let result = Cli::new("git")
            .args(["--no-optional-locks", "-C"])
            .arg(repo)
            .args(args)
            .output()?;
        ensure!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        Ok(result.stdout)
    };
    git(&["init", "-b", "main"])?;
    git(&["config", "--local", "user.name", "Arena Fixture"])?;
    git(&["config", "--local", "user.email", "arena-fixture@localhost"])?;
    git(&["config", "--local", "commit.gpgsign", "false"])?;
    fs::write(
        repo.join("math.js"),
        "function add(a,b){return a+b;} module.exports={add};\n",
    )?;
    fs::write(
        repo.join("math.test.cjs"),
        "const test=require('node:test');const assert=require('node:assert/strict');const {add}=require('./math');test('add',()=>assert.equal(add(2,3),5));\n",
    )?;
    git(&["add", "-A", "--"])?;
    git(&["commit", "-m", "Initial Arena fixture"])?;
    let snapshot = || -> Result<_> {
        Ok((
            git(&["rev-parse", "HEAD"])?,
            git(&["status", "--porcelain"])?,
            fs::read(repo.join(".git/index"))?,
        ))
    };
    let before = snapshot()?;
    let created = fixture
        .wire
        .call(
            "arena.create",
            json!({
                "workspaceId":fixture.workspace,
                "prompt":"Add a function triple(n) to math.js with a test",
                "contestants":[
                    {"adapterId":"claude-code","model":"haiku","permissionMode":"acceptEdits"},
                    {"adapterId":"codex","permissionMode":"danger-full-access"}
                ],
                "validation":{"argv":["node","--test"],"timeoutSecs":60}
            }),
        )
        .await?;
    let id = created["arena"]["id"].as_str().context("Arena ID")?;
    let sessions = created["contestants"]
        .as_array()
        .context("Arena contestants")?
        .iter()
        .filter_map(|item| item["sessionId"].as_str())
        .collect::<Vec<_>>();
    let output=tokio::time::timeout(Duration::from_secs(240),async{
        let mut last_check=Instant::now()-Duration::from_secs(1);
        loop {
            if last_check.elapsed()>=Duration::from_millis(500) {
                let status=fixture.wire.call("arena.get",json!({"arenaId":id})).await?;
                if status["arena"]["status"]!="running" {break Ok::<_,anyhow::Error>(status);}
                last_check=Instant::now();
            }
            let Ok(Ok(envelope))=tokio::time::timeout(Duration::from_millis(200),fixture.wire.event()).await else {continue;};
            let event=&envelope["payload"]["event"];
            let Some(session)=envelope["payload"]["sessionId"].as_str() else {continue;};
            if envelope["event"]=="agents.event" && event["type"]=="permissionRequested" && sessions.contains(&session) {
                fixture.wire.call("agents.respondPermission",json!({"sessionId":session,"requestId":event["requestId"],"decision":"allow"})).await?;
            }
        }
    }).await??;
    ensure!(snapshot()? == before, "Arena mutated the original worktree");
    println!(
        "Live arena status: {}; main working tree unchanged.",
        output["arena"]["status"]
    );
    for item in output["contestants"]
        .as_array()
        .context("Completed contestants")?
    {
        println!("Live contestant: {item}");
    }
    fixture
        .wire
        .call("arena.cleanup", json!({"arenaId":id,"confirm":true}))
        .await?;
    Ok(())
}

async fn verify_new_acp(adapter: &str, file: &str) -> Result<()> {
    real_agents()?;
    let mut fixture = Fixture::start().await?;
    let id = fixture.session(adapter, "agent-managed", None).await?;
    let text = fixture
        .turn(&id, "Reply with exactly: acp-ok", Some("allow"))
        .await?;
    let outcome = |phase: &str, events: &[Value]| {
        for event in events.iter().filter(|event| {
            [
                "sessionOptions",
                "error",
                "assistantMessage",
                "turnCompleted",
                "toolFinished",
            ]
            .contains(&event["type"].as_str().unwrap_or_default())
        }) {
            if event["type"] == "sessionOptions" {
                let data = &event["options"];
                println!(
                    "{adapter} {phase}: loadSession={}, modes={}, model count={}",
                    data["resume"],
                    data["permissionModes"],
                    data["models"].as_array().map_or(0, Vec::len)
                );
            } else {
                println!("{adapter} {phase}: {event}");
            }
        }
    };
    outcome("text", &text);
    if text.iter().any(|event| event["type"] == "error") {
        return Err(anyhow!("{adapter} text: adapter reported an error"));
    }
    ensure!(
        text.iter()
            .filter_map(|event| event["text"].as_str())
            .any(|text| text.trim() == "acp-ok"),
        "{adapter}: unexpected text reply"
    );
    let prompt =
        format!("Create {file} containing exactly two bytes: hi. Do not modify other files.");
    let first = fixture.turn(&id, &prompt, Some("allow")).await?;
    outcome("file", &first);
    let target = fixture.root.path().join(file);
    if !target.exists()
        && adapter == "codex-acp"
        && first.iter().any(|event| {
            [
                "sandbox",
                "landlock",
                "bubblewrap",
                "permission denied",
                "read-only",
            ]
            .iter()
            .any(|needle| event.to_string().to_ascii_lowercase().contains(needle))
        })
    {
        let saved = fixture
            .wire
            .call("agents.getSession", json!({"sessionId":id}))
            .await?;
        let declared = saved["options"]["permissionModes"]
            .as_array()
            .context("codex mode options")?;
        for mode in ["workspace-write", "agent-full-access", "danger-full-access"] {
            if mode == saved["session"]["permissionMode"]
                || !declared.iter().any(|value| value["id"] == mode)
            {
                continue;
            }
            println!("{adapter}: testing advertised {mode} after sandbox error");
            fixture
                .wire
                .call(
                    "agents.updateSession",
                    json!({"sessionId":id,"permissionMode":mode}),
                )
                .await?;
            let retry = fixture.turn(&id, &prompt, Some("allow")).await?;
            outcome(mode, &retry);
            if target.exists() {
                break;
            }
        }
    }
    ensure!(
        std::fs::read(target)? == b"hi",
        "{adapter}: wrong file bytes"
    );
    let saved = fixture
        .wire
        .call("agents.getSession", json!({"sessionId":id}))
        .await?;
    if saved["options"]["resume"] == true {
        let resume=fixture.turn(&id,"Without tools, reply with the exact filename I asked you to create in your previous turn.",Some("allow")).await?;
        outcome("resume", &resume);
        ensure!(
            resume
                .iter()
                .filter_map(|event| event["text"].as_str())
                .any(|text| text.contains(file)),
            "{adapter}: resume did not recall the filename"
        );
        let after = fixture
            .wire
            .call("agents.getSession", json!({"sessionId":id}))
            .await?;
        ensure!(
            saved["session"]["vendorSessionId"] == after["session"]["vendorSessionId"],
            "{adapter}: vendor session changed"
        );
    }
    Ok(())
}

#[tokio::test]
#[ignore = "real vendor CLI, opt in: VISCOSITY_REAL_AGENTS=1 cargo test -p viscosityd --test agents -- --ignored --test-threads=1"]
async fn verify_devin_acp() -> Result<()> {
    verify_new_acp("devin-acp", "acp-devin.txt").await
}
#[tokio::test]
#[ignore = "real vendor CLI, opt in: VISCOSITY_REAL_AGENTS=1 cargo test -p viscosityd --test agents -- --ignored --test-threads=1"]
async fn verify_claude_acp() -> Result<()> {
    verify_new_acp("claude-acp", "acp-claude.txt").await
}
#[tokio::test]
#[ignore = "real vendor CLI, opt in: VISCOSITY_REAL_AGENTS=1 cargo test -p viscosityd --test agents -- --ignored --test-threads=1"]
async fn verify_codex_acp() -> Result<()> {
    verify_new_acp("codex-acp", "acp-codex.txt").await
}

#[cfg(unix)]
#[tokio::test]
#[ignore = "real vendor CLI, opt in: VISCOSITY_REAL_AGENTS=1 cargo test -p viscosityd --test agents -- --ignored --test-threads=1"]
async fn verify_live_shadow_review() -> Result<()> {
    real_agents()?;
    let mut fixture = Fixture::start().await?;
    let root = fixture.root.path();
    ensure!(
        std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(root)
            .status()?
            .success(),
        "Git init failed"
    );
    std::fs::write(root.join("note.txt"), "Original\n")?;
    let id = fixture
        .session("claude-code", "acceptEdits", Some("haiku"))
        .await?;
    let _ = fixture
        .turn(
            &id,
            "Replace note.txt with the single line Updated. Do not modify other files.",
            Some("allow"),
        )
        .await?;
    ensure!(
        std::fs::read_to_string(fixture.root.path().join("note.txt"))?.trim() == "Updated",
        "Claude did not make the requested change"
    );
    let turns = fixture
        .wire
        .call("checkpoints.turns", json!({"sessionId":id}))
        .await?;
    let started=fixture.wire.call("review.start",json!({"sessionId":id,"turnCheckpointId":turns[0]["checkpointId"],"reviewerAdapterId":"codex"})).await?;
    let review = started["reviewSessionId"]
        .as_str()
        .context("Review session ID")?;
    loop {
        let event = fixture.wire.event().await?;
        if event["event"] != "agents.event" {
            continue;
        }
        let payload = &event["payload"];
        let data = &payload["event"];
        if payload["sessionId"] == id
            && matches!(
                data["type"].as_str(),
                Some("reviewCompleted" | "reviewFailed")
            )
        {
            println!("live Shadow Review: {data}");
            ensure!(data["type"] == "reviewCompleted", "Review did not parse");
            break;
        }
        if payload["sessionId"] == review && data["type"] == "permissionRequested" {
            fixture
                .wire
                .call(
                    "agents.respondPermission",
                    json!({"sessionId":review,"requestId":data["requestId"],"decision":"deny"}),
                )
                .await?;
        }
    }
    Ok(())
}

/// A stand-in for the vendor CLI: it records each start and then waits, so the turn stays
/// running until the host stops it.
#[cfg(unix)]
#[tokio::test]
async fn owned_agent_turn_is_listed_restarted_and_stopped() -> Result<()> {
    use std::os::unix::fs::PermissionsExt;

    let mut fixture = Fixture::start().await?;
    let executable = fixture.root.path().join("agent-fixture");
    std::fs::write(
        &executable,
        r#"#!/bin/sh
input=$(cat)
printf '%s\n' "$input" >> starts
printf '%s\n' '{"type":"system","subtype":"init","session_id":"fixture-session"}'
exec sleep 60
"#,
    )?;
    std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o755))?;
    fixture
        .wire
        .call(
            "settings.set",
            json!({"scope":"user","key":"agents.claude.executable","value":executable}),
        )
        .await?;
    let id = fixture.session("claude-code", "plan", None).await?;
    fixture
        .wire
        .call(
            "agents.send",
            json!({"sessionId":id,"text":"keep going, then write to dev@example.com"}),
        )
        .await?;
    let starts = fixture.root.path().join("starts");
    // The listed agent process, once the stand-in has been started `count` times.
    async fn agent(fixture: &mut Fixture, starts: &Path, count: usize) -> Result<Value> {
        tokio::time::timeout(Duration::from_secs(15), async {
            loop {
                let owned = fixture.wire.call("host.processes", json!({})).await?;
                let started = std::fs::read_to_string(starts).unwrap_or_default();
                if started.lines().count() == count
                    && let Some(process) = owned
                        .as_array()
                        .and_then(|list| list.iter().find(|process| process["kind"] == "agent"))
                {
                    return anyhow::Ok(process.clone());
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await?
    }
    let first = agent(&mut fixture, &starts, 1).await?;
    assert_eq!(first["owner"], id.as_str());
    assert_eq!(first["label"], "claude-code");
    assert!(first["startedAt"].is_string());
    let pid = first["pid"].as_u64().context("agent pid")?;
    assert!(Path::new(&format!("/proc/{pid}")).exists());
    if cfg!(target_os = "linux") {
        assert!(
            first["rssKib"].as_u64().is_some_and(|rss| rss > 0),
            "{first}"
        );
    }

    // Restart: the turn is cancelled and the same prompt starts a new process.
    fixture
        .wire
        .call("host.processRestart", json!({ "pid": pid }))
        .await?;
    let second = agent(&mut fixture, &starts, 2).await?;
    assert_ne!(second["pid"], first["pid"]);
    assert_eq!(second["owner"], id.as_str());
    // The address was redacted before the first turn was started: the restarted turn gets
    // the very prompt the first one got.
    assert_eq!(
        std::fs::read_to_string(&starts)?,
        "keep going, then write to [redacted]\nkeep going, then write to [redacted]\n"
    );
    // The first process is gone, and its pid is no longer the host's to stop.
    let refused = fixture
        .wire
        .call("host.processStop", json!({ "pid": pid }))
        .await
        .err()
        .context("stopped a process the host no longer owns")?;
    assert!(
        refused.to_string().contains("permission_denied"),
        "{refused}"
    );

    fixture
        .wire
        .call("host.processStop", json!({ "pid": second["pid"] }))
        .await?;
    tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            let owned = fixture.wire.call("host.processes", json!({})).await?;
            let stored = fixture
                .wire
                .call("agents.getSession", json!({"sessionId":id}))
                .await?;
            if owned == json!([]) && stored["session"]["status"] == "idle" {
                return anyhow::Ok(stored);
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await??;
    let stored = fixture
        .wire
        .call("agents.getSession", json!({"sessionId":id}))
        .await?;
    let prompts = stored["events"]
        .as_array()
        .context("events")?
        .iter()
        .filter(|entry| entry["event"]["type"] == "userMessage")
        .count();
    assert_eq!(prompts, 2, "the restart sent the prompt once more");

    // A restart that cannot send the prompt again is refused while the turn is still
    // running: the attached file now leads outside the workspace.
    let notes = fixture.root.path().join("notes.txt");
    std::fs::write(&notes, "a note")?;
    fixture
        .wire
        .call(
            "agents.send",
            json!({"sessionId":id,"text":"read the note","context":[{"kind":"file","path":"notes.txt"}]}),
        )
        .await?;
    let listed = |owned: &Value| {
        owned
            .as_array()
            .and_then(|list| list.iter().find(|process| process["kind"] == "agent"))
            .cloned()
    };
    let third = tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            let owned = fixture.wire.call("host.processes", json!({})).await?;
            // Listed, and the stand-in has recorded this start.
            if let Some(process) = listed(&owned)
                && std::fs::read_to_string(&starts)?.contains("read the note")
            {
                return anyhow::Ok(process);
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await??;
    std::fs::remove_file(&notes)?;
    std::os::unix::fs::symlink("/", &notes)?;
    let started = std::fs::read_to_string(&starts)?;
    let refused = fixture
        .wire
        .call("host.processRestart", json!({ "pid": third["pid"] }))
        .await
        .err()
        .context("restarted with context outside the workspace")?;
    assert!(
        refused.to_string().contains("path_outside_workspace"),
        "{refused}"
    );
    let owned = fixture.wire.call("host.processes", json!({})).await?;
    assert_eq!(
        listed(&owned).map(|process| process["pid"].clone()),
        Some(third["pid"].clone()),
        "the refused restart ended the turn"
    );
    assert_eq!(std::fs::read_to_string(&starts)?, started);
    fixture
        .wire
        .call("host.processStop", json!({ "pid": third["pid"] }))
        .await?;
    Ok(())
}

/// Host shutdown ends every process tree the daemon owns: a stand-in agent and a grandchild
/// that ignores SIGINT and SIGTERM are both gone once the daemon has stopped on SIGTERM.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn daemon_shutdown_ends_agent_trees() -> Result<()> {
    use std::os::unix::fs::PermissionsExt;

    let mut fixture = Fixture::start().await?;
    let executable = fixture.root.path().join("agent-fixture");
    std::fs::write(
        &executable,
        "#!/bin/sh\ncat > /dev/null\n(trap '' INT TERM; exec sleep 300) &\necho $! > grandchild\nexec sleep 300\n",
    )?;
    std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o755))?;
    fixture
        .wire
        .call(
            "settings.set",
            json!({"scope":"user","key":"agents.claude.executable","value":executable}),
        )
        .await?;
    let id = fixture.session("claude-code", "plan", None).await?;
    fixture
        .wire
        .call("agents.send", json!({"sessionId":id,"text":"wait"}))
        .await?;
    let file = fixture.root.path().join("grandchild");
    let pid = tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            if let Some(pid) = std::fs::read_to_string(&file)
                .ok()
                .and_then(|text| text.trim().parse::<u32>().ok())
            {
                return pid;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await?;
    let running = |pid: u32| {
        std::fs::read_to_string(format!("/proc/{pid}/stat"))
            .ok()
            .and_then(|stat| {
                stat.rsplit_once(')')
                    .map(|(_, rest)| rest.trim_start().starts_with('Z'))
            })
            == Some(false)
    };
    ensure!(running(pid), "grandchild did not start");
    let daemon = fixture.daemon.id().context("daemon pid")?;
    ensure!(
        std::process::Command::new("kill")
            .args(["-TERM", &daemon.to_string()])
            .status()?
            .success()
    );
    tokio::time::timeout(Duration::from_secs(20), fixture.daemon.wait()).await??;
    for _ in 0..100 {
        if !running(pid) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    ensure!(!running(pid), "grandchild {pid} outlived the daemon");
    Ok(())
}
