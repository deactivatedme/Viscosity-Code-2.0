//! Codeshare across real processes: a host `viscosityd`, the `viscosity-relay` binary, and a
//! guest `viscosityd`, all on loopback. The guest UI side is a WebSocket client of the guest
//! daemon's loopback proxy, as the desktop UI would be.
//!
//! The harness keeps every child's command line, environment, and output: when anything
//! fails, the error carries each child's exit status and the end of its stderr, so a CI run
//! on a machine nobody can log in to says why.

#[path = "support/wire.rs"]
mod wire;

use anyhow::{Context, Result, anyhow, bail, ensure};
use futures_util::SinkExt;
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    fmt::Write as _,
    path::{Path, PathBuf},
    process::Stdio,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, BufReader},
    net::TcpStream,
    process::{Child, Command},
    sync::oneshot,
    task::JoinHandle,
};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async, tungstenite::Message};

const DAEMON: &str = env!("CARGO_BIN_EXE_viscosityd");
/// At least 32 characters, or the daemon ignores `VISCOSITYD_TOKEN` and writes a token file.
const TOKEN: &str = "codeshare-tests-local-only-token-000";
/// Lines of each child's stderr shown in a failure report.
const REPORT_LINES: usize = 60;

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

/// The `{"type":"listening",…}` line a daemon or relay prints first. Tolerates the `\r\n`
/// a Windows console writer may produce.
fn listening(line: &str) -> Result<Value> {
    let value: Value = serde_json::from_str(line.trim_end_matches(['\r', '\n']))
        .with_context(|| format!("not a JSON line: {line:?}"))?;
    ensure!(
        value["type"] == "listening",
        "unexpected first line: {line}"
    );
    Ok(value)
}

fn redact(text: &str) -> String {
    text.replace(TOKEN, "<redacted>")
}

type Lines = Arc<Mutex<VecDeque<String>>>;

/// Reads a child's stream line by line (lossy, so one bad byte cannot stop the reader),
/// keeps the last lines, and hands the first line to `first`.
fn collect(
    stream: impl AsyncRead + Unpin + Send + 'static,
    lines: Lines,
    mut first: Option<oneshot::Sender<String>>,
) -> JoinHandle<()> {
    tokio::spawn(async move {
        let mut reader = BufReader::new(stream);
        let mut buffer = Vec::new();
        loop {
            buffer.clear();
            match reader.read_until(b'\n', &mut buffer).await {
                Ok(0) | Err(_) => return,
                Ok(_) => {}
            }
            let line = String::from_utf8_lossy(&buffer)
                .trim_end_matches(['\r', '\n'])
                .to_owned();
            if let Some(first) = first.take() {
                let _ = first.send(line.clone());
            }
            if let Ok(mut lines) = lines.lock() {
                if lines.len() == 4 * REPORT_LINES {
                    lines.pop_front();
                }
                lines.push_back(line);
            }
        }
    })
}

/// One child process and everything needed to explain its failure.
struct Process {
    label: String,
    command: String,
    env: Vec<(String, String)>,
    child: Child,
    stdout: Lines,
    stderr: Lines,
    readers: Vec<JoinHandle<()>>,
}

/// Every child of the test, in start order. Data directories live here too, so they are
/// removed only after the processes using them have exited (Windows cannot delete them
/// earlier).
#[derive(Default)]
struct Processes {
    list: Vec<Process>,
    dirs: Vec<tempfile::TempDir>,
}

