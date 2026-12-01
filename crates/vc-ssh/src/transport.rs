use crate::{
    diagnostic::{Failure, Result, failure, timed},
    host_keys::KnownKeys,
};
use russh::{
    Channel, ChannelMsg, Disconnect,
    client::{self, AuthResult},
    keys::{
        self, PrivateKeyWithHashAlg, PublicKeyOrCertificate,
        agent::{AgentIdentity, client::AgentClient},
    },
};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::net::{TcpStream, lookup_host};
use vc_protocol::{AcceptHostKey, Secret, ServerFacts, ServerOptions, ServerProfile, SshAuth};

pub(crate) type SshChannel = Channel<client::Msg>;

#[derive(Clone)]
pub struct ConnectPlan {
    pub profile: ServerProfile,
    pub jump: Option<ServerProfile>,
    pub(crate) request: vc_protocol::ServerConnect,
}

pub struct Verifier {
    known: KnownKeys,
    host: String,
    port: u16,
    accept: Option<AcceptHostKey>,
    refused: Arc<Mutex<Option<Failure>>>,
}
impl client::Handler for Verifier {
    type Error = Failure;

    async fn check_server_key(&mut self, key: &PublicKeyOrCertificate) -> Result<bool> {
        match self
            .known
            .check(&self.host, self.port, key, self.accept.as_ref())
            .await
        {
            Ok(()) => Ok(true),
            Err(error) => {
                if let Ok(mut refusal) = self.refused.lock() {
                    *refusal = Some(error);
                }
                Ok(false)
            }
        }
    }
}

pub struct Transport {
    handle: client::Handle<Verifier>,
    jump: Option<client::Handle<Verifier>>,
}

impl Transport {
    pub async fn connect(known: &KnownKeys, plan: &ConnectPlan) -> Result<Self> {
        let hop = if let Some(jump) = &plan.jump {
            Some(
                open(
                    known,
                    &jump.options,
                    None,
                    plan.request.accept_jump_host_key.clone(),
                    plan.request.jump_passphrase.as_ref(),
                    plan.request.jump_password.as_ref(),
                )
                .await
                .map_err(|error| jump_failure(&jump.options.name, error))?,
            )
        } else {
            None
        };
        let handle = open(
            known,
            &plan.profile.options,
            hop.as_ref(),
            plan.request.accept_host_key.clone(),
            plan.request.passphrase.as_ref(),
            plan.request.password.as_ref(),
        )
        .await?;
        Ok(Self { handle, jump: hop })
    }

    pub fn is_closed(&self) -> bool {
        self.handle.is_closed()
    }

    pub async fn close(&self) {
        let _ = self
            .handle
            .disconnect(Disconnect::ByApplication, "Disconnect requested", "en")
            .await;
        if let Some(jump) = &self.jump {
            let _ = jump
                .disconnect(Disconnect::ByApplication, "Disconnect requested", "en")
                .await;
        }
    }

    pub(crate) async fn channel(&self) -> Result<SshChannel> {
        timed(Duration::from_secs(10), async {
            Ok(self.handle.channel_open_session().await?)
        })
        .await
    }

    pub(crate) async fn direct(&self, host: &str, port: u16, from_port: u16) -> Result<SshChannel> {
        direct(&self.handle, host, port, from_port).await
    }

    /// A channel to `port` on the server's loopback, or `None` when nothing accepts
    /// connections there. An sshd that refuses to forward is an error, not a closed port.
    pub(crate) async fn loopback(&self, port: u16) -> Result<Option<SshChannel>> {
        timed(Duration::from_secs(10), async {
            match self
                .handle
                .channel_open_direct_tcpip("127.0.0.1", u32::from(port), "127.0.0.1", 0)
                .await
            {
                Ok(channel) => Ok(Some(channel)),
                Err(russh::Error::ChannelOpenFailure(russh::ChannelOpenFailure::ConnectFailed)) => {
                    Ok(None)
                }
                Err(error) => Err(error.into()),
            }
        })
        .await
    }

    pub async fn exec(
        &self,
        argv: &[String],
        stdin: Option<Vec<u8>>,
        timeout: Duration,
    ) -> Result<Exec> {
        let command = quote_argv(argv)?;
        timed(timeout, async {
            let mut channel = self.channel().await?;
            channel.exec(true, command).await?;
            if let Some(data) = stdin {
                channel.data_bytes(data).await?;
            }
            channel.eof().await?;
            let mut output = Exec {
                exit_code: None,
                stdout: Vec::new(),
                stderr: Vec::new(),
            };
            while let Some(message) = channel.wait().await {
                match message {
                    ChannelMsg::Data { data } => capped(&mut output.stdout, &data),
                    ChannelMsg::ExtendedData { data, .. } => capped(&mut output.stderr, &data),
                    ChannelMsg::ExitStatus { exit_status } => output.exit_code = Some(exit_status),
                    ChannelMsg::Close => break,
                    ChannelMsg::Failure => {
                        return Err(failure("channel_open_failed", "The server rejected exec"));
                    }
                    _ => {}
                }
            }
            Ok(output)
        })
        .await
    }

