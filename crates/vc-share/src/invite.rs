//! Invite codes: `vcs1:<base64url payload>:<check>`.
//!
//! The payload carries the pre-shared key, so an invite is a bearer secret until a
//! join is accepted. It is only ever held in [`vc_protocol::Secret`] or in zeroized
//! buffers, and never logged.

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use vc_protocol::Secret;
use zeroize::{Zeroize, Zeroizing};

use crate::{Error, Result};

pub const PREFIX: &str = "vcs1";
pub const VERSION: u32 = 1;
pub const TICKET_LEN: usize = 16;
pub const PSK_LEN: usize = 32;

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Endpoint {
    Direct { host: String, port: u16 },
    Relay { url: String },
}

/// The decoded invite. `Debug` never prints the key.
#[derive(Clone)]
pub struct Invite {
    pub share_id: String,
    pub room_id: String,
    pub ticket: [u8; TICKET_LEN],
    pub endpoints: Vec<Endpoint>,
    pub psk: Zeroizing<[u8; PSK_LEN]>,
    pub host_name: String,
    /// Unix seconds.
    pub expires_at: i64,
}

impl std::fmt::Debug for Invite {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Invite")
            .field("share_id", &self.share_id)
            .field("room_id", &self.room_id)
            .field("endpoints", &self.endpoints)
            .field("host_name", &self.host_name)
            .field("expires_at", &self.expires_at)
            .finish_non_exhaustive()
    }
}

#[derive(Deserialize, Serialize)]
struct Payload {
    v: u32,
    share: String,
    room: String,
    ticket: String,
    endpoints: Vec<Endpoint>,
    psk: String,
    host: String,
    exp: i64,
}

impl Drop for Payload {
    fn drop(&mut self) {
        self.psk.zeroize();
    }
}

fn check(payload: &str) -> String {
    URL_SAFE_NO_PAD.encode(&Sha256::digest(payload.as_bytes())[..6])
}

impl Invite {
    pub fn encode(&self) -> Secret {
        let payload = Payload {
            v: VERSION,
            share: self.share_id.clone(),
            room: self.room_id.clone(),
            ticket: URL_SAFE_NO_PAD.encode(self.ticket),
            endpoints: self.endpoints.clone(),
            psk: URL_SAFE_NO_PAD.encode(*self.psk),
            host: self.host_name.clone(),
            exp: self.expires_at,
        };
        let json = Zeroizing::new(serde_json::to_vec(&payload).unwrap_or_default());
        let body = Zeroizing::new(URL_SAFE_NO_PAD.encode(&*json));
        let check = check(&body);
        Secret::new(format!("{PREFIX}:{}:{check}", *body))
    }

    /// Parses and validates an invite code, including its expiry.
    pub fn decode(code: &Secret, now: i64) -> Result<Self> {
        let invalid = || Error::Invite("This is not a valid Codeshare invite".into());
        let text = code.expose().trim();
        let mut parts = text.split(':');
        let (Some(prefix), Some(body), Some(sum), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return Err(invalid());
        };
        if prefix != PREFIX {
            return Err(Error::Invite(
                "This invite is for a different Codeshare version".into(),
            ));
        }
        if check(body) != sum {
            return Err(Error::Invite(
                "The invite code is incomplete or mistyped".into(),
            ));
        }
        let json = Zeroizing::new(URL_SAFE_NO_PAD.decode(body).map_err(|_| invalid())?);
        let payload: Payload = serde_json::from_slice(&json).map_err(|_| invalid())?;
        if payload.v != VERSION {
            return Err(Error::Invite(
                "This invite is for a different Codeshare version".into(),
            ));
        }
        if payload.exp <= now {
            return Err(Error::Invite("This invite has expired".into()));
        }
        let mut psk = Zeroizing::new([0u8; PSK_LEN]);
        let raw = Zeroizing::new(
            URL_SAFE_NO_PAD
                .decode(&payload.psk)
                .map_err(|_| invalid())?,
        );
        if raw.len() != PSK_LEN {
            return Err(invalid());
        }
        psk.copy_from_slice(&raw);
        let ticket = URL_SAFE_NO_PAD
            .decode(&payload.ticket)
            .ok()
            .and_then(|bytes| <[u8; TICKET_LEN]>::try_from(bytes).ok())
            .ok_or_else(invalid)?;
        if payload.endpoints.is_empty() || payload.endpoints.len() > 4 {
            return Err(invalid());
        }
        Ok(Self {
            share_id: payload.share.clone(),
            room_id: payload.room.clone(),
            ticket,
            endpoints: payload.endpoints.clone(),
            psk,
            host_name: payload.host.chars().take(64).collect(),
            expires_at: payload.exp,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Invite {
        Invite {
            share_id: "share".into(),
            room_id: "room".into(),
            ticket: [7; TICKET_LEN],
            endpoints: vec![
                Endpoint::Direct {
                    host: "127.0.0.1".into(),
                    port: 4000,
                },
                Endpoint::Relay {
                    url: "wss://relay.example/".into(),
                },
            ],
            psk: Zeroizing::new([9; PSK_LEN]),
            host_name: "Ada".into(),
            expires_at: 2_000,
        }
    }

    #[test]
    fn round_trips_and_rejects_tampering_expiry_and_versions() {
        let code = sample().encode();
        assert!(code.expose().starts_with("vcs1:"));
        let decoded = Invite::decode(&code, 1_000).unwrap();
        assert_eq!(decoded.endpoints, sample().endpoints);
        assert_eq!(*decoded.psk, [9; PSK_LEN]);
        assert!(!format!("{decoded:?}").contains("psk"));
        assert!(Invite::decode(&code, 2_000).is_err());
        let mut tampered = code.expose().to_owned();
        tampered.insert(10, 'A');
        assert!(Invite::decode(&Secret::new(tampered), 1_000).is_err());
        let other = code.expose().replacen("vcs1", "vcs2", 1);
        assert!(Invite::decode(&Secret::new(other), 1_000).is_err());
        assert!(Invite::decode(&Secret::new("hello".into()), 1_000).is_err());
    }
}
