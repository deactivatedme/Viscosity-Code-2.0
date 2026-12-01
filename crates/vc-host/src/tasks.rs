use super::{Host, Result, emit, lock, store_error};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::{Path, PathBuf},
    process::Stdio,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncRead, AsyncReadExt},
    process::Command,
    sync::{Notify, broadcast, oneshot},
};
use vc_protocol::*;

const TAIL: usize = 16 * 1024;

pub(super) fn valid_relative(path: &str) -> bool {
    !path.contains(['\0', '\\', ':'])
        && !Path::new(path).components().any(|part| {
            matches!(
                part,
                std::path::Component::RootDir
                    | std::path::Component::Prefix(_)
                    | std::path::Component::ParentDir
            )
        })
}

fn valid_env(env: &BTreeMap<String, String>) -> bool {
    env.iter().all(|(name, value)| {
        let mut chars = name.chars();
        chars
            .next()
            .is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
            && chars.all(|character| character.is_ascii_alphanumeric() || character == '_')
            && !value.contains('\0')
    })
}

fn valid_argv(argv: &[String]) -> bool {
    argv.first()
        .is_some_and(|program| !program.trim().is_empty())
        && argv.iter().all(|arg| !arg.contains('\0'))
}

pub(super) fn profiles(value: serde_json::Value) -> Result<Vec<EnvironmentProfile>> {
    let profiles: Vec<EnvironmentProfile> = serde_json::from_value(value)
        .map_err(|_| RpcError::invalid_params("Invalid environment profile structure"))?;
    let mut ids = HashSet::new();
    for profile in &profiles {
        if profile.id.trim().is_empty()
            || !ids.insert(&profile.id)
            || profile.name.trim().is_empty()
            || profile
                .cwd
                .as_deref()
                .is_some_and(|cwd| !valid_relative(cwd))
            || profile.env.as_ref().is_some_and(|env| !valid_env(env))
        {
            return Err(RpcError::invalid_params(
                "Environment profiles require a unique ID, a name, a workspace-relative directory and valid variable names",
            ));
        }
        let mut task_ids = HashSet::new();
        for task in profile.tasks.iter().flatten() {
            if task.id.trim().is_empty()
                || !task_ids.insert(&task.id)
                || task.label.trim().is_empty()
                || !valid_argv(&task.argv)
                || task.cwd.as_deref().is_some_and(|cwd| !valid_relative(cwd))
            {
                return Err(RpcError::invalid_params(
                    "Environment tasks require a unique ID, a label, an argument vector and a workspace-relative directory",
                ));
            }
        }
    }
    Ok(profiles)
}

struct RunningTask {
    stop: Arc<Notify>,
    pid: Option<u32>,
    program: String,
    started_at: String,
}
type Running = Arc<Mutex<HashMap<String, RunningTask>>>;
pub(super) struct Tasks {
    running: Running,
    events: broadcast::Sender<EventEnvelope>,
}

pub(super) struct Completion {
    pub exit: TaskExit,
    pub tail: String,
}

impl Drop for Tasks {
    fn drop(&mut self) {
        if let Ok(running) = lock(&self.running) {
            for task in running.values() {
                task.stop.notify_one();
            }
        }
    }
}

impl Tasks {
    pub fn new(events: broadcast::Sender<EventEnvelope>) -> Self {
        Self {
            running: Default::default(),
            events,
        }
    }

    /// `protected` runs the command with the agent environment: it runs code an agent wrote
    /// without the user starting it, so no credential of this process reaches it.
    pub fn start(
        &self,
        request: TaskRun,
        cwd: PathBuf,
        protected: bool,
    ) -> Result<(TaskRunId, oneshot::Receiver<Completion>)> {
        if !valid_argv(&request.argv) || request.env.as_ref().is_some_and(|env| !valid_env(env)) {
            return Err(RpcError::invalid_params(
                "Task requires a command and valid environment variables",
            ));
        }
        let start = Instant::now();
        let search = request
            .env
            .as_ref()
            .and_then(|value| value.get("PATH"))
            .map(std::ffi::OsString::from)
            .or_else(|| std::env::var_os("PATH"));
        let mut command = Command::from(vc_platform::command_in(
            Path::new(&request.argv[0]),
            &cwd,
            search.as_deref(),
        )?);
        if protected {
            command
                .env_clear()
                .envs(vc_secrets::environment::agent_environment(&[]));
        }
        command
            .args(&request.argv[1..])
            .envs(request.env.unwrap_or_default())
            .current_dir(cwd)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        #[cfg(unix)]
        command.process_group(0);
        let mut child = vc_platform::spawn_tree(&mut command)?;
        let record = RunningTask {
            stop: Arc::new(Notify::new()),
            pid: child.id(),
            program: request.argv[0].clone(),
            started_at: chrono::Utc::now().to_rfc3339(),
        };
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| RpcError::internal("Missing task stdout"))?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| RpcError::internal("Missing task stderr"))?;
        let task_run_id = uuid::Uuid::new_v4().to_string();
        let stop = record.stop.clone();
        lock(&self.running)?.insert(task_run_id.clone(), record);
        let (send, receive) = oneshot::channel();
        let active = self.running.clone();
        let events = self.events.clone();
        let id = task_run_id.clone();
        tokio::spawn(async move {
            let tail = Arc::new(Mutex::new(String::new()));
            let output = async {
                tokio::join!(
                    relay(stdout, &id, &request.workspace_id, &events, &tail),
                    relay(stderr, &id, &request.workspace_id, &events, &tail)
                );
            };
            let mut output = Box::pin(output);
            let mut output_complete = false;
            let status = tokio::select! {
                status = child.wait() => status,
                () = &mut output => {
                    output_complete = true;
                    tokio::select! {
                        status = child.wait() => status,
                        _ = stop.notified() => stop_child(&mut child).await,
                    }
                }
                _ = stop.notified() => stop_child(&mut child).await,
            };
            if !output_complete {
                let _ = tokio::time::timeout(Duration::from_secs(1), &mut output).await;
            }
            drop(output);
            let exit = TaskExit {
                task_run_id: id.clone(),
                workspace_id: request.workspace_id,
                exit_code: status.ok().and_then(|value| value.code()),
                duration_ms: start.elapsed().as_millis().try_into().unwrap_or(u64::MAX),
            };
            if let Ok(mut running) = lock(&active) {
                running.remove(&id);
            }
            emit(&events, "tasks.exit", &exit);
            let tail = lock(&tail).map(|value| value.clone()).unwrap_or_default();
            let _ = send.send(Completion { exit, tail });
        });
        Ok((TaskRunId { task_run_id }, receive))
    }

    pub(super) fn cancel(&self, id: &str) -> Result<()> {
        lock(&self.running)?
            .get(id)
            .ok_or_else(|| RpcError::not_found("Task is not running"))?
            .stop
            .notify_one();
        Ok(())
    }

    /// The running task processes, as `(task run id, program, pid, start)`.
    pub(super) fn processes(&self) -> Result<Vec<(String, String, u32, String)>> {
        Ok(lock(&self.running)?
            .iter()
            .filter_map(|(id, task)| {
                Some((
                    id.clone(),
                    task.program.clone(),
                    task.pid?,
                    task.started_at.clone(),
                ))
            })
            .collect())
    }
}

