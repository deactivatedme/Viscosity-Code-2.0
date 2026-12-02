#![forbid(unsafe_code)]

#[cfg(any(windows, test))]
mod conpty;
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
pub use vc_protocol::{PtyInfo, PtySignal, ShellInfo};

/// Terminals one host keeps open at once, running or exited and not yet closed. Each keeps at
/// most `SCROLLBACK_CAP` of output, so this also bounds the host's scrollback memory.
pub const MAX_TERMINALS: usize = 32;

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
    master: Mutex<Option<Box<dyn MasterPty + Send>>>,
    writer: Mutex<Box<dyn Write + Send>>,
    killer: Mutex<Box<dyn ChildKiller + Send + Sync>>,
    scrollback: Mutex<Scrollback>,
    reaped: AtomicBool,
}

pub struct PtyManager {
    sessions: Mutex<BTreeMap<String, Arc<Session>>>,
    sink: Arc<dyn Fn(PtyEvent) + Send + Sync>,
    max_terminals: usize,
}

impl PtyManager {
    pub fn new(sink: impl Fn(PtyEvent) + Send + Sync + 'static) -> Self {
        Self {
            sessions: Mutex::new(BTreeMap::new()),
            sink: Arc::new(sink),
            max_terminals: MAX_TERMINALS,
        }
    }

