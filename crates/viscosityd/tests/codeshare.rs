//! Codeshare across real processes: a host `viscosityd`, the `viscosity-relay` binary, and a
//! guest `viscosityd`, all on loopback. The guest UI side is a WebSocket client of the guest
//! daemon's loopback proxy, as the desktop UI would be.

#[path = "support/wire.rs"]
mod wire;

use anyhow::{Context, Result, anyhow, ensure};
use futures_util::SinkExt;
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    net::TcpStream,
    process::{Child, Command},
};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async, tungstenite::Message};

const DAEMON: &str = env!("CARGO_BIN_EXE_viscosityd");
const TOKEN: &str = "codeshare-tests-local-only-token-000";

/// The relay binary from the same build. `cargo test --workspace` builds it (the relay
/// crate has integration tests); otherwise it is built here into a separate target dir.
fn relay_binary() -> Result<PathBuf> {
    let name = format!("viscosity-relay{}", std::env::consts::EXE_SUFFIX);
    let sibling = Path::new(DAEMON).with_file_name(&name);
    if sibling.is_file() {
        return Ok(sibling);
    }
    let target = Path::new(DAEMON)
        .parent()
        .and_then(Path::parent)
        .context("target directory")?
        .join("codeshare-relay");
    let status = std::process::Command::new(env!("CARGO"))
        .args(["build", "-p", "viscosity-relay", "--bin", "viscosity-relay"])
        .env("CARGO_TARGET_DIR", &target)
        .status()?;
    ensure!(status.success(), "building viscosity-relay failed");
    Ok(target.join("debug").join(name))
}

struct Wire {
    socket: WebSocketStream<MaybeTlsStream<TcpStream>>,
    id: u64,
    events: VecDeque<Value>,
}

impl Wire {
    async fn open(url: &str, token: &str) -> Result<Self> {
        let socket = connect_async(url).await?.0;
        let mut wire = Self {
            socket,
            id: 0,
            events: VecDeque::new(),
        };
        wire.send(json!({ "type": "auth", "token": token })).await?;
        ensure!(wire.recv().await?["type"] == "ready", "auth failed");
        Ok(wire)
    }
    async fn recv(&mut self) -> Result<Value> {
        tokio::time::timeout(Duration::from_secs(30), wire::json(&mut self.socket)).await?
    }
    async fn send(&mut self, value: Value) -> Result<()> {
        self.socket
            .send(Message::Text(value.to_string().into()))
            .await?;
        Ok(())
    }
    async fn call(&mut self, method: &str, params: Value) -> Result<Value> {
        self.try_call(method, params)
            .await?
            .map_err(|error| anyhow!("{method}: {error}"))
    }
    async fn try_call(&mut self, method: &str, params: Value) -> Result<Result<Value, Value>> {
        self.id += 1;
        let id = self.id;
        self.send(json!({ "id": id, "method": method, "params": params }))
            .await?;
        loop {
            let value = self.recv().await?;
            if value["id"] == id {
                return Ok(if value["ok"] == true {
                    Ok(value["result"].clone())
                } else {
                    Err(value["error"].clone())
                });
            }
            self.events.push_back(value);
        }
    }
    async fn event(&mut self, name: &str, matches: impl Fn(&Value) -> bool) -> Result<Value> {
        if let Some(index) = self
            .events
            .iter()
            .position(|event| event["event"] == name && matches(&event["payload"]))
        {
            return Ok(self.events.remove(index).unwrap_or_default()["payload"].clone());
        }
        loop {
            let value = self.recv().await?;
            if value["event"] == name && matches(&value["payload"]) {
                return Ok(value["payload"].clone());
            }
        }
    }
}

struct Daemon {
    child: Child,
    port: u64,
    _data: tempfile::TempDir,
}

impl Daemon {
    async fn start(roots: &[&Path]) -> Result<Self> {
        let data = tempfile::tempdir()?;
        let mut command = Command::new(DAEMON);
        command
            .arg("--data-dir")
            .arg(data.path())
            .arg("--insecure-memory-secrets");
        for root in roots {
            command.arg("--root").arg(root);
        }
        let mut child = command
            .env("VISCOSITYD_TOKEN", TOKEN)
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .kill_on_drop(true)
            .spawn()?;
        let mut lines = BufReader::new(child.stdout.take().context("stdout")?).lines();
        let first = tokio::time::timeout(Duration::from_secs(10), lines.next_line())
            .await??
            .context("daemon stopped")?;
        let port = serde_json::from_str::<Value>(&first)?["port"]
            .as_u64()
            .context("port")?;
        Ok(Self {
            child,
            port,
            _data: data,
        })
    }
    async fn wire(&self) -> Result<Wire> {
        Wire::open(&format!("ws://127.0.0.1:{}/rpc", self.port), TOKEN).await
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.child.start_kill();
    }
}

