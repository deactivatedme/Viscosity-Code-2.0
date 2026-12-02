#![cfg(target_os = "linux")]
#[path = "support/fixture.rs"]
mod fixture;

use anyhow::{Context, Result};
use fixture::{Background, Fixture, high_port, key};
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

/// A connected manager on the fixture, with the events it emits.
async fn connected(
    fixture: &Fixture,
    profile: ServerProfile,
) -> Result<(
    std::sync::Arc<Manager>,
    String,
    mpsc::UnboundedReceiver<Event>,
    ServerFacts,
)> {
    let known = KnownKeys::new(&fixture.data, Some(&fixture.home));
    let sha = fingerprint(&known, &profile).await;
    let (send, events) = mpsc::unbounded_channel();
    let manager = Manager::new(
        known,
        Configuration::default(),
        "test".into(),
        move |event| {
            let _ = send.send(event);
        },
    );
    let id = profile.id.clone();
    let connection = manager
        .connect(ConnectPlan::new(
            profile,
            None,
            request(&id, Some(&sha), true),
        ))
        .await?;
    Ok((manager, connection.connection_id, events, connection.facts))
}

fn executable(path: &std::path::Path, script: &str) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::create_dir_all(path.parent().context("stand-in directory")?)?;
    fs::write(path, script)?;
    Ok(fs::set_permissions(
        path,
        fs::Permissions::from_mode(0o755),
    )?)
}

