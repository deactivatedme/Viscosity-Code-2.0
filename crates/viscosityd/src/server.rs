use std::{collections::HashSet, io, sync::Arc, time::Duration};

use futures_util::{SinkExt, StreamExt};
use serde::{
    Deserialize, Deserializer,
    de::{IgnoredAny, MapAccess, Visitor},
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use tokio::{
    net::{TcpListener, TcpStream},
    sync::{broadcast, mpsc, watch},
    task::JoinSet,
    time::timeout,
};
use tokio_tungstenite::{
    WebSocketStream, accept_hdr_async_with_config,
    tungstenite::{
        Message, Utf8Bytes,
        handshake::server::{ErrorResponse, Request as Upgrade, Response as UpgradeResponse},
        http::{StatusCode, header::ORIGIN},
        protocol::{CloseFrame, WebSocketConfig, frame::coding::CloseCode},
    },
};
use vc_host::{ConnectionOrder, Host, MAX_IN_FLIGHT};
use vc_protocol::{EventEnvelope, Request, Response, RpcError};

const AUTH_TIMEOUT: Duration = Duration::from_secs(5);
const WRITE_TIMEOUT: Duration = Duration::from_secs(2);
const MAX_WS_BYTES: usize = 256 * 1024 * 1024;

pub async fn serve(
    listener: TcpListener,
    host: Arc<Host>,
    token_hash: [u8; 32],
    origins: Vec<String>,
    shutdown: impl Future<Output = io::Result<()>>,
) -> io::Result<()> {
    let origins = Arc::new(origins);
    let (stop, _) = watch::channel(false);
    let mut connections = JoinSet::new();
    tokio::pin!(shutdown);
    let result = loop {
        tokio::select! {
            result = &mut shutdown => break result,
            accepted = listener.accept() => {
                match accepted {
                    Ok((socket, _)) => {
                        let host = host.clone();
                        let origins = origins.clone();
                        let stop = stop.subscribe();
                        connections.spawn(connection(socket, host, token_hash, origins, stop));
                    }
                    Err(error) => break Err(error),
                }
            }
            Some(Err(error)) = connections.join_next(), if !connections.is_empty() => {
                tracing::warn!(%error, "Connection task failed");
            }
        }
    };
    drop(listener);
    stop.send_replace(true);
    while let Some(completed) = connections.join_next().await {
        if let Err(error) = completed {
            tracing::warn!(%error, "Connection task failed on shutdown");
        }
    }
    result
}

async fn connection(
    stream: TcpStream,
    host: Arc<Host>,
    token_hash: [u8; 32],
    origins: Arc<Vec<String>>,
    mut stop: watch::Receiver<bool>,
) {
    if *stop.borrow() {
        return;
    }
    #[allow(
        clippy::result_large_err,
        reason = "The WebSocket upgrade callback requires this error type"
    )]
    let handshake = timeout(
        AUTH_TIMEOUT,
        accept_hdr_async_with_config(
            stream,
            |request: &Upgrade, response: UpgradeResponse| {
                if request.headers().get_all(ORIGIN).iter().any(|origin| {
                    !origins
                        .iter()
                        .any(|allowed| origin.as_bytes() == allowed.as_bytes())
                }) {
                    return Err(reject(StatusCode::FORBIDDEN));
                }
                if request.uri().path() != "/rpc" {
                    return Err(reject(StatusCode::NOT_FOUND));
                }
                Ok(response)
            },
            Some(
                WebSocketConfig::default()
                    .max_message_size(Some(MAX_WS_BYTES))
                    .max_frame_size(Some(MAX_WS_BYTES)),
            ),
        ),
    );
    let mut socket = tokio::select! {
        result = handshake => match result {
            Ok(Ok(socket)) => socket,
            _ => return,
        },
        _ = stop.changed() => return,
    };

    let authenticated = tokio::select! {
        valid = authenticate(&mut socket, token_hash) => valid,
        _ = stop.changed() => false,
    };
    if !authenticated {
        let _ = timeout(
            WRITE_TIMEOUT,
            socket.send(close_frame(4401, "Authentication failed")),
        )
        .await;
        return;
    }
    let mut events = host.subscribe();
    let mut search_events = host.subscribe_search();
    if !matches!(
        timeout(
            WRITE_TIMEOUT,
            socket.send(Message::Text(Utf8Bytes::from_static(r#"{"type":"ready"}"#)))
        )
        .await,
        Ok(Ok(()))
    ) {
        return;
    }

    let (mut sink, mut incoming) = socket.split();
    let (outgoing, mut messages) = mpsc::channel(128);
    let (writer_done, mut writer_closed) = watch::channel(false);
    let writer = tokio::spawn(async move {
        while let Some(message) = messages.recv().await {
            let is_close = matches!(message, Message::Close(_));
            if !matches!(timeout(WRITE_TIMEOUT, sink.send(message)).await, Ok(Ok(()))) || is_close {
                break;
            }
        }
        writer_done.send_replace(true);
    });

    let mut requests = JoinSet::new();
    let order = ConnectionOrder::default();
    let mut watches = HashSet::new();
    let close = loop {
        tokio::select! {
            _ = stop.changed() => break Some(close_frame(1001, "Host is shutting down")),
            _ = writer_closed.changed() => break None,
            frame = incoming.next(), if requests.len() < MAX_IN_FLIGHT => {
                match frame {
                    Some(Ok(Message::Text(text))) => match serde_json::from_str::<Request>(&text) {
                        Ok(request) => {
                            let job = order.dispatch(host.clone(), request.method.clone(), request.params.clone());
                            requests.spawn(async move { (request, job.await) });
                        }
                        Err(_) => {
                            let id = recover_id(&text);
                            if let Some(id) = id {
                                if enqueue(&outgoing, &Response { id, outcome: Err(RpcError::invalid_request("Malformed RPC request")) }).await.is_err() {
                                    break None;
                                }
                            } else {
                                break Some(close_frame(4400, "Malformed RPC request"));
                            }
                        }
                    },
                    // Tungstenite queues the automatic Pong when it reads a Ping.
                    Some(Ok(Message::Ping(_) | Message::Pong(_))) => {}
                    Some(Ok(Message::Close(_)) | Err(_)) | None => break None,
                    Some(Ok(_)) => break Some(close_frame(4400, "Expected an RPC text frame")),
                }
            }
            Some(joined) = requests.join_next(), if !requests.is_empty() => {
                match joined {
                    Ok((request, outcome)) => {
                        update_watches(&mut watches, &request, &outcome);
                        if enqueue(&outgoing, &Response { id: request.id, outcome }).await.is_err() { break None; }
                    }
                    Err(error) => tracing::warn!(%error, "RPC request task failed"),
                }
            }
            Some(event) = search_events.recv() => {
                if enqueue(&outgoing, &event).await.is_err() { break None; }
            }
            event = events.recv() => {
                match event {
                    Ok(event) => if enqueue(&outgoing, &event).await.is_err() { break None; },
                    Err(broadcast::error::RecvError::Lagged(skipped)) => {
                        tracing::warn!(skipped, "WebSocket client lagged behind host events");
                        // The bus is lossy by design; the client refetches from its stream cursors.
                        if enqueue(&outgoing, &EventEnvelope::events_lost(skipped)).await.is_err() { break None; }
                    }
                    Err(broadcast::error::RecvError::Closed) => break None,
                }
            }
        }
    };
    drop(search_events);
    if let Some(message) = close {
        let _ = outgoing.try_send(message);
    }
    drop(outgoing);
    if timeout(WRITE_TIMEOUT, writer_closed.wait_for(|done| *done))
        .await
        .is_err()
    {
        writer.abort();
    }
    let _ = writer.await;
    while let Some(joined) = requests.join_next().await {
        if let Ok((request, outcome)) = joined {
            update_watches(&mut watches, &request, &outcome);
        }
    }
    for id in watches {
        if let Err(error) = host.dispatch("fs.unwatch", json!({ "watchId": id })).await {
            tracing::debug!(%error, id, "Watch cleanup after disconnect");
        }
    }
}

fn recover_id(text: &str) -> Option<u64> {
    struct IdVisitor<'a>(&'a mut Option<u64>);
    impl<'de> Visitor<'de> for IdVisitor<'_> {
        type Value = ();

        fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            formatter.write_str("an RPC request object")
        }

        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
            while let Some(key) = map.next_key::<String>()? {
                if key == "id" {
                    if self.0.is_some() {
                        *self.0 = None;
                        break;
                    }
                    *self.0 = Some(map.next_value()?);
                } else {
                    map.next_value::<IgnoredAny>()?;
                }
            }
            Ok(())
        }
    }

    let mut id = None;
    let _ = serde_json::Deserializer::from_str(text).deserialize_map(IdVisitor(&mut id));
    id
}

