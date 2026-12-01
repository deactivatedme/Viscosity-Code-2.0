use crate::{
    diagnostic::{self, Failure, Result, failure, timed},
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
use vc_protocol::{
    AcceptHostKey, Secret, ServerFacts, ServerOptions, ServerProfile, ServerTool, ServerTools,
    SshAuth, ToolKind,
};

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
                Err(error) => Err(diagnostic::forward_failure(error, "127.0.0.1", port)),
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

    /// The time one SSH request takes to be answered, in milliseconds.
    pub async fn ping(&self) -> Result<u32> {
        let start = std::time::Instant::now();
        timed(Duration::from_secs(10), async {
            Ok(self.handle.send_ping().await?)
        })
        .await?;
        // A session that ended while waiting resolves the ping without an answer.
        if self.is_closed() {
            return Err(failure("disconnected", "The SSH transport closed"));
        }
        Ok(u32::try_from(start.elapsed().as_millis()).unwrap_or(u32::MAX))
    }

    /// Reads the server's facts. The project directory's disk is measured only when a
    /// directory is given; without one those two values stay unknown.
    pub async fn probe(&self, directory: Option<&str>) -> Result<ServerFacts> {
        let result = self
            .exec(
                &[
                    "sh".into(),
                    "-c".into(),
                    PROBE.into(),
                    "probe".into(),
                    directory.unwrap_or_default().into(),
                ],
                None,
                Duration::from_secs(12),
            )
            .await?;
        let mut facts = facts(&String::from_utf8_lossy(&result.stdout));
        facts.latency_ms = self.ping().await.ok();
        Ok(facts)
    }

    /// Looks for every supported agent CLI and runtime dependency where a login shell and the
    /// usual user installers would put them.
    pub async fn tools(&self) -> Result<ServerTools> {
        let mut argv = vec![
            "sh".to_owned(),
            "-c".into(),
            format!("{USER_PATH}{TOOLS}"),
            "tools".into(),
        ];
        argv.extend(
            AGENT_CLIS
                .iter()
                .chain(RUNTIMES)
                .map(|name| (*name).to_owned()),
        );
        let result = self.exec(&argv, None, Duration::from_secs(90)).await?;
        if result.exit_code != Some(0) {
            return Err(diagnostic::command_failure(
                "tool probe",
                &String::from_utf8_lossy(&result.stderr),
            ));
        }
        Ok(tools(&String::from_utf8_lossy(&result.stdout)))
    }

    /// Resolves a directory on the server, or says why it cannot be used: it does not exist,
    /// is not a directory, or the SSH user lacks access (`writable` also requires write access).
    pub async fn directory(&self, directory: &str, writable: bool) -> Result<String> {
        let result = self
            .exec(
                &[
                    "sh".into(),
                    "-c".into(),
                    DIRECTORY.into(),
                    "directory".into(),
                    directory.into(),
                    if writable { "w" } else { "" }.into(),
                ],
                None,
                Duration::from_secs(15),
            )
            .await?;
        diagnostic::directory(&String::from_utf8_lossy(&result.stdout), directory)
    }
}

/// Reads the `key=value` lines of the facts probe. A key that is absent stays `None`.
fn facts(output: &str) -> ServerFacts {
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
    ServerFacts {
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
        uptime_secs: number("uptime"),
        data_disk_total_kib: number("data_disk_total"),
        data_disk_available_kib: number("data_disk_available"),
        latency_ms: None,
    }
}

