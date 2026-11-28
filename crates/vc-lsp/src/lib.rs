#![forbid(unsafe_code)]

mod process;
mod registry;
mod transport;
pub use registry::{LANGUAGES, Override, ServerSpec, executable, spec};

use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
use tokio::sync::{mpsc, oneshot};
use vc_protocol::{LspDiagnostics, LspDocument, LspLog, LspServer, LspState, RpcError};

pub enum Event {
    Status { workspace_id: String },
    Diagnostics(LspDiagnostics),
    Log(LspLog),
}

type EventSink = Arc<dyn Fn(Event) + Send + Sync>;
type Key = (String, ServerSpec);
type SharedStatus = Arc<Mutex<LspServer>>;
struct Running {
    mail: mpsc::UnboundedSender<Command>,
    status: SharedStatus,
    documents: HashSet<String>,
}

pub struct Manager {
    running: Mutex<HashMap<Key, Running>>,
    sink: EventSink,
}

#[derive(Clone, Copy)]
pub enum SyncAction {
    Open,
    Change,
    Save,
    Close,
}
enum Command {
    SyncAction(SyncAction, String, LspDocument),
    Request(
        String,
        String,
        Value,
        oneshot::Sender<Result<Value, RpcError>>,
    ),
    Restart,
    Stop,
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|error| error.into_inner())
}

impl Manager {
    pub fn new(sink: impl Fn(Event) + Send + Sync + 'static) -> Self {
        Self {
            running: Mutex::new(HashMap::new()),
            sink: Arc::new(sink),
        }
    }

    pub fn status(&self, workspace_id: &str, spec: &ServerSpec) -> Option<LspServer> {
        lock(&self.running)
            .get(&(workspace_id.into(), spec.clone()))
            .map(|running| lock(&running.status).clone())
    }

    pub fn sync(
        &self,
        root: PathBuf,
        spec: ServerSpec,
        executable: PathBuf,
        action: SyncAction,
        doc: LspDocument,
    ) -> Result<(), RpcError> {
        let uri = file_uri(Path::new(&doc.path))?;
        let key = (doc.workspace_id.clone(), spec.clone());
        let mut running = lock(&self.running);
        if !matches!(action, SyncAction::Open) && !running.contains_key(&key) {
            return Ok(());
        }
        let server = running.entry(key).or_insert_with(|| {
            let status = Arc::new(Mutex::new(LspServer {
                state: LspState::Starting,
                command: spec.command.clone(),
                pid: None,
                name: None,
                version: None,
                languages: Vec::new(),
                progress: None,
            }));
            let (mail, inbox) = mpsc::unbounded_channel();
            tokio::spawn(process::run(
                process::Server {
                    workspace_id: doc.workspace_id.clone(),
                    root,
                    spec,
                    executable,
                    status: status.clone(),
                    sink: self.sink.clone(),
                },
                inbox,
            ));
            Running {
                mail,
                status,
                documents: HashSet::new(),
            }
        });
        match action {
            SyncAction::Open => {
                server.documents.insert(uri.clone());
            }
            SyncAction::Close => {
                server.documents.remove(&uri);
            }
            _ => {}
        }
        server
            .mail
            .send(Command::SyncAction(action, uri, doc))
            .map_err(|_| RpcError::unavailable("Language server stopped"))
    }

    pub async fn request(
        &self,
        workspace_id: &str,
        method: &str,
        path: &Path,
        params: Value,
    ) -> Result<Value, RpcError> {
        let uri = file_uri(path)?;
        let (send, receive) = oneshot::channel();
        {
            let servers = lock(&self.running);
            let (_, server) = servers
                .iter()
                .find(|((id, _), server)| id == workspace_id && server.documents.contains(&uri))
                .ok_or_else(|| RpcError::unavailable("Language server has not started"))?;
            if lock(&server.status).state != LspState::Ready {
                return Err(RpcError::unavailable("Language server is not ready"));
            }
            server
                .mail
                .send(Command::Request(method.into(), uri, params, send))
                .map_err(|_| RpcError::unavailable("Language server stopped"))?;
        }
        receive
            .await
            .map_err(|_| RpcError::unavailable("Language server stopped"))?
    }

    pub fn restart(&self, workspace_id: &str, spec: &ServerSpec) {
        if let Some(server) = lock(&self.running).get(&(workspace_id.into(), spec.clone())) {
            let _ = server.mail.send(Command::Restart);
        }
    }

    pub fn stop(&self, workspace_id: &str) {
        lock(&self.running).retain(|(id, _), server| {
            if id == workspace_id {
                let _ = server.mail.send(Command::Stop);
                false
            } else {
                true
            }
        });
    }
}

pub fn file_uri(path: &Path) -> Result<String, RpcError> {
    url::Url::from_file_path(path)
        .map(|uri| uri.to_string())
        .map_err(|_| RpcError::invalid_params("Invalid absolute path for language server"))
}

pub fn uri_path(uri: &str) -> Option<PathBuf> {
    url::Url::parse(uri).ok()?.to_file_path().ok()
}

/// Convert a UTF-16 LSP column to a UTF-8 slice boundary.
pub fn column_to_byte(line: &str, column: u32) -> Option<usize> {
    let mut offset = 0;
    for (byte, character) in line.char_indices() {
        if offset == column {
            return Some(byte);
        }
        offset += character.len_utf16() as u32;
    }
    (offset == column).then_some(line.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf16_counts_a_surrogate_pair_as_two_columns() {
        let line = "a🌸é";
        assert_eq!(column_to_byte(line, 1), Some(1));
        assert_eq!(column_to_byte(line, 2), None);
        assert_eq!(column_to_byte(line, 3), Some(5));
        assert_eq!(column_to_byte(line, 4), Some(7));
        assert_eq!(column_to_byte(line, 5), None);
    }
}
