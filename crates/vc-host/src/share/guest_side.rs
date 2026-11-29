//! This host as a Codeshare guest: `share.join`, `share.leave`, `share.reconnect`.
//!
//! After the encrypted channel is accepted, the guest UI talks to the remote host through
//! a loopback WebSocket that requires a per-join token, like attaching a remote helper.

use std::{net::Ipv4Addr, sync::Arc, time::Duration};

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use tokio::{
    net::{TcpListener, TcpStream},
    sync::{mpsc, watch},
};
use tokio_tungstenite::tungstenite::{
    Message as Ws, Utf8Bytes,
    handshake::server::{ErrorResponse, Request as Upgrade, Response as UpgradeResponse},
    http::{StatusCode, header::ORIGIN},
    protocol::{CloseFrame, WebSocketConfig, frame::coding::CloseCode},
};
use vc_protocol::*;
use vc_share::{Carrier, Channel, Endpoint, Invite, Message, TICKET_LEN};
use zeroize::Zeroizing;

use super::network::{resume_window, share_error};
use crate::{Host, Result, emit};

pub(crate) const GUEST_STATE: &str = "share.guestState";
const ACCEPT_WAIT: Duration = Duration::from_secs(150);

pub(crate) struct GuestSide {
    host_name: String,
    fingerprint: String,
    endpoint: Endpoint,
    room: String,
    resume: Option<([u8; TICKET_LEN], Zeroizing<[u8; 32]>)>,
    resumable_until: Option<i64>,
    outgoing: Option<mpsc::Sender<Message>>,
    stop: Option<watch::Sender<bool>>,
}

impl Drop for GuestSide {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            stop.send_replace(true);
        }
    }
}

fn state_event(state: &str, side: Option<&GuestSide>, reason: Option<String>) -> ShareGuestState {
    ShareGuestState {
        state: state.into(),
        fingerprint: side.map(|side| side.fingerprint.clone()),
        host_name: side.map(|side| side.host_name.clone()),
        reason,
        resumable_until: side
            .and_then(|side| side.resumable_until)
            .and_then(|at| chrono::DateTime::from_timestamp(at, 0))
            .map(|at| at.to_rfc3339()),
    }
}

async fn reach(endpoint: &Endpoint, room: &str) -> Result<Carrier> {
    match endpoint {
        Endpoint::Direct { host, port } => {
            let stream = tokio::time::timeout(
                Duration::from_secs(10),
                TcpStream::connect((host.as_str(), *port)),
            )
            .await
            .map_err(|_| RpcError::unavailable("The host did not answer"))?
            .map_err(|error| RpcError::unavailable(format!("Cannot reach the host: {error}")))?;
            Ok(vc_share::wire::tcp_carrier(stream))
        }
        Endpoint::Relay { url } => {
            let url = vc_share::wire::relay_url(url).map_err(share_error)?;
            vc_share::relay::guest(&url, room)
                .await
                .map_err(share_error)
        }
    }
}

