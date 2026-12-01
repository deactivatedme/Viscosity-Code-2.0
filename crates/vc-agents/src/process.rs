use crate::{EventSink, Outcome, TurnHandle, TurnRequest};
use std::{
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::Command,
    sync::watch,
};
use vc_protocol::{AdapterStatus, AgentAuth, AgentErrorCode, AgentEvent, AuthState, RpcError};

pub trait Parser: Send + 'static {
    fn parse(&mut self, line: &str) -> Vec<AgentEvent>;
}
const OUT_LIMIT: usize = 64 * 1024;

pub fn cap(text: &str, size: usize) -> String {
    const MARK: &str = "\n[truncated]";
    if text.len() <= size {
        return text.to_owned();
    }
    let offset = text.floor_char_boundary(size.saturating_sub(MARK.len()));
    format!("{}{}", &text[..offset], MARK)
}

pub fn scrub(text: &str) -> String {
    vc_secrets::scrub(text)
}

/// Replaces a command's inherited environment with the agent environment policy
/// (`vc_secrets::environment`). Every process started for an agent goes through this;
/// `documented` is the started vendor CLI's own variables (empty for anything else, such as a
/// validation command running agent-written code).
pub fn protect_environment<'a>(command: &'a mut Command, documented: &[&str]) -> &'a mut Command {
    command
        .env_clear()
        .envs(vc_secrets::environment::agent_environment(documented))
}

pub fn filtered(text: &str) -> String {
    cap(&scrub(text), OUT_LIMIT)
}

pub fn executable(name: &str, requested: Option<&Path>) -> Option<PathBuf> {
    if let Some(path) = requested {
        return vc_platform::executable_candidate(path.to_owned());
    }
    let cwd = std::env::current_dir().ok()?;
    let search = std::env::var_os("PATH");
    vc_platform::find_program(Path::new(name), &cwd, search.as_deref())
}

pub(crate) fn command(executable: &Path, documented: &[&str]) -> std::io::Result<Command> {
    let mut command = Command::from(vc_platform::command(executable)?);
    protect_environment(&mut command, documented).kill_on_drop(true);
    Ok(command)
}

pub fn unknown_auth() -> AgentAuth {
    AgentAuth {
        state: AuthState::Unknown,
        method: None,
        plan: None,
    }
}

pub async fn probe(
    path: Option<PathBuf>,
    vendor: &str,
    auth_args: &[&str],
    env: &[(&str, &str)],
    documented: &[&str],
    map: impl Fn(&str, bool) -> AgentAuth,
) -> AdapterStatus {
    let mut status = AdapterStatus {
        install_hint: None,
        installed: false,
        executable_path: None,
        version: None,
        auth: unknown_auth(),
        problems: vec![],
    };
    let Some(path) = path else {
        status
            .problems
            .push(format!("{vendor} executable was not found"));
        return status;
    };
    status.installed = true;
    status.executable_path = Some(path.to_string_lossy().into_owned());
    let mut version = match command(&path, documented) {
        Ok(command) => command,
        Err(error) => {
            status.problems.push(scrub(&error.to_string()));
            return status;
        }
    };
    match version
        .arg("--version")
        .envs(env.iter().copied())
        .output()
        .await
    {
        Ok(output) if output.status.success() => {
            status.version = Some(cap(
                &scrub(String::from_utf8_lossy(&output.stdout).trim()),
                200,
            ));
        }
        _ => status
            .problems
            .push(format!("{vendor} did not report a version")),
    }
    if auth_args.is_empty() {
        return status;
    }
    let result = match command(&path, documented) {
        Ok(mut command) => {
            command
                .args(auth_args)
                .envs(env.iter().copied())
                .output()
                .await
        }
        Err(error) => Err(error),
    };
    match result {
        Ok(output) => {
            let content = if output.stdout.is_empty() {
                &output.stderr
            } else {
                &output.stdout
            };
            status.auth = map(&String::from_utf8_lossy(content), output.status.success());
        }
        Err(_) => status
            .problems
            .push(format!("{vendor} could not report authentication status")),
    }
    status
}

struct ChildHandle {
    cancel: watch::Sender<bool>,
    pid: Option<u32>,
}
impl TurnHandle for ChildHandle {
    fn cancel(&self) {
        self.cancel.send_replace(true);
    }
    fn pid(&self) -> Option<u32> {
        self.pid
    }
}
impl Drop for ChildHandle {
    fn drop(&mut self) {
        self.cancel.send_replace(true);
    }
}

