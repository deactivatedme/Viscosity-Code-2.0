#![forbid(unsafe_code)]

mod log;
mod server;

use anyhow::{Context, Result};
use clap::Parser;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    net::Ipv4Addr,
    path::{Path, PathBuf},
};
use tokio::net::TcpListener;
use vc_host::{Host, HostConfig};
use vc_protocol::PROTOCOL_VERSION;

#[derive(Parser)]
#[command(version, about)]
struct Args {
    #[arg(long, default_value_t = 0)]
    port: u16,
    #[arg(long)]
    data_dir: Option<PathBuf>,
    #[arg(long)]
    root: Vec<PathBuf>,
    #[arg(long)]
    allow_origin: Vec<String>,
    #[arg(long)]
    token_file: Option<PathBuf>,
    #[arg(long, conflicts_with = "token_file")]
    token_stdin: bool,
    #[arg(long)]
    helper_binary: Option<PathBuf>,
    #[arg(long)]
    insecure_memory_secrets: bool,
    /// Conformance testing only: send Devin API requests to this http:// loopback URL instead
    /// of Devin's documented host, and poll tracked sessions every second. Needs
    /// `--insecure-memory-secrets`, so no key from the OS credential store is ever sent there.
    #[arg(long, requires = "insecure_memory_secrets")]
    devin_test_endpoint: Option<String>,
}

/// A daemon started by a service manager has that manager's environment, not the PATH the
/// user's shell would give it. Before it starts such a unit, the desktop's helper records the
/// PATH it searched for tools in `<data_dir>/daemon.path`. Directories recorded there that
/// this process's PATH lacks are appended, and empty entries it has are dropped, by starting
/// this program again in place (same PID): a running process cannot safely change its own
/// environment.
#[cfg(unix)]
fn adopt_recorded_path(data_dir: &Path) {
    use std::os::unix::process::CommandExt;
    let file = data_dir.join("daemon.path");
    let small = std::fs::symlink_metadata(&file)
        .is_ok_and(|metadata| metadata.is_file() && metadata.len() <= 64 * 1024);
    // No record: nothing to add, and an empty entry is still dropped.
    let recorded = small
        .then(|| std::fs::read_to_string(&file).ok())
        .flatten()
        .unwrap_or_default();
    let Some(path) = merged_path(std::env::var_os("PATH"), &recorded) else {
        return;
    };
    let Ok(program) = std::env::current_exe() else {
        return;
    };
    // `exec` returns only when the program could not be started again.
    let error = vc_platform::raw_command(program)
        .args(std::env::args_os().skip(1))
        .env("PATH", path)
        .exec();
    eprintln!("Could not restart with the PATH recorded in daemon.path: {error}");
}

/// `current` without its empty entries and with the absolute directories of `recorded` it
/// lacks appended, or `None` when that changes nothing (also the case after the restart
/// above). An empty entry means the current directory to whoever searches the PATH, so none
/// is ever kept or produced.
#[cfg(unix)]
fn merged_path(current: Option<std::ffi::OsString>, recorded: &str) -> Option<std::ffi::OsString> {
    let original = current
        .as_deref()
        .map(|path| std::env::split_paths(path).collect::<Vec<_>>());
    let mut search = original
        .iter()
        .flatten()
        .filter(|directory| !directory.as_os_str().is_empty())
        .cloned()
        .collect::<Vec<_>>();
    for directory in std::env::split_paths(recorded.trim()) {
        if directory.is_absolute() && !search.contains(&directory) {
            search.push(directory);
        }
    }
    if original.as_ref().unwrap_or(&Vec::new()) == &search {
        return None;
    }
    if search.is_empty() {
        // The PATH was nothing but empty entries: what is searched when there is no PATH.
        search = vec!["/usr/bin".into(), "/bin".into()];
    }
    std::env::join_paths(search).ok()
}

/// Every log line the daemon writes goes through the one redactor (`vc_secrets::scrub`).
fn redacted_stderr() -> vc_secrets::Redacting<std::io::Stderr> {
    vc_secrets::Redacting(std::io::stderr())
}

