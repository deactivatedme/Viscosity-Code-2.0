//! Owner side of the Codeshare transport: listeners, the relay link, and the join flow.

use std::{
    net::{IpAddr, SocketAddr},
    sync::{Arc, Mutex},
    time::Duration,
};

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde_json::{Value, json};
use tokio::sync::{Semaphore, mpsc, oneshot, watch};
use vc_protocol::*;
use vc_share::{Carrier, Channel, Endpoint, Message, RateLimit, TicketKind, Tickets};
use zeroize::Zeroizing;

use super::{GuestIdentity, GuestLink, SHARE_PARTICIPANTS, serve_guest};
use crate::{Host, Result, emit};

pub(crate) const JOIN_TIMEOUT: Duration = Duration::from_secs(120);
/// Seconds a dropped guest may reconnect without a new invite.
pub(crate) fn resume_window() -> i64 {
    #[cfg(test)]
    {
        let seconds = TEST_RESUME_WINDOW.load(std::sync::atomic::Ordering::Relaxed);
        if seconds > 0 {
            return seconds;
        }
    }
    300
}
#[cfg(test)]
pub(crate) static TEST_RESUME_WINDOW: std::sync::atomic::AtomicI64 =
    std::sync::atomic::AtomicI64::new(0);
const HELLO_TIMEOUT: Duration = Duration::from_secs(30);
pub(crate) const SHARE_JOIN: &str = "share.joinRequested";
pub(crate) const SHARE_STATE: &str = "share.state";

pub(crate) enum Decision {
    Accept(Option<SharePermissions>),
    Reject,
}

pub(crate) struct PendingJoin {
    pub request: ShareJoinRequested,
    pub decide: oneshot::Sender<Decision>,
}

pub(crate) struct Network {
    pub tickets: Arc<Tickets>,
    pub endpoints: Vec<Endpoint>,
    pub room: String,
    pub relay_up: bool,
    pub stop: watch::Sender<bool>,
}

impl Drop for Network {
    fn drop(&mut self) {
        self.stop.send_replace(true);
        self.tickets.remove_where(|_| true);
    }
}

/// Opens the transport chosen in `share.start`.
pub(crate) async fn open(host: &Arc<Host>, params: &ShareStart) -> Result<Network> {
    let tickets = Arc::new(Tickets::default());
    let limit = Arc::new(Mutex::new(RateLimit::default()));
    let (stop, stopped) = watch::channel(false);
    let room = URL_SAFE_NO_PAD.encode(vc_share::random_bytes::<16>());
    let (carriers_tx, carriers) = mpsc::channel::<Carrier>(16);
    let endpoints = match params.mode {
        ShareMode::Direct => {
            let address: IpAddr = params
                .address
                .as_deref()
                .unwrap_or("127.0.0.1")
                .trim()
                .parse()
                .map_err(|_| RpcError::invalid_params("Enter an IP address to listen on"))?;
            if address.is_unspecified() {
                return Err(RpcError::invalid_params(
                    "Choose a specific address; guests need one to connect to",
                ));
            }
            if !address.is_loopback() && params.allow_non_loopback != Some(true) {
                return Err(RpcError::invalid_params(
                    "Listening beyond this computer needs allowNonLoopback",
                ));
            }
            let listener =
                tokio::net::TcpListener::bind(SocketAddr::new(address, params.port.unwrap_or(0)))
                    .await
                    .map_err(|error| RpcError::unavailable(format!("Cannot listen: {error}")))?;
            let port = listener.local_addr()?.port();
            let mut stop = stopped.clone();
            tokio::spawn(async move {
                loop {
                    tokio::select! {
                        _ = stop.changed() => break,
                        accepted = listener.accept() => match accepted {
                            Ok((stream, _)) => {
                                if carriers_tx.send(vc_share::wire::tcp_carrier(stream)).await.is_err() {
                                    break;
                                }
                            }
                            Err(error) => {
                                tracing::warn!(%error, "Codeshare listener stopped");
                                break;
                            }
                        },
                    }
                }
            });
            vec![Endpoint::Direct {
                host: address.to_string(),
                port,
            }]
        }
        ShareMode::Relay => {
            let text = params
                .relay_url
                .as_deref()
                .filter(|url| !url.trim().is_empty())
                .ok_or_else(|| {
                    RpcError::invalid_params("Set a relay URL to share through a relay")
                })?;
            let url = vc_share::wire::relay_url(text).map_err(share_error)?;
            let link = vc_share::relay::host(&url, &room)
                .await
                .map_err(share_error)?;
            tokio::spawn(relay_loop(
                Arc::downgrade(host),
                url.clone(),
                room.clone(),
                link,
                carriers_tx,
                stopped.clone(),
            ));
            vec![Endpoint::Relay {
                url: url.to_string(),
            }]
        }
    };
    tokio::spawn(accept_loop(
        Arc::downgrade(host),
        carriers,
        tickets.clone(),
        limit.clone(),
        stopped,
    ));
    Ok(Network {
        tickets,
        endpoints,
        room,
        relay_up: true,
        stop,
    })
}

