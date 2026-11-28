#![forbid(unsafe_code)]

mod shells;
mod stream;

use chrono::{SecondsFormat, Utc};
use portable_pty::{ChildKiller, CommandBuilder, MasterPty, PtySize, native_pty_system};
pub use shells::detect_shells;
use std::{
    collections::BTreeMap,
    env,
    io::{self, Write},
    path::PathBuf,
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering},
    },
    thread,
};
use stream::OutputThreads;
pub use stream::{Attach, Scrollback};
use uuid::Uuid;
use vc_protocol::RpcError;
pub use vc_protocol::{PtyInfo, ShellInfo};

pub enum PtyEvent {
    Data {
        pty_id: String,
        offset: u64,
        bytes: Vec<u8>,
    },
    Exit {
        pty_id: String,
        exit_code: Option<u32>,
        signal: Option<String>,
    },
}

pub struct SpawnOptions {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub cwd: PathBuf,
    pub env: BTreeMap<String, String>,
    pub cols: u16,
    pub rows: u16,
    pub name: String,
}

struct Session {
    info: Mutex<PtyInfo>,
    master: Mutex<Box<dyn MasterPty + Send>>,
    writer: Mutex<Box<dyn Write + Send>>,
    killer: Mutex<Box<dyn ChildKiller + Send + Sync>>,
    scrollback: Mutex<Scrollback>,
    reaped: AtomicBool,
}

pub struct PtyManager {
    sessions: Mutex<BTreeMap<String, Arc<Session>>>,
    sink: Arc<dyn Fn(PtyEvent) + Send + Sync>,
}

impl PtyManager {
    pub fn new(sink: impl Fn(PtyEvent) + Send + Sync + 'static) -> Self {
        Self {
            sessions: Mutex::new(BTreeMap::new()),
            sink: Arc::new(sink),
        }
    }

    pub fn spawn(&self, options: SpawnOptions) -> Result<PtyInfo, RpcError> {
        let path = options
            .env
            .get("PATH")
            .map(|path| path.into())
            .or_else(|| env::var_os("PATH"));
        let program = vc_platform::find_program(&options.program, &options.cwd, path.as_deref())
            .ok_or_else(|| {
                RpcError::not_found(format!(
                    "Program is missing or not executable: {}",
                    options.program.display()
                ))
            })?;
        let launch = vc_platform::launch(&program, path.as_deref())?;
        let size = pty_size(options.cols, options.rows);
        let pair = native_pty_system().openpty(size).map_err(service_error)?;
        let reader = pair.master.try_clone_reader().map_err(service_error)?;
        let writer = pair.master.take_writer().map_err(service_error)?;

        let mut command = CommandBuilder::new(&launch.program);
        command.args(&launch.prefix);
        command.cwd(&options.cwd);
        command.args(&options.args);
        command.env("TERM", "xterm-256color");
        command.env("COLORTERM", "truecolor");
        command.env("TERM_PROGRAM", "ViscosityCode");
        for (key, value) in options.env {
            command.env(key, value);
        }

        let mut child = pair.slave.spawn_command(command).map_err(spawn_error)?;
        drop(pair.slave);
        let pty_id = Uuid::new_v4().to_string();
        let info = PtyInfo {
            pty_id: pty_id.clone(),
            pid: child.process_id(),
            name: options.name,
            program: program.to_string_lossy().into_owned(),
            cwd: options.cwd.to_string_lossy().into_owned(),
            cols: size.cols,
            rows: size.rows,
            exited: false,
            exit_code: None,
            created_at: Utc::now().to_rfc3339_opts(SecondsFormat::Nanos, true),
        };
        let session = Arc::new(Session {
            info: Mutex::new(info.clone()),
            master: Mutex::new(pair.master),
            writer: Mutex::new(writer),
            killer: Mutex::new(child.clone_killer()),
            scrollback: Mutex::new(Scrollback::default()),
            reaped: AtomicBool::new(false),
        });

        let sink = self.sink.clone();
        let output_id = pty_id.clone();
        let output_session = session.clone();
        let threads = match OutputThreads::start(reader, move |bytes| {
            let Ok(mut scrollback) = output_session.scrollback.lock() else {
                return;
            };
            let offset = scrollback.append(&bytes);
            drop(scrollback);
            sink(PtyEvent::Data {
                pty_id: output_id.clone(),
                offset,
                bytes,
            });
        }) {
            Ok(threads) => threads,
            Err(error) => {
                let _ = kill_session(&session);
                let _ = child.wait();
                return Err(error.into());
            }
        };

        let mut sessions = lock(&self.sessions)?;
        sessions.insert(pty_id.clone(), session.clone());
        let wait_session = session.clone();
        let sink = self.sink.clone();
        let wait_id = pty_id.clone();
        let launch = Arc::new(Mutex::new(Some((child, threads))));
        let waiter_launch = launch.clone();
        if let Err(error) = thread::Builder::new()
            .name("vc-pty-waiter".into())
            .spawn(move || {
                let Some((mut child, threads)) = waiter_launch
                    .lock()
                    .ok()
                    .and_then(|mut launch| launch.take())
                else {
                    return;
                };
                let status = child.wait();
                wait_session.reaped.store(true, Ordering::Release);
                threads.join();
                let (exit_code, signal) = match status {
                    Ok(status) => {
                        let signal = status.signal().map(str::to_owned);
                        (signal.is_none().then(|| status.exit_code()), signal)
                    }
                    Err(error) => {
                        tracing::warn!(%error, pty_id = %wait_id, "Cannot wait for PTY child");
                        (None, None)
                    }
                };
                if let Ok(mut info) = wait_session.info.lock() {
                    info.exited = true;
                    info.exit_code = exit_code;
                }
                sink(PtyEvent::Exit {
                    pty_id: wait_id,
                    exit_code,
                    signal,
                });
            })
        {
            sessions.remove(&pty_id);
            let _ = kill_session(&session);
            if let Some((mut child, threads)) = lock(&launch)?.take() {
                let _ = child.wait();
                threads.join();
            }
            return Err(error.into());
        }
        Ok(info)
    }

