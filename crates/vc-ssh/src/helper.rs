use crate::{
    Exec, Transport,
    diagnostic::{self, Failure, Result, failure, timed},
    transport::{SshChannel, USER_PATH, capped, quote_argv},
    tunnel::{Tunnel, internal},
};
use futures_util::{SinkExt, StreamExt};
use russh::ChannelMsg;
use russh_sftp::{client::SftpSession, protocol::FileAttributes};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, path::PathBuf, sync::Arc, time::Duration};
use tokio::{sync::oneshot, time::Instant};
use tokio_tungstenite::{WebSocketStream, client_async, connect_async, tungstenite::Message};
use vc_protocol::{
    DaemonLog, DaemonManager, DaemonStatus, HelloResult, HelperInstalled, HelperRemoved,
    HelperStatus, PROTOCOL_VERSION, RpcError, Secret, ServerAttached, ServerFacts,
};

/// The `systemd --user` unit that owns the persistent daemon when a server has one installed.
const UNIT: &str = "viscosityd.service";

#[derive(Default)]
pub struct Configuration {
    pub binaries: BTreeMap<String, PathBuf>,
    pub origins: Vec<String>,
}

struct Paths {
    root: String,
    bin: String,
    executable: String,
    version: String,
    data: String,
    home: String,
}

impl Paths {
    async fn find(transport: &Transport, version: &str) -> Result<Self> {
        if version.is_empty()
            || !version
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b".+-".contains(&c))
        {
            return Err(failure("protocol", "Invalid helper version"));
        }
        let home = command(transport, &["sh", "-c", "printf '%s' \"$HOME\""]).await?;
        let home =
            String::from_utf8(home).map_err(|_| failure("protocol", "Remote HOME is not UTF-8"))?;
        if !home.starts_with('/') || home.contains('\0') || home == "/" {
            return Err(failure(
                "protocol",
                "Remote HOME must be an absolute directory",
            ));
        }
        let root = format!("{}/.viscosity-code", home.trim_end_matches('/'));
        let bin = format!("{root}/bin");
        Ok(Self {
            executable: format!("{bin}/viscosityd-{version}"),
            version: format!("{bin}/version"),
            data: format!("{root}/daemon"),
            root,
            bin,
            home,
        })
    }
    async fn check_dirs(&self, sftp: &SftpSession) -> Result<()> {
        for path in [&self.root, &self.bin, &self.data] {
            if let Some(metadata) = metadata(sftp, path).await?
                && !metadata.is_dir()
            {
                return Err(failure(
                    "protocol",
                    format!("Managed helper directory is not a directory: {path}"),
                ));
            }
        }
        Ok(())
    }
}

fn operation(error: russh_sftp::client::error::Error) -> Failure {
    use russh_sftp::{client::error::Error, protocol::StatusCode};
    let kind = match &error {
        Error::Status(status) if status.status_code == StatusCode::PermissionDenied => {
            "permission_denied"
        }
        _ => "protocol",
    };
    failure(kind, format!("SFTP: {error}"))
}

async fn metadata(sftp: &SftpSession, path: &str) -> Result<Option<FileAttributes>> {
    use russh_sftp::{client::error::Error, protocol::StatusCode};
    match sftp.symlink_metadata(path).await {
        Ok(metadata) => Ok(Some(metadata)),
        Err(Error::Status(status)) if status.status_code == StatusCode::NoSuchFile => Ok(None),
        Err(error) => Err(operation(error)),
    }
}

async fn sftp(transport: &Transport) -> Result<SftpSession> {
    timed(Duration::from_secs(10), async {
        let channel = transport.channel().await?;
        channel.request_subsystem(true, "sftp").await?;
        SftpSession::new(channel.into_stream())
            .await
            .map_err(operation)
    })
    .await
}

async fn exec(transport: &Transport, command: &[&str]) -> Result<Exec> {
    transport
        .exec(
            &command
                .iter()
                .map(|arg| (*arg).to_owned())
                .collect::<Vec<_>>(),
            None,
            Duration::from_secs(15),
        )
        .await
}

async fn command(transport: &Transport, command: &[&str]) -> Result<Vec<u8>> {
    let result = exec(transport, command).await?;
    if result.exit_code == Some(0) {
        Ok(result.stdout)
    } else {
        Err(diagnostic::command_failure(
            command[0],
            &String::from_utf8_lossy(&result.stderr),
        ))
    }
}