async fn stop_child(
    child: &mut vc_platform::TreeChild,
) -> std::io::Result<std::process::ExitStatus> {
    // Package scripts commonly leave descendants holding the task's output pipes.
    #[cfg(unix)]
    if let Some(pid) = child.id().and_then(|id| i32::try_from(id).ok()) {
        use nix::{
            sys::signal::{Signal, killpg},
            unistd::Pid,
        };
        let _ = killpg(Pid::from_raw(pid), Signal::SIGKILL);
    }
    let _ = child.start_kill();
    child.wait().await
}

async fn relay(
    mut input: impl AsyncRead + Unpin,
    id: &str,
    workspace: &str,
    events: &broadcast::Sender<EventEnvelope>,
    tail: &Mutex<String>,
) {
    let mut buffer = [0; 4096];
    let mut pending = Vec::new();
    loop {
        let count = input.read(&mut buffer).await.unwrap_or(0);
        pending.extend_from_slice(&buffer[..count]);
        let valid = match std::str::from_utf8(&pending) {
            Err(error) if error.error_len().is_none() && count > 0 => error.valid_up_to(),
            _ => pending.len(),
        };
        if valid > 0 {
            let text = String::from_utf8_lossy(&pending[..valid]).into_owned();
            pending.drain(..valid);
            if let Ok(mut output) = lock(tail) {
                output.push_str(&text);
                let at = output.ceil_char_boundary(output.len().saturating_sub(TAIL));
                output.drain(..at);
            }
            emit(
                events,
                "tasks.output",
                TaskOutput {
                    task_run_id: id.into(),
                    workspace_id: workspace.into(),
                    text,
                },
            );
        }
        if count == 0 {
            break;
        }
    }
}

impl Host {
    pub(super) fn start_task(
        &self,
        request: TaskRun,
        protected: bool,
    ) -> Result<(TaskRunId, oneshot::Receiver<Completion>)> {
        let root = self.workspace_root(&request.workspace_id)?;
        let cwd = match &request.cwd {
            Some(cwd) if valid_relative(cwd) => lock(&self.paths)?.resolve(root.join(cwd))?,
            Some(_) => {
                return Err(RpcError::invalid_params(
                    "Task cwd must be workspace-relative",
                ));
            }
            None => root.clone(),
        };
        if !cwd.starts_with(root) || !cwd.is_dir() {
            return Err(RpcError::invalid_params(
                "Task directory is not inside the workspace",
            ));
        }
        self.tasks.start(request, cwd, protected)
    }

    pub(super) fn tasks_run(&self, request: TaskRun) -> Result<TaskRunId> {
        self.start_task(request, false).map(|(id, _)| id)
    }

    pub(super) fn tasks_cancel(&self, request: TaskRunId) -> Result<Empty> {
        self.tasks.cancel(&request.task_run_id)?;
        Ok(Empty {})
    }

    pub(super) fn environment_profile(
        &self,
        workspace: &str,
    ) -> Result<Option<EnvironmentProfile>> {
        let store = lock(&self.store)?;
        let user = store.get_all("user").map_err(store_error)?;
        let workspace = store
            .get_all(&format!("workspace:{workspace}"))
            .map_err(store_error)?;
        let list = workspace
            .get("environments.profiles")
            .or_else(|| user.get("environments.profiles"));
        let active = workspace
            .get("environments.active")
            .or_else(|| user.get("environments.active"))
            .and_then(serde_json::Value::as_str);
        let Some((list, active)) = list.zip(active) else {
            return Ok(None);
        };
        Ok(profiles(list.clone())?
            .into_iter()
            .find(|profile| profile.id == active))
    }
}
