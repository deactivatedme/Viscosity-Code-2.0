use super::{
    MANAGED,
    config::{self, Setup},
    updates::Updates,
};
use crate::{EventSink, Outcome, TurnHandle, TurnRequest, adapters::safe_value, process};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    path::PathBuf,
    process::Stdio,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader, Lines},
    process::{ChildStdin, ChildStdout},
    sync::{mpsc, watch},
    time::{Instant, sleep_until},
};
use vc_protocol::*;

const VERSION: u32 = 1;
const CANCEL_TIMEOUT: Duration = Duration::from_secs(3);
const SETUP_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Initialize {
    protocol_version: u32,
    #[serde(default)]
    agent_capabilities: Capabilities,
    #[serde(default)]
    auth_methods: Vec<AuthMethod>,
}

#[derive(Deserialize)]
struct AuthMethod {
    id: String,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Capabilities {
    #[serde(default)]
    load_session: bool,
}

#[derive(Deserialize)]
struct ResponseError {
    code: i32,
    message: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PromptResult {
    stop_reason: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PermissionRequest {
    session_id: String,
    tool_call: super::updates::Tool,
    options: Vec<AgentPermissionOption>,
}

enum Failure {
    Cancelled,
    EndOfStream,
    Protocol(String),
    Vendor(ResponseError),
}

type Pending = Arc<Mutex<HashMap<String, Vec<AgentPermissionOption>>>>;
type Reply = (String, Decision, String);

struct Handle {
    cancel: watch::Sender<bool>,
    replies: mpsc::UnboundedSender<Reply>,
    pending: Pending,
    pid: Option<u32>,
}

impl TurnHandle for Handle {
    fn cancel(&self) {
        self.cancel.send_replace(true);
    }

    fn pid(&self) -> Option<u32> {
        self.pid
    }

    fn respond(&self, req: AgentPermissionParams) -> Result<(), RpcError> {
        let mut pending = self
            .pending
            .lock()
            .map_err(|_| RpcError::internal("ACP permission state unavailable"))?;
        let options = pending
            .get(&req.request_id)
            .ok_or_else(|| RpcError::not_found("No ACP permission prompt is pending"))?;
        let once = match req.decision {
            Decision::Allow => AgentPermissionKind::AllowOnce,
            Decision::Deny => AgentPermissionKind::RejectOnce,
        };
        let option = match &req.option_id {
            Some(id) => options.iter().find(|option| option.option_id == *id),
            None => options.iter().find(|option| option.kind == once),
        }
        .ok_or_else(|| RpcError::invalid_params("No matching ACP permission option"))?;
        let decision = match option.kind {
            AgentPermissionKind::AllowOnce | AgentPermissionKind::AllowAlways => Decision::Allow,
            AgentPermissionKind::RejectOnce | AgentPermissionKind::RejectAlways => Decision::Deny,
        };
        self.replies
            .send((req.request_id.clone(), decision, option.option_id.clone()))
            .map_err(|_| RpcError::not_found("ACP turn ended"))?;
        pending.remove(&req.request_id);
        Ok(())
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        self.cancel();
    }
}

struct Connection {
    input: ChildStdin,
    output: Lines<BufReader<ChildStdout>>,
    cancel: watch::Receiver<bool>,
    replies: mpsc::UnboundedReceiver<Reply>,
    pending: Pending,
    requests: HashMap<String, Value>,
    session: Option<String>,
    next_id: u32,
    cancelled: bool,
    sink: EventSink,
    updates: Updates,
}

impl Connection {
    async fn write(&mut self, message: Value) -> Result<(), Failure> {
        let mut line = message.to_string();
        line.push('\n');
        self.input
            .write_all(line.as_bytes())
            .await
            .map_err(|_| Failure::EndOfStream)
    }

    fn diagnostic(&self, message: &str) {
        self.sink.event(AgentEvent::Diagnostic {
            message: message.into(),
        });
    }

    async fn request<T: serde::de::DeserializeOwned>(
        &mut self,
        method: &str,
        params: Value,
    ) -> Result<T, Failure> {
        if *self.cancel.borrow() {
            return Err(Failure::Cancelled);
        }
        let id = self.next_id;
        self.next_id += 1;
        self.write(json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}))
            .await?;
        let prompting = method == "session/prompt";
        let mut deadline = (!prompting).then(|| Instant::now() + SETUP_TIMEOUT);
        loop {
            tokio::select! {
                biased;
                _ = self.cancel.changed(), if !self.cancelled => {
                    self.cancelled = true;
                    if !prompting {
                        return Err(Failure::Cancelled);
                    }
                    deadline = Some(Instant::now() + CANCEL_TIMEOUT);
                    let cancel = async {
                        self.write(json!({"jsonrpc":"2.0","method":"session/cancel","params":{"sessionId":self.session}})).await?;
                        self.resolve_pending().await
                    };
                    if tokio::time::timeout(CANCEL_TIMEOUT, cancel).await.is_err() {
                        return Err(Failure::Cancelled);
                    }
                }
                () = async {
                    if let Some(deadline) = deadline { sleep_until(deadline).await; }
                    else { std::future::pending::<()>().await; }
                } => {
                    return Err(if self.cancelled { Failure::Cancelled } else {
                        Failure::Protocol(format!("ACP {method} timed out"))
                    });
                }
                Some((request_id, decision, option_id)) = self.replies.recv() => {
                    if let Some(wire_id) = self.requests.remove(&request_id) {
                        self.write(json!({"jsonrpc":"2.0","id":wire_id,"result":{"outcome":{"outcome":"selected","optionId":option_id}}})).await?;
                        self.sink.event(AgentEvent::PermissionResolved { request_id, decision });
                    }
                }
                line = self.output.next_line() => {
                    let line = line.map_err(|_| Failure::EndOfStream)?.ok_or(Failure::EndOfStream)?;
                    let Ok(frame) = serde_json::from_str::<Value>(&line) else {
                        self.diagnostic("Unparseable ACP output");
                        continue;
                    };
                    if frame["jsonrpc"] != "2.0" {
                        self.diagnostic("Unrecognized ACP frame");
                        continue;
                    }
                    if let Some(method) = frame["method"].as_str() {
                        self.incoming(method, &frame, prompting).await?;
                    } else if frame["id"] == id {
                        if self.cancelled {
                            return Err(Failure::Cancelled);
                        }
                        if let Some(error) = frame.get("error") {
                            return Err(Failure::Vendor(serde_json::from_value(error.clone()).map_err(|_| Failure::Protocol(format!("Invalid ACP error for {method}")))?));
                        }
                        return serde_json::from_value(frame["result"].clone()).map_err(|_| Failure::Protocol(format!("Invalid ACP response for {method}")));
                    } else {
                        self.diagnostic("Unrecognized ACP response");
                    }
                }
            }
        }
    }

