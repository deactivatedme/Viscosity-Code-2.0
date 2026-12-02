#![cfg(target_os = "linux")]

#[path = "../../vc-ssh/tests/support/fixture.rs"]
mod fixture;

#[path = "support/wire.rs"]
mod wire;

use anyhow::{Context, Result, ensure};
use fixture::{Background, Fixture, high_port};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::{fs, os::unix::fs::PermissionsExt, path::Path, time::Duration};
use tokio::{
    net::{TcpListener, TcpStream},
    sync::mpsc,
};
use tokio_tungstenite::{WebSocketStream, connect_async, tungstenite::Message};
use vc_protocol::*;
use vc_ssh::{Configuration, ConnectPlan, Event, KnownKeys, Manager, Transport};

async fn read(
    socket: &mut WebSocketStream<tokio_tungstenite::MaybeTlsStream<TcpStream>>,
) -> Result<Value> {
    tokio::time::timeout(Duration::from_secs(12), wire::json(socket)).await?
}
async fn call(
    socket: &mut WebSocketStream<tokio_tungstenite::MaybeTlsStream<TcpStream>>,
    id: u32,
    method: &str,
    params: Value,
) -> Result<Value> {
    socket
        .send(Message::Text(
            json!({ "id":id, "method":method, "params":params })
                .to_string()
                .into(),
        ))
        .await?;
    loop {
        let result = read(socket).await?;
        if result["id"] != id {
            continue;
        }
        ensure!(result["ok"] == true, "Remote {method} failed: {result}");
        return Ok(result["result"].clone());
    }
}
fn request(id: &str) -> ServerConnect {
    ServerConnect {
        server_id: id.into(),
        password: None,
        passphrase: None,
        accept_host_key: None,
        jump_password: None,
        jump_passphrase: None,
        accept_jump_host_key: None,
    }
}
fn running(binary: &str) -> bool {
    fs::read_dir("/proc")
        .into_iter()
        .flatten()
        .flatten()
        .any(|entry| {
            fs::read_link(entry.path().join("exe")).ok().as_deref() == Some(Path::new(binary))
        })
}
/// Whether no process runs `binary` within a few seconds: a daemon removes its record as
/// the last step of a clean shutdown, so its process may still be ending when a stop returns.
async fn exits(binary: &str) -> bool {
    for _ in 0..50 {
        if !running(binary) {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    false
}

#[tokio::test]
async fn helper_install_attach_recover_detach_and_uninstall() -> Result<()> {
    let mut fixture = Fixture::new().await?;
    assert!(fixture.encrypted.is_file());
    let binary = fixture.dir.path().join("viscosityd");
    let status = std::process::Command::new("strip")
        .args(["--strip-debug", "-o"])
        .arg(&binary)
        .arg(env!("CARGO_BIN_EXE_viscosityd"))
        .status()?;
    ensure!(
        status.success(),
        "Could not strip the disposable helper fixture"
    );
    let version = env!("CARGO_PKG_VERSION");
    let known = KnownKeys::new(&fixture.data, Some(&fixture.home));
    let mut profile = fixture.profile("helper");
    let key = Transport::connect(
        &known,
        &ConnectPlan::new(profile.clone(), None, request("helper")),
    )
    .await
    .err()
    .context("Host key should be unknown")?;
    let fingerprint = key
        .0
        .extra
        .fingerprint_sha256
        .context("No host fingerprint")?;
    profile.options.auto_reconnect = true;
    let mut credentials = request("helper");
    credentials.accept_host_key = Some(AcceptHostKey {
        fingerprint_sha256: fingerprint,
        remember: true,
    });
    let (send, mut events) = mpsc::unbounded_channel();
    let manager = Manager::new(
        known,
        Configuration {
            binaries: [("linux-x86_64".into(), binary)].into(),
            origins: vec![],
        },
        version.into(),
        move |event| {
            let _ = send.send(event);
        },
    );
    let id = manager
        .connect(ConnectPlan::new(profile, None, credentials))
        .await?
        .connection_id;
    assert!(!manager.helper_status(&id).await?.installed);
    let installed = manager.helper_install(&id).await?;
    assert!(installed.hash_verified && installed.status.installed);
    assert_eq!(installed.status.installed_version.as_deref(), Some(version));
    let installed_path = installed.status.path;
    let directory = fixture.home.join("workspace");
    fs::create_dir(&directory)?;
    let request = ServerAttach {
        connection_id: id.clone(),
        directory: Some(directory.to_string_lossy().into_owned()),
    };
    let remote = manager.attach(request.clone(), None).await?;
    assert_eq!(remote.hello.protocol_version, PROTOCOL_VERSION);
    assert!(running(&installed_path));
    let (mut socket, _) = connect_async(&remote.url).await?;
    socket
        .send(Message::Text(
            json!({"type":"auth","token":remote.token.expose()})
                .to_string()
                .into(),
        ))
        .await?;
    assert_eq!(read(&mut socket).await?["type"], "ready");
    assert_eq!(
        call(&mut socket, 1, "host.hello", json!({})).await?["protocolVersion"],
        PROTOCOL_VERSION
    );
    call(&mut socket, 2, "workspace.open", json!({"path":directory})).await?;
    let path = directory.join("saved.txt");
    call(
        &mut socket,
        3,
        "fs.writeFile",
        json!({"path":path,"content":"remote saved"}),
    )
    .await?;
    assert_eq!(fs::read_to_string(path)?, "remote saved");
    let pty = call(
        &mut socket,
        4,
        "pty.spawn",
        json!({"cwd":directory,"program":"/bin/sh","cols":80,"rows":24}),
    )
    .await?;
    ensure!(pty["ptyId"].is_string(), "Missing remote PTY ID");
    socket.close(None).await?;

    fixture.stop();
    tokio::time::timeout(Duration::from_secs(12), async {
        loop {
            if let Some(Event::State(state)) = events.recv().await
                && state.state == "reconnecting"
            {
                assert_eq!(state.diagnostic.unwrap().kind, "disconnected");
                break;
            }
        }
    })
    .await
    .context("Waiting for the disconnected SSH transport to enter reconnecting")?;
    // Each failed attempt reports its own cause while the host keeps trying.
    tokio::time::timeout(Duration::from_secs(12), async {
        loop {
            if let Some(Event::State(state)) = events.recv().await
                && state.state == "reconnecting"
            {
                assert_eq!(state.diagnostic.unwrap().kind, "connection_refused");
                break;
            }
        }
    })
    .await
    .context("Waiting for the failed reconnect attempt to be reported")?;
    fixture.start(false).await?;
    tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            if let Some(Event::State(state)) = events.recv().await
                && state.state == "connected"
            {
                break;
            }
        }
    })
    .await
    .context("Waiting for the restored SSH connection and helper")?;
    let attached = manager.attach(request.clone(), None).await?;
    assert_ne!(remote.token.expose(), attached.token.expose());
    manager.detach(&id).await?;
    tokio::time::timeout(Duration::from_secs(10), async {
        while running(&installed_path) {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .context("Waiting for the detached helper process to exit")?;

    let proxy = TcpListener::bind(("127.0.0.1", 0)).await?;
    let port = proxy.local_addr()?.port();
    let fake = tokio::spawn(async move {
        loop {
            let (stream, _) = proxy.accept().await.unwrap();
            tokio::spawn(async move {
                let Ok(mut ws) = tokio_tungstenite::accept_async(stream).await else {
                    return;
                };
                if ws.next().await.is_none() {
                    return;
                }
                ws.send(Message::Text(r#"{"type":"ready"}"#.into()))
                    .await
                    .unwrap();
                if ws.next().await.is_none() {
                    return;
                }
                ws.send(Message::Text(
                    r#"{"id":1,"ok":true,"result":{"protocolVersion":999}}"#.into(),
                ))
                .await
                .unwrap();
            });
        }
    });
    fs::write(
        &installed_path,
        format!(
            "#!/bin/sh\nprintf '%s\\n' '{{\"type\":\"listening\",\"port\":{port}}}'\ncat >/dev/null\n"
        ),
    )?;
    fs::set_permissions(&installed_path, fs::Permissions::from_mode(0o755))?;
    let wrong = manager
        .attach(request, None)
        .await
        .err()
        .context("Expected protocol mismatch")?;
    assert_eq!(wrong.0.kind, "helper_version_mismatch");
    assert!(wrong.0.detail.contains("999"));
    fake.abort();
    let removed = manager.helper_uninstall(&id).await?;
    assert_eq!(removed.removed.len(), 2);
    assert!(!Path::new(&installed_path).exists());
    assert!(!fixture.home.join(".viscosity-code/daemon").exists());
    let refused_port = high_port()?;
    assert!(
        TcpStream::connect(("127.0.0.1", refused_port))
            .await
            .is_err()
    );
    manager.disconnect(&id).await?;
    Ok(())
}

type Socket = WebSocketStream<tokio_tungstenite::MaybeTlsStream<TcpStream>>;
async fn open(remote: &ServerAttached) -> Result<Socket> {
    let (mut socket, _) = connect_async(&remote.url).await?;
    socket
        .send(Message::Text(
            json!({"type":"auth","token":remote.token.expose()})
                .to_string()
                .into(),
        ))
        .await?;
    ensure!(read(&mut socket).await?["type"] == "ready", "Auth failed");
    Ok(socket)
}
/// Polls `agents.getSession` until `done` accepts the result.
async fn session_until(
    socket: &mut Socket,
    params: Value,
    done: impl Fn(&Value) -> bool,
) -> Result<Value> {
    for id in 1000..1300 {
        let stored = call(socket, id, "agents.getSession", params.clone()).await?;
        if done(&stored) {
            return Ok(stored);
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    anyhow::bail!("The agent session did not reach the expected state")
}
fn kinds(stored: &Value) -> Vec<&str> {
    stored["events"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| entry["event"]["type"].as_str())
        .collect()
}
async fn state(events: &mut mpsc::UnboundedReceiver<Event>, wanted: &str) -> Result<()> {
    tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            if let Some(Event::State(state)) = events.recv().await
                && state.state == wanted
            {
                break;
            }
        }
    })
    .await
    .with_context(|| format!("Waiting for the SSH connection to become {wanted}"))
}
/// Kills a daemon the test left behind, so a failed assertion cannot leak a detached process.
struct Stray(std::path::PathBuf);
impl Drop for Stray {
    fn drop(&mut self) {
        let pid = fs::read(&self.0)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
            .and_then(|record| record["pid"].as_u64());
        if let Some(pid) = pid {
            let _ = std::process::Command::new("kill")
                .args(["-KILL", &pid.to_string()])
                .stderr(std::process::Stdio::null())
                .status();
        }
    }
}

#[tokio::test]
async fn persistent_daemon_outlives_the_transport_and_stops_only_explicitly() -> Result<()> {
    use base64::Engine;
    let mut fixture = Fixture::new().await?;
    let record = fixture.home.join(".viscosity-code/daemon/daemon.json");
    let _stray = Stray(record.clone());
    let binary = fixture.dir.path().join("viscosityd");
    let stripped = std::process::Command::new("strip")
        .args(["--strip-debug", "-o"])
        .arg(&binary)
        .arg(env!("CARGO_BIN_EXE_viscosityd"))
        .status()?;
    ensure!(stripped.success(), "Could not strip the helper fixture");
    // A server without a usable `ps` (slim images, BusyBox): nothing may depend on it.
    let bin = fixture.dir.path().join("bin");
    fs::create_dir(&bin)?;
    fs::write(bin.join("ps"), "#!/bin/sh\nexit 1\n")?;
    fs::set_permissions(bin.join("ps"), fs::Permissions::from_mode(0o755))?;
    let known = KnownKeys::new(&fixture.data, Some(&fixture.home));
    let mut profile = fixture.profile("persistent");
    profile.options.auto_reconnect = true;
    profile.options.helper_mode = Some(HelperMode::Persistent);
    let unknown = Transport::connect(
        &known,
        &ConnectPlan::new(profile.clone(), None, request("persistent")),
    )
    .await
    .err()
    .context("Host key should be unknown")?;
    let mut credentials = request("persistent");
    credentials.accept_host_key = Some(AcceptHostKey {
        fingerprint_sha256: unknown
            .0
            .extra
            .fingerprint_sha256
            .context("No host fingerprint")?,
        remember: true,
    });
    let (send, mut events) = mpsc::unbounded_channel();
    let manager = Manager::new(
        known,
        Configuration {
            binaries: [("linux-x86_64".into(), binary)].into(),
            origins: vec![],
        },
        env!("CARGO_PKG_VERSION").into(),
        move |event| {
            let _ = send.send(event);
        },
    );
    let id = manager
        .connect(ConnectPlan::new(profile, None, credentials))
        .await?
        .connection_id;
    let installed = manager.helper_install(&id).await?.status;
    assert!(!installed.running);
    let installed_path = installed.path;
    assert!(!manager.daemon_status(&id).await?.running);
    let directory = fixture.home.join("workspace");
    fs::create_dir(&directory)?;
    let request = ServerAttach {
        connection_id: id.clone(),
        directory: Some(directory.to_string_lossy().into_owned()),
    };

    let remote = manager.attach(request.clone(), None).await?;
    let instance = remote.hello.instance_id.clone().context("No instance id")?;
    let status = manager.daemon_status(&id).await?;
    assert!(status.running);
    assert_eq!(status.instance_id.as_deref(), Some(instance.as_str()));
    assert_eq!(status.managed_by, Some(DaemonManager::Detached));
    assert_eq!(
        status.host_version.as_deref(),
        Some(env!("CARGO_PKG_VERSION"))
    );
    assert_eq!(fs::metadata(&record)?.permissions().mode() & 0o777, 0o600);
    let recorded: Value = serde_json::from_slice(&fs::read(&record)?)?;
    assert_eq!(recorded["pid"], status.pid.context("No daemon pid")?);
    assert_eq!(recorded["protocolVersion"], PROTOCOL_VERSION);

    // A stand-in for the vendor CLI: it starts a turn and finishes only when released.
    let agent = directory.join("agent-fixture");
    fs::write(
        &agent,
        r#"#!/bin/sh
cat >/dev/null
printf '%s\n' '{"type":"system","subtype":"init","session_id":"fixture-session"}'
i=0
while [ ! -f release ] && [ "$i" -lt 600 ]; do sleep 0.05; i=$((i+1)); done
[ -f release ] || exit 3
printf '%s\n' '{"type":"assistant","message":{"id":"fixture-message","content":[{"type":"text","text":"finished after the drop"}]}}' \
'{"type":"result","is_error":false}'
"#,
    )?;
    fs::set_permissions(&agent, fs::Permissions::from_mode(0o755))?;
    let mut socket = open(&remote).await?;
    let workspace = call(&mut socket, 1, "workspace.open", json!({"path":directory})).await?;
    call(
        &mut socket,
        2,
        "settings.set",
        json!({"scope":"user","key":"agents.claude.executable","value":agent}),
    )
    .await?;
    let session = call(
        &mut socket,
        3,
        "agents.createSession",
        json!({"workspaceId":workspace["id"],"adapterId":"claude-code","permissionMode":"plan"}),
    )
    .await?["id"]
        .as_str()
        .context("No agent session id")?
        .to_owned();
    let pty = call(
        &mut socket,
        4,
        "pty.spawn",
        json!({"cwd":directory,"program":"/bin/sh","cols":80,"rows":24}),
    )
    .await?["ptyId"]
        .as_str()
        .context("No PTY id")?
        .to_owned();
    call(
        &mut socket,
        5,
        "pty.write",
        json!({"ptyId":pty,"data":"echo persistent-$((40+2))\n"}),
    )
    .await?;
    call(
        &mut socket,
        6,
        "agents.send",
        json!({"sessionId":session,"text":"first"}),
    )
    .await?;
    let before = session_until(&mut socket, json!({"sessionId":session}), |stored| {
        kinds(stored).contains(&"sessionStarted")
    })
    .await?;
    assert_eq!(before["session"]["status"], "running");
    let seen = before["events"]
        .as_array()
        .and_then(|events| events.last())
        .and_then(|entry| entry["seq"].as_u64())
        .context("No event sequence")?;
    drop(socket);

    // (a) The SSH transport drops mid-turn and the turn finishes while nothing is connected.
    fixture.stop();
    state(&mut events, "reconnecting").await?;
    assert!(running(&installed_path));
    fs::write(directory.join("release"), "")?;
    fixture.start(false).await?;
    state(&mut events, "connected").await?;
    let again = manager.attach(request.clone(), None).await?;
    assert_eq!(again.hello.instance_id.as_deref(), Some(instance.as_str()));
    assert_eq!(again.token.expose(), remote.token.expose());
    let mut socket = open(&again).await?;
    let after = session_until(
        &mut socket,
        json!({"sessionId":session,"afterSeq":seen}),
        |stored| stored["session"]["status"] == "idle",
    )
    .await?;
    let missed = after["events"].as_array().context("No events")?;
    assert!(
        missed
            .iter()
            .all(|entry| entry["seq"].as_u64() > Some(seen))
    );
    assert!(missed.iter().any(|entry| {
        entry["event"]["type"] == "assistantMessage"
            && entry["event"]
                .to_string()
                .contains("finished after the drop")
    }));
    assert_eq!(kinds(&after).last(), Some(&"turnCompleted"));

    // (b) The terminal started before the drop is listed and replays its scrollback.
    let listed = call(&mut socket, 10, "pty.list", json!({})).await?;
    assert!(listed["sessions"].as_array().is_some_and(|sessions| {
        sessions
            .iter()
            .any(|info| info["ptyId"] == pty.as_str() && info["exited"] == false)
    }));
    let scrollback = call(&mut socket, 11, "pty.attach", json!({"ptyId":pty})).await?;
    let scrollback = base64::engine::general_purpose::STANDARD
        .decode(scrollback["dataBase64"].as_str().context("No scrollback")?)?;
    assert!(String::from_utf8_lossy(&scrollback).contains("persistent-42"));

    // Detaching drops the tunnel only.
    drop(socket);
    manager.detach(&id).await?;
    assert!(
        TcpStream::connect(
            again
                .url
                .trim_start_matches("ws://")
                .trim_end_matches("/rpc")
        )
        .await
        .is_err()
    );
    let status = manager.daemon_status(&id).await?;
    assert_eq!(status.instance_id.as_deref(), Some(instance.as_str()));
    assert!(
        manager.helper_status(&id).await?.running,
        "The helper status reports the daemon, not this connection's tunnel"
    );

    // (c) The daemon itself dies mid-turn: the next attach finds a new instance and the turn
    // is interrupted, never completed.
    let reattached = manager.attach(request.clone(), None).await?;
    assert_eq!(
        reattached.hello.instance_id.as_deref(),
        Some(instance.as_str())
    );
    let mut socket = open(&reattached).await?;
    fs::remove_file(directory.join("release"))?;
    call(
        &mut socket,
        20,
        "agents.send",
        json!({"sessionId":session,"text":"second"}),
    )
    .await?;
    let second = session_until(&mut socket, json!({"sessionId":session}), |stored| {
        kinds(stored)
            .iter()
            .filter(|kind| **kind == "sessionStarted")
            .count()
            == 2
    })
    .await?;
    let seen = second["events"]
        .as_array()
        .and_then(|events| events.last())
        .and_then(|entry| entry["seq"].as_u64())
        .context("No event sequence")?;
    drop(socket);
    let killed = std::process::Command::new("kill")
        .args(["-KILL", &status.pid.context("No daemon pid")?.to_string()])
        .status()?;
    ensure!(killed.success(), "Could not kill the daemon");
    // A dying process gives up its executable before its sockets: wait for the port too.
    let port = status.port.context("No daemon port")?;
    tokio::time::timeout(Duration::from_secs(10), async {
        while running(&installed_path) || TcpStream::connect(("127.0.0.1", port)).await.is_ok() {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .context("Waiting for the killed daemon to exit")?;
    assert!(record.exists(), "A killed daemon leaves its record behind");
    assert!(!manager.daemon_status(&id).await?.running);
    let restarted = manager.attach(request.clone(), None).await?;
    let next = restarted
        .hello
        .instance_id
        .clone()
        .context("No instance id")?;
    assert_ne!(next, instance);
    let recorded: Value = serde_json::from_slice(&fs::read(&record)?)?;
    assert_eq!(recorded["instanceId"], next.as_str());
    let mut socket = open(&restarted).await?;
    let interrupted = call(
        &mut socket,
        30,
        "agents.getSession",
        json!({"sessionId":session,"afterSeq":seen}),
    )
    .await?;
    assert_eq!(interrupted["session"]["status"], "interrupted");
    assert_eq!(kinds(&interrupted), ["error"]);
    assert_eq!(
        interrupted["events"][0]["event"]["message"],
        "The host stopped while this turn was running."
    );
    // Let the orphaned stand-in agent of the killed daemon exit.
    fs::write(directory.join("release"), "")?;
    drop(socket);

    // The periodic health check re-discovers by itself: the daemon dies while attached and
    // nothing calls attach, yet a new daemon is running and attached within one check.
    let pid = manager.daemon_status(&id).await?.pid.context("No pid")?;
    let killed = std::process::Command::new("kill")
        .args(["-KILL", &pid.to_string()])
        .status()?;
    ensure!(killed.success(), "Could not kill the daemon");
    let recovered = tokio::time::timeout(Duration::from_secs(60), async {
        loop {
            let status = manager.daemon_status(&id).await?;
            if let Some(found) = status.instance_id {
                break anyhow::Ok(found);
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    })
    .await
    .context("Waiting for the health check to restart the daemon")??;
    assert_ne!(recovered, next);
    let held = manager.attach(request.clone(), None).await?;
    assert_eq!(held.hello.instance_id.as_deref(), Some(recovered.as_str()));
    // The periodic tick also measures both round trips and publishes them. Nothing in this
    // test asks for a measurement, so one that arrives was made by the timer.
    let periodic = tokio::time::timeout(Duration::from_secs(45), async {
        loop {
            let event = events.recv().await.context("The event channel closed")?;
            if let Event::Latency(latency) = event
                && latency.hello_ms.is_some()
            {
                break anyhow::Ok(latency);
            }
        }
    })
    .await
    .context("Waiting for the periodic latency measurement")??;
    assert_eq!(periodic.connection_id, id);
    assert!(periodic.ssh_ms.is_some_and(|ms| ms < 5_000), "{periodic:?}");

    // A recorded process that cannot be confirmed to be the daemon (here: it rejects the token
    // stored beside it, which is reported as invalid pairing) is never reported stopped,
    // signalled or uninstalled over.
    let token_file = fixture.home.join(".viscosity-code/daemon/daemon.token");
    let token = fs::read(&token_file)?;
    fs::write(&token_file, "0".repeat(64))?;
    for kind in [
        manager
            .daemon_status(&id)
            .await
            .err()
            .map(|error| error.0.kind),
        manager
            .helper_status(&id)
            .await
            .err()
            .map(|error| error.0.kind),
        manager
            .daemon_stop(&id)
            .await
            .err()
            .map(|error| error.0.kind),
        manager
            .helper_uninstall(&id)
            .await
            .err()
            .map(|error| error.0.kind),
    ] {
        assert_eq!(kind.as_deref(), Some("pairing_invalid"));
    }
    assert!(running(&installed_path) && record.exists());
    assert!(Path::new(&installed_path).exists());
    fs::write(&token_file, token)?;

    // (f) Stopping is explicit and real; uninstall stops a running daemon before removing it.
    let stopped = manager.daemon_stop(&id).await?;
    assert!(!stopped.running && stopped.pid.is_none() && !stopped.forced);
    assert!(exits(&installed_path).await);
    assert!(!record.exists(), "A clean shutdown removes the record");
    manager.attach(request, None).await?;
    assert!(running(&installed_path));
    let removed = manager.helper_uninstall(&id).await?;
    assert_eq!(removed.removed.len(), 2);
    assert!(exits(&installed_path).await);
    assert!(!fixture.home.join(".viscosity-code/daemon").exists());
    manager.disconnect(&id).await?;
    Ok(())
}

/// Exercises the `systemctl --user` branch against stand-in `systemctl` and `loginctl`
/// scripts, not against systemd: it checks which commands the helper issues, how it reads
/// their answers, the unit file it installs, and that the unit's own `ExecStart` line starts
/// a daemon attach then finds.
#[tokio::test]
async fn persistent_daemon_uses_the_user_unit_when_one_exists() -> Result<()> {
    let fixture = Fixture::new().await?;
    let _stray = Stray(fixture.home.join(".viscosity-code/daemon/daemon.json"));
    let binary = fixture.dir.path().join("viscosityd");
    let stripped = std::process::Command::new("strip")
        .args(["--strip-debug", "-o"])
        .arg(&binary)
        .arg(env!("CARGO_BIN_EXE_viscosityd"))
        .status()?;
    ensure!(stripped.success(), "Could not strip the helper fixture");
    let bin = fixture.dir.path().join("bin");
    fs::create_dir(&bin)?;
    fs::write(
        bin.join("systemctl"),
        r#"#!/bin/sh
[ "$1" = --user ] || exit 1
printf '%s\n' "$*" >> "$HOME/systemctl.calls"
unit=$HOME/.config/systemd/user/viscosityd.service
case "$2" in
show-environment) exit 0 ;;
daemon-reload|disable) [ ! -e "$HOME/no.session" ] || { echo 'Failed to connect to bus' >&2; exit 1; } ;;
enable) [ ! -e "$HOME/enable.fails" ] || { echo 'Failed to enable unit: stand-in' >&2; exit 1; } ;;
cat) [ -f "$unit" ] ;;
start)
    # A unit that systemd accepts and that then does not come up.
    [ ! -e "$HOME/start.fails" ] || exit 0
    # As systemd would: the unit's own ExecStart with %h expanded, no shell profile.
    line=$(sed -n 's/^ExecStart=//p' "$unit" | sed "s|%h|$HOME|g")
    sh -c "exec $line" </dev/null >/dev/null 2>&1 &
    echo $! > "$HOME/unit.pid" ;;
status) echo 'viscosityd.service: stand-in status, start-limit-hit'; exit 3 ;;
show) cat "$HOME/unit.pid" 2>/dev/null || echo 0 ;;
stop) kill -TERM "$(cat "$HOME/unit.pid")" && rm "$HOME/unit.pid" ;;
*) exit 1 ;;
esac
"#,
    )?;
    fs::set_permissions(bin.join("systemctl"), fs::Permissions::from_mode(0o755))?;
    fs::write(
        bin.join("loginctl"),
        "#!/bin/sh\nif [ -e \"$HOME/linger\" ]; then echo yes; else echo no; fi\n",
    )?;
    fs::set_permissions(bin.join("loginctl"), fs::Permissions::from_mode(0o755))?;
    // What a login shell adds to the PATH is not in the environment a unit is started with.
    fs::write(
        fixture.home.join(".profile"),
        "PATH=\"$HOME/tools/bin:$PATH\"\nexport PATH\n",
    )?;
    let known = KnownKeys::new(&fixture.data, Some(&fixture.home));
    let mut profile = fixture.profile("unit");
    profile.options.helper_mode = Some(HelperMode::Persistent);
    let unknown = Transport::connect(
        &known,
        &ConnectPlan::new(profile.clone(), None, request("unit")),
    )
    .await
    .err()
    .context("Host key should be unknown")?;
    let mut credentials = request("unit");
    credentials.accept_host_key = Some(AcceptHostKey {
        fingerprint_sha256: unknown
            .0
            .extra
            .fingerprint_sha256
            .context("No host fingerprint")?,
        remember: true,
    });
    let manager = Manager::new(
        known,
        Configuration {
            binaries: [("linux-x86_64".into(), binary)].into(),
            // One the shipped unit does not name, and one it does.
            origins: vec!["http://localhost:1420".into(), "tauri://localhost".into()],
        },
        env!("CARGO_PKG_VERSION").into(),
        |_| {},
    );
    let id = manager
        .connect(ConnectPlan::new(profile, None, credentials))
        .await?
        .connection_id;
    // Without lingering a user unit would be stopped with the last session: no unit is
    // installed, and the result says why.
    let unit = fixture.home.join(".config/systemd/user/viscosityd.service");
    let detached = manager.helper_install(&id).await?;
    assert_eq!(detached.service, Some(DaemonManager::Detached));
    let why = detached.service_note.context("No fallback reason")?;
    // No unit and no daemon: nothing to stop or disable is suggested.
    assert!(
        why.contains(&format!("loginctl enable-linger {}", fixture.username))
            && !why.contains("systemctl --user disable")
            && !why.contains("Stop Remote Service"),
        "{why}"
    );
    assert!(!unit.exists());
    fs::write(fixture.home.join("linger"), "")?;
    // Enabling fails where no unit was: none is left for attach to start, nor a stray file.
    let fails = fixture.home.join("enable.fails");
    fs::write(&fails, "")?;
    let failed = manager.helper_install(&id).await?;
    assert_eq!(failed.service, Some(DaemonManager::Detached));
    let why = failed
        .service_note
        .context("No reason for the failed enable")?;
    assert!(
        why.contains("`systemctl --user enable` failed: Failed to enable unit: stand-in"),
        "{why}"
    );
    assert!(!unit.exists());
    let units = || -> Result<Vec<String>> {
        let mut names = Vec::new();
        for entry in fs::read_dir(fixture.home.join(".config/systemd/user"))? {
            names.push(entry?.file_name().to_string_lossy().into_owned());
        }
        Ok(names)
    };
    assert!(units()?.is_empty(), "{:?}", units()?);
    fs::remove_file(&fails)?;
    let installed = manager.helper_install(&id).await?;
    assert_eq!(
        (installed.service, installed.service_note),
        (Some(DaemonManager::Systemd), None)
    );
    let installed_path = installed.status.path;
    let text = fs::read_to_string(&unit)?;
    assert!(
        text.contains(
            "\nExecStart=%h/.viscosity-code/bin/viscosityd --port 0 --data-dir %h/.viscosity-code/daemon --allow-origin tauri://localhost --allow-origin http://tauri.localhost --allow-origin https://tauri.localhost --allow-origin http://localhost:1420\n"
        ),
        "{text}"
    );
    // One process killed for memory must not take the daemon and every other turn with it.
    assert!(text.contains("\nOOMPolicy=continue\n"), "{text}");
    assert_eq!(
        fs::canonicalize(fixture.home.join(".viscosity-code/bin/viscosityd"))?,
        fs::canonicalize(&installed_path)?
    );
    let calls = fs::read_to_string(fixture.home.join("systemctl.calls"))?;
    assert!(calls.contains("--user daemon-reload\n--user enable viscosityd.service"));
    assert!(!calls.contains("--user start"), "installing starts nothing");

    // Enabling fails over a unit that is there (one setup.sh installed, say): that unit is
    // put back as it was and is still what attach starts.
    let kept = format!("{text}# kept\n");
    fs::write(&unit, &kept)?;
    fs::write(&fails, "")?;
    let failed = manager.helper_install(&id).await?;
    assert_eq!(failed.service, Some(DaemonManager::Systemd));
    assert!(
        failed
            .service_note
            .is_some_and(|note| note.contains("`systemctl --user enable` failed"))
    );
    assert_eq!(fs::read_to_string(&unit)?, kept);
    assert_eq!(units()?, ["viscosityd.service"]);
    fs::remove_file(&fails)?;

    // Lingering is turned off again. The unit that is installed is left as it is, and it is
    // not what starts the daemon: systemd would stop it when the last session ends.
    fs::remove_file(fixture.home.join("linger"))?;
    let unused = manager.helper_install(&id).await?;
    assert_eq!(unused.service, Some(DaemonManager::Detached));
    assert!(
        unused
            .service_note
            .is_some_and(|note| note.contains("loginctl enable-linger"))
    );
    assert_eq!(fs::read_to_string(&unit)?, kept);
    let attach = || ServerAttach {
        connection_id: id.clone(),
        directory: None,
    };
    let start_log = fixture.home.join(".viscosity-code/daemon/daemon.start.log");
    manager.attach(attach(), None).await?;
    let status = manager.daemon_status(&id).await?;
    assert_eq!(status.managed_by, Some(DaemonManager::Detached));
    assert_eq!(status.service_note, None);
    assert!(start_log.exists(), "not the detached start");
    assert!(
        !fs::read_to_string(fixture.home.join("systemctl.calls"))?.contains("--user start"),
        "a unit without lingering was started"
    );
    assert!(!manager.daemon_stop(&id).await?.running);

    // The unit already runs the daemon without lingering (systemd started it at login, or
    // setup.sh did): it is not replaced, and its status says what systemd will do to it.
    let at_login = std::process::Command::new(bin.join("systemctl"))
        .args(["--user", "start", "viscosityd.service"])
        .env("HOME", &fixture.home)
        .status()?;
    ensure!(at_login.success(), "the stand-in unit did not start");
    let mut status = None;
    for _ in 0..100 {
        // Not an answer yet while the daemon is still starting.
        if let Ok(found) = manager.daemon_status(&id).await
            && found.running
        {
            status = Some(found);
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let status = status.context("The unit's daemon did not come up")?;
    assert_eq!(status.managed_by, Some(DaemonManager::Systemd));
    let note = status.service_note.context("No note without lingering")?;
    // The unit runs the daemon: what the user can do without an administrator is said too.
    assert!(
        note.contains("when the last session of")
            && note.contains(&format!("loginctl enable-linger {}", fixture.username))
            && note.contains("Stop Remote Service")
            && note.contains("systemctl --user disable viscosityd.service"),
        "{note}"
    );
    manager.attach(attach(), None).await?;
    assert_eq!(manager.daemon_status(&id).await?.pid, status.pid);
    fs::write(fixture.home.join("linger"), "")?;
    let status = manager.daemon_status(&id).await?;
    assert_eq!(
        (status.managed_by, status.service_note),
        (Some(DaemonManager::Systemd), None)
    );
    assert!(!manager.daemon_stop(&id).await?.running);

    // A unit that does not come up: the cause shown is what systemd says about the unit,
    // not the log an earlier detached start left behind.
    fs::write(&start_log, "Another viscosityd is already running")?;
    fs::write(fixture.home.join("start.fails"), "")?;
    let down = manager
        .attach(attach(), None)
        .await
        .err()
        .context("Attached to a unit that did not start")?;
    assert_eq!(down.0.kind, "helper_not_running");
    assert!(
        down.0.detail.contains("stand-in status, start-limit-hit")
            && down
                .0
                .detail
                .contains("journalctl --user -u viscosityd.service")
            && !down.0.detail.contains("Another viscosityd"),
        "{}",
        down.0.detail
    );
    fs::remove_file(fixture.home.join("start.fails"))?;
    fs::remove_file(&start_log)?;

    let starts = |calls: &str| calls.matches("--user start viscosityd.service").count();
    let before = starts(&fs::read_to_string(fixture.home.join("systemctl.calls"))?);
    let remote = manager.attach(attach(), None).await?;
    let status = manager.daemon_status(&id).await?;
    // Still the unit's main process: adopting the recorded PATH kept its PID.
    assert_eq!(status.managed_by, Some(DaemonManager::Systemd));
    assert_eq!(status.instance_id, remote.hello.instance_id);
    let home = fixture.home.to_string_lossy().into_owned();
    let pid = status.pid.context("No pid")?;
    // Started by the unit's line, through the link, with the origin the installer appended.
    assert!(
        String::from_utf8_lossy(&fs::read(format!("/proc/{pid}/cmdline"))?)
            .replace('\0', " ")
            .contains("--allow-origin http://localhost:1420"),
    );
    let environment = fs::read(format!("/proc/{pid}/environ"))?;
    let path = environment
        .split(|byte| *byte == 0)
        .find_map(|variable| variable.strip_prefix(b"PATH="))
        .map(|path| String::from_utf8_lossy(path).into_owned())
        .context("The daemon has no PATH")?;
    let searched = path.split(':').collect::<Vec<_>>();
    assert!(
        searched.contains(&format!("{home}/tools/bin").as_str()),
        "{path}"
    );
    assert!(
        searched.contains(&format!("{home}/.local/bin").as_str()),
        "{path}"
    );
    assert_eq!(
        manager.tools(&id).await?.search_path,
        searched,
        "the probe and the unit's daemon search the same directories"
    );
    // The unit started it, not the detached start, which leaves its own start log.
    assert!(!start_log.exists());
    assert!(!manager.daemon_stop(&id).await?.running);
    assert!(exits(&installed_path).await);
    let calls = fs::read_to_string(fixture.home.join("systemctl.calls"))?;
    assert_eq!(starts(&calls), before + 1);
    assert!(calls.contains("--user stop viscosityd.service"));
    // Uninstalling takes the unit with it, so nothing is left enabled without its program;
    // also when no user session answers that could disable it first.
    fs::write(fixture.home.join("no.session"), "")?;
    let removed = manager.helper_uninstall(&id).await?.removed;
    assert!(
        removed.contains(&unit.to_string_lossy().into_owned()),
        "{removed:?}"
    );
    assert!(!unit.exists());
    assert!(
        fs::read_to_string(fixture.home.join("systemctl.calls"))?
            .contains("--user disable viscosityd.service")
    );
    manager.disconnect(&id).await?;
    Ok(())
}

/// A daemon the app did not just start, on a server whose sshd forbids forwarding (the rule
/// was added while it ran, or a unit started it at boot): it cannot be asked through its
/// port, and is still reported, stopped and uninstalled. A record whose pid belongs to
/// something else is not acted on, and a record of a dead process counts as stopped.
#[tokio::test]
async fn daemon_behind_forbidden_forwarding_is_still_reported_stopped_and_uninstalled() -> Result<()>
{
    let mut fixture = Fixture::new().await?;
    let data = fixture.home.join(".viscosity-code/daemon");
    let _stray = Stray(data.join("daemon.json"));
    let mut profile = fixture.profile("locked-down");
    profile.options.helper_mode = Some(HelperMode::Persistent);
    let version = env!("CARGO_PKG_VERSION");
    let (manager, id, _events) = connected(&fixture, profile.clone(), version).await?;
    let remote = manager
        .attach(
            ServerAttach {
                connection_id: id.clone(),
                directory: None,
            },
            None,
        )
        .await?;
    let before = manager.daemon_status(&id).await?;
    let pid = before.pid.context("No pid")?;
    manager.disconnect(&id).await?;

    fixture.sshd_options = "AllowTcpForwarding no\n".into();
    fixture.start(false).await?;
    // Connecting installs the helper again, which replaces the file the daemon runs from.
    let (manager, id, _events) = connected(&fixture, profile, version).await?;
    // A process that ended but was not collected yet is not alive.
    let alive = |pid: u32| {
        fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|stat| {
            !stat
                .rsplit(')')
                .next()
                .is_some_and(|state| state.trim_start().starts_with('Z'))
        })
    };
    assert!(alive(pid));
    let status = manager.daemon_status(&id).await?;
    assert!(status.running);
    assert_eq!(status.pid, Some(pid));
    assert_eq!(status.port, before.port);
    assert_eq!(status.instance_id, remote.hello.instance_id);
    assert_eq!(status.managed_by, Some(DaemonManager::Detached));
    // Read from the daemon's answer, which this server does not let through.
    assert_eq!(status.host_version, None);
    assert!(manager.helper_status(&id).await?.running);
    let refused = manager
        .attach(
            ServerAttach {
                connection_id: id.clone(),
                directory: None,
            },
            None,
        )
        .await
        .err()
        .context("Attached without forwarding")?;
    assert_eq!(refused.0.kind, "forwarding_prohibited");

    // The record names a process that is not the daemon: nothing is signalled.
    let record = fs::read(data.join("daemon.json"))?;
    let mut bystander = std::process::Command::new("sleep").arg("300").spawn()?;
    let mut forged: Value = serde_json::from_slice(&record)?;
    forged["pid"] = json!(bystander.id());
    fs::write(data.join("daemon.json"), forged.to_string())?;
    for unknown in [
        manager.daemon_status(&id).await.err(),
        manager.daemon_stop(&id).await.err(),
        manager.helper_uninstall(&id).await.err(),
    ] {
        let unknown = unknown.context("An unidentified process was treated as the daemon")?;
        assert_eq!(unknown.0.kind, "helper_unresponsive", "{unknown}");
    }
    assert!(
        bystander.try_wait()?.is_none(),
        "the bystander was signalled"
    );
    bystander.kill()?;
    bystander.wait()?;
    // Its pid is now nobody's: the record is stale and the daemon counts as stopped.
    assert!(!manager.daemon_status(&id).await?.running);
    assert!(alive(pid), "the daemon was stopped");

    fs::write(data.join("daemon.json"), record)?;
    let stopped = manager.daemon_stop(&id).await?;
    assert!(!stopped.running && !stopped.forced);
    // Removing the record is the last thing a daemon does before it exits.
    for _ in 0..100 {
        if !alive(pid) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(!alive(pid));
    assert!(!data.join("daemon.json").exists());
    let removed = manager.helper_uninstall(&id).await?.removed;
    assert_eq!(removed.len(), 2, "{removed:?}");
    assert!(!data.exists());
    manager.disconnect(&id).await?;
    Ok(())
}

#[tokio::test]
async fn second_daemon_on_one_data_directory_refuses_and_stale_record_is_replaced() -> Result<()> {
    use tokio::io::{AsyncBufReadExt, BufReader};
    let data = tempfile::tempdir()?;
    let record = data.path().join("daemon.json");
    // Left by a daemon that died: no such process holds the lock.
    fs::write(
        &record,
        r#"{"port":1,"pid":4194304,"protocolVersion":1,"instanceId":"gone"}"#,
    )?;
    let token = format!("{}\n", "t".repeat(64));
    let daemon = |stdin: bool| {
        let mut command = tokio::process::Command::new(env!("CARGO_BIN_EXE_viscosityd"));
        command
            .arg("--data-dir")
            .arg(data.path())
            .arg("--insecure-memory-secrets")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true);
        if stdin {
            command.arg("--token-stdin");
        }
        command.spawn()
    };
    let mut first = daemon(false)?;
    let mut lines = BufReader::new(first.stdout.take().context("No stdout")?).lines();
    let listening: Value = serde_json::from_str(
        &tokio::time::timeout(Duration::from_secs(10), lines.next_line())
            .await??
            .context("The daemon stopped")?,
    )?;
    let recorded: Value = serde_json::from_slice(&fs::read(&record)?)?;
    assert_eq!(recorded["pid"], first.id().context("No pid")?);
    assert_eq!(recorded["port"], listening["port"]);
    assert_eq!(recorded["protocolVersion"], PROTOCOL_VERSION);
    assert!(
        recorded["instanceId"]
            .as_str()
            .is_some_and(|id| id != "gone")
    );
    assert_eq!(fs::metadata(&record)?.permissions().mode() & 0o777, 0o600);
    for stdin in [false, true] {
        let refused =
            tokio::time::timeout(Duration::from_secs(10), daemon(stdin)?.wait_with_output())
                .await??;
        assert!(!refused.status.success());
        let stderr = String::from_utf8_lossy(&refused.stderr);
        assert!(
            stderr.contains("Another viscosityd is already running on data directory")
                && stderr.contains(&format!("(PID {}, persistent mode)", recorded["pid"])),
            "{stderr}"
        );
    }
    // The refused daemons left the running one's record alone.
    assert_eq!(
        serde_json::from_slice::<Value>(&fs::read(&record)?)?,
        recorded
    );
    // Losing the session that started it does not end the daemon; a clean stop removes the record.
    let signal = |name: &str, pid: u32| {
        std::process::Command::new("kill")
            .args([name, &pid.to_string()])
            .status()
    };
    let pid = first.id().context("No pid")?;
    ensure!(
        signal("-HUP", pid)?.success(),
        "Could not signal the daemon"
    );
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(first.try_wait()?.is_none(), "SIGHUP ended the daemon");
    ensure!(
        signal("-TERM", pid)?.success(),
        "Could not signal the daemon"
    );
    tokio::time::timeout(Duration::from_secs(10), first.wait()).await??;
    assert!(!record.exists());

    // A session daemon whose stdin never closes (its SSH connection is half-open) gives way
    // to the next session daemon, and a session daemon is never recorded as persistent.
    use tokio::io::AsyncWriteExt;
    let session = || {
        let token = token.clone();
        let spawned = daemon(true);
        async move {
            let mut child = spawned?;
            let mut stdin = child.stdin.take().context("No stdin")?;
            stdin.write_all(token.as_bytes()).await?;
            let mut lines = BufReader::new(child.stdout.take().context("No stdout")?).lines();
            let line = tokio::time::timeout(Duration::from_secs(15), lines.next_line())
                .await??
                .context("The session daemon stopped")?;
            ensure!(line.contains("listening"), "{line}");
            anyhow::Ok((child, stdin))
        }
    };
    let (mut stale, _stale_stdin) = session().await?;
    let (current, _stdin) = session().await?;
    tokio::time::timeout(Duration::from_secs(5), stale.wait())
        .await
        .context("The replaced session daemon is still running")??;
    assert!(!record.exists());
    let refused =
        tokio::time::timeout(Duration::from_secs(10), daemon(false)?.wait_with_output()).await??;
    let stderr = String::from_utf8_lossy(&refused.stderr);
    assert!(
        !refused.status.success()
            && stderr.contains(&format!(
                "(PID {}, session mode)",
                current.id().context("No pid")?
            )),
        "{stderr}"
    );
    Ok(())
}