#[tokio::main]
async fn main() -> Result<()> {
    if std::env::args_os()
        .nth(1)
        .is_some_and(|argument| argument == "permission-mcp" || argument == "--permission-mcp")
    {
        let endpoint = vc_agents::permission_mcp::endpoint_from_env()
            .context("Missing permission bridge endpoint")?;
        vc_agents::permission_mcp::run(endpoint).await?;
        return Ok(());
    }
    let args = Args::parse();
    // A session daemon logs to the SSH channel that owns it.
    if args.token_stdin {
        tracing_subscriber::fmt()
            .with_writer(redacted_stderr)
            .init();
    }
    let data_dir = args.data_dir.map(Ok).unwrap_or_else(|| {
        dirs::data_dir()
            .map(|dir| dir.join("viscosity-code/daemon"))
            .context("Platform data directory is unavailable")
    })?;
    // Two daemons must never share one store, whichever way either was started.
    std::fs::create_dir_all(&data_dir)?;
    #[cfg(unix)]
    if !args.token_stdin {
        adopt_recorded_path(&data_dir);
    }
    let lock = lock_data_dir(&data_dir, args.token_stdin)?;
    // A daemon that outlives its starter keeps its own bounded log, opened only once the
    // lock shows the file is not another daemon's.
    if !args.token_stdin {
        match log::RotatingLog::open(data_dir.join("daemon.log"), log::LIMIT) {
            Ok(file) => {
                use std::io::IsTerminal;
                use tracing_subscriber::fmt::writer::{BoxMakeWriter, MakeWriterExt};
                let file = std::sync::Mutex::new(file);
                // Run by hand in a terminal, the daemon shows there what it logs.
                let writer = if std::io::stderr().is_terminal() {
                    BoxMakeWriter::new(file.and(redacted_stderr))
                } else {
                    BoxMakeWriter::new(file)
                };
                tracing_subscriber::fmt()
                    .with_ansi(false)
                    .with_writer(writer)
                    .init()
            }
            Err(error) => {
                tracing_subscriber::fmt()
                    .with_writer(redacted_stderr)
                    .init();
                tracing::warn!(%error, "Could not open daemon.log; logging to stderr");
            }
        }
    }
    // Without a stdin token the daemon outlives whoever started it and records how to reach it.
    let state = (!args.token_stdin).then(|| data_dir.join("daemon.json"));
    let (stdin_hash, stdin_closed) = if args.token_stdin {
        let (hash, closed) = read_stdin_token().await?;
        (Some(hash), Some(closed))
    } else {
        (None, None)
    };
    let (token_hash, token_file) = match stdin_hash {
        Some(hash) => (hash, None),
        None => token(&data_dir, args.token_file)?,
    };
    let config = HostConfig {
        launch_path: None,
        data_dir: data_dir.clone(),
        allowed_roots: (!args.root.is_empty()).then_some(args.root),
        host_version: env!("CARGO_PKG_VERSION").into(),
        remote: vc_host::RemoteConfiguration {
            binaries: args
                .helper_binary
                .map(|path| {
                    (
                        format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH),
                        path,
                    )
                })
                .into_iter()
                .collect(),
            origins: args.allow_origin.clone(),
        },
    };
    let host = if args.insecure_memory_secrets {
        eprintln!(
            "Warning: insecure process-memory credential storage is enabled for this daemon."
        );
        Host::new_with_memory_secrets(config)?
    } else {
        Host::new(config)?
    };
    // The desktop writes the server profile's project directories here before it attaches.
    host.restrict_to_roots_file(data_dir.join("daemon.roots"));
    if let Some(endpoint) = &args.devin_test_endpoint {
        eprintln!("Warning: Devin API requests go to the test endpoint {endpoint}, not to Devin.");
        host.devin_endpoint(endpoint, std::time::Duration::from_secs(1))
            .map_err(|error| anyhow::anyhow!(error.message))?;
    }
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, args.port)).await?;
    tracing::info!(
        port = listener.local_addr()?.port(),
        pid = std::process::id(),
        version = env!("CARGO_PKG_VERSION"),
        "viscosityd listening on loopback"
    );
    let signal = shutdown_signal(state.is_some())?;
    let shutdown = async {
        match stdin_closed {
            Some(closed) => tokio::select! {
                signal = signal => signal,
                _ = closed => Ok(()),
            },
            None => signal.await,
        }
    };
    if let Some(path) = &state {
        // Holding the lock means whatever is recorded here belongs to a daemon that is gone.
        if let Ok(stale) = std::fs::read(path) {
            tracing::warn!(
                "Replacing daemon.json left by a daemon that did not shut down cleanly: {}",
                String::from_utf8_lossy(&stale)
            );
        }
        write_private(
            path,
            json!({
                "port": listener.local_addr()?.port(), "pid": std::process::id(),
                "protocolVersion": PROTOCOL_VERSION, "instanceId": host.instance_id(),
            })
            .to_string()
            .as_bytes(),
        )?;
    }
    use std::io::Write;
    let mut stdout = std::io::stdout().lock();
    writeln!(
        stdout,
        "{}",
        json!({
            "type": "listening", "port": listener.local_addr()?.port(),
            "protocolVersion": PROTOCOL_VERSION, "tokenFile": token_file,
        })
    )?;
    stdout.flush()?;
    drop(stdout);
    let mode = if args.token_stdin {
        "session"
    } else {
        "persistent"
    };
    host.record_daemon("started", json!({"pid": std::process::id(), "mode": mode}))
        .map_err(|error| anyhow::anyhow!(error.message))?;
    let served = server::serve(
        listener,
        host.clone(),
        token_hash,
        args.allow_origin,
        shutdown,
    )
    .await;
    let ended = host.shutdown();
    if let Err(error) = host.record_daemon(
        "stopped",
        json!({"pid": std::process::id(), "mode": mode, "processTreesEnded": ended}),
    ) {
        tracing::warn!(%error, "Could not record the daemon stop in the audit log");
    }
    // The host's subsystems end before the record goes: removing it is the last step.
    drop(host);
    if let Some(path) = &state {
        let _ = std::fs::remove_file(path);
    }
    drop(lock);
    served?;
    Ok(())
}