/// Reads the tool probe: `path=`, `user_session=` and one tab-separated `tool` line each.
fn tools(output: &str) -> ServerTools {
    let mut found = ServerTools {
        read_at: chrono::Utc::now().to_rfc3339(),
        search_path: Vec::new(),
        user_session: None,
        tools: Vec::new(),
    };
    for line in output.lines() {
        if let Some(path) = line.strip_prefix("path=") {
            found.search_path = path
                .split(':')
                .filter(|dir| !dir.is_empty())
                .map(str::to_owned)
                .collect();
        } else if let Some(answer) = line.strip_prefix("user_session=") {
            found.user_session = Some(answer == "yes");
        } else if let Some(tool) = line.strip_prefix("tool\t") {
            let mut fields = tool.split('\t');
            let Some(name) = fields.next().filter(|name| !name.is_empty()) else {
                continue;
            };
            let path = fields.next().filter(|path| path.starts_with('/'));
            let version = fields
                .next()
                .map(str::trim)
                .filter(|version| path.is_some() && !version.is_empty())
                .map(|version| version.chars().take(200).collect());
            found.tools.push(ServerTool {
                name: name.to_owned(),
                kind: if AGENT_CLIS.contains(&name) {
                    ToolKind::Agent
                } else {
                    ToolKind::Runtime
                },
                path: path.map(str::to_owned),
                version,
                diagnostic: None,
            });
        }
    }
    // The directories themselves are in `search_path`; repeating them per tool is noise.
    let searched = found.search_path.len();
    for tool in &mut found.tools {
        if tool.kind == ToolKind::Agent && tool.path.is_none() {
            tool.diagnostic = Some(
                *failure(
                    "agent_cli_missing",
                    format!(
                        "{} was not found in the {searched} directories searched (the login shell's PATH and the per-user install directories).",
                        tool.name
                    ),
                )
                .0,
            );
        }
    }
    found
}

