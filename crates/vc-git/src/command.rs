use std::{
    ffi::OsStr,
    io::ErrorKind,
    path::Path,
    process::{Output, Stdio},
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt},
    process::Command,
};
use vc_protocol::RpcError;

pub type Result<T> = std::result::Result<T, RpcError>;

/// Longest a fetch or push may run: a remote that never answers, or a credential helper that
/// waits for input, ends with a timeout instead of holding the request.
const NETWORK_TIMEOUT: Duration = Duration::from_secs(120);
const LOCAL_TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Default)]
pub struct Git {
    #[cfg(test)]
    pub(crate) isolated: bool,
    #[cfg(test)]
    pub(crate) network_timeout: Option<Duration>,
}

/// An inherited `GIT_ALLOW_PROTOCOL` overrides `protocol.ext.allow=never`, so `ext` is dropped
/// from it; the rest of the user's list is kept.
fn without_ext(allowed: &OsStr) -> String {
    allowed
        .to_string_lossy()
        .split(':')
        .filter(|name| *name != "ext")
        .collect::<Vec<_>>()
        .join(":")
}

#[cfg(test)]
#[test]
fn an_inherited_protocol_list_is_kept_without_ext() {
    assert_eq!(without_ext(OsStr::new("https:ssh")), "https:ssh");
    assert_eq!(without_ext(OsStr::new("ext:https")), "https");
    assert_eq!(without_ext(OsStr::new("ext")), "");
    assert_eq!(without_ext(OsStr::new("")), "");
}

/// Variables that point git at another repository. The RPC root is authoritative, including
/// when the host launches from a Git hook; gh, which runs git, drops them too.
pub const REPOSITORY_ENV: &[&str] = &[
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_COMMON_DIR",
    "GIT_INDEX_FILE",
    "GIT_NAMESPACE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_PREFIX",
    "GIT_GLOB_PATHSPECS",
    "GIT_NOGLOB_PATHSPECS",
    "GIT_ICASE_PATHSPECS",
];

/// Tracing prints transport commands, URLs with credentials included, to stderr, which
/// reaches error messages.
pub const TRACE_ENV: &[&str] = &[
    "GIT_TRACE",
    "GIT_TRACE_PACKET",
    "GIT_TRACE_PACKFILE",
    "GIT_TRACE_PERFORMANCE",
    "GIT_TRACE_SETUP",
    "GIT_TRACE_CURL",
    "GIT_TRACE_CURL_NO_DATA",
    "GIT_TRACE_SHALLOW",
    "GIT_TRACE2",
    "GIT_TRACE2_EVENT",
    "GIT_TRACE2_PERF",
    "GIT_CURL_VERBOSE",
    "GIT_TRACE_REDACT",
];