/// Takes the exclusive lock on the data directory and records its holder in the lock file.
fn lock_data_dir(data_dir: &Path, session: bool) -> Result<std::fs::File> {
    use std::io::Write;
    let path = data_dir.join("daemon.lock");
    // Not truncated on open: until the lock is held the contents belong to its holder.
    let mut lock = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(&path)?;
    if !acquired(&lock)? {
        // A holder that has only just taken the lock gets time to record itself.
        std::thread::sleep(std::time::Duration::from_millis(100));
        let holder = std::fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
            .unwrap_or_default();
        let held_by_session = holder["session"] == true;
        // A session daemon lives on one SSH channel. A newer session start means that channel
        // is gone for its client, even while the server has not noticed (a half-open
        // connection), so the newer one replaces it. A persistent daemon is never replaced.
        if !(session && held_by_session && take_over(&lock, holder["pid"].as_u64())?) {
            anyhow::bail!(
                "Another viscosityd is already running on data directory {}{}",
                data_dir.display(),
                holder["pid"]
                    .as_u64()
                    .map(|pid| format!(
                        " (PID {pid}, {} mode)",
                        if held_by_session {
                            "session"
                        } else {
                            "persistent"
                        }
                    ))
                    .unwrap_or_default()
            );
        }
    }
    lock.set_len(0)?;
    lock.write_all(
        json!({ "pid": std::process::id(), "session": session })
            .to_string()
            .as_bytes(),
    )?;
    Ok(lock)
}

fn acquired(lock: &std::fs::File) -> Result<bool> {
    match lock.try_lock() {
        Ok(()) => Ok(true),
        Err(std::fs::TryLockError::WouldBlock) => Ok(false),
        Err(std::fs::TryLockError::Error(error)) => {
            Err(error).context("Could not lock the data directory")
        }
    }
}

