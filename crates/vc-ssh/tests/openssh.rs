#![cfg(target_os = "linux")]
#[path = "support/fixture.rs"]
mod fixture;

use anyhow::{Context, Result};
use fixture::{Fixture, high_port, key};
use std::{fs, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::mpsc,
};
use vc_protocol::*;
use vc_ssh::{Configuration, ConnectPlan, Event, KnownKeys, Manager, Transport};

fn request(id: &str, fingerprint: Option<&str>, remember: bool) -> ServerConnect {
    ServerConnect {
        server_id: id.into(),
        passphrase: None,
        password: None,
        accept_host_key: fingerprint.map(|fingerprint| AcceptHostKey {
            fingerprint_sha256: fingerprint.into(),
            remember,
        }),
        jump_passphrase: None,
        jump_password: None,
        accept_jump_host_key: None,
    }
}

async fn fingerprint(known: &KnownKeys, profile: &ServerProfile) -> String {
    let err = Transport::connect(
        known,
        &ConnectPlan::new(profile.clone(), None, request(&profile.id, None, false)),
    )
    .await
    .err()
    .expect("untrusted key");
    assert_eq!(err.0.kind, "host_key_unknown");
    err.0.extra.fingerprint_sha256.expect("fingerprint")
}

#[tokio::test]
async fn known_keys_auth_jump_exec_and_facts() -> Result<()> {
    let mut fixture = Fixture::new().await?;
    let known = KnownKeys::new(&fixture.data, Some(&fixture.home));
    let profile = fixture.profile("main");
    let first = fingerprint(&known, &profile).await;
    let connect = |candidate: ServerProfile, request: ServerConnect| {
        ConnectPlan::new(candidate, None, request)
    };
    let ssh = Transport::connect(
        &known,
        &connect(profile.clone(), request("main", Some(&first), false)),
    )
    .await
    .with_context(|| fs::read_to_string(fixture.dir.path().join("sshd.log")).unwrap_or_default())?;
    assert!(!fixture.data.join("known_hosts").exists());
    ssh.close().await;
    let ssh = Transport::connect(
        &known,
        &connect(profile.clone(), request("main", Some(&first), true)),
    )
    .await?;
    assert!(fixture.data.join("known_hosts").exists());
    let arguments = [
        "a space",
        "x'y",
        "$(printf injected)",
        "`uname`",
        ";",
        "a\nb",
        "-f",
        "",
    ];
    let argv = ["printf", "%s\\0"]
        .into_iter()
        .chain(arguments)
        .map(str::to_owned)
        .collect::<Vec<_>>();
    let result = ssh.exec(&argv, None, Duration::from_secs(5)).await?;
    assert_eq!(result.exit_code, Some(0));
    assert_eq!(
        result.stdout,
        arguments
            .into_iter()
            .flat_map(|value| value.bytes().chain([0]))
            .collect::<Vec<_>>()
    );
    let facts = ssh.probe(Some(fixture.home.to_str().unwrap())).await?;
    assert_eq!(facts.os.as_deref(), Some("Linux"));
    assert!(
        facts.hostname.is_some()
            && facts.cpu_count.is_some()
            && facts.memory_available_kib.is_some()
            && facts.disk_total_kib.is_some()
    );
    ssh.close().await;

    let mut encrypted = profile.clone();
    encrypted.options.key_path = Some(fixture.encrypted.to_string_lossy().into_owned());
    assert_eq!(
        Transport::connect(
            &known,
            &connect(encrypted.clone(), request("main", None, false))
        )
        .await
        .err()
        .unwrap()
        .0
        .kind,
        "passphrase_required"
    );
    let mut wrong = request("main", None, false);
    wrong.passphrase = Some(Secret::new("wrong".into()));
    assert_eq!(
        Transport::connect(&known, &connect(encrypted.clone(), wrong))
            .await
            .err()
            .unwrap()
            .0
            .kind,
        "auth_failed"
    );
    let mut right = request("main", None, false);
    right.passphrase = Some(Secret::new("fixture passphrase".into()));
    Transport::connect(&known, &connect(encrypted, right))
        .await?
        .close()
        .await;
    let other = fixture.dir.path().join("other-client");
    key(&other, "")?;
    let mut invalid = profile.clone();
    invalid.options.key_path = Some(other.to_string_lossy().into_owned());
    let error = Transport::connect(&known, &connect(invalid, request("main", None, false)))
        .await
        .err()
        .unwrap();
    assert_eq!(error.0.kind, "auth_failed");
    assert!(error.0.detail.contains("offered") && error.0.detail.contains("publickey"));
    let jump = fixture.profile("jump");
    let connection = Transport::connect(
        &known,
        &ConnectPlan::new(
            profile.clone(),
            Some(jump.clone()),
            request("main", None, false),
        ),
    )
    .await?;
    assert!(connection.probe(None).await?.hostname.is_some());
    connection.close().await;
    let mut broken = jump;
    broken.options.port = high_port()?;
    let error = Transport::connect(
        &known,
        &ConnectPlan::new(profile.clone(), Some(broken), request("main", None, false)),
    )
    .await
    .err()
    .unwrap();
    assert_eq!(error.0.extra.hop.as_deref(), Some("jump"));
    assert_eq!(error.0.kind, "connection_refused");

    fixture.start(true).await?;
    let error = Transport::connect(
        &known,
        &connect(profile.clone(), request("main", Some(&first), true)),
    )
    .await
    .err()
    .unwrap();
    assert_eq!(error.0.kind, "host_key_mismatch");
    assert_eq!(
        error.0.extra.fingerprints_known.unwrap().as_slice(),
        std::slice::from_ref(&first)
    );
    let next = error.0.extra.fingerprint_presented.unwrap();
    assert_ne!(next, first);
    let error = Transport::connect(
        &known,
        &connect(profile.clone(), request("main", Some(&next), true)),
    )
    .await
    .err()
    .unwrap();
    assert_eq!(error.0.kind, "host_key_mismatch");
    known.forget("127.0.0.1", fixture.port).await?;
    Transport::connect(
        &known,
        &connect(profile, request("main", Some(&next), true)),
    )
    .await?
    .close()
    .await;
    Ok(())
}