async fn direct(
    handle: &client::Handle<Verifier>,
    host: &str,
    port: u16,
    from: u16,
) -> Result<SshChannel> {
    timed(Duration::from_secs(10), async {
        handle
            .channel_open_direct_tcpip(host, u32::from(port), "127.0.0.1", u32::from(from))
            .await
            .map_err(|error| diagnostic::forward_failure(error, host, port))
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
                // Small packets (keystrokes, the latency ping) are sent at once instead of
                // waiting for the peer's delayed acknowledgement of earlier data.
                stream.set_nodelay(true)?;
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
  if [ -n "$1" ]; then df -kP -- "$1" 2>/dev/null | awk 'NR==2{print "disk_total="$2"\ndisk_available="$4}'; fi
  awk '{printf "uptime=%d\n", $1}' /proc/uptime 2>/dev/null
  data=$HOME/.viscosity-code; [ -d "$data" ] || data=$HOME
  df -kP -- "$data" 2>/dev/null | awk 'NR==2{print "data_disk_total="$2"\ndata_disk_available="$4}'
fi
for tool in git rg claude codex; do
  if command -v "$tool" >/dev/null 2>&1; then value=yes; else value=no; fi
  printf '%s=%s\n' "$tool" "$value"
done
"#;

/// The agent CLIs and ACP adapters the app can drive, and what they and the helper need.
const AGENT_CLIS: &[&str] = &[
    "claude",
    "codex",
    "opencode",
    "grok",
    "devin",
    "cursor-agent",
    "claude-agent-acp",
    "codex-acp",
];
const RUNTIMES: &[&str] = &["git", "node", "npm", "bun", "gh", "systemctl"];

/// Extends `PATH` with what the user's login shell would add and with the usual per-user
/// install directories, so tools installed for the user are found over a non-login SSH exec.
/// Used by the tool probe and to start the remote daemon, so both see the same tools.
///
/// `vc_capture` runs a command for at most five seconds with its output in a temporary file.
/// Nothing is read through a pipe, which would stay open for as long as any process the
/// command left in the background (a login profile that starts a service), and the bound
/// does not need `timeout` to be installed. The command runs in its own process group where
/// `setsid` exists, so a command that is cut off takes what it was running in the foreground
/// with it. The temporary file is removed when the script ends for any reason, including the
/// SSH channel closing under it (the next write then raises SIGPIPE).
// shortcut: the nvm entry is the highest installed version, not nvm's default alias; resolve
// the alias if a server needs an older default.
// shortcut: without `setsid` only the command itself is killed at the bound, not its children;
// start a process group another way if a server without util-linux or BusyBox matters.
pub(crate) const USER_PATH: &str = r#"
vc_out=
vc_close() { if [ -n "$vc_out" ]; then rm -f -- "$vc_out"; fi; vc_out=; }
trap vc_close EXIT
trap 'vc_close; exit 1' HUP INT TERM PIPE
vc_open() {
  vc_out=$(mktemp 2>/dev/null) || {
    vc_out=${TMPDIR:-/tmp}/.vc-probe.$$
    ( umask 077; set -C; : >"$vc_out" ) 2>/dev/null || vc_out=
  }
}
vc_capture() {
  if command -v setsid >/dev/null 2>&1; then
    setsid "$@" </dev/null >"${vc_out:-/dev/null}" 2>/dev/null &
    vc_pid=$!; vc_group=-$vc_pid
  else
    "$@" </dev/null >"${vc_out:-/dev/null}" 2>/dev/null &
    vc_pid=$!; vc_group=$vc_pid
  fi
  ( trap 'kill "$vc_nap" 2>/dev/null; exit 0' TERM
    sleep 5 & vc_nap=$!
    wait "$vc_nap"; kill -s KILL -- "$vc_group" ) </dev/null >/dev/null 2>&1 &
  vc_watch=$!
  wait "$vc_pid" 2>/dev/null; vc_status=$?
  kill "$vc_watch" 2>/dev/null; wait "$vc_watch" 2>/dev/null
  return "$vc_status"
}
vc_path() {
  vc_open; vc_found=
  if [ -n "$vc_out" ]; then
    vc_capture "${SHELL:-/bin/sh}" -lc 'printf "\n__vc_path__%s\n" "$PATH"'
    vc_found=$(sed -n 's/^__vc_path__//p' "$vc_out" | tail -n 1)
  fi
  vc_close
  vc_nvm=$(ls -d "${NVM_DIR:-$HOME/.nvm}"/versions/node/*/bin 2>/dev/null </dev/null)
  vc_nvm=$( { printf '%s\n' "$vc_nvm" | sort -V 2>/dev/null || printf '%s\n' "$vc_nvm" | sort; } | tail -n 1)
  vc_found="$vc_found:$HOME/.local/bin:$HOME/.npm-global/bin:$HOME/.bun/bin:$HOME/.cargo/bin:$HOME/.volta/bin:$HOME/.local/share/fnm/aliases/default/bin:$HOME/.fnm/aliases/default/bin:$vc_nvm"
  vc_ifs=$IFS; IFS=:
  for vc_dir in $vc_found; do
    case "$vc_dir" in /*) ;; *) continue ;; esac
    case ":$PATH:" in *":$vc_dir:"*) ;; *) PATH="$PATH:$vc_dir" ;; esac
  done
  IFS=$vc_ifs; export PATH
}
"#;

const TOOLS: &str = r#"
vc_path
printf 'path=%s\n' "$PATH"
vc_open
for tool in "$@"; do
  path=$(command -v "$tool" 2>/dev/null) || path=
  version=
  case "$path" in /*)
    vc_capture "$path" --version
    if [ -n "$vc_out" ]; then version=$(head -n 1 "$vc_out" | tr '\t' ' '); fi ;;
  esac
  printf 'tool\t%s\t%s\t%s\n' "$tool" "$path" "$version"
done
sshd=$(command -v sshd 2>/dev/null) || sshd=
for candidate in /usr/sbin/sshd /usr/local/sbin/sshd; do
  if [ -z "$sshd" ] && [ -x "$candidate" ]; then sshd=$candidate; fi
done
version=
case "$sshd" in /*)
  vc_capture sh -c '"$1" -V 2>&1' sh "$sshd"
  if [ -n "$vc_out" ]; then version=$(sed -n 's/^\(OpenSSH_[^ ,]*\).*/\1/p' "$vc_out" | head -n 1); fi ;;
esac
printf 'tool\tsshd\t%s\t%s\n' "$sshd" "$version"
if command -v systemctl >/dev/null 2>&1; then
  if vc_capture systemctl --user show-environment; then echo user_session=yes; else echo user_session=no; fi
fi
vc_close
"#;

const DIRECTORY: &str = r#"
if ! [ -e "$1" ]; then printf missing; exit 0; fi
if ! [ -d "$1" ]; then printf not_directory; exit 0; fi
if ! cd -- "$1" 2>/dev/null; then printf denied; exit 0; fi
if ! [ -r . ]; then printf unreadable; exit 0; fi
if [ -n "$2" ] && ! [ -w . ]; then printf unwritable; exit 0; fi
printf 'ok\n%s' "$(pwd -P)"
"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn facts_parser_reads_a_linux_probe_and_leaves_other_systems_unavailable() {
        let linux = facts(include_str!(
            "../../../fixtures/remote-probe/facts-linux.txt"
        ));
        assert_eq!(linux.os.as_deref(), Some("Linux"));
        assert_eq!(linux.distribution.as_deref(), Some("Ubuntu 24.04.5 LTS"));
        assert_eq!(linux.cpu_count, Some(4));
        assert_eq!(linux.load.as_deref(), Some("0.00 0.22 0.75"));
        assert_eq!(linux.memory_total_kib, Some(16_473_316));
        assert_eq!(linux.memory_available_kib, Some(15_614_324));
        assert_eq!(linux.disk_available_kib, Some(30_440_988));
        assert_eq!(linux.data_disk_total_kib, Some(264_212_084));
        assert_eq!(linux.data_disk_available_kib, Some(30_440_988));
        assert_eq!(linux.uptime_secs, Some(14_883));
        assert_eq!((linux.git, linux.codex), (Some(true), Some(false)));
        assert_eq!(linux.latency_ms, None);
        let other = facts(include_str!(
            "../../../fixtures/remote-probe/facts-darwin.txt"
        ));
        assert_eq!(other.os.as_deref(), Some("Darwin"));
        assert_eq!(other.arch.as_deref(), Some("arm64"));
        assert_eq!(other.git, Some(true));
        assert_eq!(
            (other.cpu_count, other.load, other.memory_total_kib),
            (None, None, None)
        );
        assert_eq!(
            (other.memory_available_kib, other.disk_available_kib),
            (None, None)
        );
        assert_eq!(
            (other.data_disk_available_kib, other.uptime_secs),
            (None, None)
        );
    }

    #[test]
    fn tools_parser_reads_paths_versions_and_marks_missing_agents() {
        let found = tools(include_str!(
            "../../../fixtures/remote-probe/tools-linux.txt"
        ));
        assert_eq!(
            found.search_path.last().unwrap(),
            "/root/.fnm/aliases/default/bin"
        );
        assert!(found.search_path.contains(&"/root/.npm-global/bin".into()));
        assert_eq!(found.user_session, Some(false));
        let tool = |name: &str| found.tools.iter().find(|tool| tool.name == name).unwrap();
        let claude = tool("claude");
        assert_eq!(claude.path.as_deref(), Some("/opt/node22/bin/claude"));
        assert_eq!(claude.version.as_deref(), Some("2.1.332 (Claude Code)"));
        assert_eq!(claude.kind, ToolKind::Agent);
        assert!(claude.diagnostic.is_none());
        let missing = tool("codex");
        assert_eq!((&missing.path, &missing.version), (&None, &None));
        let diagnostic = missing.diagnostic.as_ref().unwrap();
        assert_eq!(diagnostic.kind, "agent_cli_missing");
        assert!(
            diagnostic.detail.starts_with(&format!(
                "codex was not found in the {} directories searched",
                found.search_path.len()
            )),
            "{}",
            diagnostic.detail
        );
        assert_eq!(tool("git").kind, ToolKind::Runtime);
        assert_eq!(tool("git").version.as_deref(), Some("git version 2.43.0"));
        assert_eq!(tool("bun").path.as_deref(), Some("/root/.bun/bin/bun"));
        assert_eq!(tool("sshd").version.as_deref(), Some("OpenSSH_9.6p1"));
        assert_eq!(
            found.tools.len(),
            AGENT_CLIS.len() + RUNTIMES.len() + 1,
            "one line per tool asked for, plus sshd"
        );
        // Not captured: a tool that printed nothing for --version, a missing runtime, and a
        // name the shell resolved to something other than a file.
        let odd = tools(
            "path=/usr/bin\ntool\tcodex-acp\t/usr/bin/codex-acp\t\ntool\tbun\t\t\ntool\tgit\tgit\tx\n",
        );
        let tool = |name: &str| odd.tools.iter().find(|tool| tool.name == name).unwrap();
        assert_eq!(
            tool("codex-acp").path.as_deref(),
            Some("/usr/bin/codex-acp")
        );
        assert_eq!(tool("codex-acp").version, None);
        assert!(tool("bun").path.is_none() && tool("bun").diagnostic.is_none());
        assert_eq!((&tool("git").path, &tool("git").version), (&None, &None));
        assert_eq!(odd.user_session, None);
    }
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