/// Stand-in CLIs, not the vendors' programs: the probe is checked for where it looks and
/// what it reads back.
#[tokio::test]
async fn facts_latency_tools_directories_and_terminal_list_come_from_the_server() -> Result<()> {
    let fixture = Fixture::new().await?;
    // Installed the way a user would: one in a per-user directory no login file names, one
    // in a directory only the login shell's profile adds.
    executable(
        &fixture.home.join(".local/bin/opencode"),
        "#!/bin/sh\necho 'opencode 9.9.9-standin'\n",
    )?;
    executable(
        &fixture.home.join("tools/bin/grok"),
        "#!/bin/sh\necho 'grok standin 1.2'\n",
    )?;
    executable(
        &fixture.home.join(".npm-global/bin/codex-acp"),
        "#!/bin/sh\nexit 3\n",
    )?;
    fs::write(
        fixture.home.join(".profile"),
        "PATH=\"$HOME/tools/bin:$PATH\"\nexport PATH\n",
    )?;
    // The keepalive interval a new profile gets: a measurement must not wait for it.
    let mut profile = fixture.profile("facts");
    profile.options.keepalive_secs = 30;
    let (manager, id, mut events, facts) = connected(&fixture, profile).await?;

    assert_eq!(facts.os.as_deref(), Some("Linux"));
    assert!(facts.cpu_count.is_some_and(|count| count > 0));
    assert!(facts.uptime_secs.is_some_and(|uptime| uptime > 0));
    assert!(facts.memory_available_kib.is_some());
    assert!(facts.disk_available_kib.is_some());
    assert!(facts.data_disk_total_kib.is_some_and(|total| total > 0));
    assert!(facts.data_disk_available_kib.is_some());
    let measured = facts.latency_ms.context("probe measured no latency")?;
    assert!(measured < 5_000, "{measured} ms on loopback");
    eprintln!("probe latency {measured} ms");

    let latency = manager.latency(&id).await?;
    assert!(latency.ssh_ms.is_some_and(|ms| ms < 5_000));
    eprintln!("ping latency {:?} ms", latency.ssh_ms);
    // Nothing is attached, so there is no host.hello to time.
    assert_eq!(latency.hello_ms, None);
    let published = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Some(Event::Latency(event)) = events.recv().await {
                break event;
            }
        }
    })
    .await?;
    assert_eq!(
        (published.connection_id, published.ssh_ms),
        (id.clone(), latency.ssh_ms)
    );

    let tools = manager.tools(&id).await?;
    let home = fixture.home.to_string_lossy().into_owned();
    let tool = |name: &str| {
        tools
            .tools
            .iter()
            .find(|tool| tool.name == name)
            .with_context(|| format!("{name} was not probed"))
    };
    assert_eq!(
        tool("opencode")?.path,
        Some(format!("{home}/.local/bin/opencode"))
    );
    assert_eq!(
        tool("opencode")?.version.as_deref(),
        Some("opencode 9.9.9-standin")
    );
    assert!(tool("opencode")?.diagnostic.is_none());
    assert_eq!(tool("grok")?.path, Some(format!("{home}/tools/bin/grok")));
    assert_eq!(tool("grok")?.version.as_deref(), Some("grok standin 1.2"));
    // Found, but it does not report a version.
    assert_eq!(
        tool("codex-acp")?.path,
        Some(format!("{home}/.npm-global/bin/codex-acp"))
    );
    assert_eq!(tool("codex-acp")?.version, None);
    assert!(tools.search_path.contains(&format!("{home}/tools/bin")));
    assert!(tools.search_path.contains(&format!("{home}/.bun/bin")));
    for agent in tools
        .tools
        .iter()
        .filter(|tool| tool.kind == ToolKind::Agent)
    {
        let missing = agent
            .diagnostic
            .as_ref()
            .is_some_and(|diagnostic| diagnostic.kind == "agent_cli_missing");
        assert_eq!(agent.path.is_none(), missing, "{}", agent.name);
    }
    assert!(
        tool("git")?
            .version
            .as_deref()
            .is_some_and(|v| v.contains("git"))
    );
    assert_eq!(tool("git")?.kind, ToolKind::Runtime);
    assert!(
        tool("sshd")?
            .version
            .as_deref()
            .is_some_and(|version| version.starts_with("OpenSSH_")),
        "{:?}",
        tool("sshd")?
    );
    assert_eq!(
        tools.user_session.is_some(),
        tool("systemctl")?.path.is_some()
    );

    // Project directories: the specific cause for each way one can be unusable.
    let project = fixture.home.join("project");
    fs::create_dir(&project)?;
    fs::write(fixture.home.join("file"), "")?;
    assert_eq!(
        manager
            .project_directory(&id, &format!("{home}/project/../project"))
            .await?,
        project.canonicalize()?.to_string_lossy()
    );
    let kind = |directory: &'static str| {
        let (manager, id, home) = (manager.clone(), id.clone(), home.clone());
        async move {
            manager
                .project_directory(&id, &format!("{home}/{directory}"))
                .await
                .err()
                .map(|error| error.0.kind)
        }
    };
    assert_eq!(kind("missing").await.as_deref(), Some("workdir_invalid"));
    assert_eq!(kind("file").await.as_deref(), Some("workdir_invalid"));
    use std::os::unix::fs::PermissionsExt;
    fs::create_dir(fixture.home.join("readonly"))?;
    fs::set_permissions(
        fixture.home.join("readonly"),
        fs::Permissions::from_mode(0o500),
    )?;
    // The superuser passes every mode check, but the kernel refuses write access to the
    // sysctl directories to every user, root included.
    let unwritable = if fixture.username != "root" {
        Some(format!("{home}/readonly"))
    } else {
        std::path::Path::new("/proc/sys")
            .is_dir()
            .then(|| "/proc/sys".to_owned())
    };
    match unwritable {
        Some(directory) => {
            let refused = manager
                .project_directory(&id, &directory)
                .await
                .err()
                .context("an unwritable directory was accepted")?;
            assert_eq!(refused.0.kind, "permission_denied");
            assert_eq!(
                refused.0.detail,
                format!("{directory} is not writable by the SSH user")
            );
            assert_eq!(
                RpcError::from(refused).code,
                vc_protocol::ErrorCode::PermissionDenied
            );
        }
        None => eprintln!(
            "SKIPPED facts_latency_tools_directories_and_terminal_list_come_from_the_server (unwritable-directory part): the fixture user is root and there is no /proc/sys"
        ),
    }

    // A terminal in a directory that does not exist is refused with that cause, not started.
    let refused = manager
        .spawn_terminal(RemoteTerminalSpawn {
            connection_id: id.clone(),
            directory: Some(format!("{home}/missing")),
            cols: 80,
            rows: 24,
        })
        .await
        .err()
        .context("terminal started in a missing directory")?;
    assert_eq!(refused.0.kind, "workdir_invalid");
    assert!(refused.0.detail.contains("missing"));
    assert!(manager.terminals(&id).await?.is_empty());
    let terminal = manager
        .spawn_terminal(RemoteTerminalSpawn {
            connection_id: id.clone(),
            directory: Some(project.to_string_lossy().into_owned()),
            cols: 80,
            rows: 24,
        })
        .await?;
    let listed = manager.terminals(&id).await?;
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].terminal_id, terminal.terminal_id);
    assert_eq!(
        listed[0].directory.as_deref(),
        Some(project.canonicalize()?.to_string_lossy().as_ref())
    );
    manager
        .terminal_write(RemoteTerminalWrite {
            connection_id: id.clone(),
            terminal_id: terminal.terminal_id.clone(),
            data: "exit\n".into(),
        })
        .await?;
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if let Some(Event::TerminalExit(_)) = events.recv().await {
                break;
            }
        }
    })
    .await?;
    // An exited terminal keeps its scrollback but is no longer running.
    assert!(manager.terminals(&id).await?.is_empty());
    assert!(manager.terminal_attach(terminal).await.is_ok());
    // No remote workspace is attached, so there is no daemon to ask.
    let error = manager
        .daemon_call(&id, "host.processes", serde_json::json!({}))
        .await
        .unwrap_err();
    assert_eq!(error.details.unwrap()["kind"], "helper_not_attached");
    manager.disconnect(&id).await?;
    Ok(())
}

