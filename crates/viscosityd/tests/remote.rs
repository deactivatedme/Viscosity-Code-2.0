#![cfg(target_os = "linux")]

#[path = "../../vc-ssh/tests/support/fixture.rs"]
mod fixture;

use anyhow::{Context, Result, ensure};
use fixture::{Fixture, high_port};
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
    let message = tokio::time::timeout(Duration::from_secs(12), socket.next())
        .await?
        .context("Missing RPC response")??;
    Ok(serde_json::from_str(message.to_text()?)?)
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
    let remote = manager.attach(request.clone()).await?;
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
    let attached = manager.attach(request.clone()).await?;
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
        .attach(request)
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
