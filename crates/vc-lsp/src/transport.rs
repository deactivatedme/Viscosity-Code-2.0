use serde_json::{Value, json};
use std::{
    collections::HashMap,
    io,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};
use tokio::{
    io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::{ChildStdin, ChildStdout},
    sync::{Mutex as AsyncMutex, oneshot},
};
use vc_protocol::RpcError;

const MAX_HEADER: usize = 8 * 1024;
const MAX_BODY: usize = 32 * 1024 * 1024;

pub(crate) async fn read_frame(
    reader: &mut (impl AsyncBufRead + Unpin),
) -> io::Result<Option<Value>> {
    let mut frame_header = Vec::new();
    let mut length = None;
    loop {
        let line_start = frame_header.len();
        let mut limited = (&mut *reader).take((MAX_HEADER + 1 - line_start) as u64);
        if limited.read_until(b'\n', &mut frame_header).await? == 0 {
            return if line_start == 0 {
                Ok(None)
            } else {
                Err(io::ErrorKind::UnexpectedEof.into())
            };
        }
        let line = &frame_header[line_start..];
        if frame_header.len() > MAX_HEADER || !line.ends_with(b"\r\n") {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Invalid LSP header",
            ));
        }
        if line == b"\r\n" {
            break;
        }
        let header = std::str::from_utf8(line).map_err(io::Error::other)?;
        if let Some((key, value)) = header.split_once(':')
            && key.eq_ignore_ascii_case("content-length")
        {
            let size = value.trim().parse::<usize>().map_err(io::Error::other)?;
            if length.replace(size).is_some() || size > MAX_BODY {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "Invalid LSP message size",
                ));
            }
        }
    }
    let mut body = vec![
        0;
        length.ok_or_else(|| io::Error::new(
            io::ErrorKind::InvalidData,
            "Missing LSP Content-Length"
        ))?
    ];
    reader.read_exact(&mut body).await?;
    serde_json::from_slice(&body)
        .map(Some)
        .map_err(io::Error::other)
}

type Pending = oneshot::Sender<Result<Value, RpcError>>;
pub(crate) struct Peer {
    input: AsyncMutex<ChildStdin>,
    pending: Mutex<HashMap<u64, Pending>>,
    superseded: Mutex<HashMap<String, u64>>,
    next: AtomicU64,
}

impl Peer {
    pub(crate) fn new(input: ChildStdin) -> Arc<Self> {
        Arc::new(Self {
            input: AsyncMutex::new(input),
            pending: Mutex::new(HashMap::new()),
            superseded: Mutex::new(HashMap::new()),
            next: AtomicU64::new(1),
        })
    }

    async fn send(&self, body: Value) -> Result<(), RpcError> {
        let body = serde_json::to_vec(&body).map_err(|err| RpcError::internal(err.to_string()))?;
        let mut input = self.input.lock().await;
        input
            .write_all(format!("Content-Length: {}\r\n\r\n", body.len()).as_bytes())
            .await
            .map_err(pipe_error)?;
        input.write_all(&body).await.map_err(pipe_error)?;
        input.flush().await.map_err(pipe_error)
    }

    pub(crate) async fn notify(&self, method: &str, params: Value) -> Result<(), RpcError> {
        self.send(json!({"jsonrpc":"2.0","method":method,"params":params}))
            .await
    }