/// The PATH a login shell would have is read without waiting for anything the user's profile
/// leaves running, and a profile that never returns is cut off.
#[tokio::test]
async fn tool_probe_is_not_held_by_what_the_login_profile_leaves_running() -> Result<()> {
    let fixture = Fixture::new().await?;
    let home = fixture.home.to_string_lossy().into_owned();
    executable(
        &fixture.home.join("tools/bin/grok"),
        "#!/bin/sh\necho 'grok standin 1.2'\n",
    )?;
    executable(
        &fixture.home.join(".local/bin/opencode"),
        "#!/bin/sh\necho 'opencode 9.9.9-standin'\n",
    )?;
    fs::write(
        fixture.home.join(".profile"),
        "PATH=\"$HOME/tools/bin:$PATH\"\nexport PATH\n",
    )?;
    // No project directory is configured for this server.
    let mut profile = fixture.profile("background");
    profile.options.default_dir = None;
    let (manager, id, _events, facts) = connected(&fixture, profile).await?;
    // Nothing was measured for a project directory, so nothing is reported for one.
    assert_eq!(
        (facts.disk_total_kib, facts.disk_available_kib),
        (None, None)
    );
    assert!(facts.data_disk_total_kib.is_some_and(|total| total > 0));
    assert!(facts.memory_total_kib.is_some());

    let timed = || async {
        let start = std::time::Instant::now();
        let tools = manager.tools(&id).await?;
        anyhow::Ok((tools, start.elapsed()))
    };
    let path = |tools: &ServerTools, name: &str| {
        tools
            .tools
            .iter()
            .find(|tool| tool.name == name)
            .and_then(|tool| tool.path.clone())
    };
    let (plain, baseline) = timed().await?;
    assert_eq!(path(&plain, "grok"), Some(format!("{home}/tools/bin/grok")));

    let background = Background::profile(&fixture.home, false)?;
    let (tools, took) = timed().await?;
    assert!(
        took < baseline + Duration::from_secs(3),
        "the probe took {took:?} with a job left running by the profile, {baseline:?} without"
    );
    // The login shell ran the profile, and its job is still running behind the probe.
    assert_eq!(background.running().len(), 1);
    assert_eq!(path(&tools, "grok"), Some(format!("{home}/tools/bin/grok")));
    assert_eq!(tools.search_path, plain.search_path);
    assert_eq!(
        tools
            .tools
            .iter()
            .map(|tool| (&tool.name, &tool.path, &tool.version))
            .collect::<Vec<_>>(),
        plain
            .tools
            .iter()
            .map(|tool| (&tool.name, &tool.path, &tool.version))
            .collect::<Vec<_>>()
    );
    drop(background);

    // A profile that never returns: its PATH stays unknown, the rest is still searched.
    let _hanging = Background::profile(&fixture.home, true)?;
    let (tools, took) = timed().await?;
    assert!(
        took > Duration::from_secs(4) && took < baseline + Duration::from_secs(10),
        "the probe took {took:?} with a profile that never returns, {baseline:?} without"
    );
    assert!(!tools.search_path.contains(&format!("{home}/tools/bin")));
    assert_eq!(
        path(&tools, "opencode"),
        Some(format!("{home}/.local/bin/opencode"))
    );
    assert_ne!(path(&tools, "grok"), Some(format!("{home}/tools/bin/grok")));
    // Cut off after five seconds, the login shell took what it was running with it.
    assert_eq!(_hanging.running(), Vec::<u32>::new());
    manager.disconnect(&id).await?;
    Ok(())
}