impl Git {
    fn command<I, S>(&self, dir: &Path, args: I) -> Command
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        self.base(dir, false, args)
    }

    /// Every call is offline (`protocol.allow=never`) except the deliberate network surface
    /// (`network`): fetch, push and reading a remote's default branch.
    fn base<I, S>(&self, dir: &Path, network: bool, args: I) -> Command
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        let mut command = Command::from(vc_platform::raw_command("git"));
        command
            .arg("-C")
            .arg(dir)
            .args([
                "--no-optional-locks",
                "-c",
                "core.quotepath=off",
                "-c",
                "color.ui=false",
                "-c",
                if network {
                    "protocol.ext.allow=never"
                } else {
                    "protocol.allow=never"
                },
                "-c",
                "core.fsmonitor=false",
                "-c",
                "submodule.recurse=false",
            ])
            .args(args)
            .envs([
                ("GIT_TERMINAL_PROMPT", "0"),
                ("GIT_OPTIONAL_LOCKS", "0"),
                ("LC_ALL", "C"),
                ("GIT_LITERAL_PATHSPECS", "1"),
                ("GIT_NO_LAZY_FETCH", "1"),
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        for name in REPOSITORY_ENV.iter().chain(TRACE_ENV) {
            command.env_remove(name);
        }
        if network {
            // The user's protocol policy applies; only `ext::` (runs a command) is refused.
            if let Some(allowed) = std::env::var_os("GIT_ALLOW_PROTOCOL") {
                command.env("GIT_ALLOW_PROTOCOL", without_ext(&allowed));
            }
        } else {
            command.env("GIT_ALLOW_PROTOCOL", "");
        }
        #[cfg(test)]
        if self.isolated {
            command.envs([
                ("GIT_CONFIG_GLOBAL", "/dev/null"),
                ("GIT_CONFIG_SYSTEM", "/dev/null"),
            ]);
            if !network {
                command.env("GIT_ALLOW_PROTOCOL", "file");
            }
            for name in ["GIT_ASKPASS", "SSH_ASKPASS", "GIT_CONFIG_COUNT"] {
                command.env_remove(name);
            }
        }
        command
    }

    /// Runs a network command with the user's git, its configuration and credential helpers.
    /// It never prompts: no terminal prompt, and ssh in batch mode unless the user configured
    /// their own ssh command.
    pub(crate) fn network<I, S>(&self, dir: &Path, args: I) -> Result<Output>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        let configured = self.run(dir, ["config", "--get", "core.sshCommand"])?;
        let mut command = self.base(dir, true, args);
        if !configured.status.success()
            && std::env::var_os("GIT_SSH_COMMAND").is_none()
            && std::env::var_os("GIT_SSH").is_none()
        {
            command.env("GIT_SSH_COMMAND", "ssh -o BatchMode=yes");
        }
        self.capture_command(command, usize::MAX, true)
            .map(|(output, _)| output)
    }

    pub(crate) fn run<I, S>(&self, dir: &Path, args: I) -> Result<Output>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        self.capture(dir, args, usize::MAX)
            .map(|(output, _)| output)
    }

    pub(crate) fn limited_output<I, S>(
        &self,
        dir: &Path,
        args: I,
        limit: usize,
    ) -> Result<(Vec<u8>, bool)>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        let (output, truncated) = self.capture(dir, args, limit)?;
        if output.status.success() {
            Ok((output.stdout, truncated))
        } else {
            Err(failure(&output))
        }
    }

    fn capture<I, S>(&self, dir: &Path, args: I, limit: usize) -> Result<(Output, bool)>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        let command = self.command(dir, args);
        self.capture_command(command, limit, false)
    }

    pub fn shadow(
        &self,
        root: &Path,
        shadow: &Path,
        args: &[&str],
        limit: usize,
    ) -> Result<(Vec<u8>, bool)> {
        self.shadow_process(root, shadow, args, limit, None, false)
    }

    pub fn shadow_process(
        &self,
        root: &Path,
        shadow: &Path,
        args: &[&str],
        limit: usize,
        input: Option<&Path>,
        allow_no_match: bool,
    ) -> Result<(Vec<u8>, bool)> {
        let mut git_dir = std::ffi::OsString::from("--git-dir=");
        git_dir.push(shadow);
        let mut work_tree = std::ffi::OsString::from("--work-tree=");
        work_tree.push(root);
        let prefix = [
            git_dir,
            work_tree,
            "-c".into(),
            "user.name=Viscosity".into(),
            "-c".into(),
            "user.email=checkpoints@localhost".into(),
            "-c".into(),
            "commit.gpgsign=false".into(),
            "-c".into(),
            "core.autocrlf=false".into(),
            "-c".into(),
            "core.quotePath=false".into(),
            "-c".into(),
            "core.hooksPath=".into(),
        ];
        let mut command = self.command(
            root,
            prefix
                .iter()
                .map(AsRef::as_ref)
                .chain(args.iter().map(OsStr::new)),
        );
        let null = if cfg!(windows) { "NUL" } else { "/dev/null" };
        command.envs([
            ("GIT_CONFIG_GLOBAL", null),
            ("GIT_CONFIG_SYSTEM", null),
            ("GIT_CONFIG_NOSYSTEM", "1"),
            ("GIT_AUTHOR_NAME", "Viscosity"),
            ("GIT_AUTHOR_EMAIL", "checkpoints@localhost"),
            ("GIT_COMMITTER_NAME", "Viscosity"),
            ("GIT_COMMITTER_EMAIL", "checkpoints@localhost"),
        ]);
        for key in [
            "GIT_CONFIG",
            "GIT_CONFIG_COUNT",
            "GIT_CONFIG_PARAMETERS",
            "GIT_TEMPLATE_DIR",
            "GIT_ATTR_SOURCE",
            "GIT_AUTHOR_DATE",
            "GIT_COMMITTER_DATE",
        ] {
            command.env_remove(key);
        }
        if args.first() == Some(&"check-ignore") {
            command.env_remove("GIT_LITERAL_PATHSPECS");
        }
        if let Some(path) = input {
            command.stdin(Stdio::from(std::fs::File::open(path)?));
        }
        let (output, truncated) = self.capture_command(command, limit, false)?;
        if output.status.success() || (allow_no_match && output.status.code() == Some(1)) {
            Ok((output.stdout, truncated))
        } else {
            Err(failure(&output))
        }
    }

    fn capture_command(
        &self,
        mut command: Command,
        limit: usize,
        network: bool,
    ) -> Result<(Output, bool)> {
        #[cfg(test)]
        let network_timeout = self.network_timeout.unwrap_or(NETWORK_TIMEOUT);
        #[cfg(not(test))]
        let network_timeout = NETWORK_TIMEOUT;
        let timeout = if network {
            network_timeout
        } else {
            LOCAL_TIMEOUT
        };
        tokio::runtime::Handle::current().block_on(async {
            tokio::time::timeout(timeout, async {
                let spawn_error = |error: std::io::Error| {
                    if error.kind() == ErrorKind::NotFound {
                        RpcError::unavailable("Git is not installed")
                    } else {
                        error.into()
                    }
                };
                let mut tree: Option<vc_platform::TreeChild> = None;
                let mut plain = None;
                let child: &mut tokio::process::Child = if network {
                    // A process group: on timeout the remote helper and ssh end with git.
                    &mut *tree.insert(vc_platform::spawn_tree(&mut command).map_err(spawn_error)?)
                } else {
                    plain.insert(command.spawn().map_err(spawn_error)?)
                };
                let stdout = child
                    .stdout
                    .take()
                    .ok_or_else(|| RpcError::io("Git stdout is unavailable"))?;
                let stderr = child
                    .stderr
                    .take()
                    .ok_or_else(|| RpcError::io("Git stderr is unavailable"))?;
                let (status, (stdout, truncated), (stderr, _)) =
                    tokio::try_join!(child.wait(), capped(stdout, limit), capped(stderr, 8192))?;
                Ok((
                    Output {
                        status,
                        stdout,
                        stderr,
                    },
                    truncated,
                ))
            })
            .await
            .map_err(|_| {
                RpcError::timeout(format!(
                    "Git command exceeded {} seconds",
                    timeout.as_secs()
                ))
            })?
        })
    }

    pub(crate) fn output<I, S>(&self, dir: &Path, args: I) -> Result<Vec<u8>>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        let output = self.run(dir, args)?;
        if output.status.success() {
            Ok(output.stdout)
        } else {
            Err(failure(&output))
        }
    }
}