#[derive(Deserialize)]
struct Auth {
    #[serde(rename = "type")]
    kind: String,
    token: vc_protocol::Secret,
}
async fn authenticate(socket: &mut WebSocketStream<TcpStream>, expected: [u8; 32]) -> bool {
    let Ok(Some(Ok(Message::Text(text)))) = timeout(AUTH_TIMEOUT, socket.next()).await else {
        return false;
    };
    let Ok(auth) = serde_json::from_str::<Auth>(&text) else {
        return false;
    };
    let digest: [u8; 32] = Sha256::digest(auth.token.expose().as_bytes()).into();
    auth.kind == "auth" && bool::from(digest.ct_eq(&expected))
}

fn update_watches(
    watches: &mut HashSet<u64>,
    request: &Request,
    outcome: &Result<Value, RpcError>,
) {
    if let Ok(result) = outcome {
        match request.method.as_str() {
            "fs.watch" => {
                if let Some(id) = result["watchId"].as_u64() {
                    watches.insert(id);
                }
            }
            "fs.unwatch" => {
                if let Some(id) = request.params["watchId"].as_u64() {
                    watches.remove(&id);
                }
            }
            _ => {}
        }
    }
}
async fn enqueue(
    outgoing: &mpsc::Sender<Message>,
    value: &impl serde::Serialize,
) -> Result<(), ()> {
    let payload = serde_json::to_string(value).map_err(|error| {
        tracing::warn!(%error, "Cannot encode WebSocket frame");
    })?;
    match timeout(WRITE_TIMEOUT, outgoing.send(Message::Text(payload.into()))).await {
        Ok(Ok(())) => Ok(()),
        _ => {
            tracing::warn!("WebSocket writer queue unavailable");
            Err(())
        }
    }
}
fn reject(status: StatusCode) -> ErrorResponse {
    let mut response = ErrorResponse::new(None);
    *response.status_mut() = status;
    response
}
fn close_frame(code: u16, reason: &'static str) -> Message {
    Message::Close(Some(CloseFrame {
        code: CloseCode::from(code),
        reason: Utf8Bytes::from_static(reason),
    }))
}

#[cfg(test)]
#[path = "server_tests.rs"]
mod tests;