impl Processes {
    /// Starts `command` with stdin closed (no child here reads it: the daemons get their
    /// token from `VISCOSITYD_TOKEN`, not `--token-stdin`, which would exit at once on a
    /// closed stdin on every platform) and waits for its first stdout line.
    async fn start(
        &mut self,
        label: &str,
        mut command: Command,
        env: &[(&str, &str)],
    ) -> Result<String> {
        let std = command.as_std();
        let mut line = format!("{:?}", std.get_program());
        for argument in std.get_args() {
            let _ = write!(line, " {argument:?}");
        }
        for (key, value) in env {
            command.env(key, value);
        }
        let mut child = command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .with_context(|| format!("starting {label}: {}", redact(&line)))?;
        let (stdout, stderr) = (Lines::default(), Lines::default());
        let (first_tx, first) = oneshot::channel();
        let readers = vec![
            collect(
                child.stdout.take().context("stdout")?,
                stdout.clone(),
                Some(first_tx),
            ),
            collect(child.stderr.take().context("stderr")?, stderr.clone(), None),
        ];
        self.list.push(Process {
            label: label.into(),
            command: line,
            env: env
                .iter()
                .map(|(key, value)| ((*key).into(), (*value).into()))
                .collect(),
            child,
            stdout,
            stderr,
            readers,
        });
        match tokio::time::timeout(Duration::from_secs(20), first).await {
            Ok(Ok(line)) => Ok(line),
            Ok(Err(_)) => bail!("{label} stopped before printing its listening line"),
            Err(_) => bail!("{label} printed nothing on stdout within 20 s"),
        }
    }

    fn data_dir(&mut self) -> Result<PathBuf> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().to_owned();
        self.dirs.push(dir);
        Ok(path)
    }

    /// Exit status, command, environment, and the end of each child's output.
    async fn report(&mut self) -> String {
        let mut out = String::from("--- child processes ---");
        for process in &mut self.list {
            let status = match process.child.try_wait() {
                Ok(Some(status)) => {
                    // Exited: let the readers drain what is left in the pipes.
                    for reader in &mut process.readers {
                        let _ = tokio::time::timeout(Duration::from_secs(2), reader).await;
                    }
                    format!("exited with {status}")
                }
                Ok(None) => "still running".into(),
                Err(error) => format!("status unavailable: {error}"),
            };
            let _ = writeln!(out, "\n[{}] {status}", process.label);
            let _ = writeln!(out, "  command: {}", redact(&process.command));
            for (key, value) in &process.env {
                let value = if key.contains("TOKEN") {
                    "<redacted>"
                } else {
                    value
                };
                let _ = writeln!(out, "  env: {key}={value}");
            }
            for (name, lines) in [("stdout", &process.stdout), ("stderr", &process.stderr)] {
                let lines = lines.lock().map(|lines| lines.clone()).unwrap_or_default();
                let skip = lines.len().saturating_sub(REPORT_LINES);
                let _ = writeln!(
                    out,
                    "  {name} (last {} of {} lines kept):",
                    lines.len() - skip,
                    lines.len()
                );
                for line in lines.iter().skip(skip) {
                    let _ = writeln!(out, "    {}", redact(line));
                }
            }
        }
        out
    }

    /// Stops every child and waits for it, so the data directories can be removed.
    async fn stop(&mut self) {
        for process in &mut self.list {
            let _ = process.child.start_kill();
            let _ = tokio::time::timeout(Duration::from_secs(10), process.child.wait()).await;
        }
    }
}

struct Wire {
    socket: WebSocketStream<MaybeTlsStream<TcpStream>>,
    id: u64,
    events: VecDeque<Value>,
}

