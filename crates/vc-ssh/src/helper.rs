use crate::{
    Transport,
    diagnostic::{Failure, Result, failure, timed},
    transport::{SshChannel, capped, quote_argv},
    tunnel::{Tunnel, internal},
};
use futures_util::{SinkExt, StreamExt};
use russh::ChannelMsg;
use russh_sftp::{client::SftpSession, protocol::FileAttributes};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, path::PathBuf, sync::Arc, time::Duration};
use tokio::sync::oneshot;
use tokio_tungstenite::{connect_async, tungstenite::Message};
use vc_protocol::{
    HelloResult, HelperInstalled, HelperRemoved, HelperStatus, PROTOCOL_VERSION, Secret,
    ServerAttached, ServerFacts,
};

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

fn operation(error: impl std::fmt::Display) -> Failure {
    failure("protocol", error.to_string())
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

async fn command(transport: &Transport, command: &[&str]) -> Result<Vec<u8>> {
    let result = transport
        .exec(
            &command
                .iter()
                .map(|arg| (*arg).to_owned())
                .collect::<Vec<_>>(),
            None,
            Duration::from_secs(15),
        )
        .await?;
    if result.exit_code == Some(0) {
        Ok(result.stdout)
    } else {
        Err(failure(
            "protocol",
            format!(
                "Remote {} failed: {}",
                command[0],
                String::from_utf8_lossy(&result.stderr).trim()
            ),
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

pub async fn status(
    transport: &Transport,
    config: &Configuration,
    version: &str,
    facts: &ServerFacts,
    running: bool,
) -> Result<HelperStatus> {
    let paths = Paths::find(transport, version).await?;
    let sftp = sftp(transport).await?;
    paths.check_dirs(&sftp).await?;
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
    running: bool,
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

pub async fn uninstall(transport: &Transport, version: &str) -> Result<HelperRemoved> {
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
    stop: Option<oneshot::Sender<oneshot::Sender<()>>>,
}
impl Helper {
    pub async fn stop(mut self) {
        self.forward.stop("Helper detached").await;
        if let Some(stop) = self.stop.take() {
            let (done, wait) = oneshot::channel();
            let _ = stop.send(done);
            let _ = tokio::time::timeout(Duration::from_secs(6), wait).await;
        }
    }
}
pub async fn attach(
    transport: Arc<Transport>,
    connection_id: &str,
    config: &Configuration,
    version: &str,
    directory: Option<String>,
) -> Result<Helper> {
    let paths = Paths::find(&transport, version).await?;
    let directory = directory.unwrap_or_else(|| paths.home.clone());
    let resolved = command(
        &transport,
        &[
            "sh",
            "-c",
            "cd -- \"$1\" && pwd -P",
            "directory",
            &directory,
        ],
    )
    .await?;
    let directory = String::from_utf8(resolved)
        .map_err(|_| failure("protocol", "Remote workspace path is not UTF-8"))?;
    let directory = directory
        .strip_suffix('\n')
        .unwrap_or(&directory)
        .to_owned();
    let inspection = sftp(&transport).await?;
    paths.check_dirs(&inspection).await?;
    if !metadata(&inspection, &paths.executable)
        .await?
        .is_some_and(|file| file.is_regular())
    {
        return Err(failure(
            "helper_not_running",
            "The helper is not installed at the expected path",
        ));
    }
    inspection.close().await.map_err(operation)?;
    let mut args = vec![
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

pub async fn hello(url: &str, token: &Secret) -> Result<HelloResult> {
    let invalid = || {
        failure(
            "helper_not_running",
            "Helper did not answer WebSocket authentication and host.hello",
        )
    };
    let result = tokio::time::timeout(Duration::from_secs(10), async {
        let (mut socket, _) = connect_async(url).await.ok()?;
        socket
            .send(Message::Text(
                serde_json::json!({"type":"auth","token":token.expose()})
                    .to_string()
                    .into(),
            ))
            .await
            .ok()?;
        let ready = socket.next().await?.ok()?;
        let ready: serde_json::Value = serde_json::from_str(ready.to_text().ok()?).ok()?;
        if ready["type"] != "ready" {
            return None;
        }
        socket
            .send(Message::Text(
                r#"{"id":1,"method":"host.hello","params":{}}"#.into(),
            ))
            .await
            .ok()?;
        let reply = socket.next().await?.ok()?;
        let reply: serde_json::Value = serde_json::from_str(reply.to_text().ok()?).ok()?;
        if reply["ok"] != true {
            return None;
        }
        Some(reply.get("result")?.clone())
    })
    .await
    .ok()
    .flatten()
    .ok_or_else(invalid)?;
    let version = result["protocolVersion"].as_u64().ok_or_else(invalid)?;
    if version != u64::from(PROTOCOL_VERSION) {
        return Err(failure(
            "helper_version_mismatch",
            format!("Local protocol {PROTOCOL_VERSION}, remote protocol {version}"),
        ));
    }
    serde_json::from_value(result).map_err(|_| invalid())
}