/// The connection closes while the probe is asking a tool for its version: the script ends
/// on its next line of output and still removes its temporary file.
#[tokio::test]
async fn tool_probe_interrupted_by_a_closed_connection_leaves_no_temporary_file() -> Result<()> {
    let fixture = Fixture::new().await?;
    let started = fixture.home.join("claude.started");
    // The first tool asked for. A stand-in, slow enough to be interrupted, in the directory
    // that leads the fixture's PATH.
    executable(
        &fixture.dir.path().join("bin/claude"),
        "#!/bin/sh\n: >\"$HOME/claude.started\"\nsleep 3\necho 'claude standin'\n",
    )?;
    let (manager, id, _events, _) = connected(&fixture, fixture.profile("interrupted")).await?;
    let temporary = fixture.dir.path().join("tmp");
    let files = || anyhow::Ok(fs::read_dir(&temporary)?.count());
    assert_eq!(files()?, 0);
    let probe = tokio::spawn({
        let (manager, id) = (manager.clone(), id.clone());
        async move { manager.tools(&id).await }
    });
    tokio::time::timeout(Duration::from_secs(20), async {
        while !started.exists() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .context("the probe never asked the stand-in for its version")?;
    assert_eq!(files()?, 1, "the probe holds one temporary file");
    manager.disconnect(&id).await?;
    assert!(probe.await?.is_err(), "the probe outlived its connection");
    tokio::time::timeout(Duration::from_secs(15), async {
        while files()? != 0 {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        anyhow::Ok(())
    })
    .await
    .context("the interrupted probe left its temporary file behind")??;
    Ok(())
}

/// Password authentication against the private sshd, whose accounts file is the fixture's
/// own. The password is given per connection and is not kept for a reconnect.
#[tokio::test]
async fn password_authentication_connects_and_a_wrong_password_names_authentication() -> Result<()>
{
    let mut fixture = Fixture::new().await?;
    // New on every run: while this test runs, the fixture sshd lets this account in with it.
    let password = format!("fixture {}", hex::encode(rand::random::<[u8; 16]>()));
    let password = password.as_str();
    if !fixture.password_login(password)? {
        eprintln!(
            "SKIPPED password_authentication: needs root, unshare and openssl to give the private sshd its own accounts file"
        );
        return Ok(());
    }
    fixture.start(false).await?;
    let known = KnownKeys::new(&fixture.data, Some(&fixture.home));
    let mut profile = fixture.profile("password");
    profile.options.auth_method = SshAuth::Password;
    profile.options.key_path = None;
    profile.options.auto_reconnect = true;
    let sha = fingerprint(&known, &profile).await;
    let attempt = |password: Option<&str>| {
        let mut request = request("password", Some(&sha), true);
        request.password = password.map(|password| Secret::new(password.to_owned()));
        ConnectPlan::new(profile.clone(), None, request)
    };
    let missing = Transport::connect(&known, &attempt(None))
        .await
        .err()
        .context("connected without a password")?;
    assert_eq!(missing.0.kind, "auth_failed");
    assert!(
        missing.0.detail.contains("Password is required"),
        "{missing}"
    );
    let wrong = Transport::connect(&known, &attempt(Some("not the fixture password")))
        .await
        .err()
        .context("connected with a wrong password")?;
    assert_eq!(wrong.0.kind, "auth_failed");
    assert_eq!(wrong.0.summary, "SSH authentication failed");
    assert!(wrong.0.detail.contains("Tried password"), "{wrong}");
    assert!(!format!("{wrong:?}").contains("not the fixture password"));

    let ssh = Transport::connect(&known, &attempt(Some(password))).await?;
    let whoami = ssh
        .exec(&["id".into(), "-un".into()], None, Duration::from_secs(5))
        .await?;
    assert_eq!(
        String::from_utf8_lossy(&whoami.stdout).trim(),
        fixture.username
    );
    ssh.close().await;

    let (send, mut events) = mpsc::unbounded_channel();
    let manager = Manager::new(
        known,
        Configuration::default(),
        "test".into(),
        move |event| {
            let _ = send.send(event);
        },
    );
    let connection = manager.connect(attempt(Some(password))).await?;
    assert_eq!(connection.facts.os.as_deref(), Some("Linux"));
    // The password was not kept: when the connection drops there is nothing to reconnect
    // with, so the profile's automatic reconnect does not apply and the user is asked again.
    fixture.stop();
    let ended = tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            match events.recv().await {
                Some(Event::State(state)) if state.state == "reconnecting" => {
                    anyhow::bail!("a password connection tried to reconnect")
                }
                Some(Event::State(state)) if state.state == "disconnected" => return Ok(state),
                Some(_) => {}
                None => anyhow::bail!("the manager stopped reporting"),
            }
        }
    })
    .await??;
    assert_eq!(
        ended.diagnostic.map(|cause| cause.kind).as_deref(),
        Some("disconnected")
    );
    Ok(())
}