async fn capped(
    mut reader: impl AsyncRead + Unpin,
    limit: usize,
) -> std::io::Result<(Vec<u8>, bool)> {
    let mut retained = Vec::new();
    let mut truncated = false;
    let mut buffer = [0; 8192];
    loop {
        let read = reader.read(&mut buffer).await?;
        if read == 0 {
            return Ok((retained, truncated));
        }
        let keep = limit.saturating_sub(retained.len()).min(read);
        retained.extend_from_slice(&buffer[..keep]);
        truncated |= keep < read;
    }
}

pub(crate) fn utf8(bytes: &[u8]) -> Result<&str> {
    std::str::from_utf8(bytes).map_err(|_| RpcError::unsupported("Git output is not valid UTF-8"))
}

pub(crate) fn message(output: &Output) -> String {
    let message = String::from_utf8_lossy(&output.stderr);
    let trimmed = message.trim();
    if trimmed.is_empty() {
        format!("Git exited with {}", output.status)
    } else {
        trimmed[..trimmed.floor_char_boundary(2048)].to_owned()
    }
}

pub(crate) fn failure(output: &Output) -> RpcError {
    let message = message(output);
    if [
        "would be overwritten",
        "would be lost",
        "unmerged",
        "not uptodate",
        "local changes",
        "CONFLICT",
        "already checked out",
        "not fully merged",
        "contains modified or untracked files",
    ]
    .iter()
    .any(|needle| message.contains(needle))
    {
        RpcError::conflict(message)
    } else if [
        "unknown revision",
        "bad revision",
        "invalid reference",
        "did not match any",
        "not a valid object name",
        "not a git repository",
        "unknown switch",
        "Needed a single revision",
        "bad object",
    ]
    .iter()
    .any(|needle| message.contains(needle))
    {
        RpcError::not_found(message)
    } else if ["invalid", "usage:"]
        .iter()
        .any(|needle| message.contains(needle))
    {
        RpcError::invalid_params(message)
    } else {
        RpcError::io(message)
    }
}
