//! Relay protocol and clients. The relay forwards opaque, already-encrypted frames.
//!
//! A client's first message is text: `{"type":"host","room":…}` or
//! `{"type":"guest","room":…}`. The relay answers `{"type":"ready"}` or
//! `{"type":"error","reason":…}`. Guests then exchange raw binary frames. The host
//! receives `{"type":"open","conn":n}` / `{"type":"closed","conn":n}` and binary frames
//! prefixed with the 4-byte big-endian connection id; it sends prefixed binary frames and
//! `{"type":"close","conn":n}`.

use std::collections::HashMap;

use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use tokio::sync::{mpsc, watch};
use tokio_tungstenite::tungstenite::Message as Ws;

use crate::{Error, Result, secure::Carrier, wire};

pub const MAX_GUESTS: usize = 4;

#[derive(Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum Control {
    Host { room: String },
    Guest { room: String },
    Ready,
    Error { reason: String },
    Open { conn: u32 },
    Closed { conn: u32 },
    Close { conn: u32 },
}

impl Control {
    pub fn text(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }
}

/// Valid room ids are 16–64 URL-safe characters.
pub fn valid_room(room: &str) -> bool {
    (16..=64).contains(&room.len())
        && room
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
}

async fn register(url: &url::Url, hello: Control) -> Result<wire::Socket> {
    let mut socket = wire::connect(url).await?;
    socket
        .send(Ws::Text(hello.text().into()))
        .await
        .map_err(|error| Error::Relay(error.to_string()))?;
    let reply = tokio::time::timeout(std::time::Duration::from_secs(10), socket.next())
        .await
        .map_err(|_| Error::Relay("The relay did not answer".into()))?;
    match reply {
        Some(Ok(Ws::Text(text))) => match serde_json::from_str::<Control>(&text) {
            Ok(Control::Ready) => Ok(socket),
            Ok(Control::Error { reason }) => Err(Error::Relay(reason)),
            _ => Err(Error::Relay("Unexpected relay reply".into())),
        },
        _ => Err(Error::Relay("The relay closed the connection".into())),
    }
}

/// Guest side: one carrier through the relay to the room's host.
pub async fn guest(url: &url::Url, room: &str) -> Result<Carrier> {
    let socket = register(url, Control::Guest { room: room.into() }).await?;
    let (mut sink, mut stream) = socket.split();
    let (to_channel, rx) = mpsc::channel::<Vec<u8>>(64);
    let (tx, mut from_channel) = mpsc::channel::<Vec<u8>>(64);
    tokio::spawn(async move {
        while let Some(Ok(message)) = stream.next().await {
            match message {
                Ws::Binary(bytes) => {
                    if to_channel.send(bytes.to_vec()).await.is_err() {
                        break;
                    }
                }
                Ws::Close(_) => break,
                _ => {}
            }
        }
    });
    tokio::spawn(async move {
        while let Some(frame) = from_channel.recv().await {
            if sink.send(Ws::Binary(frame.into())).await.is_err() {
                break;
            }
        }
        let _ = sink.close().await;
    });
    Ok(Carrier { tx, rx })
}

/// Host side: one registered room; each guest connection arrives as a carrier.
pub struct HostLink {
    pub carriers: mpsc::Receiver<Carrier>,
    /// `true` while the relay connection is up.
    pub connected: watch::Receiver<bool>,
    stop: Option<tokio::sync::oneshot::Sender<()>>,
}

impl Drop for HostLink {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
    }
}

pub async fn host(url: &url::Url, room: &str) -> Result<HostLink> {
    let socket = register(url, Control::Host { room: room.into() }).await?;
    let (carriers_tx, carriers) = mpsc::channel(8);
    let (connected_tx, connected) = watch::channel(true);
    let (stop, stopped) = tokio::sync::oneshot::channel();
    tokio::spawn(run_host(socket, carriers_tx, connected_tx, stopped));
    Ok(HostLink {
        carriers,
        connected,
        stop: Some(stop),
    })
}

async fn run_host(
    socket: wire::Socket,
    carriers: mpsc::Sender<Carrier>,
    connected: watch::Sender<bool>,
    mut stopped: tokio::sync::oneshot::Receiver<()>,
) {
    let (mut sink, mut stream) = socket.split();
    let (out_tx, mut out_rx) = mpsc::channel::<Ws>(256);
    let mut guests: HashMap<u32, mpsc::Sender<Vec<u8>>> = HashMap::new();
    loop {
        tokio::select! {
            _ = &mut stopped => break,
            Some(message) = out_rx.recv() => {
                if sink.send(message).await.is_err() { break; }
            }
            message = stream.next() => {
                let Some(Ok(message)) = message else { break };
                match message {
                    Ws::Text(text) => match serde_json::from_str::<Control>(&text) {
                        Ok(Control::Open { conn }) => {
                            let (to_channel, rx) = mpsc::channel::<Vec<u8>>(64);
                            let (tx, mut from_channel) = mpsc::channel::<Vec<u8>>(64);
                            guests.insert(conn, to_channel);
                            let out = out_tx.clone();
                            tokio::spawn(async move {
                                while let Some(frame) = from_channel.recv().await {
                                    let mut tagged = conn.to_be_bytes().to_vec();
                                    tagged.extend_from_slice(&frame);
                                    if out.send(Ws::Binary(tagged.into())).await.is_err() {
                                        return;
                                    }
                                }
                                let _ = out.send(Ws::Text(Control::Close { conn }.text().into())).await;
                            });
                            if carriers.send(Carrier { tx, rx }).await.is_err() { break; }
                        }
                        Ok(Control::Closed { conn }) => { guests.remove(&conn); }
                        _ => {}
                    },
                    Ws::Binary(bytes) if bytes.len() >= 4 => {
                        let conn = u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
                        if let Some(guest) = guests.get(&conn)
                            && guest.send(bytes[4..].to_vec()).await.is_err()
                        {
                            guests.remove(&conn);
                        }
                    }
                    Ws::Close(_) => break,
                    _ => {}
                }
            }
        }
    }
    let _ = sink.close().await;
    connected.send_replace(false);
}