impl Host {
    fn guest_side(&self) -> Result<std::sync::MutexGuard<'_, Option<GuestSide>>> {
        crate::lock(&self.share.guest)
    }

    fn emit_guest(&self, state: &str, reason: Option<String>) {
        let event = {
            let side = self.guest_side();
            let side = side.as_ref().ok().and_then(|side| side.as_ref());
            state_event(state, side, reason)
        };
        emit(&self.events, GUEST_STATE, event);
    }

    pub(crate) fn share_join(&self, params: ShareJoin) -> Result<ShareJoined> {
        let name = params.name.trim().to_owned();
        if name.is_empty() || name.chars().count() > 40 {
            return Err(RpcError::invalid_params(
                "Your name must be 1–40 characters",
            ));
        }
        let invite = Invite::decode(&params.invite, vc_share::unix_now()).map_err(share_error)?;
        if self
            .guest_side()?
            .as_ref()
            .is_some_and(|side| side.outgoing.is_some())
        {
            return Err(RpcError::conflict(
                "Leave the current Codeshare session first",
            ));
        }
        let host = self
            .weak
            .upgrade()
            .ok_or_else(|| RpcError::unavailable("Host is shutting down"))?;
        tokio::runtime::Handle::current().block_on(async move {
            let mut last = RpcError::unavailable("The invite has no endpoints");
            for endpoint in &invite.endpoints {
                let carrier = match reach(endpoint, &invite.room_id).await {
                    Ok(carrier) => carrier,
                    Err(error) => {
                        last = error;
                        continue;
                    }
                };
                let channel = vc_share::secure::initiate(carrier, invite.ticket, &invite.psk)
                    .await
                    .map_err(share_error)?;
                *host.guest_side()? = Some(GuestSide {
                    host_name: invite.host_name.clone(),
                    fingerprint: channel.fingerprint.clone(),
                    endpoint: endpoint.clone(),
                    room: invite.room_id.clone(),
                    resume: None,
                    resumable_until: None,
                    outgoing: None,
                    stop: None,
                });
                return host
                    .handshake_done(channel, json!({ "type": "hello", "name": name }))
                    .await;
            }
            Err(last)
        })
    }

    pub(crate) fn share_reconnect(&self, _: Empty) -> Result<ShareJoined> {
        let (endpoint, room, ticket, psk) = {
            let side = self.guest_side()?;
            let side = side
                .as_ref()
                .ok_or_else(|| RpcError::not_found("You are not in a Codeshare session"))?;
            if side.outgoing.is_some() {
                return Err(RpcError::conflict("The session is still connected"));
            }
            let (ticket, psk) = side.resume.clone().ok_or_else(|| {
                RpcError::permission_denied("This session cannot be resumed. Ask for a new invite.")
            })?;
            if side
                .resumable_until
                .is_none_or(|until| until <= vc_share::unix_now())
            {
                return Err(RpcError::permission_denied(
                    "More than five minutes have passed. Ask the host for a new invite.",
                ));
            }
            (side.endpoint.clone(), side.room.clone(), ticket, psk)
        };
        let host = self
            .weak
            .upgrade()
            .ok_or_else(|| RpcError::unavailable("Host is shutting down"))?;
        tokio::runtime::Handle::current().block_on(async move {
            let carrier = reach(&endpoint, &room).await?;
            let channel = vc_share::secure::initiate(carrier, ticket, &psk)
                .await
                .map_err(|_| {
                    RpcError::permission_denied(
                        "The host no longer accepts this session. Ask for a new invite.",
                    )
                })?;
            if let Some(side) = host.guest_side()?.as_mut() {
                side.fingerprint = channel.fingerprint.clone();
            }
            host.handshake_done(channel, json!({ "type": "resume" }))
                .await
        })
    }

    pub(crate) fn share_leave(&self, _: Empty) -> Result<Empty> {
        let side = self
            .guest_side()?
            .take()
            .ok_or_else(|| RpcError::not_found("You are not in a Codeshare session"))?;
        if let Some(outgoing) = &side.outgoing {
            let _ = outgoing.try_send(Message::Control(json!({ "type": "leave" })));
        }
        let event = state_event("left", Some(&side), None);
        drop(side);
        emit(&self.events, GUEST_STATE, event);
        Ok(Empty {})
    }

    async fn handshake_done(
        self: Arc<Self>,
        mut channel: Channel,
        hello: Value,
    ) -> Result<ShareJoined> {
        self.emit_guest("waiting", None);
        if channel
            .outgoing
            .send(Message::Control(hello))
            .await
            .is_err()
        {
            return Err(RpcError::unavailable("The connection closed"));
        }
        let deadline = tokio::time::Instant::now() + ACCEPT_WAIT;
        let accepted = loop {
            match tokio::time::timeout_at(deadline, channel.incoming.recv()).await {
                Ok(Some(Message::Control(value))) => match value["type"].as_str() {
                    Some("waiting") => continue,
                    Some("accepted") => break value,
                    Some("rejected") => {
                        let reason = value["reason"]
                            .as_str()
                            .unwrap_or("The host declined the request")
                            .to_owned();
                        self.guest_side()?.take();
                        self.emit_guest("rejected", Some(reason.clone()));
                        return Err(RpcError::permission_denied(reason));
                    }
                    _ => continue,
                },
                Ok(Some(Message::Rpc(_))) => continue,
                Ok(None) => {
                    self.guest_side()?.take();
                    self.emit_guest("rejected", None);
                    return Err(RpcError::unavailable("The host closed the connection"));
                }
                Err(_) => {
                    self.guest_side()?.take();
                    return Err(RpcError::timeout("The host did not answer in time"));
                }
            }
        };
        let invalid = || RpcError::internal("The host sent an invalid acceptance");
        let resume = (|| {
            let ticket = URL_SAFE_NO_PAD
                .decode(accepted["resume"]["ticket"].as_str()?)
                .ok()?;
            let psk = Zeroizing::new(
                URL_SAFE_NO_PAD
                    .decode(accepted["resume"]["psk"].as_str()?)
                    .ok()?,
            );
            let mut key = Zeroizing::new([0u8; 32]);
            if psk.len() != 32 {
                return None;
            }
            key.copy_from_slice(&psk);
            Some((<[u8; TICKET_LEN]>::try_from(ticket).ok()?, key))
        })();
        let hello: HelloResult =
            serde_json::from_value(accepted["hello"].clone()).map_err(|_| invalid())?;
        let permissions: SharePermissions =
            serde_json::from_value(accepted["permissions"].clone()).map_err(|_| invalid())?;
        let host_name = accepted["hostName"]
            .as_str()
            .ok_or_else(invalid)?
            .to_owned();
        let root = accepted["root"].as_str().ok_or_else(invalid)?.to_owned();
        let guest_id = accepted["guestId"].as_str().ok_or_else(invalid)?.to_owned();
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
        let url = format!("ws://127.0.0.1:{}/rpc", listener.local_addr()?.port());
        let token = Secret::new(hex::encode(vc_share::random_bytes::<32>()));
        let token_hash: [u8; 32] = Sha256::digest(token.expose().as_bytes()).into();
        let (stop, stopped) = watch::channel(false);
        {
            let mut side = self.guest_side()?;
            let side = side
                .as_mut()
                .ok_or_else(|| RpcError::cancelled("You left the session"))?;
            side.host_name.clone_from(&host_name);
            side.resume = resume;
            side.resumable_until = None;
            side.outgoing = Some(channel.outgoing.clone());
            side.stop = Some(stop);
        }
        tokio::spawn(proxy(
            Arc::downgrade(&self),
            listener,
            token_hash,
            self.origins.clone(),
            channel,
            stopped,
        ));
        self.emit_guest("connected", None);
        Ok(ShareJoined {
            url,
            token,
            hello,
            host_name,
            root,
            guest_id,
            permissions,
        })
    }

    fn proxy_ended(&self, reason: &str) {
        let state = {
            let Ok(mut side) = self.guest_side() else {
                return;
            };
            let Some(current) = side.as_mut() else {
                return;
            };
            current.outgoing = None;
            if reason == "disconnected" && current.resume.is_some() {
                current.resumable_until = Some(vc_share::unix_now() + resume_window());
                "disconnected"
            } else {
                current.resume = None;
                reason
            }
        };
        if state != "disconnected" {
            let event = {
                let mut side = self.guest_side().ok();
                let taken = side.as_mut().and_then(|side| side.take());
                state_event(state, taken.as_ref(), None)
            };
            emit(&self.events, GUEST_STATE, event);
        } else {
            self.emit_guest(state, None);
        }
    }
}

