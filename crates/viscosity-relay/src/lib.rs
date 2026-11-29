#![forbid(unsafe_code)]
//! Codeshare relay. A room is one host and up to four guests. The relay forwards
//! opaque binary frames (already end-to-end encrypted by the peers) between them,
//! stores nothing, and logs only room counts and byte totals.

use std::{
    collections::HashMap,
    net::{IpAddr, SocketAddr},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use futures_util::{SinkExt, StreamExt};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    net::TcpListener,
    sync::{mpsc, watch},
    task::JoinSet,
};
use tokio_tungstenite::{
    accept_async_with_config,
    tungstenite::{
        Message as Ws,
        protocol::{CloseFrame, WebSocketConfig, frame::coding::CloseCode},
    },
};
use vc_share::relay::{Control, MAX_GUESTS, valid_room};

/// A TLS acceptor from PEM files (certificate chain and private key).
pub fn tls_acceptor(
    cert: &std::path::Path,
    key: &std::path::Path,
) -> anyhow::Result<tokio_rustls::TlsAcceptor> {
    use anyhow::Context;
    use rustls_pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject};
    let chain = CertificateDer::pem_file_iter(cert)
        .context("Cannot read the TLS certificate")?
        .collect::<std::result::Result<Vec<_>, _>>()
        .context("Invalid TLS certificate")?;
    let key = PrivateKeyDer::from_pem_file(key).context("Cannot read the TLS private key")?;
    let config = rustls::ServerConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()?
    .with_no_client_auth()
    .with_single_cert(chain, key)
    .context("The TLS certificate and key do not match")?;
    Ok(tokio_rustls::TlsAcceptor::from(Arc::new(config)))
}

#[derive(Clone)]
pub struct Config {
    pub max_rooms: usize,
    /// Largest binary frame accepted from a peer (bytes).
    pub max_frame: usize,
    pub idle_timeout: Duration,
    pub max_connections_per_ip: usize,
    pub tls: Option<Arc<tokio_rustls::TlsAcceptor>>,
    /// Test instrumentation: receives a copy of every frame the relay forwards.
    pub tap: Option<mpsc::UnboundedSender<Vec<u8>>>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            max_rooms: 256,
            max_frame: vc_share::secure::MAX_WIRE_FRAME + 4,
            idle_timeout: Duration::from_secs(600),
            max_connections_per_ip: 16,
            tls: None,
            tap: None,
        }
    }
}

#[derive(Default, Debug)]
pub struct Stats {
    pub rooms_opened: AtomicU64,
    pub rooms_closed: AtomicU64,
    pub bytes_forwarded: AtomicU64,
}

struct Room {
    host: mpsc::Sender<Ws>,
    guests: HashMap<u32, mpsc::Sender<Ws>>,
    next: u32,
    active: Instant,
    generation: u64,
    closed: watch::Sender<bool>,
}

#[derive(Default)]
struct State {
    rooms: HashMap<String, Room>,
    per_ip: HashMap<IpAddr, usize>,
    generation: u64,
}

struct Relay {
    config: Config,
    state: Mutex<State>,
    stats: Arc<Stats>,
}

impl Relay {
    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn forwarded(&self, room: &str, frame: &[u8]) {
        self.stats
            .bytes_forwarded
            .fetch_add(frame.len() as u64, Ordering::Relaxed);
        if let Some(tap) = &self.config.tap {
            let _ = tap.send(frame.to_vec());
        }
        if let Some(room) = self.state().rooms.get_mut(room) {
            room.active = Instant::now();
        }
    }