fn platform(facts: &ServerFacts) -> (String, String) {
    let os = facts.os.as_deref().unwrap_or("unknown").to_lowercase();
    let arch = match facts.arch.as_deref() {
        Some("aarch64" | "arm64") => "aarch64",
        Some(arch) => arch,
        None => "unknown",
    };
    (os, arch.into())
}

async fn matching_binary(
    configuration: &Configuration,
    facts: &ServerFacts,
) -> Option<(PathBuf, u64)> {
    let (os, arch) = platform(facts);
    let path = configuration.binaries.get(&format!("{os}-{arch}"))?;
    let metadata = tokio::fs::metadata(path).await.ok()?;
    metadata.is_file().then_some((path.clone(), metadata.len()))
}

/// `running` is whether this connection holds a session helper; `None` asks the server
/// whether the persistent daemon is running, attached or not.
pub async fn status(
    transport: &Transport,
    config: &Configuration,
    version: &str,
    facts: &ServerFacts,
    running: Option<bool>,
) -> Result<HelperStatus> {
    let paths = Paths::find(transport, version).await?;
    let sftp = sftp(transport).await?;
    paths.check_dirs(&sftp).await?;
    let running = match running {
        Some(running) => running,
        None => known(discover(transport, &sftp, &paths).await?)?.is_some(),
    };
    let installed = metadata(&sftp, &paths.executable)
        .await?
        .is_some_and(|meta| meta.is_regular());
    let recorded = match metadata(&sftp, &paths.version).await? {
        Some(meta) if meta.is_regular() && meta.size.is_some_and(|size| size <= 1024) => {
            Some(sftp.read(paths.version.as_str()).await.map_err(operation)?)
        }
        _ => None,
    };
    let installed_version = recorded
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .map(|text| text.trim().to_owned());
    let local = matching_binary(config, facts).await;
    Ok(HelperStatus {
        installed,
        compatible: installed_version
            .as_ref()
            .map(|found| found == version && installed),
        installed_version,
        path: paths.executable,
        running,
        binary_name: local.as_ref().and_then(|(path, _)| {
            path.file_name()
                .map(|name| name.to_string_lossy().into_owned())
        }),
        binary_size: local.map(|(_, bytes)| bytes),
    })
}

pub async fn install(
    transport: &Transport,
    config: &Configuration,
    version: &str,
    facts: &ServerFacts,
    running: Option<bool>,
) -> std::result::Result<HelperInstalled, vc_protocol::RpcError> {
    let Some((local, size)) = matching_binary(config, facts).await else {
        let (os, arch) = platform(facts);
        return Err(vc_protocol::RpcError::unsupported(format!(
            "No helper build available for {os}-{arch}"
        )));
    };
    let bytes = tokio::fs::read(&local).await.map_err(Failure::from)?;
    if bytes.len() as u64 != size {
        return Err(failure("protocol", "Local helper changed during installation").into());
    }
    let paths = Paths::find(transport, version).await?;
    let sftp = sftp(transport).await?;
    paths.check_dirs(&sftp).await?;
    for directory in [&paths.root, &paths.bin] {
        if metadata(&sftp, directory).await?.is_none() {
            command(transport, &["mkdir", "-m", "700", "--", directory]).await?;
        }
        sftp.set_metadata(
            directory.as_str(),
            FileAttributes {
                permissions: Some(0o700),
                ..Default::default()
            },
        )
        .await
        .map_err(operation)?;
    }
    let temporary = format!("{}.{}.tmp", paths.executable, uuid::Uuid::new_v4());
    let outcome = async {
        sftp.write(temporary.as_str(), &bytes)
            .await
            .map_err(operation)?;
        let remote = sftp.metadata(temporary.as_str()).await.map_err(operation)?;
        if remote.size != Some(size) {
            return Err(failure("protocol", "Uploaded helper size differs"));
        }
        let hash_verified = facts.os.as_deref() == Some("Linux")
            && transport
                .exec(
                    &[
                        "sh".into(),
                        "-c".into(),
                        "command -v sha256sum >/dev/null 2>&1".into(),
                    ],
                    None,
                    Duration::from_secs(10),
                )
                .await?
                .exit_code
                == Some(0);
        if hash_verified {
            let remote = command(transport, &["sha256sum", "--", &temporary]).await?;
            let digest = hex::encode(Sha256::digest(&bytes));
            if String::from_utf8_lossy(&remote).split_whitespace().next() != Some(&digest) {
                return Err(failure("protocol", "Uploaded helper SHA-256 differs"));
            }
        }
        sftp.set_metadata(
            temporary.as_str(),
            FileAttributes {
                permissions: Some(0o755),
                ..Default::default()
            },
        )
        .await
        .map_err(operation)?;
        rename(&sftp, &temporary, &paths.executable).await?;
        let stamp_tmp = format!("{}.{}.tmp", paths.version, uuid::Uuid::new_v4());
        sftp.write(stamp_tmp.as_str(), version.as_bytes())
            .await
            .map_err(operation)?;
        let stamp = rename(&sftp, &stamp_tmp, &paths.version).await;
        if stamp.is_err() {
            let _ = sftp.remove_file(stamp_tmp.as_str()).await;
        }
        stamp?;
        Ok(hash_verified)
    }
    .await;
    if outcome.is_err() {
        let _ = sftp.remove_file(temporary.as_str()).await;
    }
    let hash_verified = outcome?;
    Ok(HelperInstalled {
        status: status(transport, config, version, facts, running).await?,
        hash_verified,
    })
}