    async fn incoming(
        &mut self,
        method: &str,
        frame: &Value,
        prompting: bool,
    ) -> Result<(), Failure> {
        if let Some(id) = frame.get("id") {
            if method == "session/request_permission" {
                if self.cancelled || !prompting {
                    return self.write(cancelled_permission(id)).await;
                }
                if let Ok(request) =
                    serde_json::from_value::<PermissionRequest>(frame["params"].clone())
                    && self.session.as_ref() == Some(&request.session_id)
                    && !request.options.is_empty()
                {
                    let request_id = uuid::Uuid::new_v4().to_string();
                    self.requests.insert(request_id.clone(), id.clone());
                    self.pending
                        .lock()
                        .map_err(|_| Failure::Protocol("ACP permission state unavailable".into()))?
                        .insert(request_id.clone(), request.options.clone());
                    let tool = request.tool_call;
                    let tool_name = tool.name.or(tool.kind).unwrap_or_else(|| "Tool".into());
                    self.sink.event(AgentEvent::PermissionRequested {
                        request_id,
                        title: process::filtered(tool.title.as_deref().unwrap_or(&tool_name)),
                        tool_name: process::filtered(&tool_name),
                        input: safe_value(tool.raw_input.unwrap_or(Value::Null)),
                        options: request
                            .options
                            .into_iter()
                            .map(|mut option| {
                                option.name = process::filtered(&option.name);
                                option
                            })
                            .collect(),
                    });
                    Ok(())
                } else {
                    self.write(json!({"jsonrpc":"2.0","id":id,"error":{"code":-32602,"message":"Invalid ACP permission request"}})).await
                }
            } else {
                self.write(json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":"Method not found"}})).await
            }
        } else {
            if method == "session/update" {
                if prompting && frame["params"]["sessionId"].as_str() == self.session.as_deref() {
                    self.updates
                        .handle(frame["params"]["update"].clone(), &self.sink);
                }
            } else {
                self.diagnostic("Unrecognized ACP notification");
            }
            Ok(())
        }
    }

    async fn resolve_pending(&mut self) -> Result<(), Failure> {
        if let Ok(mut pending) = self.pending.lock() {
            pending.clear();
        }
        for (request_id, wire_id) in std::mem::take(&mut self.requests) {
            self.sink.event(AgentEvent::PermissionResolved {
                request_id,
                decision: Decision::Deny,
            });
            self.write(cancelled_permission(&wire_id)).await?;
        }
        Ok(())
    }

    async fn run(
        &mut self,
        req: TurnRequest,
        vendor: &str,
        cursor: bool,
    ) -> Result<String, Failure> {
        let initialized: Initialize = self.request("initialize", json!({
            "protocolVersion": VERSION,
            "clientCapabilities": {"fs":{"readTextFile":false,"writeTextFile":false},"terminal":false},
            "clientInfo": {"name":"viscosity-code","title":"Viscosity Code","version":env!("CARGO_PKG_VERSION")},
        })).await?;
        if initialized.protocol_version != VERSION {
            return Err(Failure::Protocol(format!(
                "ACP protocol version mismatch: client {VERSION}, {vendor} {}",
                initialized.protocol_version
            )));
        }
        let resume = initialized.agent_capabilities.load_session;
        let saved = req.vendor_session_id;
        let mut params = json!({"cwd":req.cwd,"mcpServers":[]});
        let method = if let Some(id) = saved.as_ref().filter(|_| resume) {
            params["sessionId"] = json!(id);
            "session/load"
        } else {
            if saved.is_some() {
                self.diagnostic("agent cannot resume; started a new session");
            }
            "session/new"
        };
        // Cursor's advertised cursor_login method reuses previously cached CLI auth.
        // Retry only when Cursor explicitly requests authentication.
        let setup: Setup = match self.request(method, params.clone()).await {
            Err(Failure::Vendor(e))
                if e.code == -32000
                    && cursor
                    && initialized
                        .auth_methods
                        .iter()
                        .any(|method| method.id == "cursor_login") =>
            {
                let _: Value = self
                    .request("authenticate", json!({"methodId":"cursor_login"}))
                    .await?;
                self.request(method, params).await?
            }
            response => response?,
        };
        let session = setup
            .session_id
            .clone()
            .or_else(|| (method == "session/load").then_some(saved).flatten())
            .ok_or_else(|| {
                Failure::Protocol("ACP session/new did not provide a session ID".into())
            })?;
        self.session = Some(session.clone());
        let prior = req
            .session_options
            .as_ref()
            .filter(|_| method == "session/load");
        let mut model_selector = setup.selector("model", prior);
        let mut mode_selector = setup.selector("mode", prior);
        for (selector, desired) in [
            (&mut model_selector, req.model.as_deref()),
            (&mut mode_selector, Some(req.permission_mode.as_str())),
        ] {
            if let Some(selector) = selector
                && let Some(desired) = desired
                && let Some((method, params)) = selector.set(&session, desired)
            {
                let _: Value = self.request(method, params).await?;
                selector.current = Some(desired.into());
            }
        }
        let model = model_selector
            .as_ref()
            .and_then(|selector| selector.current.clone());
        let mode = mode_selector
            .as_ref()
            .and_then(|selector| selector.current.clone())
            .unwrap_or_else(|| MANAGED.into());
        self.sink.event(AgentEvent::SessionStarted {
            vendor_session_id: session.clone(),
            model,
            permission_mode: Some(mode),
        });
        self.sink.event(AgentEvent::SessionOptions {
            options: config::options(resume, model_selector, mode_selector),
        });
        let prompt = match req.instructions.filter(|_| req.first_turn) {
            Some(instructions) => format!(
                "<viscosity-session-instructions>\n{instructions}\n</viscosity-session-instructions>\n\n{}",
                req.prompt
            ),
            None => req.prompt,
        };
        let result: PromptResult = self
            .request(
                "session/prompt",
                json!({"sessionId":session,"prompt":[{"type":"text","text":prompt}]}),
            )
            .await?;
        Ok(result.stop_reason)
    }
}

fn cancelled_permission(id: &Value) -> Value {
    json!({"jsonrpc":"2.0","id":id,"result":{"outcome":{"outcome":"cancelled"}}})
}

pub fn start(
    path: PathBuf,
    args: &[String],
    vendor: String,
    cursor: bool,
    req: TurnRequest,
    sink: EventSink,
) -> Result<Box<dyn TurnHandle>, RpcError> {
    let mut command = process::command(&path)?;
    command
        .args(args)
        .current_dir(&req.cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(unix)]
    command.process_group(0);
    let mut child = vc_platform::spawn_tree(&mut command)
        .map_err(|error| RpcError::unavailable(error.to_string()))?;
    let pid = child.id();
    let input = child
        .stdin
        .take()
        .ok_or_else(|| RpcError::unavailable("No ACP stdin"))?;
    let output = child
        .stdout
        .take()
        .ok_or_else(|| RpcError::unavailable("No ACP stdout"))?;
    let mut stderr = child
        .stderr
        .take()
        .ok_or_else(|| RpcError::unavailable("No ACP stderr"))?;
    let (cancel, signal) = watch::channel(false);
    let (replies, inbox) = mpsc::unbounded_channel();
    let pending = Pending::default();
    let mut connection = Connection {
        input,
        output: BufReader::new(output).lines(),
        cancel: signal,
        replies: inbox,
        pending: pending.clone(),
        requests: HashMap::new(),
        session: None,
        next_id: 1,
        cancelled: false,
        sink: sink.clone(),
        updates: Updates::default(),
    };
    tokio::spawn(async move {
        let stderr = tokio::spawn(async move {
            let mut tail = Vec::new();
            let mut chunk = [0; 4096];
            while let Ok(length @ 1..) = stderr.read(&mut chunk).await {
                tail.extend_from_slice(&chunk[..length]);
                tail.drain(..tail.len().saturating_sub(2048));
            }
            process::scrub(String::from_utf8_lossy(&tail).trim())
        });
        let start = Instant::now();
        let result = connection.run(req, &vendor, cursor).await;
        connection.updates.flush(&sink);
        let _ =
            tokio::time::timeout(Duration::from_millis(200), connection.resolve_pending()).await;
        let cancelled = connection.cancelled || matches!(&result, Err(Failure::Cancelled));
        let reason = if cancelled {
            Some("cancelled".into())
        } else {
            result.as_ref().ok().cloned()
        };
        if let Some(reason) = reason {
            sink.event(AgentEvent::TurnCompleted {
                stop_reason: Some(reason),
                duration_ms: Some(start.elapsed().as_millis() as u64),
                is_error: false,
            });
        }
        drop(connection);
        let status = if cancelled || result.is_err() {
            #[cfg(unix)]
            process::signal(child.id(), rustix::process::Signal::KILL);
            let _ = child.start_kill();
            child.wait().await
        } else {
            match tokio::time::timeout(CANCEL_TIMEOUT, child.wait()).await {
                Ok(status) => status,
                Err(_) => {
                    #[cfg(unix)]
                    process::signal(child.id(), rustix::process::Signal::KILL);
                    let _ = child.start_kill();
                    child.wait().await
                }
            }
        };
        let errors = tokio::time::timeout(Duration::from_millis(500), stderr)
            .await
            .ok()
            .and_then(Result::ok)
            .unwrap_or_default();
        let outcome = if cancelled {
            Outcome::Cancelled
        } else {
            match result {
                Ok(_) => {
                    if !status.is_ok_and(|status| status.success()) {
                        sink.event(AgentEvent::Diagnostic {
                            message: format!(
                                "ACP agent exited unsuccessfully after the turn: {errors}"
                            ),
                        });
                    }
                    Outcome::Completed
                }
                Err(failure) => {
                    let (code, message, recoverable) = match failure {
                        Failure::Protocol(message) => (AgentErrorCode::Protocol, message, false),
                        Failure::Vendor(e) if e.code == -32000 => (
                            AgentErrorCode::Auth,
                            format!("{vendor} is not signed in. Sign in with its own CLI."),
                            false,
                        ),
                        Failure::Vendor(e) => (
                            AgentErrorCode::VendorError,
                            process::filtered(&e.message),
                            true,
                        ),
                        Failure::EndOfStream => (
                            AgentErrorCode::ProcessExit,
                            if errors.is_empty() {
                                format!("{vendor} ended its ACP stream before completing the turn")
                            } else {
                                errors
                            },
                            true,
                        ),
                        Failure::Cancelled => unreachable!(),
                    };
                    sink.event(AgentEvent::Error {
                        code,
                        message,
                        recoverable,
                    });
                    Outcome::Error
                }
            }
        };
        sink.close(outcome);
    });
    Ok(Box::new(Handle {
        cancel,
        replies,
        pending,
        pid,
    }))
}

pub async fn initialize_version(path: &std::path::Path, args: &[String]) -> Option<String> {
    tokio::time::timeout(Duration::from_secs(5), async {
        let mut child = process::command(path).ok()?.args(args).stdin(Stdio::piped())
            .stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
        let mut input = child.stdin.take()?;
        let output = child.stdout.take()?;
        input.write_all(b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{\"protocolVersion\":1,\"clientCapabilities\":{}}}\n").await.ok()?;
        let mut reader = BufReader::new(output).lines();
        while let Some(line) = reader.next_line().await.ok()? {
            let Ok(item) = serde_json::from_str::<Value>(&line) else {continue;};
            if item["id"] == 1 {
                return item["result"]["agentInfo"]["version"].as_str().map(process::filtered);
            }
        }
        None
    }).await.ok().flatten()
}