/// Ends the session daemon that holds `lock`, then takes the lock. The pid comes from the lock
/// file, which only the holder of the lock writes.
#[cfg(unix)]
fn take_over(lock: &std::fs::File, pid: Option<u64>) -> Result<bool> {
    use rustix::process::{Pid, Signal, kill_process};
    let Some(pid) = pid.and_then(|pid| i32::try_from(pid).ok()) else {
        return Ok(false);
    };
    let Some(holder) = Pid::from_raw(pid).filter(|_| pid > 1) else {
        return Ok(false);
    };
    for signal in [Signal::TERM, Signal::KILL] {
        // An error means the holder is already gone; the lock then frees by itself.
        let _ = kill_process(holder, signal);
        for _ in 0..100 {
            if acquired(lock)? {
                tracing::warn!("Replaced the session daemon with PID {pid}");
                return Ok(true);
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }
    Ok(false)
}
#[cfg(not(unix))]
fn take_over(_: &std::fs::File, _: Option<u64>) -> Result<bool> {
    Ok(false)
}

async fn read_stdin_token() -> Result<([u8; 32], tokio::sync::oneshot::Receiver<()>)> {
    use std::io::{BufRead, Read};
    let (key, hash) = tokio::sync::oneshot::channel();
    let (ended, closed) = tokio::sync::oneshot::channel();
    std::thread::Builder::new()
        .name("viscosityd-stdin".into())
        .spawn(move || {
            let mut input = std::io::stdin().lock();
            let mut line = String::new();
            if input.by_ref().take(4097).read_line(&mut line).is_err() {
                return;
            }
            let secret = vc_protocol::Secret::new(line);
            let Some(value) = secret.expose().strip_suffix('\n') else {
                return;
            };
            let value = value.strip_suffix('\r').unwrap_or(value);
            if !(32..=4096).contains(&value.len()) {
                return;
            }
            vc_secrets::remember(value);
            if key.send(Sha256::digest(value.as_bytes()).into()).is_err() {
                return;
            }
            drop(secret);
            let _ = std::io::copy(&mut input, &mut std::io::sink());
            let _ = ended.send(());
        })?;
    Ok((
        hash.await
            .context("Expected a newline-terminated token on stdin (32–4096 bytes)")?,
        closed,
    ))
}

fn token(data_dir: &Path, path: Option<PathBuf>) -> Result<([u8; 32], Option<PathBuf>)> {
    if let Ok(token) = std::env::var("VISCOSITYD_TOKEN")
        && token.chars().count() >= 32
    {
        vc_secrets::remember(&token);
        return Ok((Sha256::digest(token.as_bytes()).into(), None));
    }
    let path = path.unwrap_or_else(|| data_dir.join("daemon.token"));
    let token = hex::encode(rand::random::<[u8; 32]>());
    vc_secrets::remember(&token);
    write_private(&path, token.as_bytes())?;
    Ok((Sha256::digest(token.as_bytes()).into(), Some(path)))
}

/// Atomically replaces `path` with owner-only contents.
fn write_private(path: &Path, contents: &[u8]) -> Result<()> {
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(parent)?;
    use std::io::Write;
    let mut file = tempfile::NamedTempFile::new_in(parent)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.as_file()
            .set_permissions(std::fs::Permissions::from_mode(0o600))?;
    }
    file.write_all(contents)?;
    file.as_file().sync_all()?;
    file.persist(path).map_err(|error| error.error)?;
    Ok(())
}

fn shutdown_signal(detached: bool) -> Result<impl Future<Output = std::io::Result<()>>> {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let mut terminate = signal(SignalKind::terminate())?;
        let mut interrupt = signal(SignalKind::interrupt())?;
        // A registered handler replaces the default action, so a daemon that outlives the
        // SSH session that started it is not ended by that session's hangup.
        let hangup = detached.then(|| signal(SignalKind::hangup())).transpose()?;
        Ok(async move {
            let _hangup = hangup;
            tokio::select! {
                _ = terminate.recv() => {},
                _ = interrupt.recv() => {},
            }
            Ok(())
        })
    }
    #[cfg(not(unix))]
    {
        let _ = detached;
        Ok(tokio::signal::ctrl_c())
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::{Args, merged_path};
    use clap::Parser;

    #[test]
    fn the_devin_test_endpoint_needs_memory_secrets() {
        let endpoint = ["viscosityd", "--devin-test-endpoint", "http://127.0.0.1:9"];
        assert!(Args::try_parse_from(endpoint).is_err());
        assert!(
            Args::try_parse_from([&endpoint[..], &["--insecure-memory-secrets"]].concat()).is_ok()
        );
    }

    #[test]
    fn recorded_path_never_adds_an_empty_entry() {
        let merged = |current: Option<&str>, recorded| {
            merged_path(current.map(Into::into), recorded)
                .map(|path| path.to_string_lossy().into_owned())
        };
        // Started with no PATH, or an empty one: only the recorded directories.
        assert_eq!(merged(None, "/a:/b\n").as_deref(), Some("/a:/b"));
        assert_eq!(merged(Some(""), "/a:/b").as_deref(), Some("/a:/b"));
        // Empty and relative recorded entries are not adopted.
        assert_eq!(
            merged(Some("/usr/bin"), ":/a::bin:/usr/bin:").as_deref(),
            Some("/usr/bin:/a")
        );
        // An empty entry the daemon was started with does not survive the restart.
        assert_eq!(
            merged(Some(":/usr/bin:"), "/a").as_deref(),
            Some("/usr/bin:/a")
        );
        // Also when nothing is missing, or nothing is recorded.
        assert_eq!(
            merged(Some(":/usr/bin"), "/usr/bin").as_deref(),
            Some("/usr/bin")
        );
        assert_eq!(
            merged(Some("/usr/bin::/a"), "").as_deref(),
            Some("/usr/bin:/a")
        );
        // Nothing but empty entries: the system directories, and then no further restart.
        for empty in ["", ":"] {
            assert_eq!(merged(Some(empty), "").as_deref(), Some("/usr/bin:/bin"));
        }
        assert_eq!(merged(Some("/usr/bin:/bin"), ""), None);
        // Nothing missing: no restart.
        assert_eq!(merged(Some("/usr/bin:/a"), "/a:/usr/bin"), None);
        assert_eq!(merged(Some("/usr/bin"), ""), None);
        assert_eq!(merged(None, ""), None);
    }
}