fn close(code: u16, reason: &'static str) -> Ws {
    Ws::Close(Some(CloseFrame {
        code: CloseCode::from(code),
        reason: Utf8Bytes::from_static(reason),
    }))
}

enum Outcome {
    UiClosed,
    Ended(&'static str),
}

async fn proxy(
    host: std::sync::Weak<Host>,
    listener: TcpListener,
    token_hash: [u8; 32],
    origins: Arc<Vec<String>>,
    mut channel: Channel,
    mut stop: watch::Receiver<bool>,
) {
    let reason = loop {
        let stream = tokio::select! {
            _ = stop.changed() => break "left",
            message = channel.incoming.recv() => match message {
                // No UI is attached: events are dropped until one is.
                Some(Message::Rpc(_)) => continue,
                Some(Message::Control(value)) => match ended(&value) {
                    Some(reason) => break reason,
                    None => continue,
                },
                None => break "disconnected",
            },
            accepted = listener.accept() => match accepted {
                Ok((stream, _)) => stream,
                Err(_) => continue,
            },
        };
        match serve_ui(stream, token_hash, &origins, &mut channel, &mut stop).await {
            Outcome::UiClosed => {}
            Outcome::Ended(reason) => break reason,
        }
    };
    drop(channel);
    if let Some(host) = host.upgrade() {
        host.proxy_ended(reason);
    }
}

fn ended(value: &Value) -> Option<&'static str> {
    match value["type"].as_str() {
        Some("removed") => Some("removed"),
        Some("ended") => Some("ended"),
        _ => None,
    }
}