async fn relay() -> Result<(Child, String)> {
    let mut child = Command::new(relay_binary()?)
        .args(["--listen", "127.0.0.1:0"])
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .kill_on_drop(true)
        .spawn()?;
    let mut lines = BufReader::new(child.stdout.take().context("relay stdout")?).lines();
    let first = tokio::time::timeout(Duration::from_secs(10), lines.next_line())
        .await??
        .context("relay stopped")?;
    let url = serde_json::from_str::<Value>(&first)?["url"]
        .as_str()
        .context("relay url")?
        .to_owned();
    Ok((child, url))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn host_relay_and_guest_processes_share_a_workspace() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().canonicalize()?;
    std::fs::write(root.join("README.md"), "hello from the host\n")?;
    std::fs::write(root.join(".env"), "TOKEN=process-secret\n")?;
    let (mut relay, relay_url) = relay().await?;
    ensure!(relay_url.starts_with("ws://127.0.0.1:"), "{relay_url}");
    let host = Daemon::start(&[&root]).await?;
    let guest = Daemon::start(&[]).await?;
    let mut owner = host.wire().await?;
    let mut owner_events = host.wire().await?;
    let workspace = owner
        .call("workspace.open", json!({ "path": root }))
        .await?["id"]
        .as_str()
        .context("workspace id")?
        .to_owned();
    owner_events.call("share.status", json!({})).await?;
    let state = owner
        .call(
            "share.start",
            json!({
                "workspaceId": workspace, "mode": "relay", "relayUrl": relay_url,
                "displayName": "Ada",
                "permissions": { "edit": true, "propose": true, "terminal": false, "git": false, "meteredDirect": false },
            }),
        )
        .await?;
    ensure!(state["state"] == "active", "{state}");
    let invite = owner.call("share.createInvite", json!({})).await?;
    let code = invite["code"].as_str().context("invite code")?.to_owned();

    let mut guest_wire = guest.wire().await?;
    let join = guest_wire.call("share.join", json!({ "invite": code, "name": "Grace" }));
    let accept = async {
        let request = owner_events
            .event("share.joinRequested", |p| p["status"] == "pending")
            .await?;
        ensure!(request["name"] == "Grace", "{request}");
        owner
            .call(
                "share.acceptJoin",
                json!({ "requestId": request["requestId"] }),
            )
            .await?;
        Ok::<_, anyhow::Error>(request)
    };
    let (joined, request) = tokio::join!(join, accept);
    let (joined, request) = (joined?, request?);
    ensure!(joined["hostName"] == "Ada", "{joined}");
    ensure!(!request["fingerprint"].as_str().unwrap_or("").is_empty());

    // The guest UI talks to the host through the guest daemon's loopback proxy.
    let url = joined["url"].as_str().context("proxy url")?;
    ensure!(url.starts_with("ws://127.0.0.1:"), "{url}");
    let token = joined["token"].as_str().context("proxy token")?;
    let mut ui = Wire::open(url, token).await?;
    let hello = ui.call("host.hello", json!({})).await?;
    ensure!(
        hello["hostname"] == "Ada" && hello["dataDir"].is_null(),
        "{hello}"
    );
    let readme = root.join("README.md");
    let read = ui.call("fs.readFile", json!({ "path": readme })).await?;
    ensure!(read["content"] == "hello from the host\n", "{read}");
    ui.call(
        "fs.writeFile",
        json!({ "path": readme, "content": "edited by Grace\n", "expectedHash": read["hash"] }),
    )
    .await?;
    ensure!(std::fs::read_to_string(&readme)? == "edited by Grace\n");
    let hidden = ui
        .try_call("fs.readFile", json!({ "path": root.join(".env") }))
        .await?
        .expect_err("hidden file");
    ensure!(hidden["code"] == "not_found", "{hidden}");
    let listing = ui.call("fs.readDir", json!({ "path": root })).await?;
    ensure!(!listing.to_string().contains(".env"), "{listing}");
    let settings = ui
        .try_call("settings.getAll", json!({ "scope": "user" }))
        .await?
        .expect_err("settings are owner-only");
    ensure!(settings["code"] == "permission_denied", "{settings}");
    let audit = owner
        .call("share.audit", json!({ "shareId": state["shareId"] }))
        .await?;
    ensure!(
        audit["entries"]
            .as_array()
            .is_some_and(|entries| entries.iter().any(|e| e["method"] == "fs.writeFile")),
        "{audit}"
    );

    // Stopping the share closes the guest's proxy connection.
    owner.call("share.stop", json!({})).await?;
    let closed = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            match wire::frame(&mut ui.socket).await {
                Ok(Message::Close(_)) | Err(_) => return,
                Ok(_) => {}
            }
        }
    })
    .await;
    ensure!(closed.is_ok(), "the guest UI was not disconnected");
    relay.start_kill()?;
    Ok(())
}
