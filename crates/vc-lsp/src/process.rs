use super::{
    Command, Event, EventSink, ServerSpec, SharedStatus, SyncAction, file_uri, lock, uri_path,
};
use crate::transport::Peer;
use serde_json::{Value, json};
use std::{collections::HashMap, io, path::PathBuf, process::Stdio, sync::Arc, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    process::Command as Process,
    sync::mpsc,
    task::JoinHandle,
    time::{Instant, sleep_until},
};
use vc_protocol::{LspDiagnostics, LspDocument, LspLog, LspState, RpcError};

const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
const DEBOUNCE: Duration = Duration::from_millis(150);
const RETRY: [Duration; 3] = [
    Duration::from_secs(1),
    Duration::from_secs(5),
    Duration::from_secs(15),
];
type Documents = HashMap<String, Document>;

pub(crate) struct Server {
    pub(crate) workspace_id: String,
    pub(crate) root: PathBuf,
    pub(crate) spec: ServerSpec,
    pub(crate) executable: PathBuf,
    pub(crate) status: SharedStatus,
    pub(crate) sink: EventSink,
}

struct Document {
    language: String,
    version: u32,
    text: String,
    change_at: Option<Instant>,
}

struct ChildServer {
    child: vc_platform::TreeChild,
    peer: Arc<Peer>,
    reader: JoinHandle<io::Result<()>>,
    errors: JoinHandle<()>,
    capabilities: Value,
}

impl Server {
    fn status(&self) {
        (self.sink)(Event::Status {
            workspace_id: self.workspace_id.clone(),
        });
    }

    fn state(&self, state: LspState) {
        let mut status = lock(&self.status);
        status.state = state;
        if state != LspState::Ready {
            status.pid = None;
            status.progress = None;
        }
        drop(status);
        self.status();
    }

    fn message(&self, level: u32, message: String) {
        (self.sink)(Event::Log(LspLog {
            workspace_id: self.workspace_id.clone(),
            server: self.spec.command.clone(),
            level,
            message,
        }));
    }

    fn notification(&self, method: &str, params: Value) {
        match method {
            "textDocument/publishDiagnostics" => {
                let Some(path) = params["uri"].as_str().and_then(uri_path) else {
                    return;
                };
                let Some(path) = path.to_str().filter(|_| path.starts_with(&self.root)) else {
                    return;
                };
                let Ok(diagnostics) = serde_json::from_value(params["diagnostics"].clone()) else {
                    return;
                };
                (self.sink)(Event::Diagnostics(LspDiagnostics {
                    workspace_id: self.workspace_id.clone(),
                    path: path.into(),
                    version: params["version"]
                        .as_u64()
                        .and_then(|number| number.try_into().ok()),
                    diagnostics,
                }));
            }
            "window/logMessage" | "window/showMessage" => {
                if let Some(message) = params["message"].as_str() {
                    self.message(
                        params["type"].as_u64().unwrap_or(4) as u32,
                        message.chars().take(8192).collect(),
                    );
                }
            }
            "$/progress" => {
                let value = &params["value"];
                if value["kind"].is_string() {
                    let progress = value["message"]
                        .as_str()
                        .or_else(|| value["title"].as_str());
                    lock(&self.status).progress = progress
                        .filter(|_| value["kind"] != "end")
                        .map(str::to_owned);
                    self.status();
                }
            }
            _ => {}
        }
    }

