//! Host-side admission: tickets (invites and resumption), handshake, rate limiting.

use std::{
    collections::{HashMap, VecDeque},
    sync::Mutex,
    time::{Duration, Instant},
};

use zeroize::Zeroizing;

use crate::{
    Error, PSK_LEN, Result, TICKET_LEN,
    secure::{self, Carrier, Channel},
    unix_now,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TicketKind {
    /// One-time invite; consumed by the first successful handshake.
    Invite { invite_id: String },
    /// Reconnection for an admitted guest; consumed and reissued on use.
    Resume { guest_id: String },
}

pub struct Ticket {
    pub psk: Zeroizing<[u8; PSK_LEN]>,
    /// Unix seconds.
    pub expires_at: i64,
    pub kind: TicketKind,
}

/// Secrets that open a handshake. They live only in this process's memory.
#[derive(Default)]
pub struct Tickets(Mutex<HashMap<[u8; TICKET_LEN], Ticket>>);

impl Tickets {
    fn map(&self) -> std::sync::MutexGuard<'_, HashMap<[u8; TICKET_LEN], Ticket>> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
    pub fn insert(&self, id: [u8; TICKET_LEN], ticket: Ticket) {
        self.map().insert(id, ticket);
    }
    pub fn remove_where(&self, mut matches: impl FnMut(&TicketKind) -> bool) {
        self.map().retain(|_, ticket| !matches(&ticket.kind));
    }
    pub fn set_expiry(&self, kind: &TicketKind, expires_at: i64) {
        for ticket in self.map().values_mut() {
            if &ticket.kind == kind {
                ticket.expires_at = expires_at;
            }
        }
    }
    pub fn kinds(&self) -> Vec<(TicketKind, i64)> {
        let now = unix_now();
        self.map()
            .values()
            .filter(|ticket| ticket.expires_at > now)
            .map(|ticket| (ticket.kind.clone(), ticket.expires_at))
            .collect()
    }
    fn key(&self, id: &[u8; TICKET_LEN]) -> Option<Zeroizing<[u8; PSK_LEN]>> {
        let now = unix_now();
        let mut map = self.map();
        map.retain(|_, ticket| ticket.expires_at > now);
        map.get(id).map(|ticket| ticket.psk.clone())
    }
    fn consume(&self, id: &[u8; TICKET_LEN]) -> Option<TicketKind> {
        let now = unix_now();
        self.map()
            .remove(id)
            .filter(|ticket| ticket.expires_at > now)
            .map(|ticket| ticket.kind)
    }
}

/// Failed handshakes per room: five within a minute pause admission for a minute.
pub struct RateLimit {
    failures: VecDeque<Instant>,
    window: Duration,
    limit: usize,
}

impl Default for RateLimit {
    fn default() -> Self {
        Self {
            failures: VecDeque::new(),
            window: Duration::from_secs(60),
            limit: 5,
        }
    }
}

impl RateLimit {
    fn prune(&mut self) {
        while self
            .failures
            .front()
            .is_some_and(|at| at.elapsed() > self.window)
        {
            self.failures.pop_front();
        }
    }
    pub fn blocked(&mut self) -> bool {
        self.prune();
        self.failures.len() >= self.limit
    }
    pub fn failed(&mut self) {
        self.prune();
        self.failures.push_back(Instant::now());
    }
}

pub struct Incoming {
    pub channel: Channel,
    pub kind: TicketKind,
}

/// Runs the responder handshake on a new carrier.
pub async fn accept(
    carrier: Carrier,
    tickets: &Tickets,
    limit: &Mutex<RateLimit>,
) -> Result<Incoming> {
    let lock = || {
        limit
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    };
    if lock().blocked() {
        return Err(Error::RateLimited);
    }
    match secure::respond(carrier, |ticket| tickets.key(ticket)).await {
        Ok((channel, ticket)) => match tickets.consume(&ticket) {
            Some(kind) => Ok(Incoming { channel, kind }),
            None => {
                lock().failed();
                Err(Error::Handshake("The invite was already used".into()))
            }
        },
        Err(error) => {
            if matches!(error, Error::Handshake(_)) {
                lock().failed();
            }
            Err(error)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Invite;

    fn ticket(tickets: &Tickets, expires_at: i64) -> ([u8; TICKET_LEN], [u8; PSK_LEN]) {
        let id = crate::random_bytes();
        let psk = crate::random_bytes();
        tickets.insert(
            id,
            Ticket {
                psk: Zeroizing::new(psk),
                expires_at,
                kind: TicketKind::Invite {
                    invite_id: "i".into(),
                },
            },
        );
        (id, psk)
    }

    async fn attempt(
        tickets: &Tickets,
        limit: &Mutex<RateLimit>,
        id: [u8; TICKET_LEN],
        psk: [u8; PSK_LEN],
    ) -> (bool, bool) {
        let (guest, host) = Carrier::pair();
        let (host, guest) = tokio::join!(
            accept(host, tickets, limit),
            secure::initiate(guest, id, &psk)
        );
        (host.is_ok(), guest.is_ok())
    }

    #[tokio::test]
    async fn invites_admit_once_and_not_after_expiry_revocation_or_with_a_wrong_key() {
        let tickets = Tickets::default();
        let limit = Mutex::new(RateLimit::default());
        let (id, psk) = ticket(&tickets, unix_now() + 1800);
        assert_eq!(attempt(&tickets, &limit, id, psk).await, (true, true));
        // Reused.
        assert!(!attempt(&tickets, &limit, id, psk).await.0);
        // Wrong key: the invite stays usable for its real holder.
        let (id, psk) = ticket(&tickets, unix_now() + 1800);
        assert!(!attempt(&tickets, &limit, id, [0; PSK_LEN]).await.0);
        assert!(attempt(&tickets, &limit, id, psk).await.0);
        // Expired.
        let (id, psk) = ticket(&tickets, unix_now() - 1);
        assert!(!attempt(&tickets, &limit, id, psk).await.0);
        // Revoked.
        let (id, psk) = ticket(&tickets, unix_now() + 1800);
        tickets.remove_where(|_| true);
        assert!(!attempt(&tickets, &limit, id, psk).await.0);
    }

    #[tokio::test]
    async fn repeated_failures_pause_admission() {
        let tickets = Tickets::default();
        let limit = Mutex::new(RateLimit::default());
        let (id, psk) = ticket(&tickets, unix_now() + 1800);
        for _ in 0..5 {
            assert!(!attempt(&tickets, &limit, id, [1; PSK_LEN]).await.0);
        }
        let (guest, host) = Carrier::pair();
        drop(guest);
        assert!(matches!(
            accept(host, &tickets, &limit).await,
            Err(Error::RateLimited)
        ));
        let _ = (psk, Invite::decode);
    }
}
