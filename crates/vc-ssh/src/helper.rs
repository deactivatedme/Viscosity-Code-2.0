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
/// The unit as shipped, written to the server by `install` and by `packaging/server/setup.sh`.
const UNIT_FILE: &str = include_str!("../../../packaging/server/viscosityd.service");

/// The unit file with an `--allow-origin` for each of `origins` its `ExecStart` lacks, or why
/// one of them cannot be written there.
fn unit_file(origins: &[String]) -> std::result::Result<String, String> {
    let mut unit = String::with_capacity(UNIT_FILE.len());
    for line in UNIT_FILE.lines() {
        unit.push_str(line);
        if line.starts_with("ExecStart=") {
            for origin in origins {
                // Nothing systemd would expand, split or unquote.
                if origin.is_empty()
                    || !origin
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || b":/.-_[]".contains(&c))
                {
                    return Err(format!(
                        "The allowed origin {origin:?} cannot be written in a unit file."
                    ));
                }
                if !line.split_whitespace().any(|word| word == origin) {
                    unit.push_str(" --allow-origin ");
                    unit.push_str(origin);
                }
            }
        }
        unit.push('\n');
    }
    Ok(unit)
}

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
    /// `bin/viscosityd`, a link to the installed version: what the unit starts.
    link: String,
    /// Where a user unit is installed.
    units: String,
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
            link: format!("{bin}/viscosityd"),
            units: format!("{}/.config/systemd/user", home.trim_end_matches('/')),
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
        // What the user unit starts, whoever installed that unit.
        let target = format!("viscosityd-{version}");
        command(transport, &["ln", "-sfn", "--", &target, &paths.link]).await?;
        Ok(hash_verified)
    }
    .await;
    if outcome.is_err() {
        let _ = sftp.remove_file(temporary.as_str()).await;
    }
    let hash_verified = outcome?;
    // Only a persistent daemon outlives the connection, so only it has a unit.
    let (service, service_note) = if running.is_none() {
        match supervise(transport, &sftp, &paths, config).await? {
            Ok(()) => (Some(DaemonManager::Systemd), None),
            Err(reason) => {
                // A unit installed earlier (by hand, or before lingering was turned off) is
                // as it was. Attach starts the daemon through it only while it is usable.
                let manager = if unit_usable(transport).await? {
                    DaemonManager::Systemd
                } else {
                    DaemonManager::Detached
                };
                (Some(manager), Some(reason))
            }
        }
    } else {
        (None, None)
    };
    Ok(HelperInstalled {
        status: status(transport, config, version, facts, running).await?,
        hash_verified,
        service,
        service_note,
    })
}

/// Asks the server whether a user unit would keep the daemon running. Prints `ok`, or a
/// keyword and what was found.
const SUPERVISION: &str = r#"
command -v systemctl >/dev/null 2>&1 || { echo no_systemctl; exit 0; }
if ! found=$(systemctl --user show-environment 2>&1); then
  printf 'no_session %s\n' "$(printf '%s\n' "$found" | head -n 1)"; exit 0
fi
user=$(id -un)
linger=$(loginctl show-user "$user" --property=Linger --value 2>/dev/null) || linger=
[ "$linger" = yes ] || { printf 'no_linger %s\n' "$user"; exit 0; }
echo ok
"#;

/// What the user can do alone about a unit that already runs the daemon unsupervised.
const DETACHED_REMEDY: &str = "Without administrator rights: Stop Remote Service, then open the workspace again, which starts the service detached from systemd, and run `systemctl --user disable viscosityd.service` on the server so that systemd does not start it at the next login.";

/// Whether a user unit would keep the daemon running after the account's last session on
/// the server ends: `Ok`, or why not.
async fn supervision(transport: &Transport) -> Result<std::result::Result<(), String>> {
    let answer = command(transport, &["sh", "-c", SUPERVISION]).await?;
    let answer = String::from_utf8_lossy(&answer);
    let (found, rest) = answer.trim().split_once(' ').unwrap_or((answer.trim(), ""));
    Ok(Err(match found {
        "ok" => return Ok(Ok(())),
        "no_systemctl" => "systemctl was not found on the server.".into(),
        "no_session" => format!(
            "`systemctl --user` cannot reach a systemd user session for this login ({rest})."
        ),
        "no_linger" => format!(
            "Lingering is not enabled for {rest}, so systemd stops a user unit, and everything it runs, when the last session of {rest} on the server ends. Run `loginctl enable-linger {rest}` on the server (with sudo if it asks for authentication)."
        ),
        _ => format!("The server did not say whether a user unit can run ({answer})."),
    }))
}