    async fn start(self: &Arc<Self>) -> Result<ChildServer, RpcError> {
        self.state(LspState::Starting);
        let mut command = Process::from(vc_platform::command(&self.executable)?);
        command
            .args(&self.spec.args)
            .current_dir(&self.root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let mut child = vc_platform::spawn_tree(&mut command)?;
        lock(&self.status).pid = child.id();
        self.status();
        let input = child
            .stdin
            .take()
            .ok_or_else(|| RpcError::internal("Missing language server stdin"))?;
        let output = child
            .stdout
            .take()
            .ok_or_else(|| RpcError::internal("Missing language server stdout"))?;
        let errors = child
            .stderr
            .take()
            .ok_or_else(|| RpcError::internal("Missing language server stderr"))?;
        let peer = Peer::new(input);
        let client = peer.clone();
        let listeners = self.clone();
        let reader = tokio::spawn(async move {
            client
                .read(output, |method, params| {
                    listeners.notification(method, params)
                })
                .await
        });
        let logger = self.clone();
        let errors = tokio::spawn(async move {
            let mut stream = BufReader::new(errors).lines();
            while let Ok(Some(line)) = stream.next_line().await {
                logger.message(4, line.chars().take(8192).collect());
            }
        });
        let mut server = ChildServer {
            child,
            peer,
            reader,
            errors,
            capabilities: Value::Null,
        };
        let root = file_uri(&self.root)?;
        let name = self
            .root
            .file_name()
            .and_then(|part| part.to_str())
            .unwrap_or("Workspace");
        let init = server.peer.request("initialize", json!({
            "processId": std::process::id(),
            "clientInfo": {"name":"Viscosity Code"},
            "rootUri":root,
            "workspaceFolders":[{"uri":root,"name":name}],
            "capabilities":{
                "general":{"positionEncodings":["utf-16"]},
                "workspace":{"configuration":true},
                "window":{"workDoneProgress":true},
                "textDocument":{
                    "synchronization":{"didSave":true},
                    "publishDiagnostics":{"versionSupport":true},
                    "completion":{"completionItem":{
                        "snippetSupport":true,"commitCharactersSupport":true,
                        "documentationFormat":["markdown","plaintext"],
                        "resolveSupport":{"properties":["documentation","detail"]}
                    }},
                    "hover":{"contentFormat":["markdown","plaintext"]},
                    "signatureHelp":{"signatureInformation":{"documentationFormat":["markdown","plaintext"],"parameterInformation":{"labelOffsetSupport":true}}},
                    "definition":{"linkSupport":true},
                    "documentSymbol":{"hierarchicalDocumentSymbolSupport":true},
                    "rename":{"prepareSupport":true}
                }
            }
        }), None, REQUEST_TIMEOUT).await?;
        if init["capabilities"]["positionEncoding"]
            .as_str()
            .is_some_and(|encoding| encoding != "utf-16")
        {
            return Err(RpcError::unsupported(
                "Language server did not negotiate UTF-16 positions",
            ));
        }
        server.capabilities = init["capabilities"].clone();
        {
            let mut status = lock(&self.status);
            status.name = init["serverInfo"]["name"].as_str().map(str::to_owned);
            status.version = init["serverInfo"]["version"].as_str().map(str::to_owned);
        }
        server.peer.notify("initialized", json!({})).await?;
        Ok(server)
    }
}

impl Drop for ChildServer {
    fn drop(&mut self) {
        self.reader.abort();
        self.errors.abort();
    }
}

impl ChildServer {
    async fn close(&mut self) {
        if tokio::time::timeout(Duration::from_secs(3), async {
            let _ = self
                .peer
                .request("shutdown", Value::Null, None, Duration::from_secs(2))
                .await;
            let _ = self.peer.notify("exit", Value::Null).await;
            self.child.wait().await
        })
        .await
        .is_err()
        {
            let _ = self.child.kill().await;
        }
    }
}

pub(crate) async fn run(server: Server, mut inbox: mpsc::UnboundedReceiver<Command>) {
    let server = Arc::new(server);
    let mut docs = Documents::new();
    let mut attempts = 0;
    loop {
        let crash = match server.start().await {
            Ok(mut child) => {
                for (uri, doc) in &mut docs {
                    let _ = opened(&child.peer, uri, doc).await;
                    doc.change_at = None;
                }
                server.state(LspState::Ready);
                match cycle(&server, &mut child, &mut inbox, &mut docs).await {
                    Exit::Stopped => return,
                    Exit::Restart => {
                        attempts = 0;
                        continue;
                    }
                    Exit::Halted => None,
                    Exit::Crash(message) => Some(message),
                }
            }
            Err(error) => Some(error.message),
        };
        let halted = crash.is_none();
        let retry_at = match crash {
            Some(message) => {
                server.message(1, message);
                server.state(LspState::Crashed);
                let at = RETRY.get(attempts).map(|delay| Instant::now() + *delay);
                attempts += 1;
                at
            }
            // Stopped on request: it waits for a document to need it, not for a retry.
            None => {
                server.message(
                    3,
                    "Stopped on request. It starts again when an open document is edited or saved."
                        .into(),
                );
                server.state(LspState::Starting);
                attempts = 0;
                None
            }
        };
        for uri in docs.keys() {
            server.notification(
                "textDocument/publishDiagnostics",
                json!({"uri":uri,"diagnostics":[]}),
            );
        }
        loop {
            tokio::select! {
                _ = until(retry_at) => break,
                next = inbox.recv() => match next {
                    None | Some(Command::Stop) => return,
                    Some(Command::Restart) => {
                        attempts = 0;
                        break;
                    }
                    Some(Command::Halt) => {}
                    Some(Command::SyncAction(action, uri, doc)) => {
                        stage(&server, &mut docs, action, uri, doc);
                        if halted && !matches!(action, SyncAction::Close) {
                            break;
                        }
                    }
                    Some(Command::Request(_, _, _, reply)) => { let _ = reply.send(Err(RpcError::unavailable("Language server disconnected"))); }
                }
            }
        }
    }
}

enum Exit {
    Stopped,
    Restart,
    /// Stopped on request, with its documents kept.
    Halted,
    Crash(String),
}

async fn until(at: Option<Instant>) {
    match at {
        Some(at) => sleep_until(at).await,
        None => std::future::pending().await,
    }
}

async fn cycle(
    server: &Server,
    child: &mut ChildServer,
    inbox: &mut mpsc::UnboundedReceiver<Command>,
    docs: &mut Documents,
) -> Exit {
    loop {
        let deadline = docs.values().filter_map(|doc| doc.change_at).min();
        let event = tokio::select! {
            result = &mut child.reader => {
                let message = match result {
                    Ok(Ok(())) => "Language server closed stdout".into(),
                    Ok(Err(error)) => format!("Language server protocol: {error}"),
                    Err(error) => error.to_string(),
                };
                return Exit::Crash(message);
            }
            _ = until(deadline) => {
                for (uri, doc) in docs.iter_mut() {
                    if doc.change_at.is_some_and(|at| at <= Instant::now())
                        && let Err(error) = flush(&child.peer, uri, doc).await {
                        return Exit::Crash(error.message);
                    }
                }
                continue;
            }
            event = inbox.recv() => event
        };
        match event {
            Some(Command::SyncAction(action, uri, document)) => {
                let version = document.version;
                let existing = docs.contains_key(&uri);
                let Some(doc) = stage(server, docs, action, uri.clone(), document) else {
                    continue;
                };
                let update = match action {
                    SyncAction::Open => {
                        if existing
                            && let Err(error) = child
                                .peer
                                .notify(
                                    "textDocument/didClose",
                                    json!({"textDocument":{"uri":uri}}),
                                )
                                .await
                        {
                            return Exit::Crash(error.message);
                        }
                        opened(&child.peer, &uri, doc).await
                    }
                    SyncAction::Save => {
                        if let Err(error) = flush(&child.peer, &uri, doc).await {
                            return Exit::Crash(error.message);
                        }
                        let mut params = json!({"textDocument":{"uri":uri}});
                        if child.capabilities["textDocumentSync"]["save"]["includeText"] == true {
                            params["text"] = json!(doc.text);
                        }
                        child.peer.notify("textDocument/didSave", params).await
                    }
                    SyncAction::Close => {
                        let update = child
                            .peer
                            .notify("textDocument/didClose", json!({"textDocument":{"uri":uri}}))
                            .await;
                        docs.remove(&uri);
                        server.notification(
                            "textDocument/publishDiagnostics",
                            json!({"uri":uri,"version":version,"diagnostics":[]}),
                        );
                        update
                    }
                    _ => Ok(()),
                };
                if let Err(error) = update {
                    return Exit::Crash(error.message);
                }
            }
            Some(Command::Request(method, uri, mut params, reply)) => {
                let Some(doc) = docs.get_mut(&uri) else {
                    let _ = reply.send(Err(RpcError::not_found(
                        "Document is not open on the language server",
                    )));
                    continue;
                };
                if let Err(error) = flush(&child.peer, &uri, doc).await {
                    let _ = reply.send(Err(error.clone()));
                    return Exit::Crash(error.message);
                }
                let capability = match method.as_str() {
                    "completionItem/resolve" => {
                        Some(&child.capabilities["completionProvider"]["resolveProvider"])
                    }
                    "textDocument/prepareRename" => {
                        Some(&child.capabilities["renameProvider"]["prepareProvider"])
                    }
                    _ => None,
                };
                if capability.is_some_and(|cap| cap != &Value::Bool(true)) {
                    let _ = reply.send(Ok(Value::Null));
                    continue;
                }
                if method != "completionItem/resolve" {
                    params["textDocument"] = json!({"uri":uri});
                }
                let peer = child.peer.clone();
                tokio::spawn(async move {
                    let key = format!("{method}:{uri}");
                    let supersedable = matches!(
                        method.as_str(),
                        "textDocument/completion"
                            | "textDocument/hover"
                            | "textDocument/signatureHelp"
                            | "textDocument/definition"
                            | "textDocument/references"
                            | "textDocument/documentSymbol"
                    );
                    let response = peer
                        .request(
                            &method,
                            params,
                            supersedable.then_some(key.as_str()),
                            REQUEST_TIMEOUT,
                        )
                        .await;
                    let _ = reply.send(response);
                });
            }
            Some(Command::Restart) => {
                child.close().await;
                return Exit::Restart;
            }
            Some(Command::Halt) => {
                child.close().await;
                return Exit::Halted;
            }
            None | Some(Command::Stop) => {
                child.close().await;
                return Exit::Stopped;
            }
        }
    }
}

fn stage<'a>(
    server: &Server,
    docs: &'a mut Documents,
    action: SyncAction,
    uri: String,
    doc: LspDocument,
) -> Option<&'a mut Document> {
    if matches!(action, SyncAction::Open) {
        let mut status = lock(&server.status);
        if !status.languages.contains(&doc.language_id) {
            status.languages.push(doc.language_id.clone());
            status.languages.sort();
        }
        drop(status);
        server.status();
        docs.insert(
            uri.clone(),
            Document {
                language: doc.language_id,
                version: doc.version,
                text: doc.text.unwrap_or_default(),
                change_at: None,
            },
        );
        return docs.get_mut(&uri);
    }
    if matches!(action, SyncAction::Close) && lock(&server.status).state != LspState::Ready {
        docs.remove(&uri);
        return None;
    }
    let current = docs.get_mut(&uri)?;
    if matches!(action, SyncAction::Change) && doc.version <= current.version {
        return None;
    }
    if doc.version > current.version && !matches!(action, SyncAction::Close) {
        current.version = doc.version;
        if let Some(text) = doc.text {
            current.text = text;
            current.change_at = Some(Instant::now() + DEBOUNCE);
        }
    }
    Some(current)
}

async fn opened(peer: &Peer, uri: &str, doc: &Document) -> Result<(), RpcError> {
    peer.notify("textDocument/didOpen", json!({
        "textDocument":{"uri":uri,"languageId":doc.language,"version":doc.version,"text":doc.text},
    })).await
}

async fn flush(peer: &Peer, uri: &str, doc: &mut Document) -> Result<(), RpcError> {
    if doc.change_at.take().is_some() {
        peer.notify("textDocument/didChange", json!({
            "textDocument":{"uri":uri,"version":doc.version},"contentChanges":[{"text":doc.text}]
        })).await?;
    }
    Ok(())
}