#[tokio::test]
async fn diagnostics_classify_real_refusal_timeout_and_dns() -> Result<()> {
    let fixture = Fixture::new().await?;
    let known = KnownKeys::new(&fixture.data, Some(&fixture.home));
    let mut profile = fixture.profile("diagnostics");
    profile.options.connect_timeout_secs = 1;
    profile.options.port = high_port()?;
    let connect = |profile: ServerProfile| {
        ConnectPlan::new(profile, None, request("diagnostics", None, false))
    };
    assert_eq!(
        Transport::connect(&known, &connect(profile.clone()))
            .await
            .err()
            .unwrap()
            .0
            .kind,
        "connection_refused"
    );
    let silent = TcpListener::bind(("127.0.0.1", 0)).await?;
    profile.options.port = silent.local_addr()?.port();
    assert_eq!(
        Transport::connect(&known, &connect(profile.clone()))
            .await
            .err()
            .unwrap()
            .0
            .kind,
        "timeout"
    );
    profile.options.host = "nonexistent-ssh-fixture.invalid".into();
    assert_eq!(
        Transport::connect(&known, &connect(profile))
            .await
            .err()
            .unwrap()
            .0
            .kind,
        "dns"
    );
    Ok(())
}

#[tokio::test]
async fn terminal_and_forwarding_use_live_remote_channels() -> Result<()> {
    let fixture = Fixture::new().await?;
    let known = KnownKeys::new(&fixture.data, Some(&fixture.home));
    let profile = fixture.profile("channels");
    let sha = fingerprint(&known, &profile).await;
    let (send, mut events) = mpsc::unbounded_channel();
    let manager = Manager::new(
        known,
        Configuration::default(),
        "test".into(),
        move |event| {
            let _ = send.send(event);
        },
    );
    let connection = manager
        .connect(ConnectPlan::new(
            profile,
            None,
            request("channels", Some(&sha), true),
        ))
        .await?
        .connection_id;
    let terminal = manager
        .spawn_terminal(RemoteTerminalSpawn {
            connection_id: connection.clone(),
            directory: None,
            cols: 80,
            rows: 24,
        })
        .await?;
    manager
        .terminal_resize(RemoteTerminalResize {
            connection_id: connection.clone(),
            terminal_id: terminal.terminal_id.clone(),
            cols: 90,
            rows: 31,
        })
        .await?;
    manager
        .terminal_write(RemoteTerminalWrite {
            connection_id: connection.clone(),
            terminal_id: terminal.terminal_id.clone(),
            data: "echo remote-$((40+2)); stty size; exit 7\n".into(),
        })
        .await?;
    let exit = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if let Some(Event::TerminalExit(event)) = events.recv().await {
                break event;
            }
        }
    })
    .await?;
    assert_eq!(exit.exit_code, Some(7));
    use base64::{Engine, engine::general_purpose::STANDARD};
    let stream = manager.terminal_attach(terminal).await?;
    let text = String::from_utf8_lossy(&STANDARD.decode(stream.data_base64)?).to_string();
    assert!(
        text.contains("remote-42") && text.contains("31 90"),
        "{text}"
    );

    let cat = manager
        .spawn_terminal(RemoteTerminalSpawn {
            connection_id: connection.clone(),
            directory: None,
            cols: 80,
            rows: 24,
        })
        .await?;
    let write = |data: String| {
        manager.terminal_write(RemoteTerminalWrite {
            connection_id: connection.clone(),
            terminal_id: cat.terminal_id.clone(),
            data,
        })
    };
    write("stty -echo; printf '\n%s%s\n' 'vc-' 'ready'; cat\n".into()).await?;
    let expected = (0..2000)
        .map(|i| b'a' + ((i * i + 19 * i) % 23) as u8)
        .collect::<Vec<_>>();
    let mut output = Vec::new();
    let marker = b"\r\nvc-ready\r\n";
    let payload_start = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if let Some(Event::TerminalData(event)) = events.recv().await
                && event.terminal_id == cat.terminal_id
            {
                output.extend(STANDARD.decode(event.data_base64).unwrap());
                if let Some(start) = output
                    .windows(marker.len())
                    .position(|bytes| bytes == marker)
                {
                    break start + marker.len();
                }
            }
        }
    })
    .await?;
    for byte in &expected {
        write(char::from(*byte).to_string()).await?;
    }
    write("\n".into()).await?;
    tokio::time::timeout(Duration::from_secs(10), async {
        while output.len() < payload_start + expected.len() + 2 {
            if let Some(Event::TerminalData(event)) = events.recv().await
                && event.terminal_id == cat.terminal_id
            {
                output.extend(STANDARD.decode(event.data_base64).unwrap());
            }
        }
    })
    .await?;
    assert_eq!(
        &output[payload_start..],
        [expected.as_slice(), b"\r\n"].concat()
    );
    manager.terminal_close(cat).await?;

    let http = TcpListener::bind(("127.0.0.1", 0)).await?;
    let port = http.local_addr()?.port();
    let task = tokio::spawn(async move {
        let (mut socket, _) = loop {
            let (mut client, addr) = http.accept().await.unwrap();
            let mut data = [0; 1024];
            if client.read(&mut data).await.unwrap_or(0) > 0 {
                break (client, addr);
            }
        };
        socket
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\nConnection: close\r\n\r\nyes")
            .await
            .unwrap();
    });
    let add = |local, remote| TunnelAdd {
        connection_id: connection.clone(),
        local_port: local,
        remote_host: "127.0.0.1".into(),
        remote_port: remote,
        label: None,
    };
    let tunnel = manager.tunnel_add(add(0, port)).await?;
    assert_eq!(tunnel.state, "active");
    let mut client = TcpStream::connect(("127.0.0.1", tunnel.local_port)).await?;
    client
        .write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\n\r\n")
        .await?;
    client.shutdown().await?;
    let mut response = Vec::new();
    tokio::time::timeout(Duration::from_secs(10), client.read_to_end(&mut response)).await??;
    task.await?;
    assert!(response.ends_with(b"yes"));
    let found = manager
        .tunnels()
        .await
        .into_iter()
        .find(|item| item.tunnel_id == tunnel.tunnel_id)
        .unwrap();
    assert!(found.connections > 0 && found.bytes_sent > 0 && found.bytes_received > 0);

    let unreachable = manager.tunnel_add(add(0, high_port()?)).await?;
    assert_eq!(unreachable.state, "unreachable");
    assert!(unreachable.reason.is_some());
    assert!(
        TcpStream::connect(("127.0.0.1", unreachable.local_port))
            .await
            .is_err()
    );
    let held = TcpListener::bind(("127.0.0.1", 0)).await?;
    let occupied = manager
        .tunnel_add(add(held.local_addr()?.port(), high_port()?))
        .await?;
    assert_eq!(occupied.state, "port_in_use");
    manager.disconnect(&connection).await?;
    Ok(())
}