async fn rename(sftp: &SftpSession, source: &str, destination: &str) -> Result<()> {
    if !sftp
        .posix_rename(source, destination)
        .await
        .map_err(operation)?
    {
        sftp.rename(source, destination).await.map_err(operation)?;
    }
    Ok(())
}

/// The persistent daemon recorded in `<data>/daemon.json`, as it answered `host.hello`.
struct Daemon {
    port: u16,
    pid: u32,
    token: Secret,
    hello: serde_json::Value,
}

enum Found {
    /// The recorded port answered `host.hello` with the recorded instance id.
    Running(Daemon),
    Stopped,
    /// The recorded port is open and a process has the recorded pid, but nothing answered as
    /// the recorded daemon: it may be busy, or both numbers may belong to something else now.
    Unknown(u32),
    /// A daemon answered on the recorded port, but not as the one recorded: it rejected the
    /// token stored beside the record, or it is a different instance.
    Mismatched(String),
}

/// A small regular file, or `None` when it is absent or is anything else.
async fn small_file(sftp: &SftpSession, path: &str) -> Result<Option<Vec<u8>>> {
    match metadata(sftp, path).await? {
        Some(meta) if meta.is_regular() && meta.size.is_some_and(|size| size <= 4096) => {
            Ok(Some(sftp.read(path).await.map_err(operation)?))
        }
        _ => Ok(None),
    }
}

/// Finds the persistent daemon by asking it, never by its process name: a daemon is running
/// only when the recorded port answers as the recorded instance, and is stopped only when the
/// record is gone, the port is closed or no process has the recorded pid.
async fn discover(transport: &Transport, sftp: &SftpSession, paths: &Paths) -> Result<Found> {
    let Some(bytes) = small_file(sftp, &format!("{}/daemon.json", paths.data)).await? else {
        return Ok(Found::Stopped);
    };
    let record = serde_json::from_slice::<serde_json::Value>(&bytes).unwrap_or_default();
    let (Some(port), Some(pid), Some(instance_id)) = (
        record["port"]
            .as_u64()
            .and_then(|n| u16::try_from(n).ok())
            .filter(|port| *port != 0),
        record["pid"]
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .filter(|pid| *pid > 1),
        record["instanceId"].as_str(),
    ) else {
        return Ok(Found::Stopped);
    };
    let Some(channel) = transport.loopback(port).await? else {
        return Ok(Found::Stopped);
    };
    let token = small_file(sftp, &format!("{}/daemon.token", paths.data))
        .await?
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .map(|token| Secret::new(token.trim().to_owned()));
    if let Some(token) = token {
        let answer = tokio::time::timeout(Duration::from_secs(10), async {
            let url = format!("ws://127.0.0.1:{port}/rpc");
            match client_async(url, channel.into_stream()).await {
                Ok((mut socket, _)) => greet(&mut socket, &token).await,
                Err(_) => Answer::Silent,
            }
        })
        .await
        .unwrap_or(Answer::Silent);
        match answer {
            Answer::Result(hello) if hello["instanceId"] == instance_id => {
                return Ok(Found::Running(Daemon {
                    port,
                    pid,
                    token,
                    hello,
                }));
            }
            Answer::Result(hello) => {
                return Ok(Found::Mismatched(format!(
                    "daemon.json records instance {instance_id} (PID {pid}) on port {port}, but the service answering there is instance {}.",
                    hello["instanceId"].as_str().unwrap_or("unknown")
                )));
            }
            Answer::Rejected => {
                return Ok(Found::Mismatched(format!(
                    "The service on port {port} (recorded PID {pid}) rejected the token stored beside it in daemon.token."
                )));
            }
            Answer::Error(_) | Answer::Silent => {}
        }
    }
    // `kill` is a shell builtin, so this does not depend on which process tools are installed.
    let pid_text = pid.to_string();
    let exists = exec(
        transport,
        &["sh", "-c", "kill -0 \"$1\"", "kill", &pid_text],
    )
    .await?;
    Ok(if exists.exit_code == Some(0) {
        Found::Unknown(pid)
    } else {
        Found::Stopped
    })
}