pub(crate) fn share_error(error: vc_share::Error) -> RpcError {
    match error {
        vc_share::Error::Invite(message) => RpcError::invalid_params(message),
        vc_share::Error::Handshake(message) => RpcError::permission_denied(message),
        vc_share::Error::RateLimited => RpcError::unavailable(error.to_string()),
        vc_share::Error::Closed(message) | vc_share::Error::Relay(message) => {
            RpcError::unavailable(message)
        }
        vc_share::Error::Io(error) => error.into(),
    }
}

/// Keeps the relay room registered; reconnects while the share runs.
async fn relay_loop(
    host: std::sync::Weak<Host>,
    url: url::Url,
    room: String,
    mut link: vc_share::relay::HostLink,
    carriers: mpsc::Sender<Carrier>,
    mut stop: watch::Receiver<bool>,
) {
    loop {
        loop {
            tokio::select! {
                _ = stop.changed() => return,
                () = relay_lost(link.connected.clone()) => break,
                carrier = link.carriers.recv() => match carrier {
                    Some(carrier) => if carriers.send(carrier).await.is_err() { return },
                    None => break,
                },
            }
        }
        set_relay(&host, false);
        loop {
            tokio::select! {
                _ = stop.changed() => return,
                () = tokio::time::sleep(Duration::from_secs(5)) => {}
            }
            if let Ok(next) = vc_share::relay::host(&url, &room).await {
                link = next;
                set_relay(&host, true);
                break;
            }
        }
    }
}

async fn relay_lost(mut connected: watch::Receiver<bool>) {
    let _ = connected.wait_for(|up| !*up).await;
}

fn set_relay(host: &std::sync::Weak<Host>, up: bool) {
    let Some(host) = host.upgrade() else { return };
    if let Ok(mut state) = host.share_state()
        && let Some(net) = state.as_mut().and_then(|active| active.net.as_mut())
    {
        net.relay_up = up;
    }
    host.emit_share_state();
}

async fn accept_loop(
    host: std::sync::Weak<Host>,
    mut carriers: mpsc::Receiver<Carrier>,
    tickets: Arc<Tickets>,
    limit: Arc<Mutex<RateLimit>>,
    mut stop: watch::Receiver<bool>,
) {
    let handshakes = Arc::new(Semaphore::new(8));
    loop {
        let carrier = tokio::select! {
            _ = stop.changed() => return,
            carrier = carriers.recv() => match carrier { Some(carrier) => carrier, None => return },
        };
        let Ok(permit) = handshakes.clone().try_acquire_owned() else {
            continue;
        };
        let (host, tickets, limit, stop) =
            (host.clone(), tickets.clone(), limit.clone(), stop.clone());
        tokio::spawn(async move {
            let incoming = vc_share::accept(carrier, &tickets, &limit).await;
            drop(permit);
            let Ok(incoming) = incoming else { return };
            let Some(host) = host.upgrade() else { return };
            admit(host, incoming.channel, incoming.kind, tickets, stop).await;
        });
    }
}

async fn control(channel: &mut Channel, wait: Duration) -> Option<Value> {
    match tokio::time::timeout(wait, channel.incoming.recv()).await {
        Ok(Some(Message::Control(value))) => Some(value),
        _ => None,
    }
}