#[tokio::test]
async fn forwarding_refused_by_sshd_and_a_closed_destination_have_their_own_causes() -> Result<()> {
    let fixture = Fixture::new().await?;
    let (manager, id, _events, _) = connected(&fixture, fixture.profile("closed")).await?;
    let add = |connection: &str, port| TunnelAdd {
        connection_id: connection.into(),
        local_port: 0,
        remote_host: "127.0.0.1".into(),
        remote_port: port,
        label: None,
    };
    let closed = manager.tunnel_add(add(&id, high_port()?)).await?;
    let diagnostic = closed.diagnostic.context("no diagnostic")?;
    assert_eq!(diagnostic.kind, "forward_target_closed");
    assert!(!diagnostic.suggestion.is_empty());
    manager.disconnect(&id).await?;

    let mut fixture = Fixture::new().await?;
    fixture.sshd_options = "AllowTcpForwarding no\n".into();
    fixture.start(false).await?;
    let listening = TcpListener::bind(("127.0.0.1", 0)).await?;
    let (manager, id, _events, _) = connected(&fixture, fixture.profile("prohibited")).await?;
    let refused = manager
        .tunnel_add(add(&id, listening.local_addr()?.port()))
        .await?;
    assert_eq!(refused.state, "unreachable");
    let diagnostic = refused.diagnostic.context("no diagnostic")?;
    assert_eq!(diagnostic.kind, "forwarding_prohibited");
    assert!(diagnostic.suggestion.contains("AllowTcpForwarding"));
    manager.disconnect(&id).await?;
    Ok(())
}

#[tokio::test]
async fn a_key_rejected_after_it_worked_is_reported_as_expired_authentication() -> Result<()> {
    let mut fixture = Fixture::new().await?;
    let mut profile = fixture.profile("expired");
    profile.options.auto_reconnect = true;
    let (_manager, _id, mut events, _) = connected(&fixture, profile).await?;
    // The server stops accepting the key and drops the connection.
    fs::write(fixture.dir.path().join("authorized"), "")?;
    fixture.start(false).await?;
    let last = tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            if let Some(Event::State(state)) = events.recv().await
                && state.state == "disconnected"
            {
                break state;
            }
        }
    })
    .await?;
    let diagnostic = last.diagnostic.context("no diagnostic")?;
    assert_eq!(diagnostic.kind, "auth_expired");
    assert_eq!(diagnostic.summary, "SSH authentication expired");
    assert!(diagnostic.detail.contains("publickey"));
    Ok(())
}