/// Connects a manager of `version` to the fixture with the stripped helper build on offer.
async fn connected(
    fixture: &Fixture,
    profile: ServerProfile,
    version: &str,
) -> Result<(
    std::sync::Arc<Manager>,
    String,
    mpsc::UnboundedReceiver<Event>,
)> {
    let binary = fixture.dir.path().join("viscosityd");
    if !binary.exists() {
        let stripped = std::process::Command::new("strip")
            .args(["--strip-debug", "-o"])
            .arg(&binary)
            .arg(env!("CARGO_BIN_EXE_viscosityd"))
            .status()?;
        ensure!(stripped.success(), "Could not strip the helper fixture");
    }
    let known = KnownKeys::new(&fixture.data, Some(&fixture.home));
    let mut credentials = request(&profile.id);
    // The first connection to the fixture accepts the fingerprint it is shown.
    if let Err(unknown) = Transport::connect(
        &known,
        &ConnectPlan::new(profile.clone(), None, request(&profile.id)),
    )
    .await
    {
        credentials.accept_host_key = Some(AcceptHostKey {
            fingerprint_sha256: unknown
                .0
                .extra
                .fingerprint_sha256
                .context("No host fingerprint")?,
            remember: true,
        });
    }
    let (send, events) = mpsc::unbounded_channel();
    let manager = Manager::new(
        known,
        Configuration {
            binaries: [("linux-x86_64".into(), binary)].into(),
            origins: vec![],
        },
        version.into(),
        move |event| {
            let _ = send.send(event);
        },
    );
    let id = manager
        .connect(ConnectPlan::new(profile, None, credentials))
        .await?
        .connection_id;
    manager.helper_install(&id).await?;
    Ok((manager, id, events))
}