/// The running daemon, `None` when there is none, or an error when that cannot be told.
async fn find_daemon(transport: &Transport, version: &str) -> Result<(Paths, Option<Daemon>)> {
    let paths = Paths::find(transport, version).await?;
    let sftp = sftp(transport).await?;
    paths.check_dirs(&sftp).await?;
    let daemon = known(discover(transport, &sftp, &paths).await?)?;
    Ok((paths, daemon))
}

fn known(found: Found) -> Result<Option<Daemon>> {
    match found {
        Found::Running(daemon) => Ok(Some(daemon)),
        Found::Stopped => Ok(None),
        Found::Unknown(pid) => Err(failure(
            "helper_unresponsive",
            format!(
                "A process with the recorded daemon PID {pid} exists and its port is open, but it did not answer host.hello as the recorded daemon. It was left untouched."
            ),
        )),
        Found::Mismatched(detail) => Err(failure("pairing_invalid", detail)),
    }
}

fn stopped() -> DaemonStatus {
    DaemonStatus {
        running: false,
        pid: None,
        port: None,
        instance_id: None,
        managed_by: None,
        host_version: None,
        forced: false,
    }
}

async fn describe(transport: &Transport, daemon: &Daemon) -> Result<DaemonStatus> {
    let unit = exec(
        transport,
        &[
            "systemctl",
            "--user",
            "show",
            "--property",
            "MainPID",
            "--value",
            UNIT,
        ],
    )
    .await?;
    let managed = unit.exit_code == Some(0)
        && String::from_utf8_lossy(&unit.stdout).trim() == daemon.pid.to_string();
    let text = |field: &str| daemon.hello[field].as_str().map(str::to_owned);
    Ok(DaemonStatus {
        running: true,
        pid: Some(daemon.pid),
        port: Some(daemon.port),
        instance_id: text("instanceId"),
        managed_by: Some(if managed {
            DaemonManager::Systemd
        } else {
            DaemonManager::Detached
        }),
        host_version: text("hostVersion"),
        forced: false,
    })
}

pub async fn daemon_status(transport: &Transport, version: &str) -> Result<DaemonStatus> {
    match find_daemon(transport, version).await?.1 {
        Some(daemon) => describe(transport, &daemon).await,
        None => Ok(stopped()),
    }
}

