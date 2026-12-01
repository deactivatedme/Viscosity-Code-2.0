use crate::{
    EventSink, PermissionEndpoint,
    adapters::{safe_value, title},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    io,
    net::SocketAddr,
    sync::{Arc, Mutex},
};
use subtle::ConstantTimeEq;
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream},
    sync::{oneshot, watch},
};
use vc_protocol::{AgentEvent, Decision, RpcError};

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Request {
    id: String,
    tool_name: String,
    input: Value,
    tool_use_id: Option<String>,
}
struct Answer {
    decision: Decision,
    message: Option<String>,
}
type Pending = Arc<Mutex<HashMap<String, oneshot::Sender<Answer>>>>;

pub struct Bridge {
    pub endpoint: PermissionEndpoint,
    pending: Pending,
    stop: watch::Sender<bool>,
    sink: EventSink,
}

impl Bridge {
    pub async fn start(sink: EventSink) -> Result<Self, RpcError> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let endpoint = PermissionEndpoint {
            addr: listener.local_addr()?.to_string(),
            token: vc_protocol::Secret::new(hex::encode(rand::random::<[u8; 32]>())),
        };
        let token = endpoint.token.clone();
        let pending: Pending = Arc::new(Mutex::new(HashMap::new()));
        let connections = pending.clone();
        let control = sink.clone();
        let (stop, mut closed) = watch::channel(false);
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = closed.changed()=>break,
                    accepted=listener.accept()=>{
                        let Ok((socket,_))=accepted else {break;};
                        let sink=sink.clone();
                        let token=token.clone();
                        let pending=connections.clone();
                        let closed=closed.clone();
                        tokio::spawn(async move {
                            if let Err(error)=serve(socket,token.expose(),pending,sink,closed).await {
                                tracing::debug!(%error,"Permission bridge connection ended");
                            }
                        });
                    }
                }
            }
        });
        Ok(Self {
            endpoint,
            pending,
            stop,
            sink: control,
        })
    }
    pub fn respond(
        &self,
        id: &str,
        decision: Decision,
        message: Option<String>,
    ) -> Result<(), RpcError> {
        let sender = self
            .pending
            .lock()
            .map_err(|_| RpcError::internal("Permission queue unavailable"))?
            .remove(id)
            .ok_or_else(|| RpcError::not_found("Permission request was not found"))?;
        self.sink.event(AgentEvent::PermissionResolved {
            request_id: id.into(),
            decision,
            resolved_by: None,
        });
        sender
            .send(Answer { decision, message })
            .map_err(|_| RpcError::not_found("Permission request has ended"))
    }
    pub fn cancel(&self) {
        let mut pending = self
            .pending
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        self.stop.send_replace(true);
        for (request_id, sender) in pending.drain() {
            self.sink.event(AgentEvent::PermissionResolved {
                request_id,
                decision: Decision::Deny,
                resolved_by: Some("host".into()),
            });
            let _ = sender.send(Answer {
                decision: Decision::Deny,
                message: Some("Turn cancelled".into()),
            });
        }
    }
}
impl Drop for Bridge {
    fn drop(&mut self) {
        self.cancel();
    }
}

async fn serve(
    socket: TcpStream,
    token: &str,
    pending: Pending,
    sink: EventSink,
    mut closed: watch::Receiver<bool>,
) -> io::Result<()> {
    if *closed.borrow() {
        return Ok(());
    }
    let (read, mut write) = socket.into_split();
    let mut input = BufReader::new(read);
    let mut supplied = String::new();
    let mut limited = (&mut input).take(130);
    let received = tokio::select! {
        _=closed.changed()=>return Ok(()),
        read=tokio::time::timeout(std::time::Duration::from_secs(3), limited.read_line(&mut supplied))=>read,
    };
    if !matches!(received,Ok(Ok(n)) if n>0) || !supplied.ends_with('\n') {
        return Ok(());
    }
    let candidate = supplied.trim_end_matches(['\r', '\n']);
    if !bool::from(candidate.as_bytes().ct_eq(token.as_bytes())) {
        return Ok(());
    }
    let mut line = String::new();
    let mut limited = (&mut input).take(2 * 1024 * 1024);
    let count = tokio::select! {
        _=closed.changed()=>return Ok(()),
        result=limited.read_line(&mut line)=>result?,
    };
    if count == 0 || !line.ends_with('\n') {
        return Ok(());
    }
    let req: Request = serde_json::from_str(&line).map_err(io::Error::other)?;
    let (tx, rx) = oneshot::channel();
    {
        let mut pending = pending
            .lock()
            .map_err(|_| io::Error::other("Permission queue unavailable"))?;
        if *closed.borrow() || pending.contains_key(&req.id) {
            return Ok(());
        }
        pending.insert(req.id.clone(), tx);
        sink.event(AgentEvent::PermissionRequested {
            request_id: req.id.clone(),
            tool_name: crate::process::filtered(&req.tool_name),
            title: title(&req.tool_name, &req.input),
            input: safe_value(req.input.clone()),
            options: Vec::new(),
        });
    }
    let Answer { decision, message } = rx.await.unwrap_or(Answer {
        decision: Decision::Deny,
        message: Some("Turn cancelled".into()),
    });
    let reply = if decision == Decision::Allow {
        json!({"id":req.id,"behavior":"allow","updatedInput":req.input})
    } else {
        json!({"id":req.id,"behavior":"deny","message":message.unwrap_or_else(||"Permission denied".into())})
    };
    write.write_all(format!("{reply}\n").as_bytes()).await
}