/// Whether attach starts the daemon through the user unit: one is installed, and systemd
/// would keep what it starts running after this connection ends.
async fn unit_usable(transport: &Transport) -> Result<bool> {
    Ok(exec(transport, &["systemctl", "--user", "cat", UNIT])
        .await?
        .exit_code
        == Some(0)
        && supervision(transport).await?.is_ok())
}

/// Installs and enables the user unit for the persistent daemon, replacing one that is
/// there. The inner error is why this call installed none; the unit path is then as it was
/// before the call: a unit that was already there is put back, and none of this call's is
/// left behind for attach to start.
async fn supervise(
    transport: &Transport,
    sftp: &SftpSession,
    paths: &Paths,
    config: &Configuration,
) -> Result<std::result::Result<(), String>> {
    let unit = match unit_file(&config.origins) {
        Ok(unit) => unit,
        Err(reason) => return Ok(Err(reason)),
    };
    if let Err(reason) = supervision(transport).await? {
        return Ok(Err(format!(
            "{reason} Install the helper again once that is changed."
        )));
    }
    command(transport, &["mkdir", "-p", "--", &paths.units]).await?;
    let path = format!("{}/{UNIT}", paths.units);
    let temporary = format!("{path}.{}.tmp", uuid::Uuid::new_v4());
    // systemd reads only names that end in a unit type, so neither file is taken for a unit.
    let backup = format!("{path}.{}.bak", uuid::Uuid::new_v4());
    let previous = metadata(sftp, &path).await?.is_some();
    if previous {
        command(transport, &["cp", "-pP", "--", &path, &backup]).await?;
    }
    let written = async {
        sftp.write(temporary.as_str(), unit.as_bytes())
            .await
            .map_err(operation)?;
        rename(sftp, &temporary, &path).await
    }
    .await;
    if written.is_err() {
        let _ = sftp.remove_file(temporary.as_str()).await;
        if previous {
            let _ = sftp.remove_file(backup.as_str()).await;
        }
    }
    written?;
    for action in ["daemon-reload", "enable"] {
        let mut argv = vec!["systemctl", "--user", action];
        if action == "enable" {
            argv.push(UNIT);
        }
        let done = exec(transport, &argv).await?;
        if done.exit_code != Some(0) {
            if previous {
                rename(sftp, &backup, &path).await?;
            } else {
                sftp.remove_file(path.as_str()).await.map_err(operation)?;
            }
            let _ = exec(transport, &["systemctl", "--user", "daemon-reload"]).await;
            return Ok(Err(format!(
                "`systemctl --user {action}` failed: {}",
                String::from_utf8_lossy(&done.stderr).trim()
            )));
        }
    }
    if previous {
        sftp.remove_file(backup.as_str()).await.map_err(operation)?;
    }
    Ok(Ok(()))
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
    /// A process has the recorded pid, but nothing shows it to be the recorded daemon (the
    /// second value says what was tried): it may be busy, or the numbers may belong to
    /// something else now.
    Unknown(u32, &'static str),
    /// sshd forbids the forwarded connection that would ask the recorded port, so the daemon
    /// was identified on the server instead (see `witnessed`). It can be reported and
    /// stopped, not attached to: `token` is empty and `hello` holds only the recorded
    /// instance id.
    Unreachable(Daemon),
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
    let channel = match transport.loopback(port).await {
        Ok(Some(channel)) => channel,
        Ok(None) => return Ok(Found::Stopped),
        Err(error) if error.0.kind == "forwarding_prohibited" => {
            return witnessed(transport, sftp, paths, port, pid, instance_id).await;
        }
        Err(error) => return Err(error),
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
        Found::Unknown(
            pid,
            "its port is open, but it did not answer host.hello as the recorded daemon",
        )
    } else {
        Found::Stopped
    })
}

/// Whether the process with the recorded pid holds the lock on `daemon.lock`, read from the
/// kernel's lock table. Shell builtins, `ls` and `/proc` only, like the `kill -0` above.
const WITNESS: &str = r#"
kill -0 "$1" 2>/dev/null || { printf gone; exit 0; }
inode=$(ls -i -- "$2" 2>/dev/null | { read -r number _; printf '%s' "$number"; })
if [ -n "$inode" ] && [ -r /proc/locks ]; then
  while read -r _ kind _ _ pid file _; do
    if [ "$kind" = FLOCK ] && [ "$pid" = "$1" ] && [ "${file##*:}" = "$inode" ]; then
      printf holder; exit 0
    fi
  done </proc/locks
fi
printf other
"#;