    pub async fn probe(&self, directory: Option<&str>) -> Result<ServerFacts> {
        let result = self
            .exec(
                &[
                    "sh".into(),
                    "-c".into(),
                    PROBE.into(),
                    "probe".into(),
                    directory.unwrap_or(".").into(),
                ],
                None,
                Duration::from_secs(12),
            )
            .await?;
        let output = String::from_utf8_lossy(&result.stdout);
        let values = output
            .lines()
            .filter_map(|line| line.split_once('='))
            .collect::<std::collections::HashMap<_, _>>();
        let get = |key| {
            values
                .get(key)
                .filter(|value| !value.is_empty())
                .map(|value| value.to_string())
        };
        let number = |key| values.get(key).and_then(|value| value.parse().ok());
        let tool = |key| {
            values.get(key).and_then(|value| match *value {
                "yes" => Some(true),
                "no" => Some(false),
                _ => None,
            })
        };
        Ok(ServerFacts {
            read_at: chrono::Utc::now().to_rfc3339(),
            os: get("os"),
            arch: get("arch"),
            distribution: get("distribution"),
            hostname: get("hostname"),
            cpu_count: number("cpu").and_then(|n| u32::try_from(n).ok()),
            load: get("load"),
            memory_total_kib: number("memory_total"),
            memory_available_kib: number("memory_available"),
            disk_total_kib: number("disk_total"),
            disk_available_kib: number("disk_available"),
            git: tool("git"),
            rg: tool("rg"),
            claude: tool("claude"),
            codex: tool("codex"),
        })
    }
}

async fn direct(
    handle: &client::Handle<Verifier>,
    host: &str,
    port: u16,
    from: u16,
) -> Result<SshChannel> {
    timed(Duration::from_secs(10), async {
        Ok(handle
            .channel_open_direct_tcpip(host, u32::from(port), "127.0.0.1", u32::from(from))
            .await?)
    })
    .await
}

fn jump_failure(name: &str, mut error: Failure) -> Failure {
    error.0.extra.hop = Some("jump".into());
    error.0.summary = format!("Jump server {name}: {}", error.0.summary);
    error
}

async fn open(
    known: &KnownKeys,
    options: &ServerOptions,
    jump: Option<&client::Handle<Verifier>>,
    accept: Option<AcceptHostKey>,
    passphrase: Option<&Secret>,
    password: Option<&Secret>,
) -> Result<client::Handle<Verifier>> {
    let refused = Arc::new(Mutex::new(None));
    let handler = Verifier {
        known: known.clone(),
        host: options.host.clone(),
        port: options.port,
        accept,
        refused: refused.clone(),
    };
    let config = Arc::new(client::Config {
        keepalive_interval: (options.keepalive_secs != 0)
            .then(|| Duration::from_secs(options.keepalive_secs.into())),
        ..Default::default()
    });
    timed(
        Duration::from_secs(options.connect_timeout_secs.into()),
        async {
            let session = if let Some(jump) = jump {
                let stream = direct(jump, &options.host, options.port, 0)
                    .await
                    .map_err(|error| {
                        let mut wrapped = failure(
                            "jump_host",
                            format!(
                                "Jump server could not open the channel to {}:{}: {error}",
                                options.host, options.port
                            ),
                        );
                        wrapped.0.extra.hop = Some("target".into());
                        wrapped
                    })?
                    .into_stream();
                client::connect_stream(config, stream, handler).await
            } else {
                let addrs = lookup_host((options.host.as_str(), options.port))
                    .await
                    .map_err(|error| failure("dns", error.to_string()))?
                    .collect::<Vec<_>>();
                if addrs.is_empty() {
                    return Err(failure("dns", "No addresses returned"));
                }
                let stream = TcpStream::connect(addrs.as_slice()).await?;
                client::connect_stream(config, stream, handler).await
            };
            if let Some(error) = refused.lock().ok().and_then(|mut refusal| refusal.take()) {
                return Err(error);
            }
            let mut handle = session?;
            authenticate(&mut handle, options, passphrase, password).await?;
            Ok(handle)
        },
    )
    .await
}