async fn ask(endpoint: &PermissionEndpoint, value: &Value) -> io::Result<Value> {
    let address: SocketAddr = endpoint.addr.parse().map_err(io::Error::other)?;
    if !address.ip().is_loopback() {
        return Err(io::Error::other("Permission bridge must be on loopback"));
    }
    let tool = value["tool_name"]
        .as_str()
        .ok_or_else(|| io::Error::other("Missing tool name"))?;
    let input = value
        .get("input")
        .cloned()
        .ok_or_else(|| io::Error::other("Missing tool input"))?;
    let req = Request {
        id: uuid::Uuid::new_v4().to_string(),
        tool_name: tool.into(),
        input,
        tool_use_id: value["tool_use_id"].as_str().map(str::to_owned),
    };
    let mut socket = TcpStream::connect(address).await?;
    socket
        .write_all(
            format!(
                "{}\n{}\n",
                endpoint.token.expose(),
                serde_json::to_string(&req)?
            )
            .as_bytes(),
        )
        .await?;
    let mut response = String::new();
    BufReader::new(socket)
        .take(3 * 1024 * 1024)
        .read_line(&mut response)
        .await?;
    let mut payload: Value = serde_json::from_str(&response)?;
    if payload["id"] != req.id {
        return Err(io::Error::other("Mismatched permission reply"));
    }
    if let Some(obj) = payload.as_object_mut() {
        obj.remove("id");
    }
    Ok(payload)
}

pub fn endpoint_from_env() -> Option<PermissionEndpoint> {
    let addr = std::env::var("VISCOSITY_PERMISSION_ADDR").ok()?;
    let token = std::env::var("VISCOSITY_PERMISSION_TOKEN").ok()?;
    if token.len() != 64 || !token.as_bytes().iter().all(u8::is_ascii_hexdigit) {
        return None;
    }
    Some(PermissionEndpoint {
        addr,
        token: vc_protocol::Secret::new(token),
    })
}

pub async fn run(endpoint: PermissionEndpoint) -> io::Result<()> {
    let mut lines = BufReader::new(tokio::io::stdin()).lines();
    let mut output = tokio::io::stdout();
    while let Some(line) = lines.next_line().await? {
        let Ok(msg) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        let Some(id) = msg.get("id") else {
            continue;
        };
        let result = match msg["method"].as_str() {
            Some("initialize") => {
                json!({"protocolVersion": msg["params"]["protocolVersion"],"capabilities":{"tools":{}},"serverInfo":{"name":"viscosity","version":"1"}})
            }
            Some("tools/list") => {
                json!({"tools":[{"name":"approve","description":"Ask the local Viscosity user for a permission decision",
              "inputSchema":{"type":"object","properties":{"tool_name":{"type":"string"},"input":{"type":"object"},"tool_use_id":{"type":"string"}},"required":["tool_name","input"]}}]})
            }
            Some("tools/call") if msg["params"]["name"] == "approve" => {
                let answer = ask(&endpoint, &msg["params"]["arguments"])
                    .await
                    .unwrap_or_else(
                        |_| json!({"behavior":"deny","message":"Permission host unavailable"}),
                    );
                json!({"content":[{"type":"text","text":answer.to_string()}]})
            }
            _ => {
                output.write_all(format!("{}\n",json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":"Method not found"}})).as_bytes()).await?;
                output.flush().await?;
                continue;
            }
        };
        output
            .write_all(format!("{}\n", json!({"jsonrpc":"2.0","id":id,"result":result})).as_bytes())
            .await?;
        output.flush().await?;
    }
    Ok(())
}