    pub fn write(&self, id: &str, bytes: &[u8]) -> Result<(), RpcError> {
        let session = self.session(id)?;
        if session.reaped.load(Ordering::Acquire) {
            return Err(RpcError::unavailable("Terminal process has exited"));
        }
        let mut writer = lock(&session.writer)?;
        writer.write_all(bytes)?;
        Ok(writer.flush()?)
    }

    pub fn resize(&self, id: &str, cols: u16, rows: u16) -> Result<(), RpcError> {
        let session = self.session(id)?;
        let size = pty_size(cols, rows);
        let master = lock(&session.master)?;
        if !session.reaped.load(Ordering::Acquire) {
            master.resize(size).map_err(service_error)?;
            let mut info = lock(&session.info)?;
            info.cols = size.cols;
            info.rows = size.rows;
        }
        Ok(())
    }

    pub fn kill(&self, id: &str) -> Result<(), RpcError> {
        let session = self.session(id)?;
        kill_session(&session)
    }

    pub fn close(&self, id: &str) -> Result<(), RpcError> {
        let mut sessions = lock(&self.sessions)?;
        let session = sessions.get(id).ok_or_else(|| unknown(id))?;
        kill_session(session)?;
        sessions.remove(id);
        Ok(())
    }

    pub fn list(&self) -> Vec<PtyInfo> {
        let Ok(sessions) = self.sessions.lock() else {
            return Vec::new();
        };
        let mut list: Vec<_> = sessions
            .values()
            .filter_map(|session| session.info.lock().ok().map(|info| info.clone()))
            .collect();
        list.sort_by(|left, right| left.created_at.cmp(&right.created_at));
        list
    }

    pub fn attach(&self, id: &str) -> Result<Attach, RpcError> {
        Ok(lock(&self.session(id)?.scrollback)?.attach())
    }

    fn session(&self, id: &str) -> Result<Arc<Session>, RpcError> {
        lock(&self.sessions)?
            .get(id)
            .cloned()
            .ok_or_else(|| unknown(id))
    }
}

impl Drop for PtyManager {
    fn drop(&mut self) {
        let sessions = self
            .sessions
            .get_mut()
            .unwrap_or_else(|error| error.into_inner());
        for (id, session) in sessions {
            if let Err(error) = kill_session(session) {
                tracing::warn!(%error, pty_id = %id, "Cannot clean up terminal");
            }
        }
    }
}