    fn close_room(&self, room: &str, generation: u64) {
        let removed = {
            let mut state = self.state();
            match state.rooms.get(room) {
                Some(entry) if entry.generation == generation => state.rooms.remove(room),
                _ => None,
            }
        };
        if let Some(room) = removed {
            room.closed.send_replace(true);
            self.stats.rooms_closed.fetch_add(1, Ordering::Relaxed);
            tracing::info!(
                open_rooms = self.state().rooms.len(),
                rooms_opened = self.stats.rooms_opened.load(Ordering::Relaxed),
                rooms_closed = self.stats.rooms_closed.load(Ordering::Relaxed),
                bytes_forwarded = self.stats.bytes_forwarded.load(Ordering::Relaxed),
                "room closed"
            );
        }
    }
}

struct IpSlot {
    relay: Arc<Relay>,
    ip: IpAddr,
}

impl Drop for IpSlot {
    fn drop(&mut self) {
        let mut state = self.relay.state();
        if let Some(count) = state.per_ip.get_mut(&self.ip) {
            *count -= 1;
            if *count == 0 {
                state.per_ip.remove(&self.ip);
            }
        }
    }
}

fn close(code: u16, reason: &'static str) -> Ws {
    Ws::Close(Some(CloseFrame {
        code: CloseCode::from(code),
        reason: reason.into(),
    }))
}

/// Serves until `shutdown` resolves, then closes every room and returns.
pub async fn serve(
    listener: TcpListener,
    config: Config,
    shutdown: impl Future<Output = ()>,
) -> Arc<Stats> {
    let relay = Arc::new(Relay {
        config,
        state: Mutex::default(),
        stats: Arc::default(),
    });
    let (stop, _) = watch::channel(false);
    let mut connections = JoinSet::new();
    let mut sweep = tokio::time::interval(
        (relay.config.idle_timeout / 2).clamp(Duration::from_millis(100), Duration::from_secs(5)),
    );
    tokio::pin!(shutdown);
    loop {
        tokio::select! {
            () = &mut shutdown => break,
            _ = sweep.tick() => sweep_idle(&relay),
            accepted = listener.accept() => {
                let Ok((socket, address)) = accepted else { continue };
                let Some(slot) = admit_ip(&relay, address) else {
                    drop(socket);
                    continue;
                };
                let relay = relay.clone();
                let stop = stop.subscribe();
                connections.spawn(async move {
                    let _slot = slot;
                    match relay.config.tls.clone() {
                        Some(tls) => {
                            if let Ok(Ok(stream)) = tokio::time::timeout(Duration::from_secs(10), tls.accept(socket)).await {
                                connection(relay, stream, stop).await;
                            }
                        }
                        None => connection(relay, socket, stop).await,
                    }
                });
            }
            Some(_) = connections.join_next(), if !connections.is_empty() => {}
        }
    }
    drop(listener);
    stop.send_replace(true);
    let _ = tokio::time::timeout(Duration::from_secs(5), async {
        while connections.join_next().await.is_some() {}
    })
    .await;
    connections.abort_all();
    tracing::info!(
        rooms_opened = relay.stats.rooms_opened.load(Ordering::Relaxed),
        bytes_forwarded = relay.stats.bytes_forwarded.load(Ordering::Relaxed),
        "relay stopped"
    );
    relay.stats.clone()
}

fn admit_ip(relay: &Arc<Relay>, address: SocketAddr) -> Option<IpSlot> {
    let mut state = relay.state();
    let count = state.per_ip.entry(address.ip()).or_default();
    if *count >= relay.config.max_connections_per_ip {
        return None;
    }
    *count += 1;
    Some(IpSlot {
        relay: relay.clone(),
        ip: address.ip(),
    })
}

fn sweep_idle(relay: &Relay) {
    let idle = relay
        .state()
        .rooms
        .iter()
        .filter(|(_, room)| room.active.elapsed() > relay.config.idle_timeout)
        .map(|(name, room)| (name.clone(), room.generation))
        .collect::<Vec<_>>();
    for (name, generation) in idle {
        relay.close_room(&name, generation);
    }
}