/// Identifies the recorded daemon without its port, for a server whose sshd forbids
/// forwarding. It is the daemon when the process with the recorded pid holds the lock on the
/// data directory and `daemon.lock`, which only that holder writes, names the same pid as a
/// persistent daemon. No such process means the record is stale. Anything else is unknown
/// and is left alone.
async fn witnessed(
    transport: &Transport,
    sftp: &SftpSession,
    paths: &Paths,
    port: u16,
    pid: u32,
    instance_id: &str,
) -> Result<Found> {
    let lock = format!("{}/daemon.lock", paths.data);
    let process = command(
        transport,
        &["sh", "-c", WITNESS, "witness", &pid.to_string(), &lock],
    )
    .await?;
    if process == b"gone" {
        return Ok(Found::Stopped);
    }
    let holder = small_file(sftp, &lock)
        .await?
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
        .unwrap_or_default();
    Ok(
        if process == b"holder" && holder["pid"] == pid && holder["session"] == false {
            Found::Unreachable(Daemon {
                port,
                pid,
                token: Secret::new(String::new()),
                hello: serde_json::json!({ "instanceId": instance_id }),
            })
        } else {
            Found::Unknown(
                pid,
                "the server forbids the forwarded connection that would ask it, and it does not hold the lock on the data directory",
            )
        },
    )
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
        Found::Running(daemon) | Found::Unreachable(daemon) => Ok(Some(daemon)),
        Found::Stopped => Ok(None),
        Found::Unknown(pid, tried) => Err(failure(
            "helper_unresponsive",
            format!(
                "A process with the recorded daemon PID {pid} exists, but {tried}. It was left untouched."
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
        service_note: None,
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
    // A unit already running the daemon (started at login, or by setup.sh) is not replaced;
    // that systemd will stop it at logout is said instead.
    let service_note = if managed {
        supervision(transport)
            .await?
            .err()
            .map(|reason| format!("{reason} {DETACHED_REMEDY}"))
    } else {
        None
    };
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
        service_note,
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
            // Where the port cannot be asked, the wait runs out instead.
            || (forced && matches!(transport.loopback(daemon.port).await, Ok(None)))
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
    // An enabled unit would otherwise be started at the next boot without its program.
    let unit = format!("{}/{UNIT}", paths.units);
    if metadata(&sftp, &unit).await?.is_some() {
        // Without a user session there is nothing to disable; the file is removed all the same.
        let _ = exec(transport, &["systemctl", "--user", "disable", UNIT]).await?;
        sftp.remove_file(unit.as_str()).await.map_err(operation)?;
        let _ = exec(transport, &["systemctl", "--user", "daemon-reload"]).await?;
        removed.push(unit);
    }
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
    // Only a detached start is known to run the executable installed for this version: a
    // unit starts whatever `bin/viscosityd` links to.
    let mut fresh = matches!(found, Found::Stopped);
    let mut by_unit = false;
    // A service that answers as someone else holds the data directory: starting another fails.
    if !matches!(
        found,
        Found::Running(_) | Found::Mismatched(_) | Found::Unreachable(_)
    ) {
        // A unit without lingering would be stopped, with the turns and terminals it runs,
        // when this account's last session ends: the detached start is used instead.
        if unit_usable(&transport).await? {
            (fresh, by_unit) = (false, true);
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
        Found::Unreachable(daemon) => {
            return Err(failure(
                "forwarding_prohibited",
                format!(
                    "The remote service is running (PID {}), but sshd refuses the forwarded connection to its port {} on the server's loopback interface.",
                    daemon.pid, daemon.port
                ),
            ));
        }
        other => {
            // Only a detached start writes the start log; systemd knows why a unit failed.
            let cause = if by_unit {
                let status = exec(
                    &transport,
                    &[
                        "systemctl",
                        "--user",
                        "status",
                        "--no-pager",
                        "--full",
                        UNIT,
                    ],
                )
                .await?;
                format!(
                    "{}\nSee `journalctl --user -u {UNIT}` on the server.",
                    String::from_utf8_lossy(&status.stdout).trim()
                )
            } else {
                let log = small_file(&sftp, &format!("{}/daemon.start.log", paths.data)).await?;
                String::from_utf8_lossy(&log.unwrap_or_default())
                    .trim()
                    .to_owned()
            };
            return Err(failure(
                "helper_not_running",
                format!(
                    "{} {}",
                    match other {
                        Found::Unknown(pid, _) =>
                            format!("The recorded daemon (PID {pid}) did not answer host.hello."),
                        _ => "The daemon did not record a listening port.".into(),
                    },
                    cause
                ),
            ));
        }
    };
    // The daemon this call started runs the executable installed for this version.
    let running = daemon.hello["hostVersion"].as_str().unwrap_or("unknown");
    if !fresh && running != version {
        let mut outdated = failure(
            "helper_outdated",
            format!(
                "The running daemon is version {running} (protocol {}); this client is version {version} (protocol {PROTOCOL_VERSION}).",
                daemon.hello["protocolVersion"]
            ),
        );
        if by_unit {
            // Stopping and attaching again would start the same version again.
            outdated.0.suggestion = format!(
                "{UNIT} starts the version that ~/.viscosity-code/bin/viscosityd links to. Install the helper again from this version of Viscosity Code, stop the remote service, then open the remote workspace again. Stopping ends the work it is running."
            );
        }
        return Err(outdated);
    }
    let hello = compatible(daemon.hello)?;
    let forward = internal(transport, connection_id.into(), daemon.port).await?;
    let url = format!("ws://127.0.0.1:{}/rpc", forward.status().await.local_port);
    Ok((forward, url, daemon.token, hello))
}

/// Writes `<data>/daemon.roots`, the directories the daemon's `workspace.open` accepts (it
/// reads the file on every open): owner-only, replaced atomically.
async fn write_roots(
    transport: &Transport,
    sftp: &SftpSession,
    paths: &Paths,
    roots: &[String],
) -> Result<()> {
    if metadata(sftp, &paths.data).await?.is_none() {
        command(transport, &["mkdir", "-p", "-m", "700", "--", &paths.data]).await?;
    }
    let file = format!("{}/daemon.roots", paths.data);
    let temporary = format!("{file}.{}.tmp", uuid::Uuid::new_v4());
    let body = serde_json::json!({ "roots": roots }).to_string();
    let outcome = async {
        sftp.write(temporary.as_str(), body.as_bytes())
            .await
            .map_err(operation)?;
        sftp.set_metadata(
            temporary.as_str(),
            FileAttributes {
                permissions: Some(0o600),
                ..Default::default()
            },
        )
        .await
        .map_err(operation)?;
        rename(sftp, &temporary, &file).await
    }
    .await;
    if outcome.is_err() {
        let _ = sftp.remove_file(temporary.as_str()).await;
    }
    outcome
}

/// Replaces the allowed-roots file of the daemon on this server (see `write_roots`).
pub async fn allowed_roots(transport: &Transport, version: &str, roots: &[String]) -> Result<()> {
    let paths = Paths::find(transport, version).await?;
    let sftp = sftp(transport).await?;
    paths.check_dirs(&sftp).await?;
    write_roots(transport, &sftp, &paths, roots).await?;
    sftp.close().await.map_err(operation)
}

/// Attaches to the daemon (starting it as the mode says). With `roots`, the daemon's
/// allowed-roots file is written first: those directories and the one being opened.
pub async fn attach(
    transport: Arc<Transport>,
    connection_id: &str,
    config: &Configuration,
    version: &str,
    directory: Option<String>,
    persistent: bool,
    roots: Option<Vec<String>>,
) -> Result<Helper> {
    let paths = Paths::find(&transport, version).await?;
    let directory = directory.unwrap_or_else(|| paths.home.clone());
    let directory = transport.directory(&directory, false).await?;
    let inspection = sftp(&transport).await?;
    paths.check_dirs(&inspection).await?;
    if let Some(mut roots) = roots {
        if !roots.contains(&directory) {
            roots.push(directory.clone());
        }
        write_roots(&transport, &inspection, &paths, &roots).await?;
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unit_starts_the_daemon_the_way_attach_looks_for_it() {
        let start = UNIT_FILE
            .lines()
            .filter(|line| line.starts_with("ExecStart="))
            .collect::<Vec<_>>();
        // One line, so further origins can be appended to it.
        assert_eq!(start.len(), 1);
        assert!(
            start[0].starts_with(
                "ExecStart=%h/.viscosity-code/bin/viscosityd --port 0 --data-dir %h/.viscosity-code/daemon "
            ),
            "{}",
            start[0]
        );
        assert!(!start[0].ends_with('\\') && !start[0].contains("--token-stdin"));
        assert!(UNIT_FILE.contains("\nRestart=on-failure\n"));
        assert!(UNIT_FILE.contains("\nNoNewPrivileges=yes\n"));
        assert!(UNIT_FILE.contains("\nWantedBy=default.target\n"));

        // The desktop's origins are in the shipped line; others are appended once.
        assert_eq!(unit_file(&["tauri://localhost".into()]).unwrap(), UNIT_FILE);
        let more = unit_file(&[
            "http://localhost:1420".into(),
            "https://tauri.localhost".into(),
            "http://[::1]:5173".into(),
        ])
        .unwrap();
        assert!(more.contains(&format!(
            "{} --allow-origin http://localhost:1420 --allow-origin http://[::1]:5173\n",
            start[0]
        )));
        assert_eq!(more.matches("https://tauri.localhost").count(), 1);
        // Nothing systemd would expand or split is written.
        for origin in [
            "http://a b",
            "http://%h",
            "$HOME",
            "",
            "http://x\ny",
            "a\"b",
        ] {
            assert!(unit_file(&[origin.into()]).is_err(), "{origin:?}");
        }
    }
}