fn kill_session(session: &Session) -> Result<(), RpcError> {
    let mut killer = lock(&session.killer)?;
    if session.reaped.load(Ordering::Acquire) {
        return Ok(());
    }
    #[cfg(unix)]
    {
        use rustix::process::{Pid, Signal, kill_process_group};
        let child = lock(&session.info)?
            .pid
            .and_then(|pid| i32::try_from(pid).ok())
            .and_then(Pid::from_raw);
        let foreground = lock(&session.master)?
            .process_group_leader()
            .and_then(Pid::from_raw);
        if let Some(foreground) = foreground.filter(|group| Some(*group) != child) {
            let _ = kill_process_group(foreground, Signal::KILL);
        }
        if let Some(child) = child {
            match kill_process_group(child, Signal::KILL) {
                Ok(()) => return Ok(()),
                Err(rustix::io::Errno::SRCH) => {}
                Err(error) => return Err(io::Error::from(error).into()),
            }
        }
    }
    match killer.kill() {
        Ok(()) => Ok(()),
        Err(error)
            if session.reaped.load(Ordering::Acquire)
                || error.kind() == io::ErrorKind::NotFound =>
        {
            Ok(())
        }
        Err(error) => Err(error.into()),
    }
}

fn pty_size(cols: u16, rows: u16) -> PtySize {
    PtySize {
        cols: cols.clamp(2, 1000),
        rows: rows.clamp(2, 1000),
        pixel_width: 0,
        pixel_height: 0,
    }
}

fn lock<T>(mutex: &Mutex<T>) -> Result<MutexGuard<'_, T>, RpcError> {
    mutex
        .lock()
        .map_err(|_| RpcError::internal("PTY service lock is poisoned"))
}
fn unknown(id: &str) -> RpcError {
    RpcError::not_found(format!("Unknown terminal: {id}"))
}
fn service_error(error: anyhow::Error) -> RpcError {
    RpcError::io(error.to_string())
}
fn spawn_error(error: anyhow::Error) -> RpcError {
    if error.downcast_ref::<io::Error>().is_some_and(|error| {
        matches!(
            error.kind(),
            io::ErrorKind::NotFound | io::ErrorKind::PermissionDenied
        )
    }) {
        RpcError::not_found(error.to_string())
    } else {
        service_error(error)
    }
}

#[cfg(all(test, unix))]
mod tests;

#[cfg(all(test, windows))]
mod windows_tests {
    use super::*;
    use std::{
        sync::mpsc,
        time::{Duration, Instant},
    };

    #[test]
    fn conpty_accepts_input_and_reports_exit_after_resize() {
        let (send, events) = mpsc::channel();
        let manager = PtyManager::new(move |event| {
            let _ = send.send(event);
        });
        let cwd = tempfile::tempdir().unwrap();
        let session = manager
            .spawn(SpawnOptions {
                program: env::var_os("ComSpec").map_or_else(|| "cmd.exe".into(), PathBuf::from),
                args: ["/d", "/q"].into_iter().map(String::from).collect(),
                cwd: cwd.path().into(),
                env: BTreeMap::new(),
                cols: 80,
                rows: 24,
                name: "Interactive ConPTY fixture".into(),
            })
            .unwrap();
        manager.resize(&session.pty_id, 110, 32).unwrap();
        manager.write(&session.pty_id, b"set /a 40+2\r\n").unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut output = Vec::new();
        while !String::from_utf8_lossy(&output).contains("42") {
            match events
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .unwrap()
            {
                PtyEvent::Data { bytes, .. } => output.extend(bytes),
                PtyEvent::Exit { .. } => panic!("Command prompt ended before processing input"),
            }
        }
        manager.write(&session.pty_id, b"exit /b 7\r\n").unwrap();
        loop {
            if let PtyEvent::Exit { exit_code, .. } =
                events.recv_timeout(Duration::from_secs(10)).unwrap()
            {
                assert_eq!(exit_code, Some(7));
                break;
            }
        }
    }

    #[test]
    fn conpty_runs_a_command_and_reports_exit() {
        let (send, events) = mpsc::channel();
        let manager = PtyManager::new(move |event| {
            let _ = send.send(event);
        });
        let cwd = tempfile::tempdir().unwrap();
        let session = manager
            .spawn(SpawnOptions {
                program: env::var_os("ComSpec").map_or_else(|| "cmd.exe".into(), PathBuf::from),
                args: ["/d", "/c", "echo", "viscosity-conpty"]
                    .into_iter()
                    .map(String::from)
                    .collect(),
                cwd: cwd.path().to_owned(),
                env: BTreeMap::new(),
                cols: 80,
                rows: 24,
                name: "ConPTY test".into(),
            })
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut output = Vec::new();
        loop {
            match events
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .unwrap()
            {
                PtyEvent::Data { bytes, .. } => output.extend(bytes),
                PtyEvent::Exit {
                    pty_id, exit_code, ..
                } => {
                    assert_eq!(pty_id, session.pty_id);
                    assert_eq!(exit_code, Some(0));
                    break;
                }
            }
        }
        assert!(String::from_utf8_lossy(&output).contains("viscosity-conpty"));
    }
}