async fn connection<S: AsyncRead + AsyncWrite + Unpin + Send + 'static>(
    relay: Arc<Relay>,
    stream: S,
    mut stop: watch::Receiver<bool>,
) {
    let limit = relay.config.max_frame + 64;
    let config = WebSocketConfig::default()
        .max_message_size(Some(limit))
        .max_frame_size(Some(limit));
    let Ok(Ok(socket)) = tokio::time::timeout(
        Duration::from_secs(10),
        accept_async_with_config(stream, Some(config)),
    )
    .await
    else {
        return;
    };
    let (mut sink, mut stream) = socket.split();
    let hello = tokio::time::timeout(Duration::from_secs(10), stream.next()).await;
    let Ok(Some(Ok(Ws::Text(text)))) = hello else {
        return;
    };
    let (out_tx, mut out_rx) = mpsc::channel::<Ws>(128);
    let writer = tokio::spawn(async move {
        while let Some(message) = out_rx.recv().await {
            let last = matches!(message, Ws::Close(_));
            if sink.send(message).await.is_err() || last {
                break;
            }
        }
        let _ = sink.close().await;
    });
    let refuse = |reason: &str| {
        Ws::Text(
            Control::Error {
                reason: reason.into(),
            }
            .text()
            .into(),
        )
    };
    match serde_json::from_str::<Control>(&text) {
        Ok(Control::Host { room }) if valid_room(&room) => {
            let generation = {
                let mut state = relay.state();
                if state.rooms.contains_key(&room) {
                    None
                } else if state.rooms.len() >= relay.config.max_rooms {
                    Some(Err(()))
                } else {
                    state.generation += 1;
                    let generation = state.generation;
                    let (closed, _) = watch::channel(false);
                    state.rooms.insert(
                        room.clone(),
                        Room {
                            host: out_tx.clone(),
                            guests: HashMap::new(),
                            next: 1,
                            active: Instant::now(),
                            generation,
                            closed,
                        },
                    );
                    Some(Ok(generation))
                }
            };
            match generation {
                Some(Ok(generation)) => {
                    let mut room_closed = relay
                        .state()
                        .rooms
                        .get(&room)
                        .map(|entry| entry.closed.subscribe());
                    relay.stats.rooms_opened.fetch_add(1, Ordering::Relaxed);
                    tracing::info!(
                        open_rooms = relay.state().rooms.len(),
                        rooms_opened = relay.stats.rooms_opened.load(Ordering::Relaxed),
                        "room opened"
                    );
                    let _ = out_tx.send(Ws::Text(Control::Ready.text().into())).await;
                    if let Some(room_closed) = room_closed.as_mut() {
                        tokio::select! {
                            () = host_loop(&relay, &room, generation, &mut stream, &out_tx, &mut stop) => {}
                            _ = room_closed.wait_for(|closed| *closed) => {}
                        }
                    }
                    relay.close_room(&room, generation);
                }
                Some(Err(())) => {
                    let _ = out_tx.send(refuse("The relay is full")).await;
                }
                None => {
                    let _ = out_tx.send(refuse("This room is already hosted")).await;
                }
            }
        }
        Ok(Control::Guest { room }) if valid_room(&room) => {
            let joined = {
                let mut state = relay.state();
                state.rooms.get_mut(&room).map(|entry| {
                    if entry.guests.len() >= MAX_GUESTS {
                        return Err(());
                    }
                    let conn = entry.next;
                    entry.next = entry.next.wrapping_add(1).max(1);
                    entry.guests.insert(conn, out_tx.clone());
                    Ok((
                        conn,
                        entry.host.clone(),
                        entry.generation,
                        entry.closed.subscribe(),
                    ))
                })
            };
            match joined {
                Some(Ok((conn, host, generation, mut room_closed))) => {
                    let _ = host
                        .send(Ws::Text(Control::Open { conn }.text().into()))
                        .await;
                    let _ = out_tx.send(Ws::Text(Control::Ready.text().into())).await;
                    tokio::select! {
                        () = guest_loop(&relay, &room, conn, &host, &mut stream, &mut stop) => {}
                        _ = room_closed.wait_for(|closed| *closed) => {}
                        _ = out_tx.closed() => {}
                    }
                    let mut state = relay.state();
                    if let Some(entry) = state
                        .rooms
                        .get_mut(&room)
                        .filter(|entry| entry.generation == generation)
                    {
                        entry.guests.remove(&conn);
                    }
                    drop(state);
                    let _ = host.try_send(Ws::Text(Control::Closed { conn }.text().into()));
                }
                Some(Err(())) => {
                    let _ = out_tx.send(refuse("This room is full")).await;
                }
                None => {
                    let _ = out_tx.send(refuse("No host is sharing in this room")).await;
                }
            }
        }
        _ => {
            let _ = out_tx
                .send(refuse("Expected a host or guest registration"))
                .await;
        }
    }
    let _ = out_tx.try_send(close(1000, "closed"));
    drop(out_tx);
    let _ = tokio::time::timeout(Duration::from_secs(2), writer).await;
}

