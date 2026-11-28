use std::{
    collections::VecDeque,
    io::{self, Read},
    sync::mpsc::{Receiver, RecvTimeoutError, sync_channel},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

const READ_CAP: usize = 64 * 1024;
pub const SCROLLBACK_CAP: usize = 2 * 1024 * 1024;
const COALESCE: Duration = Duration::from_millis(8);

#[derive(Default)]
pub struct Scrollback {
    bytes: VecDeque<u8>,
    end: u64,
}
pub struct Attach {
    pub bytes: Vec<u8>,
    pub offset: u64,
    pub next_offset: u64,
}
impl Scrollback {
    pub fn append(&mut self, bytes: &[u8]) -> u64 {
        let offset = self.end;
        self.end += bytes.len() as u64;
        self.bytes.extend(bytes);
        let excess = self.bytes.len().saturating_sub(SCROLLBACK_CAP);
        self.bytes.drain(..excess);
        offset
    }

    pub fn attach(&self) -> Attach {
        Attach {
            bytes: self.bytes.iter().copied().collect(),
            offset: self.end - self.bytes.len() as u64,
            next_offset: self.end,
        }
    }
}

pub struct OutputThreads {
    reader: JoinHandle<()>,
    emitter: JoinHandle<()>,
}

impl OutputThreads {
    pub fn start(
        mut reader: Box<dyn Read + Send>,
        emit: impl Fn(Vec<u8>) + Send + 'static,
    ) -> io::Result<Self> {
        let (send, receive) = sync_channel(8);
        let emitter = thread::Builder::new()
            .name("vc-pty-output".into())
            .spawn(move || coalesce(&receive, emit))?;
        let reader = thread::Builder::new()
            .name("vc-pty-reader".into())
            .spawn(move || {
                let mut buffer = vec![0; READ_CAP];
                loop {
                    match reader.read(&mut buffer) {
                        Ok(0) => break,
                        Ok(count) => {
                            if send.send(buffer[..count].to_vec()).is_err() {
                                break;
                            }
                        }
                        Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                        Err(error) => {
                            // Unix PTY masters commonly report EIO when the last slave closes.
                            tracing::trace!(%error, "PTY reader closed");
                            break;
                        }
                    }
                }
            })?;
        Ok(Self { reader, emitter })
    }

    pub fn join(self) {
        if self.reader.join().is_err() {
            tracing::warn!("PTY reader panicked");
        }
        if self.emitter.join().is_err() {
            tracing::warn!("PTY output emitter panicked");
        }
    }
}

fn coalesce(receive: &Receiver<Vec<u8>>, emit: impl Fn(Vec<u8>)) {
    let mut remaining = Vec::new();
    loop {
        let mut batch = if remaining.is_empty() {
            let Ok(chunk) = receive.recv() else {
                break;
            };
            chunk
        } else {
            std::mem::take(&mut remaining)
        };
        let deadline = Instant::now() + COALESCE;
        while batch.len() < READ_CAP {
            let now = Instant::now();
            if now >= deadline {
                break;
            }
            match receive.recv_timeout(deadline - now) {
                Ok(mut chunk) => {
                    let room = READ_CAP - batch.len();
                    if chunk.len() > room {
                        remaining = chunk.split_off(room);
                    }
                    batch.append(&mut chunk);
                }
                Err(RecvTimeoutError::Disconnected | RecvTimeoutError::Timeout) => break,
            }
        }
        emit(batch);
    }
}