impl Wire {
    async fn open(url: &str, token: &str) -> Result<Self> {
        let socket = connect_async(url)
            .await
            .with_context(|| format!("connecting to {url}"))?
            .0;
        let mut wire = Self {
            socket,
            id: 0,
            events: VecDeque::new(),
        };
        wire.send(json!({ "type": "auth", "token": token })).await?;
        let ready = wire.recv().await?;
        ensure!(
            ready["type"] == "ready",
            "auth failed: {}",
            redact(&ready.to_string())
        );
        Ok(wire)
    }
    async fn recv(&mut self) -> Result<Value> {
        tokio::time::timeout(Duration::from_secs(30), wire::json(&mut self.socket))
            .await
            .context("no frame within 30 s")?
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
            let value = self
                .recv()
                .await
                .with_context(|| format!("awaiting {method}"))?;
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
    /// A call that must fail; returns its error.
    async fn refused(&mut self, method: &str, params: Value) -> Result<Value> {
        match self.try_call(method, params).await? {
            Ok(result) => bail!("{method} should have been refused, returned {result}"),
            Err(error) => Ok(error),
        }
    }
    /// The first event called `name` whose payload matches, skipping all others.
    async fn event(&mut self, name: &str, matches: impl Fn(&Value) -> bool) -> Result<Value> {
        if let Some(index) = self
            .events
            .iter()
            .position(|event| event["event"] == name && matches(&event["payload"]))
        {
            return Ok(self.events.remove(index).unwrap_or_default()["payload"].clone());
        }
        loop {
            let value = self
                .recv()
                .await
                .with_context(|| format!("awaiting {name}"))?;
            if value["event"] == name && matches(&value["payload"]) {
                return Ok(value["payload"].clone());
            }
        }
    }
}

struct Daemon {
    port: u64,
}

impl Daemon {
    async fn start(processes: &mut Processes, label: &str, roots: &[&Path]) -> Result<Self> {
        let data = processes.data_dir()?;
        let mut command = Command::new(DAEMON);
        command
            .arg("--data-dir")
            .arg(&data)
            .arg("--insecure-memory-secrets");
        for root in roots {
            command.arg("--root").arg(root);
        }
        let first = processes
            .start(label, command, &[("VISCOSITYD_TOKEN", TOKEN)])
            .await?;
        let port = listening(&first)?["port"].as_u64().context("port")?;
        Ok(Self { port })
    }
    async fn wire(&self) -> Result<Wire> {
        Wire::open(&format!("ws://127.0.0.1:{}/rpc", self.port), TOKEN).await
    }
}

async fn relay(processes: &mut Processes) -> Result<String> {
    let mut command = Command::new(relay_binary()?);
    command.args(["--listen", "127.0.0.1:0"]);
    let first = processes.start("relay", command, &[]).await?;
    Ok(listening(&first)?["url"]
        .as_str()
        .context("relay url")?
        .to_owned())
}

#[test]
fn listening_lines_parse_with_either_line_ending() {
    for line in [
        "{\"type\":\"listening\",\"port\":4100}",
        "{\"type\":\"listening\",\"port\":4100}\n",
        "{\"type\":\"listening\",\"port\":4100}\r\n",
        "{\"type\":\"listening\",\"port\":4100}\r",
    ] {
        assert_eq!(listening(line).unwrap()["port"], 4100, "{line:?}");
    }
    assert!(listening("{\"type\":\"error\"}").is_err());
    assert!(listening("Error: daemon failed").is_err());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn host_relay_and_guest_processes_share_a_workspace() -> Result<()> {
    let mut processes = Processes::default();
    let outcome = share_a_workspace(&mut processes).await;
    let report = match &outcome {
        Ok(()) => None,
        Err(_) => Some(processes.report().await),
    };
    processes.stop().await;
    match (outcome, report) {
        (Err(error), Some(report)) => Err(anyhow!("{error:?}\n\n{report}")),
        (outcome, _) => outcome,
    }
}

async fn share_a_workspace(processes: &mut Processes) -> Result<()> {
    let dir = tempfile::tempdir()?;
    // `std::fs::canonicalize` returns `\\?\C:\…` on Windows, a form `PathPolicy` refuses as
    // an alias; the platform helper returns the ordinary path whenever one exists.
    let root = vc_platform::canonicalize(dir.path())?;
    std::fs::write(root.join("README.md"), "hello from the host\n")?;
    std::fs::write(root.join(".env"), "TOKEN=process-secret\n")?;
    let relay_url = relay(processes).await?;
    ensure!(relay_url.starts_with("ws://127.0.0.1:"), "{relay_url}");
    let host = Daemon::start(processes, "host viscosityd", &[&root]).await?;
    let guest = Daemon::start(processes, "guest viscosityd", &[]).await?;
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
    ensure!(
        !request["fingerprint"].as_str().unwrap_or("").is_empty(),
        "{request}"
    );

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
        .refused("fs.readFile", json!({ "path": root.join(".env") }))
        .await?;
    ensure!(hidden["code"] == "not_found", "{hidden}");
    let listing = ui.call("fs.readDir", json!({ "path": root })).await?;
    ensure!(!listing.to_string().contains(".env"), "{listing}");
    let settings = ui
        .refused("settings.getAll", json!({ "scope": "user" }))
        .await?;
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
    Ok(())
}