    pub fn spawn(&self, options: SpawnOptions) -> Result<PtyInfo, RpcError> {
        let open = lock(&self.sessions)?.len();
        if open >= self.max_terminals {
            return Err(limit_error(self.max_terminals));
        }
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
            master: Mutex::new(Some(pair.master)),
            writer: Mutex::new(writer),
            killer: Mutex::new(child.clone_killer()),
            scrollback: Mutex::new(Scrollback::default()),
            reaped: AtomicBool::new(false),
        });

        let sink = self.sink.clone();
        let output_id = pty_id.clone();
        let output_session = session.clone();
        #[cfg(windows)]
        let reader = {
            let session = session.clone();
            Box::new(conpty::StartupCursor::new(reader, move || {
                let sent = lock(&session.writer).and_then(|mut writer| {
                    writer.write_all(b"\x1b[1;1R")?;
                    Ok(writer.flush()?)
                });
                if let Err(error) = sent {
                    tracing::debug!(%error, "Cannot answer ConPTY startup cursor query");
                }
            }))
        };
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
        // Checked again under the lock: two spawns may have passed the first check together.
        if sessions.len() >= self.max_terminals {
            drop(sessions);
            let _ = kill_session(&session);
            let _ = child.wait();
            threads.join();
            return Err(limit_error(self.max_terminals));
        }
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
                drain_output(&wait_session, threads);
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
                drain_output(&session, threads);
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
        if !session.reaped.load(Ordering::Acquire)
            && let Some(master) = master.as_ref()
        {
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

    /// Sends `signal` to the terminal's foreground process group (the job in front, else the
    /// shell). On Windows, which has no process groups for a console, `Interrupt` types
    /// Ctrl+C and the other signals end the terminal's process tree like `kill`.
    pub fn signal(&self, id: &str, signal: PtySignal) -> Result<(), RpcError> {
        let session = self.session(id)?;
        if session.reaped.load(Ordering::Acquire) {
            return Err(RpcError::unavailable("Terminal process has exited"));
        }
        #[cfg(unix)]
        {
            use rustix::process::{Pid, Signal, kill_process_group};
            let foreground = lock(&session.master)?
                .as_ref()
                .and_then(|master| master.process_group_leader())
                .and_then(Pid::from_raw);
            let shell = lock(&session.info)?
                .pid
                .and_then(|pid| i32::try_from(pid).ok())
                .and_then(Pid::from_raw);
            let group = foreground.or(shell).ok_or_else(|| {
                RpcError::unavailable("The terminal has no process group to signal")
            })?;
            let signal = match signal {
                PtySignal::Interrupt => Signal::INT,
                PtySignal::Terminate => Signal::TERM,
                PtySignal::Kill => Signal::KILL,
                PtySignal::Hangup => Signal::HUP,
            };
            match kill_process_group(group, signal) {
                Ok(()) | Err(rustix::io::Errno::SRCH) => Ok(()),
                Err(error) => Err(io::Error::from(error).into()),
            }
        }
        #[cfg(windows)]
        {
            match signal {
                PtySignal::Interrupt => self.write(id, b"\x03"),
                _ => kill_session(&session),
            }
        }
    }

    pub fn close(&self, id: &str) -> Result<(), RpcError> {
        let mut sessions = lock(&self.sessions)?;
        let session = sessions.get(id).ok_or_else(|| unknown(id))?;
        kill_session(session)?;
        sessions.remove(id);
        Ok(())
    }

    /// How many terminals are open, running or exited and not yet closed.
    pub fn open(&self) -> usize {
        self.sessions.lock().map_or(0, |sessions| sessions.len())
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

fn drain_output(_session: &Session, threads: OutputThreads) {
    #[cfg(windows)]
    {
        // ConPTY keeps the output pipe open after the child exits. Keep reading
        // while ClosePseudoConsole flushes the final output and closes the pipe.
        thread::sleep(std::time::Duration::from_millis(40));
        let master = _session
            .master
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        drop(master);
    }
    threads.join();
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
            .as_ref()
            .and_then(|master| master.process_group_leader())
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
/// The error a host gives when it already has `limit` terminals open (details kind
/// `terminal_limit`); hosts that count other terminals against the limit use it too.
pub fn limit_error(limit: usize) -> RpcError {
    RpcError::unavailable(format!(
        "This host already has {limit} terminals open, holding up to {} MiB of scrollback. Close a terminal to open another.",
        limit * stream::SCROLLBACK_CAP / (1024 * 1024)
    ))
    .with_details(serde_json::json!({
        "kind": "terminal_limit",
        "limit": limit,
        "scrollbackLimitBytes": limit * stream::SCROLLBACK_CAP,
    }))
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
                args: ["/d", "/q", "/k", "echo", "vc-terminal-ready"]
                    .into_iter()
                    .map(String::from)
                    .collect(),
                cwd: cwd.path().into(),
                env: BTreeMap::new(),
                cols: 80,
                rows: 24,
                name: "Interactive ConPTY fixture".into(),
            })
            .unwrap();
        let mut output = Vec::new();
        read_until(&events, &mut output, "vc-terminal-ready");
        manager.resize(&session.pty_id, 110, 32).unwrap();
        manager
            .write(&session.pty_id, b"set /a 123456+654321\r")
            .unwrap();
        read_until(&events, &mut output, "777777");
        manager.write(&session.pty_id, b"exit /b 7\r").unwrap();
        await_exit(&events, &session.pty_id, &mut output, 7);
        drop(manager);
        assert!(matches!(
            events.recv_timeout(Duration::from_secs(20)),
            Err(mpsc::RecvTimeoutError::Disconnected)
        ));
    }

    fn read_until(events: &mpsc::Receiver<PtyEvent>, output: &mut Vec<u8>, marker: &str) {
        let deadline = Instant::now() + Duration::from_secs(20);
        while !visible_text(output).contains(marker) {
            match events
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .unwrap()
            {
                PtyEvent::Data { bytes, .. } => output.extend(bytes),
                PtyEvent::Exit { .. } => panic!("Command prompt ended before {marker}"),
            }
        }
    }

    fn visible_text(bytes: &[u8]) -> String {
        let text = String::from_utf8_lossy(bytes);
        let mut chars = text.chars();
        let mut visible = String::new();
        while let Some(ch) = chars.next() {
            if ch == '\x1b' {
                match chars.next() {
                    Some('[') => while chars.next().is_some_and(|c| !('@'..='~').contains(&c)) {},
                    Some(']') => {
                        while let Some(c) = chars.next() {
                            if c == '\x07' || (c == '\x1b' && chars.next() == Some('\\')) {
                                break;
                            }
                        }
                    }
                    _ => {}
                }
            } else {
                visible.push(ch);
            }
        }
        visible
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
        let mut output = Vec::new();
        await_exit(&events, &session.pty_id, &mut output, 0);
        drop(manager);
        assert!(matches!(
            events.recv_timeout(Duration::from_secs(20)),
            Err(mpsc::RecvTimeoutError::Disconnected)
        ));
        assert!(visible_text(&output).contains("viscosity-conpty"));
    }

    fn await_exit(
        events: &mpsc::Receiver<PtyEvent>,
        id: &str,
        output: &mut Vec<u8>,
        expected: u32,
    ) {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            match events
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .unwrap()
            {
                PtyEvent::Data { bytes, .. } => output.extend(bytes),
                PtyEvent::Exit {
                    pty_id, exit_code, ..
                } => {
                    assert_eq!(pty_id, id);
                    assert_eq!(exit_code, Some(expected));
                    break;
                }
            }
        }
    }
}