#[tokio::test]
async fn temporary_agent_authenticates_without_reading_user_keys() -> Result<()> {
    use std::process::{Command, Stdio};
    let fixture = Fixture::new().await?;
    let known = KnownKeys::new(&fixture.data, Some(&fixture.home));
    let mut profile = fixture.profile("agent");
    let sha = fingerprint(&known, &profile).await;
    Transport::connect(
        &known,
        &ConnectPlan::new(profile.clone(), None, request("agent", Some(&sha), true)),
    )
    .await?
    .close()
    .await;
    profile.options.auth_method = vc_protocol::SshAuth::Agent;
    profile.options.key_path = None;
    let socket = fixture.dir.path().join("agent.sock");
    let child = Command::new("ssh-agent")
        .args(["-D", "-a"])
        .arg(&socket)
        .env("HOME", &fixture.home)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    struct Agent(std::process::Child);
    impl Drop for Agent {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let _agent = Agent(child);
    tokio::time::timeout(Duration::from_secs(3), async {
        while !socket.exists() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await?;
    let loaded = Command::new("ssh-add")
        .arg(&fixture.key)
        .env("HOME", &fixture.home)
        .env("SSH_AUTH_SOCK", &socket)
        .output()?;
    anyhow::ensure!(
        loaded.status.success(),
        "Temporary SSH agent did not load the test key"
    );
    let data = fixture.data.to_str().unwrap();
    let output = Command::new(std::env::current_exe()?)
        .args(["--exact", "agent_fixture_child", "--nocapture"])
        .env("HOME", &fixture.home)
        .env("SSH_AUTH_SOCK", &socket)
        .env("VC_SSH_TEST_PROFILE", serde_json::to_string(&profile)?)
        .env("VC_SSH_TEST_DATA", data)
        .output()?;
    anyhow::ensure!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stdout)
    );
    Ok(())
}

#[tokio::test]
async fn agent_fixture_child() -> Result<()> {
    let Ok(json) = std::env::var("VC_SSH_TEST_PROFILE") else {
        return Ok(());
    };
    let profile: ServerProfile = serde_json::from_str(&json)?;
    let data = std::path::PathBuf::from(std::env::var("VC_SSH_TEST_DATA")?);
    let home = std::path::PathBuf::from(std::env::var("HOME")?);
    let known = KnownKeys::new(&data, Some(&home));
    let ssh = Transport::connect(
        &known,
        &ConnectPlan::new(profile, None, request("agent", None, false)),
    )
    .await?;
    assert!(ssh.probe(None).await?.hostname.is_some());
    ssh.close().await;
    Ok(())
}