/// Stops the persistent daemon and everything it runs. Does nothing when none is running, and
/// fails without signalling anything when the recorded process cannot be confirmed to be it.
pub async fn stop_daemon(transport: &Transport, version: &str) -> Result<DaemonStatus> {
    let (paths, Some(daemon)) = find_daemon(transport, version).await? else {
        return Ok(stopped());
    };
    let pid = daemon.pid.to_string();
    let signal = |name: &'static str| {
        let pid = pid.clone();
        async move {
            exec(
                transport,
                &["sh", "-c", "kill -s \"$1\" \"$2\"", "kill", name, &pid],
            )
            .await
        }
    };
    if describe(transport, &daemon).await?.managed_by == Some(DaemonManager::Systemd) {
        // A unit whose process is killed behind its back may be restarted by systemd.
        command(transport, &["systemctl", "--user", "stop", UNIT]).await?;
    } else {
        signal("TERM").await?;
    }
    // A clean shutdown removes the record as its last step; a killed daemon leaves it behind.
    let record = format!("{}/daemon.json", paths.data);
    let present = [
        "sh",
        "-c",
        "kill -0 \"$1\" && [ -e \"$2\" ]",
        "sh",
        &pid,
        &record,
    ];
    let mut forced = false;
    let mut deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if exec(transport, &present).await?.exit_code != Some(0)
            // A killed process stays visible until its parent collects it; its port does not.
            || (forced && transport.loopback(daemon.port).await?.is_none())
        {
            return Ok(DaemonStatus {
                forced,
                ..stopped()
            });
        }
        if Instant::now() >= deadline {
            if forced {
                return Err(failure(
                    "protocol",
                    format!("The remote daemon (PID {pid}) did not stop"),
                ));
            }
            signal("KILL").await?;
            forced = true;
            deadline = Instant::now() + Duration::from_secs(5);
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

pub async fn uninstall(transport: &Transport, version: &str) -> Result<HelperRemoved> {
    // A detached daemon would otherwise keep running on deleted files.
    stop_daemon(transport, version).await?;
    let paths = Paths::find(transport, version).await?;
    let sftp = sftp(transport).await?;
    paths.check_dirs(&sftp).await?;
    let mut removed = Vec::new();
    for path in [&paths.bin, &paths.data] {
        if metadata(&sftp, path).await?.is_some() {
            command(transport, &["rm", "-rf", "--", path]).await?;
            removed.push(path.clone());
        }
    }
    Ok(HelperRemoved { removed })
}

pub struct Helper {
    pub info: ServerAttached,
    forward: Arc<Tunnel>,
    /// Ends a session-mode daemon. `None` for a persistent daemon, which is never stopped by
    /// dropping its tunnel.
    stop: Option<oneshot::Sender<oneshot::Sender<()>>>,
}
impl Helper {
    /// Drops the tunnel and, in session mode, the daemon that lives on this SSH channel.
    pub async fn stop(mut self) {
        self.forward.stop("Helper detached").await;
        if let Some(stop) = self.stop.take() {
            let (done, wait) = oneshot::channel();
            let _ = stop.send(done);
            let _ = tokio::time::timeout(Duration::from_secs(6), wait).await;
        }
    }
}
/// Starts the daemon in its own session with nothing tied to this SSH channel. The daemon
/// writes its own rotated `daemon.log`; what it prints before that, or when it cannot start,
/// goes to `daemon.start.log`, replaced on every start.
fn start_script() -> String {
    format!(
        r#"{USER_PATH}vc_path
data=$1; shift
mkdir -p -m 700 -- "$data" || exit 1
if command -v setsid >/dev/null 2>&1; then set -- setsid "$@"; else set -- nohup "$@"; fi
"$@" </dev/null >"$data/daemon.start.log" 2>&1 &"#
    )
}

/// Records the PATH a detached start would give the daemon in `<data>/daemon.path`. A daemon
/// started by a service manager reads it, because it gets that manager's environment instead.
fn record_path_script() -> String {
    format!(
        r#"{USER_PATH}vc_path
umask 077
mkdir -p -m 700 -- "$1" || exit 1
printf '%s' "$PATH" >"$1/daemon.path.tmp" && mv -f -- "$1/daemon.path.tmp" "$1/daemon.path""#
    )
}

/// Both helper modes reach the daemon through a forwarded channel to the server's loopback.
/// A server that forbids forwarding is refused before a daemon is started that nothing could
/// then reach, stop or uninstall. Whether anything listens on the port asked for is irrelevant.
async fn forwarding_permitted(transport: &Transport) -> Result<()> {
    match transport.loopback(1).await {
        Ok(Some(channel)) => {
            let _ = channel.close().await;
            Ok(())
        }
        Ok(None) => Ok(()),
        Err(mut error) => {
            if error.0.kind == "forwarding_prohibited" {
                error.0.detail = "sshd refuses to open forwarded connections to the server's own loopback interface, which is how the remote service is reached. The remote service was not started.".into();
            }
            Err(error)
        }
    }
}

/// Attaches to the running persistent daemon, starting it first when none is running. A
/// daemon left running by another version is reported, never attached to or replaced: only an
/// explicit stop ends the work it runs.
async fn attach_persistent(
    transport: Arc<Transport>,
    connection_id: &str,
    config: &Configuration,
    paths: &Paths,
    version: &str,
) -> Result<(Arc<Tunnel>, String, Secret, HelloResult)> {
    let sftp = sftp(&transport).await?;
    let mut found = discover(&transport, &sftp, paths).await?;
    let fresh = matches!(found, Found::Stopped);
    // A service that answers as someone else holds the data directory: starting another fails.
    if !matches!(found, Found::Running(_) | Found::Mismatched(_)) {
        let unit = exec(&transport, &["systemctl", "--user", "cat", UNIT]).await?;
        if unit.exit_code == Some(0) {
            // The unit runs with systemd's environment: the daemon adopts the recorded PATH.
            let record = record_path_script();
            command(
                &transport,
                &["sh", "-c", &record, "viscosityd", &paths.data],
            )
            .await?;
            command(&transport, &["systemctl", "--user", "start", UNIT]).await?;
        } else {
            let script = start_script();
            let mut start = vec![
                "sh",
                "-c",
                &script,
                "viscosityd",
                &paths.data,
                &paths.executable,
                "--port",
                "0",
                "--data-dir",
                &paths.data,
            ];
            for origin in &config.origins {
                start.extend(["--allow-origin", origin]);
            }
            command(&transport, &start).await?;
        }
        let answered = tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                found = discover(&transport, &sftp, paths).await?;
                if matches!(found, Found::Running(_)) {
                    return Ok::<_, Failure>(());
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        })
        .await;
        if let Ok(result) = answered {
            result?;
        }
    }
    let daemon = match found {
        Found::Running(daemon) => daemon,
        Found::Mismatched(detail) => return Err(failure("pairing_invalid", detail)),
        other => {
            let log = small_file(&sftp, &format!("{}/daemon.start.log", paths.data)).await?;
            return Err(failure(
                "helper_not_running",
                format!(
                    "{} {}",
                    match other {
                        Found::Unknown(pid) =>
                            format!("The recorded daemon (PID {pid}) did not answer host.hello."),
                        _ => "The daemon did not record a listening port.".into(),
                    },
                    String::from_utf8_lossy(&log.unwrap_or_default()).trim()
                ),
            ));
        }
    };
    // The daemon this call started runs the executable installed for this version.
    let running = daemon.hello["hostVersion"].as_str().unwrap_or("unknown");
    if !fresh && running != version {
        return Err(failure(
            "helper_outdated",
            format!(
                "The running daemon is version {running} (protocol {}); this client is version {version} (protocol {PROTOCOL_VERSION}).",
                daemon.hello["protocolVersion"]
            ),
        ));
    }
    let hello = compatible(daemon.hello)?;
    let forward = internal(transport, connection_id.into(), daemon.port).await?;
    let url = format!("ws://127.0.0.1:{}/rpc", forward.status().await.local_port);
    Ok((forward, url, daemon.token, hello))
}

