use std::io::{self, Cursor, Read};

/// portable-pty enables INHERIT_CURSOR. Answer its initial query in the host,
/// including for headless clients without an attached terminal renderer.
pub(crate) struct StartupCursor<R, F> {
    reader: R,
    reply: Option<F>,
    pending: Cursor<Vec<u8>>,
}

impl<R, F> StartupCursor<R, F> {
    pub(crate) fn new(reader: R, reply: F) -> Self {
        Self {
            reader,
            reply: Some(reply),
            pending: Cursor::default(),
        }
    }
}

impl<R: Read, F: FnOnce()> Read for StartupCursor<R, F> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if buffer.is_empty() {
            return Ok(0);
        }
        if let Some(reply) = self.reply.take() {
            const QUERY: &[u8] = b"\x1b[6n";
            let pending = self.pending.get_mut();
            for expected in QUERY {
                let mut byte = [0];
                match self.reader.read_exact(&mut byte) {
                    Ok(()) => pending.push(byte[0]),
                    Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => break,
                    Err(error) => return Err(error),
                }
                if byte[0] != *expected {
                    break;
                }
            }
            if pending == QUERY {
                reply();
                pending.clear();
            }
        }
        let count = self.pending.read(buffer)?;
        if count > 0 {
            Ok(count)
        } else {
            self.reader.read(buffer)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn answers_only_the_cursor_query_at_stream_start() {
        for (input, expected, requests) in [
            (&b"\x1b[6nready\x1b[6n"[..], &b"ready\x1b[6n"[..], 1),
            (
                &b"\x1b[?25hready\x1b[6n"[..],
                &b"\x1b[?25hready\x1b[6n"[..],
                0,
            ),
            (&b"\x1b[6"[..], &b"\x1b[6"[..], 0),
        ] {
            let sent = Cell::new(0);
            let mut output = [0; 1];
            let mut bytes = Vec::new();
            let mut reader = StartupCursor::new(input, || sent.set(sent.get() + 1));
            while reader.read(&mut output).unwrap() != 0 {
                bytes.push(output[0]);
            }
            assert_eq!(bytes, expected);
            assert_eq!(sent.get(), requests);
        }
    }
}
