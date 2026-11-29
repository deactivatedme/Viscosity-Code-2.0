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

#[derive(Default)]
pub struct Git {
    #[cfg(test)]
    pub(crate) isolated: bool,
}

impl Git {
    fn command<I, S>(&self, dir: &Path, args: I) -> Command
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
                "protocol.allow=never",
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
                ("GIT_ALLOW_PROTOCOL", ""),
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        // The RPC root is authoritative, including when the host launches from a Git hook.
        for name in [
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
        ] {
            command.env_remove(name);
        }
        #[cfg(test)]
        if self.isolated {
            command.envs([
                ("GIT_CONFIG_GLOBAL", "/dev/null"),
                ("GIT_ALLOW_PROTOCOL", "file"),
                ("GIT_CONFIG_SYSTEM", "/dev/null"),
            ]);
        }
        command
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
        self.capture_command(command, limit)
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
        let (output, truncated) = self.capture_command(command, limit)?;
        if output.status.success() || (allow_no_match && output.status.code() == Some(1)) {
            Ok((output.stdout, truncated))
        } else {
            Err(failure(&output))
        }
    }

    fn capture_command(&self, mut command: Command, limit: usize) -> Result<(Output, bool)> {
        tokio::runtime::Handle::current().block_on(async {
            tokio::time::timeout(Duration::from_secs(60), async {
                let mut child = command.spawn().map_err(|error| {
                    if error.kind() == ErrorKind::NotFound {
                        RpcError::unavailable("Git is not installed")
                    } else {
                        error.into()
                    }
                })?;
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
            .map_err(|_| RpcError::timeout("Git command exceeded 60 seconds"))?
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