type Incoming<S> = futures_util::stream::SplitStream<tokio_tungstenite::WebSocketStream<S>>;

async fn host_loop<S: AsyncRead + AsyncWrite + Unpin>(
    relay: &Relay,
    room: &str,
    generation: u64,
    stream: &mut Incoming<S>,
    out: &mpsc::Sender<Ws>,
    stop: &mut watch::Receiver<bool>,
) {
    loop {
        let message = tokio::select! {
            _ = stop.changed() => {
                let _ = out.send(close(1001, "Relay is shutting down")).await;
                return;
            }
            _ = out.closed() => return,
            message = stream.next() => message,
        };
        let still_open = relay
            .state()
            .rooms
            .get(room)
            .is_some_and(|entry| entry.generation == generation);
        if !still_open {
            let _ = out.send(close(1000, "Room closed")).await;
            return;
        }
        match message {
            Some(Ok(Ws::Binary(bytes)))
                if bytes.len() > 4 && bytes.len() <= relay.config.max_frame =>
            {
                let conn = u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
                let guest = relay
                    .state()
                    .rooms
                    .get(room)
                    .and_then(|entry| entry.guests.get(&conn).cloned());
                relay.forwarded(room, &bytes[4..]);
                if let Some(guest) = guest {
                    let _ = guest.send(Ws::Binary(bytes.slice(4..))).await;
                }
            }
            Some(Ok(Ws::Text(text))) => {
                if let Ok(Control::Close { conn }) = serde_json::from_str(&text) {
                    let guest = relay
                        .state()
                        .rooms
                        .get_mut(room)
                        .and_then(|entry| entry.guests.remove(&conn));
                    if let Some(guest) = guest {
                        let _ = guest.send(close(1000, "Removed by host")).await;
                    }
                }
            }
            Some(Ok(Ws::Ping(_) | Ws::Pong(_))) => {}
            _ => return,
        }
    }
}

async fn guest_loop<S: AsyncRead + AsyncWrite + Unpin>(
    relay: &Relay,
    room: &str,
    conn: u32,
    host: &mpsc::Sender<Ws>,
    stream: &mut Incoming<S>,
    stop: &mut watch::Receiver<bool>,
) {
    loop {
        let message = tokio::select! {
            _ = stop.changed() => return,
            message = stream.next() => message,
        };
        match message {
            Some(Ok(Ws::Binary(bytes)))
                if !bytes.is_empty() && bytes.len() + 4 <= relay.config.max_frame =>
            {
                relay.forwarded(room, &bytes);
                let mut tagged = conn.to_be_bytes().to_vec();
                tagged.extend_from_slice(&bytes);
                if host.send(Ws::Binary(tagged.into())).await.is_err() {
                    return;
                }
            }
            Some(Ok(Ws::Ping(_) | Ws::Pong(_))) => {}
            _ => return,
        }
    }
}

#[cfg(test)]
mod tests;