/// The server keeps a vanished client's connection open (no keepalive answer reaches it, as
/// behind NAT or after an address change), so the session helper's stdin never closes.
#[tokio::test]
async fn session_helper_is_reattached_while_the_server_still_holds_the_old_connection() -> Result<()>
{
    let fixture = Fixture::new().await?;
    let mut profile = fixture.profile("half-open");
    profile.options.auto_reconnect = true;
    profile.options.helper_mode = Some(HelperMode::Session);
    let (manager, id, mut events) = connected(&fixture, profile, env!("CARGO_PKG_VERSION")).await?;
    let request = ServerAttach {
        connection_id: id.clone(),
        directory: None,
    };
    let first = manager.attach(request.clone(), None).await?;
    let lock = fixture.home.join(".viscosity-code/daemon/daemon.lock");
    let holder = || -> Result<u64> {
        let record: Value = serde_json::from_slice(&fs::read(&lock)?)?;
        ensure!(record["session"] == true, "Not a session daemon: {record}");
        record["pid"].as_u64().context("No pid in the lock record")
    };
    let stale = holder()?;
    assert!(Path::new(&format!("/proc/{stale}")).exists());

    fixture.freeze();
    state(&mut events, "reconnecting").await?;
    // The reconnect re-attaches by itself: connected again with nothing to report.
    let restored = tokio::time::timeout(Duration::from_secs(40), async {
        loop {
            if let Some(Event::State(state)) = events.recv().await
                && state.state == "connected"
            {
                break state;
            }
        }
    })
    .await
    .context("Waiting for the connection to come back")?;
    assert!(
        restored.diagnostic.is_none(),
        "{:?}",
        restored.diagnostic.map(|diagnostic| diagnostic.detail)
    );
    let second = manager.attach(request, None).await?;
    assert_ne!(second.token.expose(), first.token.expose());
    assert_ne!(second.hello.instance_id, first.hello.instance_id);
    let current = holder()?;
    assert_ne!(current, stale);
    let gone = fs::read_to_string(format!("/proc/{stale}/stat"))
        .map(|stat| stat.contains(") Z "))
        .unwrap_or(true);
    assert!(gone, "The stale session daemon is still running");
    manager.disconnect(&id).await?;
    Ok(())
}