async fn serve_ui(
    stream: TcpStream,
    token_hash: [u8; 32],
    origins: &[String],
    channel: &mut Channel,
    stop: &mut watch::Receiver<bool>,
) -> Outcome {
    #[allow(
        clippy::result_large_err,
        reason = "The WebSocket upgrade callback requires this error type"
    )]
    let callback = |request: &Upgrade, response: UpgradeResponse| {
        let reject = |status| {
            let mut response = ErrorResponse::new(None);
            *response.status_mut() = status;
            response
        };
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
    };
    let config = WebSocketConfig::default()
        .max_message_size(Some(256 * 1024 * 1024))
        .max_frame_size(Some(256 * 1024 * 1024));
    let Ok(Ok(mut socket)) = tokio::time::timeout(
        Duration::from_secs(5),
        tokio_tungstenite::accept_hdr_async_with_config(stream, callback, Some(config)),
    )
    .await
    else {
        return Outcome::UiClosed;
    };
    let authenticated = match tokio::time::timeout(Duration::from_secs(5), socket.next()).await {
        Ok(Some(Ok(Ws::Text(text)))) => serde_json::from_str::<Value>(&text)
            .ok()
            .filter(|auth| auth["type"] == "auth")
            .and_then(|auth| auth["token"].as_str().map(str::to_owned))
            .map(Zeroizing::new)
            .is_some_and(|token| {
                let digest: [u8; 32] = Sha256::digest(token.as_bytes()).into();
                bool::from(digest.ct_eq(&token_hash))
            }),
        _ => false,
    };
    if !authenticated {
        let _ = socket.send(close(4401, "Authentication failed")).await;
        return Outcome::UiClosed;
    }
    if socket
        .send(Ws::Text(Utf8Bytes::from_static(r#"{"type":"ready"}"#)))
        .await
        .is_err()
    {
        return Outcome::UiClosed;
    }
    loop {
        tokio::select! {
            _ = stop.changed() => {
                let _ = socket.send(close(1000, "Left the session")).await;
                return Outcome::Ended("left");
            }
            frame = socket.next() => match frame {
                Some(Ok(Ws::Text(text))) => {
                    if channel.outgoing.send(Message::Rpc(text.to_string())).await.is_err() {
                        let _ = socket.send(close(4410, "Connection to the host lost")).await;
                        return Outcome::Ended("disconnected");
                    }
                }
                Some(Ok(Ws::Ping(_) | Ws::Pong(_))) => {}
                _ => return Outcome::UiClosed,
            },
            message = channel.incoming.recv() => match message {
                Some(Message::Rpc(text)) => {
                    if socket.send(Ws::Text(text.into())).await.is_err() {
                        return Outcome::UiClosed;
                    }
                }
                Some(Message::Control(value)) => {
                    if let Some(reason) = ended(&value) {
                        let _ = socket.send(close(4411, "The host ended your access")).await;
                        return Outcome::Ended(reason);
                    }
                }
                None => {
                    let _ = socket.send(close(4410, "Connection to the host lost")).await;
                    return Outcome::Ended("disconnected");
                }
            },
        }
    }
}
