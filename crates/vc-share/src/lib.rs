#![forbid(unsafe_code)]
//! Codeshare transport: invites, the Noise channel, direct TCP and relay carriers.
//! See docs/CODESHARE.md. This crate carries opaque RPC text; policy lives in `vc-host`.

pub mod acceptor;
pub mod invite;
pub mod relay;
pub mod secure;
pub mod wire;

pub use acceptor::{Incoming, RateLimit, Ticket, TicketKind, Tickets, accept};
pub use invite::{Endpoint, Invite, PSK_LEN, TICKET_LEN};
pub use secure::{Carrier, Channel, Message};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Invite(String),
    #[error("{0}")]
    Handshake(String),
    #[error("{0}")]
    Closed(String),
    #[error("{0}")]
    Relay(String),
    #[error("Too many failed join attempts. Try again in a minute.")]
    RateLimited,
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

pub type Result<T> = std::result::Result<T, Error>;

/// Current Unix time in seconds.
pub fn unix_now() -> i64 {
    chrono::Utc::now().timestamp()
}

/// A random identifier for rooms, tickets, and resumption.
pub fn random_bytes<const N: usize>() -> [u8; N] {
    rand::random()
}