#[tokio::test]
async fn daemon_started_by_another_version_is_reported_and_replaced_only_after_a_stop() -> Result<()>
{
    let fixture = Fixture::new().await?;
    let _stray = Stray(fixture.home.join(".viscosity-code/daemon/daemon.json"));
    let mut profile = fixture.profile("upgrade");
    profile.options.helper_mode = Some(HelperMode::Persistent);
    let attach = |id: &str| ServerAttach {
        connection_id: id.into(),
        directory: None,
    };
    let version = env!("CARGO_PKG_VERSION");
    let (old, old_id, _) = connected(&fixture, profile.clone(), version).await?;
    let started = old.attach(attach(&old_id), None).await?;
    old.disconnect(&old_id).await?;

    // The same build installed under another version stands in for an upgraded desktop.
    let (new, id, _) = connected(&fixture, profile, "0.0.0-other").await?;
    let status = new.helper_status(&id).await?;
    assert_eq!(status.compatible, Some(true));
    assert!(status.running);
    let outdated = new
        .attach(attach(&id), None)
        .await
        .err()
        .context("Attached to a daemon of another version")?;
    assert_eq!(outdated.0.kind, "helper_outdated");
    assert!(
        outdated.0.detail.contains(version) && outdated.0.detail.contains("0.0.0-other"),
        "{}",
        outdated.0.detail
    );
    // It is reported, not replaced: the daemon and its work are untouched.
    let running = new.daemon_status(&id).await?;
    assert_eq!(running.instance_id, started.hello.instance_id);
    assert_eq!(running.host_version.as_deref(), Some(version));

    assert!(!new.daemon_stop(&id).await?.running);
    let restarted = new.attach(attach(&id), None).await?;
    assert_ne!(restarted.hello.instance_id, started.hello.instance_id);
    let pid = new.daemon_status(&id).await?.pid.context("No pid")?;
    assert_eq!(
        fs::read_link(format!("/proc/{pid}/exe"))?,
        Path::new(&status.path)
    );
    new.helper_uninstall(&id).await?;
    new.disconnect(&id).await?;
    Ok(())
}