async fn admit(
    host: Arc<Host>,
    mut channel: Channel,
    kind: TicketKind,
    tickets: Arc<Tickets>,
    stop: watch::Receiver<bool>,
) {
    let Some(hello) = control(&mut channel, HELLO_TIMEOUT).await else {
        return;
    };
    let admitted = match kind {
        TicketKind::Invite { .. } => {
            let name = hello["name"]
                .as_str()
                .map(|name| name.trim().chars().take(40).collect::<String>())
                .filter(|name| !name.is_empty() && hello["type"] == "hello");
            let Some(name) = name else { return };
            join_request(&host, &mut channel, name).await
        }
        TicketKind::Resume { guest_id } => {
            if hello["type"] != "resume" {
                return;
            }
            host.resume_guest(&guest_id)
        }
    };
    let (identity, removed) = match admitted {
        Ok(admitted) => admitted,
        Err(error) => {
            let _ = channel
                .outgoing
                .send(Message::Control(
                    json!({ "type": "rejected", "reason": error.message }),
                ))
                .await;
            tokio::time::sleep(Duration::from_millis(200)).await;
            return;
        }
    };
    let accepted = host.accepted_message(&identity, &tickets);
    let Ok(accepted) = accepted else {
        return;
    };
    if channel
        .outgoing
        .send(Message::Control(accepted))
        .await
        .is_err()
    {
        host.guest_disconnected(&identity);
        return;
    }
    bridge(host, channel, identity, removed, tickets, stop).await;
}

async fn join_request(
    host: &Arc<Host>,
    channel: &mut Channel,
    name: String,
) -> Result<(Arc<GuestIdentity>, watch::Receiver<bool>)> {
    let request_id = uuid::Uuid::new_v4().to_string();
    let (decide, decision) = oneshot::channel();
    let request = {
        let mut state = host.share_state()?;
        let active = state
            .as_mut()
            .ok_or_else(|| RpcError::unavailable("The share has ended"))?;
        if active.guests.len() >= 3 {
            return Err(RpcError::conflict("This share is full"));
        }
        let request = ShareJoinRequested {
            share_id: active.scope.share_id.clone(),
            request_id: request_id.clone(),
            name: name.clone(),
            fingerprint: channel.fingerprint.clone(),
            expires_at: (chrono::Utc::now() + JOIN_TIMEOUT).to_rfc3339(),
            status: "pending".into(),
        };
        active.joins.insert(
            request_id.clone(),
            PendingJoin {
                request: request.clone(),
                decide,
            },
        );
        request
    };
    emit(&host.events, SHARE_JOIN, &request);
    host.emit_share_state();
    let _ = channel
        .outgoing
        .send(Message::Control(json!({ "type": "waiting" })))
        .await;
    let outcome = tokio::select! {
        decision = tokio::time::timeout(JOIN_TIMEOUT, decision) => match decision {
            Ok(Ok(decision)) => Some(decision),
            Ok(Err(_)) => Some(Decision::Reject),
            Err(_) => None,
        },
        () = closed(channel) => Some(Decision::Reject),
    };
    let status = match &outcome {
        Some(Decision::Accept(_)) => "accepted",
        Some(Decision::Reject) => "rejected",
        None => "expired",
    };
    if let Ok(mut state) = host.share_state()
        && let Some(active) = state.as_mut()
    {
        active.joins.remove(&request_id);
    }
    emit(
        &host.events,
        SHARE_JOIN,
        ShareJoinRequested {
            status: status.into(),
            ..request
        },
    );
    host.emit_share_state();
    match outcome {
        Some(Decision::Accept(permissions)) => {
            host.admit_guest(name, channel.fingerprint.clone(), permissions)
        }
        Some(Decision::Reject) => Err(RpcError::permission_denied("The host declined the request")),
        None => Err(RpcError::timeout(
            "The host did not answer within two minutes",
        )),
    }
}

async fn closed(channel: &Channel) {
    let mut closed = channel.closed.clone();
    let _ = closed.wait_for(Option::is_some).await;
}

