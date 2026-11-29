//! The encrypted channel: a Noise `NNpsk0` handshake keyed by the invite's 32-byte
//! secret, then ChaCha20-Poly1305 transport messages with implicit nonces. Any frame
//! that fails to decrypt (tampered, truncated, replayed, reordered) closes the channel.

use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use serde_json::Value;
use sha2::{Digest, Sha256};
use snow::{Builder, TransportState};
use tokio::{
    sync::{mpsc, watch},
    time::{Instant, timeout},
};
use zeroize::Zeroizing;

use crate::{Error, PSK_LEN, Result, TICKET_LEN};

pub const PATTERN: &str = "Noise_NNpsk0_25519_ChaChaPoly_BLAKE2s";
const PROLOGUE: &[u8] = b"viscosity-codeshare-v1";
/// Largest frame accepted from any carrier.
pub const MAX_WIRE_FRAME: usize = 1024 * 1024;
/// Largest reassembled application message (large RPC results are chunked).
pub const MAX_MESSAGE: usize = 96 * 1024 * 1024;
const NOISE_MAX: usize = 65535;
const TAG: usize = 16;
const CHUNK: usize = NOISE_MAX - TAG - 1;
pub const IDLE_TIMEOUT: Duration = Duration::from_secs(60);
pub const PING_INTERVAL: Duration = Duration::from_secs(20);
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
const QUEUE: usize = 64;

const KIND_CONTROL: u8 = 1;
const KIND_RPC: u8 = 2;
const KIND_PING: u8 = 3;
const KIND_PONG: u8 = 4;
const KIND_CLOSE: u8 = 5;
const MORE: u8 = 1;

/// Raw frames from a transport (TCP or relay). Bounded in both directions.
pub struct Carrier {
    pub tx: mpsc::Sender<Vec<u8>>,
    pub rx: mpsc::Receiver<Vec<u8>>,
}