/// The daemon is started with the PATH the tool probe searches, keeps its own log, answers for
/// its processes through the tunnel, and a record that no longer matches it is reported as
/// invalid pairing instead of being signalled or replaced.
#[tokio::test]
async fn persistent_daemon_path_log_processes_and_pairing_causes() -> Result<()> {
    let fixture = Fixture::new().await?;
    let data = fixture.home.join(".viscosity-code/daemon");
    let _stray = Stray(data.join("daemon.json"));
    let home = fixture.home.to_string_lossy().into_owned();
    fs::create_dir_all(fixture.home.join("tools/bin"))?;
    fs::write(
        fixture.home.join(".profile"),
        "PATH=\"$HOME/tools/bin:$PATH\"\nexport PATH\n",
    )?;
    // A stand-in for a vendor CLI that is installed but signed out, first on the PATH so a
    // real one on this machine is not asked instead.
    let codex = fixture.dir.path().join("bin/codex");
    fs::create_dir_all(fixture.dir.path().join("bin"))?;
    fs::write(
        &codex,
        "#!/bin/sh\ncase \"$1\" in --version) echo 'codex-cli 9.9.9-standin' ;; login) echo 'Not logged in'; exit 1 ;; esac\n",
    )?;
    fs::set_permissions(&codex, fs::Permissions::from_mode(0o755))?;
    let mut profile = fixture.profile("facts");
    profile.options.helper_mode = Some(HelperMode::Persistent);
    let (manager, id, _events) = connected(&fixture, profile, env!("CARGO_PKG_VERSION")).await?;
    // Without a remote service there is nobody to ask about sign-in: found, nothing more.
    let before = manager.tools(&id).await?;
    let found = before
        .tools
        .iter()
        .find(|tool| tool.name == "codex")
        .context("codex was not probed")?;
    assert_eq!(found.path.as_deref(), codex.to_str());
    assert_eq!(found.version.as_deref(), Some("codex-cli 9.9.9-standin"));
    assert!(found.diagnostic.is_none(), "{found:?}");
    let attach = |directory: Option<String>| ServerAttach {
        connection_id: id.clone(),
        directory,
    };
    let kind = |result: vc_ssh::Result<ServerAttached>| {
        result
            .err()
            .map(|error| (error.0.kind.clone(), error.0.detail.clone()))
            .context("attach succeeded")
    };

    let (cause, detail) = kind(
        manager
            .attach(attach(Some(format!("{home}/missing"))), None)
            .await,
    )?;
    assert_eq!(cause, "workdir_invalid");
    assert!(detail.ends_with("/missing does not exist"), "{detail}");
    // Refused before anything was started.
    assert!(!manager.daemon_status(&id).await?.running);

    let remote = manager.attach(attach(None), None).await?;
    let pid = manager.daemon_status(&id).await?.pid.context("No pid")?;
    let environment = fs::read(format!("/proc/{pid}/environ"))?;
    let path = environment
        .split(|byte| *byte == 0)
        .find_map(|variable| variable.strip_prefix(b"PATH="))
        .map(|path| String::from_utf8_lossy(path).into_owned())
        .context("The daemon has no PATH")?;
    let searched = path.split(':').collect::<Vec<_>>();
    // From the login shell's profile, and a per-user install directory no profile names.
    assert!(
        searched.contains(&format!("{home}/tools/bin").as_str()),
        "{path}"
    );
    assert!(
        searched.contains(&format!("{home}/.local/bin").as_str()),
        "{path}"
    );
    let tools = manager.tools(&id).await?;
    assert_eq!(
        tools.search_path, searched,
        "the probe and the daemon search the same directories"
    );
    // The attached service found the same program and says it is signed out.
    let signed_out = tools
        .tools
        .iter()
        .find(|tool| tool.name == "codex")
        .and_then(|tool| tool.diagnostic.as_ref())
        .context("the signed-out CLI has no diagnostic")?;
    assert_eq!(signed_out.kind, "agent_signed_out");
    assert_eq!(signed_out.summary, "Agent CLI is signed out");
    assert!(!signed_out.suggestion.is_empty());

    let log = manager.daemon_log(&id).await?;
    assert_eq!(log.path, data.join("daemon.log").to_string_lossy());
    assert!(
        log.text.contains("viscosityd listening on loopback"),
        "{}",
        log.text
    );
    assert_eq!(
        fs::metadata(data.join("daemon.log"))?.permissions().mode() & 0o777,
        0o600
    );
    let latency = manager.latency(&id).await?;
    assert!(
        latency.ssh_ms.is_some() && latency.hello_ms.is_some(),
        "{latency:?}"
    );

    manager
        .daemon_call(&id, "workspace.open", json!({ "path": remote.directory }))
        .await
        .map_err(|error| anyhow::anyhow!(error.message))?;
    let spawned = manager
        .daemon_call(
            &id,
            "pty.spawn",
            json!({"cwd":remote.directory,"program":"/bin/sh","cols":80,"rows":24}),
        )
        .await
        .map_err(|error| anyhow::anyhow!(error.message))?;
    let processes = || async {
        manager
            .daemon_call(&id, "host.processes", json!({}))
            .await
            .map_err(|error| anyhow::anyhow!(error.message))
    };
    let owned = processes().await?;
    assert_eq!(owned.as_array().map(Vec::len), Some(1), "{owned}");
    assert_eq!(owned[0]["kind"], "terminal");
    assert_eq!(owned[0]["pid"], spawned["pid"]);
    assert_eq!(owned[0]["owner"], spawned["ptyId"]);
    assert!(owned[0]["rssKib"].as_u64().is_some_and(|rss| rss > 0));
    // The daemon's refusal arrives with its code: this test process is not the daemon's child.
    let refused = manager
        .daemon_call(
            &id,
            "host.processStop",
            json!({ "pid": std::process::id() }),
        )
        .await
        .unwrap_err();
    assert_eq!(refused.code, ErrorCode::PermissionDenied);
    manager
        .daemon_call(&id, "host.processStop", json!({ "pid": spawned["pid"] }))
        .await
        .map_err(|error| anyhow::anyhow!(error.message))?;
    tokio::time::timeout(Duration::from_secs(10), async {
        while processes().await? != json!([]) {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        anyhow::Ok(())
    })
    .await??;

    // The token beside the record is no longer the daemon's.
    manager.detach(&id).await?;
    let token = fs::read(data.join("daemon.token"))?;
    fs::write(data.join("daemon.token"), "0".repeat(64))?;
    let (cause, detail) = kind(manager.attach(attach(None), None).await)?;
    assert_eq!(cause, "pairing_invalid");
    assert!(detail.contains("rejected the token"), "{detail}");
    let status = manager.daemon_status(&id).await.err().context("status")?;
    assert_eq!(status.0.kind, "pairing_invalid");
    fs::write(data.join("daemon.token"), &token)?;
    // The record names another instance than the daemon that answers.
    let record = fs::read(data.join("daemon.json"))?;
    let mut other: Value = serde_json::from_slice(&record)?;
    other["instanceId"] = json!("another-instance");
    fs::write(data.join("daemon.json"), other.to_string())?;
    let (cause, detail) = kind(manager.attach(attach(None), None).await)?;
    assert_eq!(cause, "pairing_invalid");
    assert!(detail.contains("another-instance"), "{detail}");
    // Reported only: the daemon was neither signalled nor replaced.
    assert!(Path::new(&format!("/proc/{pid}")).exists());
    fs::write(data.join("daemon.json"), &record)?;
    assert_eq!(manager.daemon_status(&id).await?.pid, Some(pid));

    manager.helper_uninstall(&id).await?;
    let (cause, _) = kind(manager.attach(attach(None), None).await)?;
    assert_eq!(cause, "helper_not_installed");
    manager.disconnect(&id).await?;
    Ok(())
}

/// Opening a remote workspace needs a forwarded connection to the daemon's loopback port. A
/// server that forbids forwarding is named as the cause in both helper modes, before a daemon
/// is started that nothing could then reach, stop or uninstall.
#[tokio::test]
async fn attach_to_a_server_that_forbids_forwarding_names_port_forwarding() -> Result<()> {
    for mode in [HelperMode::Session, HelperMode::Persistent] {
        let mut fixture = Fixture::new().await?;
        fixture.sshd_options = "AllowTcpForwarding no\n".into();
        fixture.start(false).await?;
        let data = fixture.home.join(".viscosity-code/daemon");
        // Only reached when a daemon was started after all, which the assertions below report.
        let _stray = Stray(data.join("daemon.json"));
        let mut profile = fixture.profile("no-forwarding");
        profile.options.helper_mode = Some(mode);
        let (manager, id, _events) =
            connected(&fixture, profile, env!("CARGO_PKG_VERSION")).await?;
        let installed = manager.helper_status(&id).await?.path;
        let refused = manager
            .attach(
                ServerAttach {
                    connection_id: id.clone(),
                    directory: None,
                },
                None,
            )
            .await
            .err()
            .with_context(|| format!("{mode:?} attach succeeded without forwarding"))?;
        assert_eq!(
            refused.0.kind, "forwarding_prohibited",
            "{mode:?}: {refused}"
        );
        assert!(refused.0.suggestion.contains("AllowTcpForwarding"));
        assert!(
            refused.0.detail.contains("was not started"),
            "{}",
            refused.0.detail
        );
        // Nothing was started: no record, no lock holder, no process of the installed helper.
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert!(!data.join("daemon.json").exists(), "{mode:?}");
        assert!(!data.join("daemon.lock").exists(), "{mode:?}");
        assert!(!running(&installed), "{mode:?}: a daemon was started");
        // So the server can still be managed: status answers and the helper can be removed.
        assert!(!manager.daemon_status(&id).await?.running);
        assert!(!manager.daemon_stop(&id).await?.running);
        let removed = manager.helper_uninstall(&id).await?.removed;
        assert!(
            removed.iter().any(|path| path.ends_with("/bin")),
            "{removed:?}"
        );
        manager.disconnect(&id).await?;
    }
    Ok(())
}

/// A login profile that leaves a job running (a service started with `&`) does not hold up or
/// fail the daemon start in either mode, and the daemon still gets the profile's PATH.
#[tokio::test]
async fn attach_is_not_held_by_what_the_login_profile_leaves_running() -> Result<()> {
    for mode in [HelperMode::Session, HelperMode::Persistent] {
        let fixture = Fixture::new().await?;
        let data = fixture.home.join(".viscosity-code/daemon");
        let _stray = Stray(data.join("daemon.json"));
        let home = fixture.home.to_string_lossy().into_owned();
        fs::create_dir_all(fixture.home.join("tools/bin"))?;
        let background = Background::profile(&fixture.home, false)?;
        let mut profile = fixture.profile("background");
        profile.options.helper_mode = Some(mode);
        let (manager, id, _events) =
            connected(&fixture, profile, env!("CARGO_PKG_VERSION")).await?;
        let start = std::time::Instant::now();
        let remote = manager
            .attach(
                ServerAttach {
                    connection_id: id.clone(),
                    directory: None,
                },
                None,
            )
            .await
            .with_context(|| format!("{mode:?} attach with a job left running by the profile"))?;
        eprintln!("{mode:?} attach took {:?}", start.elapsed());
        assert!(remote.hello.instance_id.is_some());
        // The login shell ran the profile and its job is still running.
        assert_eq!(background.running().len(), 1, "{mode:?}");
        let holder: Value = serde_json::from_slice(&fs::read(data.join("daemon.lock"))?)?;
        let pid = holder["pid"]
            .as_u64()
            .context("No pid in the lock record")?;
        assert_eq!(holder["session"], mode == HelperMode::Session);
        let environment = fs::read(format!("/proc/{pid}/environ"))?;
        let path = environment
            .split(|byte| *byte == 0)
            .find_map(|variable| variable.strip_prefix(b"PATH="))
            .map(|path| String::from_utf8_lossy(path).into_owned())
            .context("The daemon has no PATH")?;
        assert!(
            path.split(':')
                .any(|dir| dir == format!("{home}/tools/bin")),
            "{mode:?}: {path}"
        );
        // The tool probe goes through the same script.
        let tools = manager.tools(&id).await?;
        assert_eq!(tools.search_path, path.split(':').collect::<Vec<_>>());
        if mode == HelperMode::Persistent {
            assert!(!manager.daemon_stop(&id).await?.running);
        }
        manager.disconnect(&id).await?;
    }
    Ok(())
}

/// A password profile through the host's own RPC surface, against the private sshd with
/// password authentication: the password reaches sshd, and afterwards it is in nothing the
/// host keeps (its database, its log, the profile it returns).
#[tokio::test]
async fn ssh_password_is_used_for_the_connection_and_is_neither_stored_nor_logged() -> Result<()> {
    use tokio::io::{AsyncBufReadExt, BufReader};
    let mut fixture = Fixture::new().await?;
    // New on every run: while this test runs, the fixture sshd lets this account in with it.
    let password = format!("fixture {}", hex::encode(rand::random::<[u8; 16]>()));
    let (password, wrong) = (password.as_str(), "not the fixture pass-word");
    if !fixture.password_login(password)? {
        eprintln!(
            "SKIPPED ssh_password_is_used_for_the_connection: needs root, unshare and openssl to give the private sshd its own accounts file"
        );
        return Ok(());
    }
    fixture.start(false).await?;
    let data = tempfile::tempdir()?;
    let mut daemon = tokio::process::Command::new(env!("CARGO_BIN_EXE_viscosityd"))
        .arg("--data-dir")
        .arg(data.path())
        .arg("--insecure-memory-secrets")
        // The user's own known_hosts is not this test's business.
        .env("HOME", &fixture.home)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .spawn()?;
    let mut lines = BufReader::new(daemon.stdout.take().context("No stdout")?).lines();
    let listening: Value = serde_json::from_str(
        &tokio::time::timeout(Duration::from_secs(10), lines.next_line())
            .await??
            .context("The daemon stopped")?,
    )?;
    let token = fs::read_to_string(listening["tokenFile"].as_str().context("No token file")?)?;
    let (mut socket, _) =
        connect_async(format!("ws://127.0.0.1:{}/rpc", listening["port"])).await?;
    socket
        .send(Message::Text(
            json!({"type":"auth","token":token}).to_string().into(),
        ))
        .await?;
    assert_eq!(read(&mut socket).await?["type"], "ready");

    let mut options = serde_json::to_value(fixture.profile("password").options)?;
    options["authMethod"] = json!("password");
    options["keyPath"] = Value::Null;
    let profile = call(&mut socket, 1, "servers.create", options).await?;
    let server = profile["id"].clone();
    // The whole reply, so a refusal can be read as well.
    let mut id = 10;
    let mut connect = async |socket: &mut Socket, extra: Value| -> Result<Value> {
        id += 1;
        let mut params = json!({ "serverId": server });
        for (key, value) in extra.as_object().context("Not an object")? {
            params[key] = value.clone();
        }
        socket
            .send(Message::Text(
                json!({"id":id,"method":"servers.connect","params":params})
                    .to_string()
                    .into(),
            ))
            .await?;
        loop {
            let reply = read(socket).await?;
            if reply["id"] == id {
                return Ok(reply);
            }
        }
    };
    let unknown = connect(&mut socket, json!({ "password": wrong })).await?;
    assert_eq!(
        unknown["error"]["details"]["kind"], "host_key_unknown",
        "{unknown}"
    );
    let trust = json!({
        "fingerprintSha256": unknown["error"]["details"]["fingerprintSha256"],
        "remember": true,
    });
    let refused = connect(
        &mut socket,
        json!({ "password": wrong, "acceptHostKey": trust }),
    )
    .await?;
    assert_eq!(
        refused["error"]["details"]["kind"], "auth_failed",
        "{refused}"
    );
    assert_eq!(refused["error"]["code"], "permission_denied");
    assert!(!refused.to_string().contains(wrong), "{refused}");
    // No password at all is the same cause, said without trying one.
    let missing = connect(&mut socket, json!({})).await?;
    assert_eq!(
        missing["error"]["details"]["kind"], "auth_failed",
        "{missing}"
    );
    let connected = connect(&mut socket, json!({ "password": password })).await?;
    assert_eq!(connected["ok"], true, "{connected}");
    let connection = connected["result"]["connectionId"].clone();
    assert_eq!(connected["result"]["facts"]["os"], "Linux");

    // What the host keeps and gives back about this server.
    let listed = call(&mut socket, 30, "servers.list", json!({})).await?;
    let log = call(
        &mut socket,
        31,
        "servers.log",
        json!({ "serverId": server }),
    )
    .await?;
    let states = call(&mut socket, 32, "servers.connections", json!({})).await?;
    assert!(log.as_array().is_some_and(|entries| !entries.is_empty()));
    for answer in [&profile, &listed, &log, &states, &connected] {
        let text = answer.to_string();
        assert!(!text.contains(password) && !text.contains(wrong), "{text}");
    }
    call(
        &mut socket,
        33,
        "servers.disconnect",
        json!({ "connectionId": connection }),
    )
    .await?;
    socket.close(None).await?;
    let _ = std::process::Command::new("kill")
        .args(["-TERM", &daemon.id().context("No pid")?.to_string()])
        .status()?;
    tokio::time::timeout(Duration::from_secs(10), daemon.wait()).await??;

    // Every file the host wrote: database, write-ahead log, daemon log, known hosts.
    fn files(directory: &Path, found: &mut Vec<std::path::PathBuf>) -> Result<()> {
        for entry in fs::read_dir(directory)? {
            let path = entry?.path();
            if path.is_dir() {
                files(&path, found)?;
            } else {
                found.push(path);
            }
        }
        Ok(())
    }
    let mut written = Vec::new();
    files(data.path(), &mut written)?;
    assert!(
        written.iter().any(|path| path.ends_with("daemon.log")),
        "{written:?}"
    );
    let contains = |bytes: &[u8], secret: &str| {
        bytes
            .windows(secret.len())
            .any(|window| window == secret.as_bytes())
    };
    let mut stored = false;
    for path in &written {
        let bytes = fs::read(path)?;
        assert!(
            !contains(&bytes, password) && !contains(&bytes, wrong),
            "{} holds the password",
            path.display()
        );
        // The check reads the files the profile and its connection log are really in.
        stored |= contains(&bytes, "SSH authentication failed");
    }
    assert!(stored, "the connection log was not found in {written:?}");
    Ok(())
}

/// The sshd settings docs/REMOTE_SETUP.md gives for a restricted service account: local
/// forwarding to the server's own loopback only. The remote service is still reached, and a
/// forward to any other destination is refused with the port-forwarding cause.
#[tokio::test]
async fn restricted_account_forwarding_rule_still_reaches_the_remote_service() -> Result<()> {
    let mut fixture = Fixture::new().await?;
    fixture.sshd_options = "AllowTcpForwarding local\nPermitOpen 127.0.0.1:*\n".into();
    fixture.start(false).await?;
    let _stray = Stray(fixture.home.join(".viscosity-code/daemon/daemon.json"));
    let mut profile = fixture.profile("restricted");
    profile.options.helper_mode = Some(HelperMode::Persistent);
    let (manager, id, _events) = connected(&fixture, profile, env!("CARGO_PKG_VERSION")).await?;
    let remote = manager
        .attach(
            ServerAttach {
                connection_id: id.clone(),
                directory: None,
            },
            None,
        )
        .await?;
    assert!(remote.hello.instance_id.is_some());
    assert!(manager.daemon_status(&id).await?.running);
    let elsewhere = manager
        .tunnel_add(TunnelAdd {
            connection_id: id.clone(),
            local_port: 0,
            // A documentation address: sshd refuses by rule before anything is dialled.
            remote_host: "192.0.2.1".into(),
            remote_port: 80,
            label: None,
        })
        .await?;
    assert_eq!(
        elsewhere.diagnostic.map(|cause| cause.kind).as_deref(),
        Some("forwarding_prohibited")
    );
    assert!(!manager.daemon_stop(&id).await?.running);
    manager.disconnect(&id).await?;
    Ok(())
}

/// Sends one request and returns its error, failing if it succeeded.
async fn refusal(socket: &mut Socket, id: u32, method: &str, params: Value) -> Result<Value> {
    socket
        .send(Message::Text(
            json!({ "id":id, "method":method, "params":params })
                .to_string()
                .into(),
        ))
        .await?;
    loop {
        let result = read(socket).await?;
        if result["id"] == id {
            ensure!(result["ok"] == false, "Remote {method} succeeded: {result}");
            return Ok(result["error"].clone());
        }
    }
}

/// The remote daemon opens only the directories the desktop lists from the server profile's
/// project directories (`<data_dir>/daemon.roots`, read on every open); anything else is
/// refused with path_outside_workspace, also after the list changes under a running daemon.
#[tokio::test]
async fn remote_daemon_opens_only_the_profiles_project_directories() -> Result<()> {
    let fixture = Fixture::new().await?;
    let _stray = Stray(fixture.home.join(".viscosity-code/daemon/daemon.json"));
    let mut profile = fixture.profile("roots");
    profile.options.helper_mode = Some(HelperMode::Persistent);
    let (manager, id, _events) = connected(&fixture, profile, env!("CARGO_PKG_VERSION")).await?;
    let [project, listed, other, later] =
        ["project", "listed", "other", "later"].map(|name| fixture.home.join(name));
    for directory in [&project, &listed, &other, &later] {
        fs::create_dir(directory)?;
    }
    fs::create_dir(project.join("sub"))?;
    let text = |path: &Path| path.to_string_lossy().into_owned();
    let remote = manager
        .attach(
            ServerAttach {
                connection_id: id.clone(),
                directory: Some(text(&project)),
            },
            Some(vec![text(&listed)]),
        )
        .await?;
    let roots = fixture.home.join(".viscosity-code/daemon/daemon.roots");
    assert_eq!(fs::metadata(&roots)?.permissions().mode() & 0o777, 0o600);
    let listed_roots: Value = serde_json::from_slice(&fs::read(&roots)?)?;
    assert_eq!(
        listed_roots["roots"],
        json!([text(&listed), text(&project)])
    );
    let mut socket = open(&remote).await?;
    call(&mut socket, 1, "workspace.open", json!({"path":project})).await?;
    call(&mut socket, 2, "workspace.open", json!({"path":listed})).await?;
    call(
        &mut socket,
        3,
        "workspace.open",
        json!({"path":project.join("sub")}),
    )
    .await?;
    let refused = refusal(&mut socket, 4, "workspace.open", json!({"path":other})).await?;
    assert_eq!(refused["code"], "path_outside_workspace", "{refused}");
    // A path that leaves an allowed root through `..` is outside it too.
    let escape = format!("{}/../other", text(&project));
    let refused = refusal(&mut socket, 5, "workspace.open", json!({"path":escape})).await?;
    assert_eq!(refused["code"], "path_outside_workspace");

    // Added to the profile while attached: the running daemon accepts it at once.
    manager
        .allowed_roots(&id, &[text(&project), text(&other)])
        .await?;
    call(&mut socket, 6, "workspace.open", json!({"path":other})).await?;
    let refused = refusal(&mut socket, 7, "workspace.open", json!({"path":later})).await?;
    assert_eq!(refused["code"], "path_outside_workspace");
    // An unreadable list allows nothing rather than everything.
    fs::write(&roots, "not json")?;
    let refused = refusal(&mut socket, 8, "workspace.open", json!({"path":later})).await?;
    assert_eq!(refused["code"], "path_outside_workspace");
    drop(socket);
    manager.daemon_stop(&id).await?;
    manager.disconnect(&id).await?;
    Ok(())
}

/// The host writes the daemon's allowed directories from the server profile's project
/// directories through its RPCs: on servers.attach, on servers.projectAdd (before the
/// profile changes, so a failed write leaves it unchanged) and on servers.projectRemove (the same).
#[tokio::test]
async fn host_writes_the_daemons_roots_from_the_profiles_projects() -> Result<()> {
    use tokio::io::{AsyncBufReadExt, BufReader};
    let fixture = Fixture::new().await?;
    let _stray = Stray(fixture.home.join(".viscosity-code/daemon/daemon.json"));
    let binary = fixture.dir.path().join("viscosityd");
    let stripped = std::process::Command::new("strip")
        .args(["--strip-debug", "-o"])
        .arg(&binary)
        .arg(env!("CARGO_BIN_EXE_viscosityd"))
        .status()?;
    ensure!(stripped.success(), "Could not strip the helper fixture");
    let data = tempfile::tempdir()?;
    let mut daemon = tokio::process::Command::new(env!("CARGO_BIN_EXE_viscosityd"))
        .arg("--data-dir")
        .arg(data.path())
        .arg("--insecure-memory-secrets")
        .arg("--helper-binary")
        .arg(&binary)
        // The user's own known_hosts is not this test's business.
        .env("HOME", &fixture.home)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .spawn()?;
    let mut lines = BufReader::new(daemon.stdout.take().context("No stdout")?).lines();
    let listening: Value = serde_json::from_str(
        &tokio::time::timeout(Duration::from_secs(10), lines.next_line())
            .await??
            .context("The daemon stopped")?,
    )?;
    let token = fs::read_to_string(listening["tokenFile"].as_str().context("No token file")?)?;
    let (mut socket, _) =
        connect_async(format!("ws://127.0.0.1:{}/rpc", listening["port"])).await?;
    socket
        .send(Message::Text(
            json!({"type":"auth","token":token}).to_string().into(),
        ))
        .await?;
    assert_eq!(read(&mut socket).await?["type"], "ready");

    let mut options = serde_json::to_value(fixture.profile("roots-host").options)?;
    options["helperMode"] = json!("persistent");
    let server = call(&mut socket, 1, "servers.create", options).await?["id"].clone();
    let unknown = refusal(
        &mut socket,
        2,
        "servers.connect",
        json!({ "serverId": server }),
    )
    .await?;
    let trust = json!({
        "fingerprintSha256": unknown["details"]["fingerprintSha256"],
        "remember": true,
    });
    let connection = call(
        &mut socket,
        3,
        "servers.connect",
        json!({ "serverId": server, "acceptHostKey": trust }),
    )
    .await?["connectionId"]
        .clone();
    call(
        &mut socket,
        4,
        "servers.helperInstall",
        json!({ "connectionId": connection }),
    )
    .await?;
    let [project, other] = ["project", "other"].map(|name| fixture.home.join(name));
    for directory in [&project, &other] {
        fs::create_dir(directory)?;
    }
    let text = |path: &Path| path.to_string_lossy().into_owned();
    let roots = fixture.home.join(".viscosity-code/daemon/daemon.roots");
    let listed = || -> Result<Vec<String>> {
        let file: Value = serde_json::from_slice(&fs::read(&roots)?)?;
        let mut roots: Vec<String> = serde_json::from_value(file["roots"].clone())?;
        roots.sort();
        Ok(roots)
    };
    call(
        &mut socket,
        5,
        "servers.attach",
        json!({ "connectionId": connection, "directory": project }),
    )
    .await?;
    assert_eq!(listed()?, [text(&project)]);
    call(
        &mut socket,
        6,
        "servers.projectAdd",
        json!({ "connectionId": connection, "directory": other }),
    )
    .await?;
    assert_eq!(listed()?, [text(&other), text(&project)]);
    call(
        &mut socket,
        7,
        "servers.projectRemove",
        json!({ "serverId": server, "path": other }),
    )
    .await?;
    assert_eq!(listed()?, [text(&project)]);

    // The list cannot be written (its path is a directory now): the profile is unchanged.
    fs::remove_file(&roots)?;
    fs::create_dir(&roots)?;
    refusal(
        &mut socket,
        8,
        "servers.projectAdd",
        json!({ "connectionId": connection, "directory": other }),
    )
    .await?;
    let projects = call(
        &mut socket,
        9,
        "servers.projects",
        json!({ "serverId": server }),
    )
    .await?;
    let paths: Vec<&str> = projects
        .as_array()
        .context("No project list")?
        .iter()
        .filter_map(|project| project["path"].as_str())
        .collect();
    assert_eq!(paths, [text(&project)]);
    // Removing a project cannot narrow the daemon's list either: refused, profile unchanged.
    refusal(
        &mut socket,
        10,
        "servers.projectRemove",
        json!({ "serverId": server, "path": project }),
    )
    .await?;
    let projects = call(
        &mut socket,
        11,
        "servers.projects",
        json!({ "serverId": server }),
    )
    .await?;
    assert_eq!(projects.as_array().map(Vec::len), Some(1), "{projects}");
    fs::remove_dir(&roots)?;

    // Local and SSH terminals share the host-wide terminal limit.
    let local = tempfile::tempdir()?;
    call(
        &mut socket,
        12,
        "workspace.open",
        json!({ "path": local.path() }),
    )
    .await?;
    let terminal = json!({ "cwd": local.path(), "program": "/bin/sh", "cols": 80, "rows": 24 });
    for id in 0..31 {
        call(&mut socket, 100 + id, "pty.spawn", terminal.clone()).await?;
    }
    let remote_terminal = json!({ "connectionId": connection, "cols": 80, "rows": 24 });
    let ssh = call(
        &mut socket,
        13,
        "servers.terminal.spawn",
        remote_terminal.clone(),
    )
    .await?;
    for (id, method, params) in [
        (14, "pty.spawn", &terminal),
        (15, "servers.terminal.spawn", &remote_terminal),
    ] {
        let refused = refusal(&mut socket, id, method, params.clone()).await?;
        assert_eq!(refused["details"]["kind"], "terminal_limit", "{refused}");
        assert_eq!(refused["details"]["limit"], 32);
    }
    call(&mut socket, 16, "servers.terminal.close", ssh).await?;
    call(&mut socket, 17, "pty.spawn", terminal).await?;

    call(
        &mut socket,
        10,
        "servers.daemonStop",
        json!({ "connectionId": connection, "confirm": true }),
    )
    .await?;
    call(
        &mut socket,
        11,
        "servers.disconnect",
        json!({ "connectionId": connection }),
    )
    .await?;
    socket.close(None).await?;
    let _ = std::process::Command::new("kill")
        .args(["-TERM", &daemon.id().context("No pid")?.to_string()])
        .status()?;
    tokio::time::timeout(Duration::from_secs(10), daemon.wait()).await??;
    Ok(())
}

/// A two-task mission runs on the server through the persistent daemon with stand-in agents;
/// the SSH connection drops while both agents work, they finish while nothing is connected,
/// and after the reconnect the mission has moved on and its worktrees are intact.
/// The allowed directories set while the connection is down are written when the
/// reconnect reattaches: a project removed meanwhile is not left allowed.
#[tokio::test]
async fn roots_set_while_reconnecting_are_written_on_reattach() -> Result<()> {
    let mut fixture = Fixture::new().await?;
    let _stray = Stray(fixture.home.join(".viscosity-code/daemon/daemon.json"));
    let mut profile = fixture.profile("roots-reconnect");
    profile.options.helper_mode = Some(HelperMode::Persistent);
    profile.options.auto_reconnect = true;
    let (manager, id, mut events) = connected(&fixture, profile, env!("CARGO_PKG_VERSION")).await?;
    let [project, removed] = ["project", "removed"].map(|name| fixture.home.join(name));
    for directory in [&project, &removed] {
        fs::create_dir(directory)?;
    }
    let text = |path: &Path| path.to_string_lossy().into_owned();
    let roots = fixture.home.join(".viscosity-code/daemon/daemon.roots");
    let listed = || -> Result<Vec<String>> {
        let file: Value = serde_json::from_slice(&fs::read(&roots)?)?;
        let mut roots: Vec<String> = serde_json::from_value(file["roots"].clone())?;
        roots.sort();
        Ok(roots)
    };
    let request = ServerAttach {
        connection_id: id.clone(),
        directory: Some(text(&project)),
    };
    manager
        .attach(request, Some(vec![text(&project), text(&removed)]))
        .await?;
    assert_eq!(listed()?, [text(&project), text(&removed)]);

    fixture.stop();
    state(&mut events, "reconnecting").await?;
    manager.allowed_roots(&id, &[text(&project)]).await?;
    fixture.start(false).await?;
    state(&mut events, "connected").await?;
    assert_eq!(listed()?, [text(&project)]);
    manager.daemon_stop(&id).await?;
    manager.disconnect(&id).await?;
    Ok(())
}

#[tokio::test]
async fn remote_mission_progresses_through_a_dropped_connection() -> Result<()> {
    let mut fixture = Fixture::new().await?;
    let _stray = Stray(fixture.home.join(".viscosity-code/daemon/daemon.json"));
    let mut profile = fixture.profile("mission");
    profile.options.helper_mode = Some(HelperMode::Persistent);
    profile.options.auto_reconnect = true;
    let (manager, id, mut events) = connected(&fixture, profile, env!("CARGO_PKG_VERSION")).await?;
    let repo = fixture.home.join("mission");
    let markers = fixture.dir.path().join("markers");
    fs::create_dir_all(&repo)?;
    fs::create_dir(&markers)?;
    let git = |args: &[&str]| -> Result<String> {
        let output = std::process::Command::new("git")
            .arg("-C")
            .arg(&repo)
            .args(args)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .output()?;
        ensure!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        Ok(String::from_utf8(output.stdout)?)
    };
    for args in [
        &["init", "-b", "main"][..],
        &["config", "--local", "user.name", "Mission Fixture"],
        &["config", "--local", "user.email", "fixture@example.test"],
        &["config", "--local", "commit.gpgsign", "false"],
    ] {
        git(args)?;
    }
    let step = |key: &str, file: &str| json!({"key":key,"title":format!("Implement {key}"),"description":format!("Write the {file} file"),"dependsOn":[],"files":[file]});
    let tasks = json!([step("t1", "one.txt"), step("t2", "two.txt")]);
    fs::write(repo.join("README.md"), "Base project\n")?;
    fs::write(
        repo.join("mission-fixture.json"),
        json!({"hold":true,"markerDir":markers,"tasks":tasks}).to_string(),
    )?;
    git(&["add", "-A", "--"])?;
    git(&["commit", "-m", "Base fixture"])?;
    let agent = fixture.dir.path().join("claude-fixture");
    fs::write(
        &agent,
        include_bytes!("../../vc-host/tests/fixtures/mission-agent.py"),
    )?;
    fs::set_permissions(&agent, fs::Permissions::from_mode(0o755))?;

    let request = ServerAttach {
        connection_id: id.clone(),
        directory: Some(repo.to_string_lossy().into_owned()),
    };
    let remote = manager.attach(request.clone(), Some(vec![])).await?;
    let instance = remote.hello.instance_id.clone().context("No instance id")?;
    let mut socket = open(&remote).await?;
    let workspace = call(&mut socket, 1, "workspace.open", json!({"path":repo})).await?;
    call(
        &mut socket,
        2,
        "settings.set",
        json!({"scope":"user","key":"agents.claude.executable","value":agent}),
    )
    .await?;
    let claude =
        |mode: &str| json!({"adapterId":"claude-code","permissionMode":mode,"model":"haiku"});
    let mission = call(
        &mut socket,
        3,
        "missions.create",
        json!({"workspaceId":workspace["id"],"goal":"Implement the fixture tasks.",
            "crew":{"planner":claude("plan"),"implementers":[claude("acceptEdits")],"reviewer":null},
            "options":{"approvePlan":false,"approveMerges":true,"maxParallel":2},
            "tasks":tasks}),
    )
    .await?;
    let mission = mission["id"].as_str().context("No mission id")?.to_owned();
    let marker = |name: &str| markers.join(name);
    let appear = |names: [&'static str; 2]| {
        let paths = names.map(marker);
        async move {
            tokio::time::timeout(Duration::from_secs(30), async {
                while !paths.iter().all(|path| path.exists()) {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
            })
            .await
            .with_context(|| format!("Missing mission markers {names:?}"))
        }
    };
    appear(["t1.started", "t2.started"]).await?;
    let running = call(&mut socket, 4, "missions.get", json!({"missionId":mission})).await?;
    assert_eq!(running["mission"]["status"], "running", "{running}");
    drop(socket);

    // The connection drops while both agents work; they finish while nothing is connected.
    fixture.stop();
    state(&mut events, "reconnecting").await?;
    fs::write(marker("release"), "")?;
    appear(["t1.finished", "t2.finished"]).await?;
    fixture.start(false).await?;
    state(&mut events, "connected").await?;
    let again = manager.attach(request, Some(vec![])).await?;
    assert_eq!(again.hello.instance_id.as_deref(), Some(instance.as_str()));
    let mut socket = open(&again).await?;
    let mut details = Value::Null;
    for attempt in 0..300 {
        details = call(
            &mut socket,
            100 + attempt,
            "missions.get",
            json!({"missionId":mission}),
        )
        .await?;
        let tasks = details["tasks"].as_array().context("No mission tasks")?;
        if tasks
            .iter()
            .all(|task| task["status"] == "awaiting_merge_approval")
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let tasks = details["tasks"].as_array().context("No mission tasks")?;
    assert!(
        tasks
            .iter()
            .all(|task| task["status"] == "awaiting_merge_approval"),
        "{details}"
    );
    for (task, file) in tasks.iter().zip(["one.txt", "two.txt"]) {
        let key = task["key"].as_str().context("No task key")?;
        let worktree = Path::new(task["worktreePath"].as_str().context("No worktree")?);
        // The worktree is intact: the agent's file is committed on the task's branch.
        assert_eq!(
            fs::read_to_string(worktree.join(file))?,
            format!("first content {key}\n")
        );
        let status = std::process::Command::new("git")
            .arg("-C")
            .arg(worktree)
            .args(["status", "--porcelain", "--untracked-files=no"])
            .output()?;
        assert!(status.status.success() && status.stdout.is_empty());
        let log = std::process::Command::new("git")
            .arg("-C")
            .arg(worktree)
            .args(["log", "--format=%s", "-1"])
            .output()?;
        assert_ne!(String::from_utf8_lossy(&log.stdout).trim(), "Base fixture");
        // Each task ran once: the reconnect did not start its agent again.
        assert_eq!(
            fs::read_to_string(marker(&format!("{key}.agents")))?
                .lines()
                .count(),
            1
        );
    }
    // The base checkout was not touched.
    assert_eq!(git(&["status", "--porcelain"])?, "");
    drop(socket);
    manager.daemon_stop(&id).await?;
    manager.disconnect(&id).await?;
    Ok(())
}