pub async fn attach(
    transport: Arc<Transport>,
    connection_id: &str,
    config: &Configuration,
    version: &str,
    directory: Option<String>,
    persistent: bool,
) -> Result<Helper> {
    let paths = Paths::find(&transport, version).await?;
    let directory = directory.unwrap_or_else(|| paths.home.clone());
    let directory = transport.directory(&directory, false).await?;
    let inspection = sftp(&transport).await?;
    paths.check_dirs(&inspection).await?;
    if !metadata(&inspection, &paths.executable)
        .await?
        .is_some_and(|file| file.is_regular())
    {
        return Err(failure(
            "helper_not_installed",
            format!("No helper at {}", paths.executable),
        ));
    }
    inspection.close().await.map_err(operation)?;
    forwarding_permitted(&transport).await?;
    if persistent {
        let (forward, url, token, hello) =
            attach_persistent(transport, connection_id, config, &paths, version).await?;
        return Ok(Helper {
            info: ServerAttached {
                url,
                token,
                hello,
                directory,
            },
            forward,
            stop: None,
        });
    }
    // Started through `sh` so the daemon gets the PATH the tool probe searched.
    let mut args = vec![
        "sh".into(),
        "-c".into(),
        format!("{USER_PATH}vc_path\nexec \"$@\""),
        "viscosityd".into(),
        paths.executable,
        "--port".into(),
        "0".into(),
        "--token-stdin".into(),
        "--data-dir".into(),
        paths.data,
    ];
    for origin in &config.origins {
        args.extend(["--allow-origin".into(), origin.clone()]);
    }
    let mut channel = transport.channel().await?;
    channel.exec(true, quote_argv(&args)?).await?;
    let token = Secret::new(hex::encode(rand::random::<[u8; 32]>()));
    channel
        .data_bytes(format!("{}\n", token.expose()).into_bytes())
        .await?;
    let setup = async {
        let port = listening(&mut channel).await?;
        let forward = internal(transport, connection_id.into(), port).await?;
        let url = format!("ws://127.0.0.1:{}/rpc", forward.status().await.local_port);
        let hello = hello(&url, &token).await?;
        Ok::<_, Failure>((forward, url, hello))
    }
    .await;
    let (forward, url, hello) = match setup {
        Ok(success) => success,
        Err(mut error) => {
            error.0.detail = error.0.detail.replace(token.expose(), "[redacted]");
            let _ = channel.eof().await;
            let _ = channel.close().await;
            return Err(error);
        }
    };
    let (stop, closed) = oneshot::channel();
    tokio::spawn(run(channel, closed));
    Ok(Helper {
        info: ServerAttached {
            url,
            token,
            hello,
            directory,
        },
        forward,
        stop: Some(stop),
    })
}