async fn bridge(
    host: Arc<Host>,
    mut channel: Channel,
    identity: Arc<GuestIdentity>,
    removed: watch::Receiver<bool>,
    tickets: Arc<Tickets>,
    mut stop: watch::Receiver<bool>,
) {
    let (to_serve, incoming) = mpsc::channel(64);
    let (outgoing, mut from_serve) = mpsc::channel(64);
    let serve = tokio::spawn(serve_guest(
        host.clone(),
        identity.clone(),
        GuestLink { incoming, outgoing },
        removed,
    ));
    let mut left = false;
    loop {
        tokio::select! {
            _ = stop.changed() => {
                let _ = channel.outgoing.send(Message::Control(json!({ "type": "ended" }))).await;
                break;
            }
            message = channel.incoming.recv() => match message {
                Some(Message::Rpc(text)) => if to_serve.send(text).await.is_err() { break },
                Some(Message::Control(value)) if value["type"] == "leave" => { left = true; break }
                Some(Message::Control(_)) => {}
                None => break,
            },
            text = from_serve.recv() => match text {
                Some(text) => if channel.outgoing.send(Message::Rpc(text)).await.is_err() { break },
                None => {
                    let _ = channel.outgoing.send(Message::Control(json!({ "type": "removed" }))).await;
                    break;
                }
            },
        }
    }
    drop(to_serve);
    let _ = serve.await;
    let kind = TicketKind::Resume {
        guest_id: identity.guest_id.clone(),
    };
    if left {
        tickets.remove_where(|ticket| ticket == &kind);
        host.remove_guest(&identity.guest_id);
    } else {
        tickets.set_expiry(&kind, vc_share::unix_now() + resume_window());
    }
    // Let the close message reach the peer before the channel drops.
    tokio::time::sleep(Duration::from_millis(100)).await;
}

impl Host {
    /// The `accepted` control message, with a fresh resumption ticket.
    fn accepted_message(&self, identity: &GuestIdentity, tickets: &Tickets) -> Result<Value> {
        let state = self.share_state()?;
        let active = state
            .as_ref()
            .ok_or_else(|| RpcError::unavailable("The share has ended"))?;
        let record = active
            .guests
            .get(&identity.guest_id)
            .ok_or_else(|| RpcError::permission_denied("You are no longer in this share"))?;
        let kind = TicketKind::Resume {
            guest_id: identity.guest_id.clone(),
        };
        tickets.remove_where(|ticket| ticket == &kind);
        let ticket = vc_share::random_bytes::<16>();
        let psk = Zeroizing::new(vc_share::random_bytes::<32>());
        let resume = json!({
            "ticket": URL_SAFE_NO_PAD.encode(ticket),
            "psk": URL_SAFE_NO_PAD.encode(*psk),
        });
        tickets.insert(
            ticket,
            vc_share::Ticket {
                psk,
                // Valid while connected; shortened to the resumption window on disconnect.
                expires_at: i64::MAX,
                kind,
            },
        );
        let hello = super::guest_hello(active.display_name.clone())?;
        Ok(json!({
            "type": "accepted",
            "guestId": identity.guest_id,
            "hostName": active.display_name,
            "root": active.scope.root,
            "workspaceId": active.scope.workspace_id,
            "permissions": record.permissions,
            "hello": hello,
            "resume": resume,
        }))
    }

    /// Re-attaches an admitted guest after a dropped connection.
    fn resume_guest(&self, guest_id: &str) -> Result<(Arc<GuestIdentity>, watch::Receiver<bool>)> {
        let mut state = self.share_state()?;
        let active = state
            .as_mut()
            .ok_or_else(|| RpcError::unavailable("The share has ended"))?;
        let record = active
            .guests
            .get_mut(guest_id)
            .ok_or_else(|| RpcError::permission_denied("You are no longer in this share"))?;
        // A previous connection that has not noticed the drop yet is closed now.
        record.close.send_replace(true);
        let (close, closed) = watch::channel(false);
        record.close = close;
        record.connected = true;
        let identity = record.identity.clone();
        let participants = active.participants();
        drop(state);
        emit(&self.events, SHARE_PARTICIPANTS, participants);
        Ok((identity, closed))
    }

