//! The RPC loop for one guest connection. The transport hands it decrypted text frames;
//! everything the guest receives passes the guest event filter.

use std::{sync::Arc, time::Duration};

use serde_json::json;
use tokio::{
    sync::{broadcast, mpsc, watch},
    task::JoinSet,
    time::timeout,
};
use vc_protocol::{EventEnvelope, Request, Response};

use super::{GuestIdentity, Principal};
use crate::{ConnectionOrder, Host, MAX_IN_FLIGHT, guest_policy};

const SEND_TIMEOUT: Duration = Duration::from_secs(10);

/// Decrypted RPC text frames in both directions. Both queues are bounded; a full
/// outgoing queue makes this loop wait, which stops reading further requests.
pub struct GuestLink {
    pub incoming: mpsc::Receiver<String>,
    pub outgoing: mpsc::Sender<String>,
}

/// Why a guest connection ended.
#[derive(Debug, PartialEq, Eq)]
pub enum GuestEnd {
    Closed,
    Removed,
    Overflow,
    Malformed,
}

async fn send(outgoing: &mpsc::Sender<String>, value: &impl serde::Serialize) -> bool {
    let Ok(text) = serde_json::to_string(value) else {
        return false;
    };
    matches!(timeout(SEND_TIMEOUT, outgoing.send(text)).await, Ok(Ok(())))
}

pub async fn serve_guest(
    host: Arc<Host>,
    guest: Arc<GuestIdentity>,
    mut link: GuestLink,
    mut removed: watch::Receiver<bool>,
) -> GuestEnd {
    let mut events = host.subscribe();
    let mut search_events = host.subscribe_search();
    let principal = Principal::Guest(guest.clone());
    let order = ConnectionOrder::default();
    let mut requests = JoinSet::new();
    let end = loop {
        if *removed.borrow() {
            break GuestEnd::Removed;
        }
        tokio::select! {
            _ = removed.changed() => break GuestEnd::Removed,
            frame = link.incoming.recv(), if requests.len() < MAX_IN_FLIGHT => {
                let Some(text) = frame else { break GuestEnd::Closed };
                match serde_json::from_str::<Request>(&text) {
                    Ok(request) => {
                        let job = order.dispatch_as(
                            host.clone(),
                            principal.clone(),
                            request.method.clone(),
                            request.params,
                        );
                        let id = request.id;
                        requests.spawn(async move { (id, job.await) });
                    }
                    Err(_) => break GuestEnd::Malformed,
                }
            }
            Some(joined) = requests.join_next(), if !requests.is_empty() => {
                if let Ok((id, outcome)) = joined
                    && !send(&link.outgoing, &Response { id, outcome }).await
                {
                    break GuestEnd::Closed;
                }
            }
            Some(event) = search_events.recv() => {
                if let Some(event) = visible(&host, &guest, &event)
                    && !send(&link.outgoing, &event).await
                {
                    break GuestEnd::Closed;
                }
            }
            event = events.recv() => match event {
                Ok(event) => {
                    if let Some(event) = visible(&host, &guest, &event)
                        && !send(&link.outgoing, &event).await
                    {
                        break GuestEnd::Closed;
                    }
                }
                Err(broadcast::error::RecvError::Lagged(_)) => break GuestEnd::Overflow,
                Err(broadcast::error::RecvError::Closed) => break GuestEnd::Closed,
            },
        }
    };
    requests.abort_all();
    while requests.join_next().await.is_some() {}
    for id in guest.watches() {
        let _ = host.dispatch("fs.unwatch", json!({ "watchId": id })).await;
    }
    for id in guest.searches() {
        let _ = host
            .dispatch("search.cancel", json!({ "searchId": id }))
            .await;
    }
    host.guest_disconnected(&guest);
    end
}

fn visible(host: &Host, guest: &GuestIdentity, event: &EventEnvelope) -> Option<EventEnvelope> {
    let (scope, _) = host.guest_context(guest).ok()?;
    guest_policy::guest_event(&scope, guest, event)
}