    pub(crate) async fn request(
        &self,
        method: &str,
        params: Value,
        key: Option<&str>,
        timeout: Duration,
    ) -> Result<Value, RpcError> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (send, receive) = oneshot::channel();
        self.pending
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .insert(id, send);
        let previous = key.and_then(|key| {
            self.superseded
                .lock()
                .unwrap_or_else(|err| err.into_inner())
                .insert(key.to_owned(), id)
        });
        if let Some(previous) = previous {
            self.cancel(previous).await;
        }
        let response = tokio::time::timeout(timeout, async {
            self.send(json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}))
                .await?;
            receive
                .await
                .map_err(|_| RpcError::unavailable("Language server disconnected"))?
        })
        .await;
        if let Some(key) = key {
            let mut active = self
                .superseded
                .lock()
                .unwrap_or_else(|err| err.into_inner());
            if active.get(key) == Some(&id) {
                active.remove(key);
            }
        }
        match response {
            Ok(result) => {
                self.take(id);
                result
            }
            Err(_) => {
                self.cancel(id).await;
                Err(RpcError::timeout(format!(
                    "Language server timed out on {method}"
                )))
            }
        }
    }

    fn take(&self, id: u64) -> Option<Pending> {
        self.pending
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .remove(&id)
    }

    async fn cancel(&self, id: u64) {
        if let Some(waiting) = self.take(id) {
            let _ = waiting.send(Err(RpcError::cancelled(
                "Language-server request cancelled",
            )));
            let _ = tokio::time::timeout(
                Duration::from_millis(250),
                self.notify("$/cancelRequest", json!({"id":id})),
            )
            .await;
        }
    }

    pub(crate) async fn read(
        &self,
        output: ChildStdout,
        on_notification: impl Fn(&str, Value),
    ) -> io::Result<()> {
        let mut output = BufReader::new(output);
        let result = self.receive(&mut output, on_notification).await;
        self.pending
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .clear();
        result
    }

    async fn receive(
        &self,
        output: &mut BufReader<ChildStdout>,
        on_notification: impl Fn(&str, Value),
    ) -> io::Result<()> {
        while let Some(message) = read_frame(output).await? {
            if let Some(method) = message["method"].as_str() {
                if let Some(id) = message.get("id") {
                    let reply = match method {
                        "workspace/configuration" => {
                            let count = message["params"]["items"].as_array().map_or(0, Vec::len);
                            json!({"jsonrpc":"2.0","id":id,"result":vec![Value::Null;count]})
                        }
                        "client/registerCapability" | "window/workDoneProgress/create" => {
                            json!({"jsonrpc":"2.0","id":id,"result":null})
                        }
                        _ => {
                            json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":"Method not found"}})
                        }
                    };
                    self.send(reply).await.map_err(io::Error::other)?;
                } else {
                    on_notification(method, message["params"].clone());
                }
            } else if let Some(sender) = message["id"].as_u64().and_then(|id| self.take(id)) {
                let response = if let Some(error) = message.get("error") {
                    let reason = error["message"]
                        .as_str()
                        .unwrap_or("Language server request failed");
                    Err(match error["code"].as_i64() {
                        Some(-32601) => RpcError::method_not_found(reason),
                        Some(-32602) => RpcError::invalid_params(reason),
                        Some(-32802..=-32800) => RpcError::cancelled(reason),
                        _ => RpcError::io(reason),
                    })
                } else {
                    Ok(message["result"].clone())
                };
                let _ = sender.send(response);
            }
        }
        Ok(())
    }
}

fn pipe_error(err: io::Error) -> RpcError {
    RpcError::io(format!("Language server stdio: {err}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::duplex;

    #[tokio::test]
    async fn split_and_merged_frames_count_bytes() {
        let (write, read) = duplex(9);
        let writer = tokio::spawn(async move {
            let mut write = write;
            for chunk in
                b"Content-Length: 6\r\n\r\n\"\xf0\x9f\x92\xa1\"Content-Length: 4\r\n\r\nnull"
                    .chunks(3)
            {
                write.write_all(chunk).await.unwrap();
            }
        });
        let mut reader = BufReader::new(read);
        assert_eq!(read_frame(&mut reader).await.unwrap(), Some(json!("💡")));
        assert_eq!(read_frame(&mut reader).await.unwrap(), Some(Value::Null));
        assert_eq!(read_frame(&mut reader).await.unwrap(), None);
        writer.await.unwrap();
    }
}