async fn authenticate(
    handle: &mut client::Handle<Verifier>,
    options: &ServerOptions,
    passphrase: Option<&Secret>,
    password: Option<&Secret>,
) -> Result<()> {
    let user = &options.username;
    let offered = match handle.authenticate_none(user).await? {
        AuthResult::Success => return Ok(()),
        AuthResult::Failure {
            remaining_methods, ..
        } => format!("{remaining_methods:?}"),
    };
    let tried = match options.auth_method {
        SshAuth::Key => {
            let path = options
                .key_path
                .clone()
                .ok_or_else(|| failure("key_file", "Private key path is required"))?;
            let passphrase = passphrase.cloned();
            let key =
                tokio::task::spawn_blocking(move || match keys::load_secret_key(&path, None) {
                    Ok(key) => Ok(key),
                    Err(keys::Error::KeyIsEncrypted) => {
                        let phrase = passphrase.as_ref().ok_or_else(|| {
                            failure("passphrase_required", "The selected key is encrypted")
                        })?;
                        keys::load_secret_key(&path, Some(phrase.expose())).map_err(|_| {
                            failure(
                                "auth_failed",
                                "The supplied passphrase did not unlock the private key",
                            )
                        })
                    }
                    Err(error) => Err(failure("key_file", error.to_string())),
                })
                .await
                .map_err(|error| failure("key_file", error.to_string()))??;
            let hash = handle.best_supported_rsa_hash().await?.flatten();
            if handle
                .authenticate_publickey(user, PrivateKeyWithHashAlg::new(Arc::new(key), hash))
                .await?
                .success()
            {
                return Ok(());
            }
            "publickey (private key)"
        }
        SshAuth::Agent => {
            #[cfg(unix)]
            let agent = AgentClient::connect_env().await;
            #[cfg(windows)]
            let agent = AgentClient::connect_named_pipe(r"\\.\pipe\openssh-ssh-agent").await;
            #[cfg(not(any(unix, windows)))]
            return Err(failure(
                "agent_unavailable",
                "SSH agent support is unavailable on this platform",
            ));
            #[cfg(any(unix, windows))]
            {
                let mut agent =
                    agent.map_err(|error| failure("agent_unavailable", error.to_string()))?;
                let identities = agent
                    .request_identities()
                    .await
                    .map_err(|error| failure("agent_unavailable", error.to_string()))?;
                let hash = handle.best_supported_rsa_hash().await?.flatten();
                for identity in identities {
                    if let AgentIdentity::PublicKey { key, .. } = identity
                        && handle
                            .authenticate_publickey_with(user, key, hash, &mut agent)
                            .await
                            .is_ok_and(|auth| auth.success())
                    {
                        return Ok(());
                    }
                }
            }
            "publickey (SSH agent)"
        }
        SshAuth::Password => {
            let secret = password.ok_or_else(|| {
                failure(
                    "auth_failed",
                    format!(
                        "Password is required. Server offered {offered}; no password attempted."
                    ),
                )
            })?;
            if handle
                .authenticate_password(user, secret.expose())
                .await?
                .success()
            {
                return Ok(());
            }
            "password"
        }
    };
    Err(failure(
        "auth_failed",
        format!("Server offered {offered}. Tried {tried}."),
    ))
}

pub struct Exec {
    pub exit_code: Option<u32>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

pub(crate) fn capped(output: &mut Vec<u8>, bytes: &[u8]) {
    const MAX: usize = 256 * 1024;
    output.extend_from_slice(&bytes[..bytes.len().min(MAX.saturating_sub(output.len()))]);
}

pub fn quote(arg: &str) -> String {
    format!("'{}'", arg.replace('\'', "'\\''"))
}
pub(crate) fn quote_argv(argv: &[String]) -> Result<String> {
    if argv.is_empty() || argv.iter().any(|arg| arg.contains('\0')) {
        return Err(failure(
            "protocol",
            "An exec command must have arguments free of NUL bytes",
        ));
    }
    Ok(argv
        .iter()
        .map(|arg| quote(arg))
        .collect::<Vec<_>>()
        .join(" "))
}

const PROBE: &str = r#"
field() { if value=$("$@" 2>/dev/null); then printf '%s=%s\n' "$name" "$value"; fi; }
name=os; field uname -s
name=arch; field uname -m
name=hostname; field hostname
if [ "$(uname -s)" = Linux ]; then
  name=cpu; field nproc
  sed -n 's/^PRETTY_NAME=//p' /etc/os-release 2>/dev/null | sed 's/^"//;s/"$//;s/^/distribution=/'
  awk 'NR==1{print "load="$1" "$2" "$3}' /proc/loadavg 2>/dev/null
  awk '/^MemTotal:/{print "memory_total="$2}/^MemAvailable:/{print "memory_available="$2}' /proc/meminfo 2>/dev/null
  df -kP -- "$1" 2>/dev/null | awk 'NR==2{print "disk_total="$2"\ndisk_available="$4}'
fi
for tool in git rg claude codex; do
  if command -v "$tool" >/dev/null 2>&1; then value=yes; else value=no; fi
  printf '%s=%s\n' "$tool" "$value"
done
"#;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn posix_quotes_preserve_bytes_and_empty_args() {
        let args = ["a space", "x'y", "$()", "`date`", ";", "a\nb", "-f", ""];
        let quoted = args
            .iter()
            .map(|arg| quote(arg))
            .collect::<Vec<_>>()
            .join(" ");
        assert_eq!(
            quoted,
            "'a space' 'x'\\''y' '$()' '`date`' ';' 'a\nb' '-f' ''"
        );
    }
}