impl Carrier {
    /// Two connected in-memory carriers, for tests.
    pub fn pair() -> (Self, Self) {
        let (a_tx, b_rx) = mpsc::channel(QUEUE);
        let (b_tx, a_rx) = mpsc::channel(QUEUE);
        (Self { tx: a_tx, rx: a_rx }, Self { tx: b_tx, rx: b_rx })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Message {
    Control(Value),
    Rpc(String),
}

/// An established channel. Dropping `outgoing` closes it.
pub struct Channel {
    pub incoming: mpsc::Receiver<Message>,
    pub outgoing: mpsc::Sender<Message>,
    pub fingerprint: String,
    pub closed: watch::Receiver<Option<String>>,
}

fn params() -> Result<snow::params::NoiseParams> {
    PATTERN
        .parse()
        .map_err(|_| Error::Handshake("Unsupported Noise pattern".into()))
}

fn prologue(ticket: &[u8; TICKET_LEN]) -> Vec<u8> {
    let mut bytes = PROLOGUE.to_vec();
    bytes.extend_from_slice(ticket);
    bytes
}

/// Short, comparable fingerprint of the handshake transcript (identical on both ends).
pub fn fingerprint(handshake_hash: &[u8]) -> String {
    let digest = Sha256::digest(handshake_hash);
    hex::encode(&digest[..8])
        .as_bytes()
        .chunks(4)
        .map(|chunk| String::from_utf8_lossy(chunk).into_owned())
        .collect::<Vec<_>>()
        .join("-")
}

async fn receive(carrier: &mut Carrier) -> Result<Vec<u8>> {
    match timeout(HANDSHAKE_TIMEOUT, carrier.rx.recv()).await {
        Ok(Some(frame)) if frame.len() <= MAX_WIRE_FRAME => Ok(frame),
        Ok(Some(_)) => Err(Error::Handshake("Handshake frame is too large".into())),
        Ok(None) => Err(Error::Closed(
            "The connection closed during the handshake".into(),
        )),
        Err(_) => Err(Error::Handshake("The handshake timed out".into())),
    }
}

async fn transmit(carrier: &Carrier, frame: Vec<u8>) -> Result<()> {
    carrier
        .tx
        .send(frame)
        .await
        .map_err(|_| Error::Closed("The connection closed during the handshake".into()))
}

/// Guest side: `ticket` selects the key on the host; `psk` is the invite secret.
pub async fn initiate(
    mut carrier: Carrier,
    ticket: [u8; TICKET_LEN],
    psk: &[u8; PSK_LEN],
) -> Result<Channel> {
    let prologue = prologue(&ticket);
    let mut state = Builder::new(params()?)
        .prologue(&prologue)
        .and_then(|builder| builder.psk(0, psk))
        .and_then(Builder::build_initiator)
        .map_err(|error| Error::Handshake(error.to_string()))?;
    let mut message = vec![0u8; NOISE_MAX];
    let length = state
        .write_message(&[], &mut message)
        .map_err(|error| Error::Handshake(error.to_string()))?;
    let mut first = ticket.to_vec();
    first.extend_from_slice(&message[..length]);
    transmit(&carrier, first).await?;
    // A host that does not know the ticket, or cannot authenticate it, just closes.
    let reply = receive(&mut carrier).await.map_err(|error| match error {
        Error::Closed(_) => Error::Handshake(
            "The host did not accept this invite (wrong, used, revoked, or expired)".into(),
        ),
        other => other,
    })?;
    let mut payload = vec![0u8; NOISE_MAX];
    state.read_message(&reply, &mut payload).map_err(|_| {
        Error::Handshake(
            "The host did not accept this invite (wrong, used, revoked, or expired)".into(),
        )
    })?;
    let fingerprint = fingerprint(state.get_handshake_hash());
    let transport = state
        .into_transport_mode()
        .map_err(|error| Error::Handshake(error.to_string()))?;
    Ok(Channel::start(carrier, transport, fingerprint))
}

/// Host side. `lookup` returns the key for a ticket and consumes it; a frame that does
/// not authenticate under that key is a failed handshake.
pub async fn respond(
    mut carrier: Carrier,
    lookup: impl FnOnce(&[u8; TICKET_LEN]) -> Option<Zeroizing<[u8; PSK_LEN]>>,
) -> Result<(Channel, [u8; TICKET_LEN])> {
    let first = receive(&mut carrier).await?;
    if first.len() <= TICKET_LEN {
        return Err(Error::Handshake("Malformed handshake".into()));
    }
    let mut ticket = [0u8; TICKET_LEN];
    ticket.copy_from_slice(&first[..TICKET_LEN]);
    let psk = lookup(&ticket).ok_or_else(|| Error::Handshake("Unknown or used invite".into()))?;
    let prologue = prologue(&ticket);
    let mut state = Builder::new(params()?)
        .prologue(&prologue)
        .and_then(|builder| builder.psk(0, &psk))
        .and_then(Builder::build_responder)
        .map_err(|error| Error::Handshake(error.to_string()))?;
    let mut payload = vec![0u8; NOISE_MAX];
    state
        .read_message(&first[TICKET_LEN..], &mut payload)
        .map_err(|_| Error::Handshake("The invite key did not match".into()))?;
    let mut message = vec![0u8; NOISE_MAX];
    let length = state
        .write_message(&[], &mut message)
        .map_err(|error| Error::Handshake(error.to_string()))?;
    transmit(&carrier, message[..length].to_vec()).await?;
    let fingerprint = fingerprint(state.get_handshake_hash());
    let transport = state
        .into_transport_mode()
        .map_err(|error| Error::Handshake(error.to_string()))?;
    Ok((Channel::start(carrier, transport, fingerprint), ticket))
}

type Shared = Arc<Mutex<TransportState>>;

fn seal(state: &Shared, plain: &[u8]) -> Option<Vec<u8>> {
    let mut out = vec![0u8; plain.len() + TAG];
    let mut state = state.lock().ok()?;
    let length = state.write_message(plain, &mut out).ok()?;
    out.truncate(length);
    Some(out)
}

fn open(state: &Shared, frame: &[u8]) -> Option<Vec<u8>> {
    if frame.len() < TAG || frame.len() > NOISE_MAX {
        return None;
    }
    let mut out = vec![0u8; frame.len()];
    let mut state = state.lock().ok()?;
    let length = state.read_message(frame, &mut out).ok()?;
    out.truncate(length);
    Some(out)
}

/// Splits one application message into sealed frames of at most 64 KiB.
fn frames(state: &Shared, kind: u8, body: &[u8]) -> Option<Vec<Vec<u8>>> {
    let mut message = Vec::with_capacity(body.len() + 1);
    message.push(kind);
    message.extend_from_slice(body);
    let count = message.len().div_ceil(CHUNK);
    let mut result = Vec::with_capacity(count);
    for (index, chunk) in message.chunks(CHUNK).enumerate() {
        let mut plain = Vec::with_capacity(chunk.len() + 1);
        plain.push(if index + 1 < count { MORE } else { 0 });
        plain.extend_from_slice(chunk);
        result.push(seal(state, &plain)?);
    }
    Some(result)
}

impl Channel {
    fn start(carrier: Carrier, transport: TransportState, fingerprint: String) -> Self {
        let state: Shared = Arc::new(Mutex::new(transport));
        let (incoming_tx, incoming) = mpsc::channel(QUEUE);
        let (outgoing, outgoing_rx) = mpsc::channel(QUEUE);
        let (pong_tx, pong_rx) = mpsc::channel(4);
        let (close, closed) = watch::channel(None);
        let Carrier { tx, rx } = carrier;
        tokio::spawn(read_loop(
            rx,
            state.clone(),
            incoming_tx,
            pong_tx,
            close.clone(),
        ));
        tokio::spawn(write_loop(tx, state, outgoing_rx, pong_rx, close));
        Self {
            incoming,
            outgoing,
            fingerprint,
            closed,
        }
    }
}

fn finish(close: &watch::Sender<Option<String>>, reason: &str) {
    close.send_if_modified(|current| {
        if current.is_none() {
            *current = Some(reason.into());
            true
        } else {
            false
        }
    });
}

async fn read_loop(
    mut rx: mpsc::Receiver<Vec<u8>>,
    state: Shared,
    incoming: mpsc::Sender<Message>,
    pong: mpsc::Sender<()>,
    close: watch::Sender<Option<String>>,
) {
    let mut closed = close.subscribe();
    let mut buffer = Vec::new();
    let reason = loop {
        let frame = tokio::select! {
            _ = closed.changed() => return,
            frame = timeout(IDLE_TIMEOUT, rx.recv()) => frame,
        };
        let frame = match frame {
            Err(_) => break "idle",
            Ok(None) => break "closed",
            Ok(Some(frame)) => frame,
        };
        if frame.len() > MAX_WIRE_FRAME {
            break "oversized frame";
        }
        let Some(plain) = open(&state, &frame) else {
            break "frame failed authentication";
        };
        let Some((&flags, chunk)) = plain.split_first() else {
            break "empty frame";
        };
        if buffer.len() + chunk.len() > MAX_MESSAGE {
            break "message too large";
        }
        buffer.extend_from_slice(chunk);
        if flags & MORE != 0 {
            continue;
        }
        let message = std::mem::take(&mut buffer);
        let Some((&kind, body)) = message.split_first() else {
            break "empty message";
        };
        let delivered = match kind {
            KIND_PING => {
                let _ = pong.try_send(());
                true
            }
            KIND_PONG => true,
            KIND_CLOSE => break "closed by peer",
            KIND_CONTROL => match serde_json::from_slice(body) {
                Ok(value) => incoming.send(Message::Control(value)).await.is_ok(),
                Err(_) => break "malformed control message",
            },
            KIND_RPC => match String::from_utf8(body.to_vec()) {
                Ok(text) => incoming.send(Message::Rpc(text)).await.is_ok(),
                Err(_) => break "malformed message",
            },
            _ => break "unknown message kind",
        };
        if !delivered {
            break "closed";
        }
    };
    finish(&close, reason);
}

async fn write_loop(
    tx: mpsc::Sender<Vec<u8>>,
    state: Shared,
    mut outgoing: mpsc::Receiver<Message>,
    mut pong: mpsc::Receiver<()>,
    close: watch::Sender<Option<String>>,
) {
    let mut closed = close.subscribe();
    let mut ping = tokio::time::interval_at(Instant::now() + PING_INTERVAL, PING_INTERVAL);
    let send = |kind: u8, body: Vec<u8>| {
        let state = state.clone();
        let tx = tx.clone();
        async move {
            let Some(frames) = frames(&state, kind, &body) else {
                return false;
            };
            for frame in frames {
                if tx.send(frame).await.is_err() {
                    return false;
                }
            }
            true
        }
    };
    loop {
        let ok = tokio::select! {
            _ = closed.changed() => {
                let _ = send(KIND_CLOSE, b"closed".to_vec()).await;
                return;
            }
            Some(()) = pong.recv() => send(KIND_PONG, Vec::new()).await,
            _ = ping.tick() => send(KIND_PING, Vec::new()).await,
            message = outgoing.recv() => match message {
                None => {
                    let _ = send(KIND_CLOSE, b"left".to_vec()).await;
                    finish(&close, "left");
                    return;
                }
                Some(Message::Control(value)) => {
                    send(KIND_CONTROL, serde_json::to_vec(&value).unwrap_or_default()).await
                }
                Some(Message::Rpc(text)) => send(KIND_RPC, text.into_bytes()).await,
            },
        };
        if !ok {
            finish(&close, "closed");
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    async fn connected() -> (Channel, Channel) {
        let (guest, host) = Carrier::pair();
        let psk = [3u8; PSK_LEN];
        let ticket = [1u8; TICKET_LEN];
        let host = tokio::spawn(respond(host, move |seen| {
            (seen == &ticket).then(|| Zeroizing::new(psk))
        }));
        let guest = initiate(guest, ticket, &psk).await.unwrap();
        let (host, _) = host.await.unwrap().unwrap();
        (guest, host)
    }

    #[tokio::test]
    async fn handshake_agrees_on_a_fingerprint_and_carries_messages() {
        let (mut guest, mut host) = connected().await;
        assert_eq!(guest.fingerprint, host.fingerprint);
        assert_eq!(guest.fingerprint.len(), 19);
        guest
            .outgoing
            .send(Message::Control(json!({"type":"hello"})))
            .await
            .unwrap();
        assert_eq!(
            host.incoming.recv().await.unwrap(),
            Message::Control(json!({"type":"hello"}))
        );
        host.outgoing.send(Message::Rpc("{}".into())).await.unwrap();
        assert_eq!(
            guest.incoming.recv().await.unwrap(),
            Message::Rpc("{}".into())
        );
    }

    #[tokio::test]
    async fn wrong_key_fails_the_handshake() {
        let (guest, host) = Carrier::pair();
        let host = tokio::spawn(respond(host, |_| Some(Zeroizing::new([1u8; PSK_LEN]))));
        let guest = initiate(guest, [0; TICKET_LEN], &[2u8; PSK_LEN]).await;
        assert!(host.await.unwrap().is_err());
        assert!(guest.is_err());
    }

    #[tokio::test]
    async fn large_messages_are_chunked_under_the_frame_limit() {
        let (guest, mut host) = connected().await;
        let text = "x".repeat(3 * 1024 * 1024 + 17);
        guest
            .outgoing
            .send(Message::Rpc(text.clone()))
            .await
            .unwrap();
        assert_eq!(host.incoming.recv().await.unwrap(), Message::Rpc(text));
    }

    /// A carrier that lets the test see and alter every frame the guest sends.
    async fn intercepted(
        alter: impl Fn(usize, Vec<u8>) -> Vec<Vec<u8>> + Send + 'static,
    ) -> (Channel, Channel) {
        let (guest_side, mut middle_guest) = Carrier::pair();
        let (mut middle_host, host_side) = Carrier::pair();
        tokio::spawn(async move {
            let mut index = 0;
            loop {
                tokio::select! {
                    Some(frame) = middle_guest.rx.recv() => {
                        for frame in alter(index, frame) {
                            if middle_host.tx.send(frame).await.is_err() { return; }
                        }
                        index += 1;
                    }
                    Some(frame) = middle_host.rx.recv() => {
                        if middle_guest.tx.send(frame).await.is_err() { return; }
                    }
                    else => return,
                }
            }
        });
        let psk = [5u8; PSK_LEN];
        let host = tokio::spawn(respond(host_side, move |_| Some(Zeroizing::new(psk))));
        let guest = initiate(guest_side, [0; TICKET_LEN], &psk).await.unwrap();
        (guest, host.await.unwrap().unwrap().0)
    }

    async fn rejected(alter: impl Fn(usize, Vec<u8>) -> Vec<Vec<u8>> + Send + 'static) {
        let (guest, mut host) = intercepted(alter).await;
        guest
            .outgoing
            .send(Message::Rpc("first".into()))
            .await
            .unwrap();
        guest
            .outgoing
            .send(Message::Rpc("second".into()))
            .await
            .unwrap();
        let mut received = Vec::new();
        while let Ok(Some(message)) = timeout(Duration::from_secs(2), host.incoming.recv()).await {
            received.push(message);
        }
        assert!(
            !received.contains(&Message::Rpc("second".into())),
            "{received:?}"
        );
        assert_eq!(
            host.closed.borrow().as_deref(),
            Some("frame failed authentication")
        );
    }

    #[tokio::test]
    async fn tampered_truncated_and_replayed_frames_close_the_channel() {
        // Frame 0 is the handshake; 1 is "first"; 2 is "second".
        rejected(|index, mut frame| {
            if index == 2 {
                let middle = frame.len() / 2;
                frame[middle] ^= 0x40;
            }
            vec![frame]
        })
        .await;
        rejected(|index, mut frame| {
            if index == 2 {
                frame.truncate(frame.len() - 3);
            }
            vec![frame]
        })
        .await;
        rejected(|index, frame| {
            if index == 1 {
                vec![frame.clone(), frame]
            } else if index == 2 {
                vec![]
            } else {
                vec![frame]
            }
        })
        .await;
    }

    #[tokio::test(start_paused = true)]
    async fn a_silent_peer_times_out_the_handshake_and_an_idle_channel() {
        let (guest_side, mut silent) = Carrier::pair();
        let holder = tokio::spawn(async move {
            let _first = silent.rx.recv().await;
            std::future::pending::<()>().await;
            drop(silent);
        });
        assert!(
            initiate(guest_side, [0; TICKET_LEN], &[4u8; PSK_LEN])
                .await
                .is_err()
        );
        holder.abort();

        // After the handshake the host's frames stop arriving (no pings, no close).
        let (guest_side, mut middle_guest) = Carrier::pair();
        let (mut middle_host, host_side) = Carrier::pair();
        tokio::spawn(async move {
            let mut forwarded = false;
            loop {
                tokio::select! {
                    Some(frame) = middle_guest.rx.recv() => {
                        let _ = middle_host.tx.send(frame).await;
                    }
                    Some(frame) = middle_host.rx.recv() => {
                        if !forwarded {
                            forwarded = true;
                            let _ = middle_guest.tx.send(frame).await;
                        }
                    }
                    else => std::future::pending::<()>().await,
                }
            }
        });
        let psk = [6u8; PSK_LEN];
        let host = tokio::spawn(respond(host_side, move |_| Some(Zeroizing::new(psk))));
        let mut guest = initiate(guest_side, [0; TICKET_LEN], &psk).await.unwrap();
        let _host = host.await.unwrap().unwrap();
        let started = Instant::now();
        assert!(guest.incoming.recv().await.is_none());
        assert!(started.elapsed() >= IDLE_TIMEOUT);
        assert_eq!(guest.closed.borrow().as_deref(), Some("idle"));
    }
}