    pub(crate) fn remove_guest(&self, guest_id: &str) -> bool {
        let Ok(mut state) = self.share_state() else {
            return false;
        };
        let Some(active) = state.as_mut() else {
            return false;
        };
        let Some(record) = active.guests.remove(guest_id) else {
            return false;
        };
        record.close.send_replace(true);
        if let Some(net) = &active.net {
            let kind = TicketKind::Resume {
                guest_id: guest_id.into(),
            };
            net.tickets.remove_where(|ticket| ticket == &kind);
        }
        let participants = active.participants();
        let share_id = active.scope.share_id.clone();
        drop(state);
        emit(&self.events, SHARE_PARTICIPANTS, participants);
        self.collab_participant_left(&share_id, guest_id);
        true
    }

    pub(crate) fn emit_share_state(&self) {
        let status = self.share_status_value();
        emit(&self.events, SHARE_STATE, status);
    }

    pub(crate) fn share_status_value(&self) -> ShareStatus {
        let Ok(state) = self.share_state() else {
            return ShareStatus { share: None };
        };
        ShareStatus {
            share: state.as_ref().map(|active| active.status()),
        }
    }
}

impl super::Active {
    pub(crate) fn status(&self) -> ShareState {
        let (endpoints, relay_up, invites) = match &self.net {
            Some(net) => (
                net.endpoints
                    .iter()
                    .map(|endpoint| match endpoint {
                        Endpoint::Direct { host, port } => ShareEndpoint {
                            kind: ShareMode::Direct,
                            host: Some(host.clone()),
                            port: Some(*port),
                            url: None,
                        },
                        Endpoint::Relay { url } => ShareEndpoint {
                            kind: ShareMode::Relay,
                            host: None,
                            port: None,
                            url: Some(url.clone()),
                        },
                    })
                    .collect(),
                net.relay_up,
                net.tickets
                    .kinds()
                    .into_iter()
                    .filter_map(|(kind, expires)| match kind {
                        TicketKind::Invite { invite_id } => Some(ShareInviteInfo {
                            invite_id,
                            expires_at: chrono::DateTime::from_timestamp(expires, 0)
                                .map(|time| time.to_rfc3339())
                                .unwrap_or_default(),
                        }),
                        TicketKind::Resume { .. } => None,
                    })
                    .collect(),
            ),
            None => (Vec::new(), true, Vec::new()),
        };
        ShareState {
            share_id: self.scope.share_id.clone(),
            workspace_id: self.scope.workspace_id.clone(),
            root: self.scope.root.to_string_lossy().into_owned(),
            display_name: self.display_name.clone(),
            state: if relay_up { "active" } else { "relay_lost" }.into(),
            detail: (!relay_up).then(|| "The relay connection dropped. Reconnecting…".to_owned()),
            endpoints,
            permissions: self.defaults,
            share_new_sessions: self.share_new_sessions,
            funded_accounts: self.funded.clone(),
            shared_sessions: self.scope.sessions.iter().cloned().collect(),
            shared_terminals: self.scope.terminals.iter().cloned().collect(),
            hidden_from_guests: self.scope.hidden.patterns().to_vec(),
            pending_invites: invites,
            join_requests: self
                .joins
                .values()
                .map(|join| join.request.clone())
                .collect(),
            started_at: self.started_at.clone(),
        }
    }
}

/// Builds and registers a one-time invite.
pub(crate) fn create_invite(
    net: &Network,
    share_id: &str,
    host_name: &str,
    minutes: u32,
) -> ShareInvite {
    let invite_id = uuid::Uuid::new_v4().to_string();
    let ticket = vc_share::random_bytes::<16>();
    let psk = Zeroizing::new(vc_share::random_bytes::<32>());
    let expires_at = vc_share::unix_now() + i64::from(minutes) * 60;
    let invite = vc_share::Invite {
        share_id: share_id.into(),
        room_id: net.room.clone(),
        ticket,
        endpoints: net.endpoints.clone(),
        psk: psk.clone(),
        host_name: host_name.into(),
        expires_at,
    };
    net.tickets.insert(
        ticket,
        vc_share::Ticket {
            psk,
            expires_at,
            kind: TicketKind::Invite {
                invite_id: invite_id.clone(),
            },
        },
    );
    ShareInvite {
        invite_id,
        code: invite.encode(),
        expires_at: chrono::DateTime::from_timestamp(expires_at, 0)
            .map(|time| time.to_rfc3339())
            .unwrap_or_default(),
    }
}