async fn listening(channel: &mut SshChannel) -> Result<u16> {
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    let ready = tokio::time::timeout(Duration::from_secs(10), async {
        while let Some(message) = channel.wait().await {
            match message {
                ChannelMsg::Data { data } => {
                    capped(&mut stdout, &data);
                    if let Some(line_end) = stdout.iter().position(|byte| *byte == b'\n') {
                        let line = serde_json::from_slice::<serde_json::Value>(&stdout[..line_end])
                            .ok()?;
                        if line["type"] != "listening" {
                            break;
                        }
                        return u16::try_from(line["port"].as_u64()?).ok();
                    }
                }
                ChannelMsg::ExtendedData { data, .. } => capped(&mut stderr, &data),
                ChannelMsg::Close | ChannelMsg::Failure => break,
                _ => {}
            }
        }
        None
    })
    .await;
    ready.ok().flatten().ok_or_else(|| {
        let tail = &stderr[stderr.len().saturating_sub(4096)..];
        failure(
            "helper_not_running",
            format!(
                "No listening announcement. {}",
                String::from_utf8_lossy(tail)
            ),
        )
    })
}

async fn run(mut channel: SshChannel, mut stop: oneshot::Receiver<oneshot::Sender<()>>) {
    loop {
        tokio::select! {
            request = &mut stop => {
                let _ = channel.eof().await;
                let _ = tokio::time::timeout(Duration::from_secs(5), async {
                    while let Some(message) = channel.wait().await {
                        if matches!(message,ChannelMsg::Close | ChannelMsg::ExitStatus { .. }) { break; }
                    }
                }).await;
                let _ = channel.close().await;
                if let Ok(done) = request { let _ = done.send(()); }
                break;
            }
            message = channel.wait() => if matches!(message,None | Some(ChannelMsg::Close)) { break; },
        }
    }
}

/// What a daemon said to one authenticated request.
enum Answer {
    Result(serde_json::Value),
    Error(RpcError),
    /// It closed the socket with the authentication failure code.
    Rejected,
    /// No daemon of this protocol answered.
    Silent,
}

async fn greet<S>(socket: &mut WebSocketStream<S>, token: &Secret) -> Answer
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    ask(socket, token, "host.hello", serde_json::json!({})).await
}

