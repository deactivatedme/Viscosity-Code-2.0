//! The log file a persistent daemon keeps in its data directory.

use std::{
    fs::{File, OpenOptions},
    io::{self, Write},
    path::PathBuf,
};

/// The current file never grows past this; one previous generation (`daemon.log.1`) is kept.
pub const LIMIT: u64 = 1024 * 1024;

/// An append-only, owner-readable log that rotates at a size limit and redacts secrets.
pub struct RotatingLog {
    path: PathBuf,
    file: File,
    written: u64,
    limit: u64,
}

fn open(path: &PathBuf) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)
}

impl RotatingLog {
    pub fn open(path: PathBuf, limit: u64) -> io::Result<Self> {
        let file = open(&path)?;
        let written = file.metadata()?.len();
        Ok(Self {
            path,
            file,
            written,
            limit,
        })
    }
}

impl Write for RotatingLog {
    /// One call is one log record: it is redacted and never split across files.
    fn write(&mut self, record: &[u8]) -> io::Result<usize> {
        let text = vc_secrets::scrub(&String::from_utf8_lossy(record));
        if self.written > 0 && self.written + text.len() as u64 > self.limit {
            let mut previous = self.path.clone().into_os_string();
            previous.push(".1");
            std::fs::rename(&self.path, previous)?;
            self.file = open(&self.path)?;
            self.written = 0;
        }
        self.file.write_all(text.as_bytes())?;
        self.written += text.len() as u64;
        Ok(record.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotates_at_the_limit_keeps_one_generation_and_redacts() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("daemon.log");
        let mut log = RotatingLog::open(path.clone(), 100).unwrap();
        let record = |n: u8| format!("{n:02} {}\n", "x".repeat(36));
        for n in 0..5 {
            log.write_all(record(n).as_bytes()).unwrap();
        }
        // Two 40-byte records fit in 100 bytes; the third starts a new file each time.
        let previous = dir.path().join("daemon.log.1");
        assert_eq!(
            std::fs::read_to_string(&previous).unwrap(),
            record(2) + &record(3)
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), record(4));
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2);
        log.write_all(b"key sk-abcdefghijklmnop1234 for dev@example.com\n")
            .unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.ends_with("key [redacted] for [redacted]\n"), "{text}");
        // A restarted daemon appends to what is there and still honours the limit.
        drop(log);
        let mut log = RotatingLog::open(path.clone(), 100).unwrap();
        log.write_all(record(9).as_bytes()).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), record(9));
        assert!(
            std::fs::read_to_string(&previous)
                .unwrap()
                .starts_with("04 ")
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
    }

    /// The daemon's subscriber writes one formatted record per call, so the redacting writer
    /// sees each secret whole: a credential value this process holds never reaches the log.
    #[test]
    fn tracing_output_is_redacted() {
        use std::sync::{Arc, Mutex};
        #[derive(Clone, Default)]
        struct Buffer(Arc<Mutex<Vec<u8>>>);
        impl Write for Buffer {
            fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
                self.0.lock().unwrap().extend_from_slice(bytes);
                Ok(bytes.len())
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        let secret = "daemon-log-fixture-credential-value";
        vc_secrets::remember(secret);
        let buffer = Buffer::default();
        let writer = buffer.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_ansi(false)
            .with_writer(move || vc_secrets::Redacting(writer.clone()))
            .finish();
        tracing::subscriber::with_default(subscriber, || {
            tracing::warn!(header = %format!("Bearer {secret}"), "Provider refused key {secret}");
        });
        let text = String::from_utf8(buffer.0.lock().unwrap().clone()).unwrap();
        assert!(text.contains("Provider refused key [redacted]"), "{text}");
        assert!(!text.contains(secret), "{text}");
    }
}