#[cfg(unix)]
pub(crate) fn signal(pid: Option<u32>, sig: rustix::process::Signal) {
    if let Some(pid) = pid
        .and_then(|p| i32::try_from(p).ok())
        .and_then(rustix::process::Pid::from_raw)
    {
        let _ = rustix::process::kill_process_group(pid, sig);
    }
}

pub fn start(
    request: TurnRequest,
    path: PathBuf,
    args: Vec<String>,
    documented: &[&str],
    sink: EventSink,
    mut parser: impl Parser,
) -> Result<Box<dyn TurnHandle>, RpcError> {
    let mut cmd = command(&path, documented)?;
    cmd.args(args)
        .envs(&request.env)
        .current_dir(&request.cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(bytes) = request.memory_limit {
        vc_platform::limit_memory(&mut cmd, bytes);
    }
    let mut child = vc_platform::spawn_tree(&mut cmd).map_err(|error| {
        RpcError::io(scrub(&format!(
            "Could not start {}: {error}",
            path.display()
        )))
    })?;
    let pid = child.id();
    let mut stdin = child
        .stdin
        .take()
        .ok_or_else(|| RpcError::internal("CLI stdin was unavailable"))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| RpcError::internal("CLI stdout was unavailable"))?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| RpcError::internal("CLI stderr was unavailable"))?;
    let (cancel, mut signal_receiver) = watch::channel(false);
    tokio::spawn(async move {
        let input = tokio::spawn(async move {
            let result = stdin.write_all(request.prompt.as_bytes()).await;
            let _ = stdin.shutdown().await;
            result
        });
        let errors = tokio::spawn(async move {
            let mut stderr = stderr;
            let mut tail = Vec::new();
            let mut chunk = [0; 4096];
            while let Ok(length) = stderr.read(&mut chunk).await {
                if length == 0 {
                    break;
                }
                tail.extend_from_slice(&chunk[..length]);
                let evict = tail.len().saturating_sub(2048);
                tail.drain(..evict);
            }
            scrub(String::from_utf8_lossy(&tail).trim())
        });
        let events = sink.clone();
        let output = tokio::spawn(async move {
            let mut result = None;
            let mut lines = BufReader::new(stdout);
            let mut bytes = Vec::new();
            loop {
                bytes.clear();
                match lines.read_until(b'\n', &mut bytes).await {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {}
                }
                let line = String::from_utf8_lossy(&bytes);
                for event in parser.parse(&line) {
                    match &event {
                        AgentEvent::TurnCompleted { is_error, .. } => {
                            result = Some(if *is_error {
                                Outcome::Error
                            } else {
                                Outcome::Completed
                            });
                        }
                        AgentEvent::Error { .. } => {
                            result = Some(Outcome::Error);
                        }
                        _ => {}
                    }
                    events.event(event);
                }
            }
            result
        });

        let result = tokio::select! {
            result = child.wait() => (false, result),
            _ = signal_receiver.changed() => {
                #[cfg(unix)] signal(child.id(), rustix::process::Signal::INT);
                #[cfg(not(unix))] let _ = child.start_kill();
                let status = match tokio::time::timeout(Duration::from_secs(3), child.wait()).await {
                    Ok(status) => status,
                    Err(_) => {
                        #[cfg(unix)] signal(child.id(), rustix::process::Signal::KILL);
                        let _ = child.start_kill();
                        child.wait().await
                    }
                };
                (true, status)
            }
        };
        let parsed = output.await.ok().flatten();
        let errors = errors.await.unwrap_or_default();
        let input = input.await.ok().and_then(Result::err);
        let fallback = || {
            if let Some(error) = input {
                scrub(&error.to_string())
            } else {
                "CLI exited without a completed turn".into()
            }
        };
        let outcome = if result.0 {
            sink.event(AgentEvent::TurnCompleted {
                stop_reason: Some("cancelled".into()),
                duration_ms: None,
                is_error: false,
            });
            Outcome::Cancelled
        } else if let Some(parsed) = parsed {
            if let Ok(status) = result.1
                && !status.success()
            {
                sink.event(AgentEvent::Diagnostic {
                    message: format!(
                        "CLI exited after reporting the turn result ({status}): {errors}"
                    ),
                });
            }
            parsed
        } else {
            let status = result
                .1
                .map_or_else(|error| error.to_string(), |status| status.to_string());
            let message = if errors.is_empty() {
                format!("{status}: {}", fallback())
            } else {
                errors
            };
            sink.event(AgentEvent::Error {
                code: AgentErrorCode::ProcessExit,
                message,
                recoverable: true,
            });
            Outcome::Error
        };
        sink.close(outcome);
    });
    Ok(Box::new(ChildHandle { cancel, pid }))
}