/// Authenticates on an open socket, sends one request and waits for its reply.
async fn ask<S>(
    socket: &mut WebSocketStream<S>,
    token: &Secret,
    method: &str,
    params: serde_json::Value,
) -> Answer
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    let exchange = async {
        socket
            .send(Message::Text(
                serde_json::json!({"type":"auth","token":token.expose()})
                    .to_string()
                    .into(),
            ))
            .await
            .ok()?;
        let ready = socket.next().await?.ok()?;
        if let Message::Close(Some(frame)) = &ready
            && u16::from(frame.code) == 4401
        {
            return Some(Answer::Rejected);
        }
        let ready: serde_json::Value = serde_json::from_str(ready.to_text().ok()?).ok()?;
        if ready["type"] != "ready" {
            return None;
        }
        socket
            .send(Message::Text(
                serde_json::json!({"id":1,"method":method,"params":params})
                    .to_string()
                    .into(),
            ))
            .await
            .ok()?;
        // Events for other work on the daemon may arrive before the reply.
        let mut reply = loop {
            let frame = socket.next().await?.ok()?;
            let frame: serde_json::Value = serde_json::from_str(frame.to_text().ok()?).ok()?;
            if frame["id"] == 1 {
                break frame;
            }
        };
        Some(if reply["ok"] == true {
            Answer::Result(reply.get_mut("result")?.take())
        } else {
            Answer::Error(serde_json::from_value(reply.get_mut("error")?.take()).ok()?)
        })
    };
    exchange.await.unwrap_or(Answer::Silent)
}

fn rejected() -> Failure {
    failure(
        "pairing_invalid",
        "The remote service rejected this connection's token.",
    )
}

fn unanswered() -> Failure {
    failure(
        "helper_not_running",
        "Helper did not answer WebSocket authentication and host.hello",
    )
}

/// A `host.hello` result from a host that speaks this client's protocol version.
fn compatible(result: serde_json::Value) -> Result<HelloResult> {
    let version = result["protocolVersion"].as_u64().ok_or_else(unanswered)?;
    if version != u64::from(PROTOCOL_VERSION) {
        return Err(failure(
            "helper_version_mismatch",
            format!("Local protocol {PROTOCOL_VERSION}, remote protocol {version}"),
        ));
    }
    serde_json::from_value(result).map_err(|_| unanswered())
}

pub async fn hello(url: &str, token: &Secret) -> Result<HelloResult> {
    let answer = tokio::time::timeout(Duration::from_secs(10), async {
        match connect_async(url).await {
            Ok((mut socket, _)) => greet(&mut socket, token).await,
            Err(_) => Answer::Silent,
        }
    })
    .await
    .unwrap_or(Answer::Silent);
    match answer {
        Answer::Result(result) => compatible(result),
        Answer::Rejected => Err(rejected()),
        Answer::Error(_) | Answer::Silent => Err(unanswered()),
    }
}

/// Calls one method on the attached daemon through its tunnel. An error the daemon returned
/// is passed on unchanged.
pub async fn call(
    url: &str,
    token: &Secret,
    method: &str,
    params: serde_json::Value,
) -> std::result::Result<serde_json::Value, RpcError> {
    let answer = tokio::time::timeout(Duration::from_secs(30), async {
        match connect_async(url).await {
            Ok((mut socket, _)) => ask(&mut socket, token, method, params).await,
            Err(_) => Answer::Silent,
        }
    })
    .await
    .unwrap_or(Answer::Silent);
    match answer {
        Answer::Result(result) => Ok(result),
        Answer::Error(error) => Err(error),
        Answer::Rejected => Err(rejected().into()),
        Answer::Silent => Err(unanswered().into()),
    }
}

/// The end of the log the persistent daemon writes in its data directory.
pub async fn daemon_log(transport: &Transport, version: &str) -> Result<DaemonLog> {
    const TAIL: usize = 64 * 1024;
    let paths = Paths::find(transport, version).await?;
    let path = format!("{}/daemon.log", paths.data);
    let bytes = command(
        transport,
        &[
            "sh",
            "-c",
            "[ -f \"$1\" ] || exit 0; tail -c \"$2\" -- \"$1\"",
            "tail",
            &path,
            &TAIL.to_string(),
        ],
    )
    .await?;
    let mut text = String::from_utf8_lossy(&bytes).into_owned();
    // A full tail most likely starts in the middle of a line.
    if bytes.len() >= TAIL
        && let Some(line) = text.find('\n')
    {
        text.drain(..=line);
    }
    Ok(DaemonLog { path, text })
}
