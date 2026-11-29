//! Codeshare host state: the active share, its guests, and guest-scoped dispatch.
//! Transport lives in `vc-share`; policy evaluation in `guest_policy`.

mod guest_side;
pub(crate) mod network;
mod owner;
pub(crate) use guest_side::GuestSide;
mod serve;
pub use serve::{GuestEnd, GuestLink, serve_guest};

use std::{
    collections::{BTreeMap, HashSet},
    path::PathBuf,
    sync::{Arc, Mutex},
};

use serde_json::{Value, json};
use tokio::sync::watch;
use vc_protocol::*;

use crate::{Host, Result, emit, guest_policy, lock};

const AUDIT_LIMIT: usize = 5000;
pub(crate) const SHARE_AUDIT: &str = "share.audit";
pub(crate) const SHARE_PARTICIPANTS: &str = "share.participantsChanged";
pub(crate) const SHARE_GUEST_SCOPE: &str = "share.guestScope";

/// Who sent a request. The desktop shell and daemon clients are the owner.
#[derive(Clone)]
pub enum Principal {
    Owner,
    Guest(Arc<GuestIdentity>),
}

/// A guest admitted by the owner. Permissions are read from the share on every
/// request so that changes apply immediately.
pub struct GuestIdentity {
    pub guest_id: String,
    pub name: String,
    pub share_id: String,
    owned: Mutex<Owned>,
}

#[derive(Default)]
struct Owned {
    watches: HashSet<u64>,
    searches: HashSet<String>,
}

impl GuestIdentity {
    pub(crate) fn new(guest_id: String, name: String, share_id: String) -> Self {
        Self {
            guest_id,
            name,
            share_id,
            owned: Mutex::default(),
        }
    }
    fn owned(&self) -> std::sync::MutexGuard<'_, Owned> {
        self.owned
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
    pub(crate) fn owns_watch(&self, id: u64) -> bool {
        self.owned().watches.contains(&id)
    }
    pub(crate) fn owns_search(&self, id: &str) -> bool {
        self.owned().searches.contains(id)
    }
    pub(crate) fn watches(&self) -> Vec<u64> {
        self.owned().watches.iter().copied().collect()
    }
    pub(crate) fn searches(&self) -> Vec<String> {
        self.owned().searches.iter().cloned().collect()
    }
}

/// An immutable view of what a share exposes; replaced whenever it changes.
#[derive(Clone, Debug)]
pub struct Scope {
    pub share_id: String,
    pub workspace_id: String,
    pub root: PathBuf,
    pub sessions: HashSet<String>,
    pub terminals: HashSet<String>,
}

pub(crate) struct GuestRecord {
    pub name: String,
    pub permissions: SharePermissions,
    pub colour: u8,
    pub fingerprint: String,
    pub joined_at: String,
    pub connected: bool,
    pub open_file: Option<String>,
    pub close: watch::Sender<bool>,
    pub identity: Arc<GuestIdentity>,
}

pub(crate) struct Active {
    pub scope: Arc<Scope>,
    pub display_name: String,
    pub defaults: SharePermissions,
    pub share_new_sessions: bool,
    pub guests: BTreeMap<String, GuestRecord>,
    pub audit: Vec<ShareAuditEntry>,
    pub started_at: String,
    pub owner_file: Option<String>,
    pub net: Option<network::Network>,
    pub joins: BTreeMap<String, network::PendingJoin>,
    pub funded: Vec<FundedAccountState>,
}

impl Active {
    pub(crate) fn new(
        workspace_id: String,
        root: PathBuf,
        display_name: String,
        defaults: SharePermissions,
    ) -> Self {
        Self {
            scope: Arc::new(Scope {
                share_id: uuid::Uuid::new_v4().to_string(),
                workspace_id,
                root,
                sessions: HashSet::new(),
                terminals: HashSet::new(),
            }),
            display_name,
            defaults,
            share_new_sessions: false,
            guests: BTreeMap::new(),
            audit: Vec::new(),
            started_at: now(),
            owner_file: None,
            net: None,
            joins: BTreeMap::new(),
            funded: Vec::new(),
        }
    }

    fn update_scope(&mut self, change: impl FnOnce(&mut Scope)) {
        let mut scope = (*self.scope).clone();
        change(&mut scope);
        self.scope = Arc::new(scope);
    }

    pub(crate) fn participants(&self) -> ShareParticipants {
        let mut participants = vec![ShareParticipant {
            id: "owner".into(),
            role: "owner".into(),
            name: self.display_name.clone(),
            colour: 1,
            permissions: None,
            fingerprint: None,
            open_file: self.owner_file.clone(),
            connected: true,
            joined_at: Some(self.started_at.clone()),
        }];
        participants.extend(self.guests.iter().map(|(id, guest)| ShareParticipant {
            id: id.clone(),
            role: "guest".into(),
            name: guest.name.clone(),
            colour: guest.colour,
            permissions: Some(guest.permissions),
            fingerprint: Some(guest.fingerprint.clone()),
            open_file: guest.open_file.clone(),
            connected: guest.connected,
            joined_at: Some(guest.joined_at.clone()),
        }));
        ShareParticipants {
            share_id: self.scope.share_id.clone(),
            participants,
        }
    }

    fn free_colour(&self) -> u8 {
        (2..=4)
            .find(|colour| !self.guests.values().any(|guest| guest.colour == *colour))
            .unwrap_or(2)
    }
}

#[derive(Default)]
pub(crate) struct Shares {
    pub active: Mutex<Option<Active>>,
    /// This host's own membership in someone else's share.
    pub guest: Mutex<Option<GuestSide>>,
}

pub(crate) fn now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

impl Host {
    pub(crate) fn share_state(&self) -> Result<std::sync::MutexGuard<'_, Option<Active>>> {
        lock(&self.share.active)
    }

    /// Scope and live permissions for a guest, or `permission_denied` once it was removed.
    pub(crate) fn guest_context(
        &self,
        guest: &GuestIdentity,
    ) -> Result<(Arc<Scope>, SharePermissions)> {
        let state = self.share_state()?;
        let active = state
            .as_ref()
            .filter(|active| active.scope.share_id == guest.share_id)
            .ok_or_else(|| RpcError::permission_denied("This share has ended"))?;
        let record = active
            .guests
            .get(&guest.guest_id)
            .ok_or_else(|| RpcError::permission_denied("You are no longer in this share"))?;
        Ok((active.scope.clone(), record.permissions))
    }

    /// Starts sharing a registered workspace (no transport). Used by `share.start`.
    pub(crate) fn begin_share(
        &self,
        workspace_id: &str,
        display_name: String,
        defaults: SharePermissions,
    ) -> Result<Arc<Scope>> {
        let root = self.workspace_root(workspace_id)?;
        let mut state = self.share_state()?;
        if state.is_some() {
            return Err(RpcError::conflict("A share is already running"));
        }
        let active = Active::new(workspace_id.into(), root, display_name, defaults);
        let scope = active.scope.clone();
        *state = Some(active);
        Ok(scope)
    }

    /// Creates a guest principal after the owner accepted a join.
    pub(crate) fn admit_guest(
        &self,
        name: String,
        fingerprint: String,
        permissions: Option<SharePermissions>,
    ) -> Result<(Arc<GuestIdentity>, watch::Receiver<bool>)> {
        let mut state = self.share_state()?;
        let active = state
            .as_mut()
            .ok_or_else(|| RpcError::not_found("No share is running"))?;
        if active.guests.len() >= 3 {
            return Err(RpcError::conflict("A share admits at most three guests"));
        }
        let guest_id = uuid::Uuid::new_v4().to_string();
        let (close, closed) = watch::channel(false);
        let colour = active.free_colour();
        let identity = Arc::new(GuestIdentity::new(
            guest_id.clone(),
            name.clone(),
            active.scope.share_id.clone(),
        ));
        active.guests.insert(
            guest_id,
            GuestRecord {
                name,
                permissions: permissions.unwrap_or(active.defaults),
                colour,
                fingerprint,
                joined_at: now(),
                connected: true,
                open_file: None,
                close,
                identity: identity.clone(),
            },
        );
        let participants = active.participants();
        drop(state);
        emit(&self.events, SHARE_PARTICIPANTS, participants);
        Ok((identity, closed))
    }

    pub(crate) fn mark_shared(
        &self,
        session: Option<&str>,
        terminal: Option<&str>,
        shared: bool,
    ) -> Result<()> {
        let mut state = self.share_state()?;
        let active = state
            .as_mut()
            .ok_or_else(|| RpcError::not_found("No share is running"))?;
        active.update_scope(|scope| {
            if let Some(id) = session {
                if shared {
                    scope.sessions.insert(id.into());
                } else {
                    scope.sessions.remove(id);
                }
            }
            if let Some(id) = terminal {
                if shared {
                    scope.terminals.insert(id.into());
                } else {
                    scope.terminals.remove(id);
                }
            }
        });
        let scope = active.scope.clone();
        let guests = active
            .guests
            .iter()
            .map(|(id, guest)| (id.clone(), guest.permissions))
            .collect::<Vec<_>>();
        drop(state);
        for (guest_id, permissions) in guests {
            self.emit_guest_scope(&scope, &guest_id, permissions);
        }
        Ok(())
    }

    pub(crate) fn emit_guest_scope(
        &self,
        scope: &Scope,
        guest_id: &str,
        permissions: SharePermissions,
    ) {
        emit(
            &self.events,
            SHARE_GUEST_SCOPE,
            ShareGuestScope {
                share_id: scope.share_id.clone(),
                guest_id: guest_id.into(),
                permissions,
                shared_sessions: scope.sessions.iter().cloned().collect(),
                shared_terminals: scope.terminals.iter().cloned().collect(),
            },
        );
    }

    pub(crate) fn audit(
        &self,
        guest: &GuestIdentity,
        method: &str,
        params: &Value,
        outcome: &Result<Value>,
    ) {
        let entry = ShareAuditEntry {
            at: now(),
            guest_id: guest.guest_id.clone(),
            guest_name: guest.name.clone(),
            method: method.into(),
            target: audit_target(params),
            outcome: match outcome {
                Ok(_) => "ok".into(),
                Err(error) if error.code == ErrorCode::PermissionDenied => "denied".into(),
                Err(_) => "failed".into(),
            },
            detail: outcome.as_ref().err().map(|error| error.message.clone()),
        };
        let Ok(mut state) = self.share_state() else {
            return;
        };
        let Some(active) = state
            .as_mut()
            .filter(|active| active.scope.share_id == guest.share_id)
        else {
            return;
        };
        if active.audit.len() >= AUDIT_LIMIT {
            active.audit.remove(0);
        }
        active.audit.push(entry.clone());
        let share_id = active.scope.share_id.clone();
        drop(state);
        emit(
            &self.events,
            SHARE_AUDIT,
            ShareAuditAppended { share_id, entry },
        );
    }

    pub(crate) fn guest_disconnected(&self, guest: &GuestIdentity) {
        let Ok(mut state) = self.share_state() else {
            return;
        };
        let Some(active) = state
            .as_mut()
            .filter(|active| active.scope.share_id == guest.share_id)
        else {
            return;
        };
        if let Some(record) = active.guests.get_mut(&guest.guest_id) {
            record.connected = false;
            record.open_file = None;
        }
        let participants = active.participants();
        drop(state);
        emit(&self.events, SHARE_PARTICIPANTS, participants);
    }

    /// Guest-visible `host.hello`: no data directory, launch path, version, or host name.
    pub(crate) fn guest_hello(&self, scope: &Scope) -> Result<Value> {
        let name = self
            .share_state()?
            .as_ref()
            .filter(|active| active.scope.share_id == scope.share_id)
            .map(|active| active.display_name.clone())
            .unwrap_or_default();
        guest_hello(name)
    }
}

/// `host.hello` as a guest sees it.
pub(crate) fn guest_hello(name: String) -> Result<Value> {
    crate::encode(HelloResult {
        launch_path: None,
        data_dir: None,
        protocol_version: PROTOCOL_VERSION,
        host_version: None,
        os: std::env::consts::OS.into(),
        arch: std::env::consts::ARCH.into(),
        hostname: name,
        capabilities: guest_capabilities(),
    })
}

impl Host {
    /// Runs a request for a guest: policy first, then the handler, then result scoping.
    pub(crate) async fn dispatch_guest(
        &self,
        guest: &Arc<GuestIdentity>,
        method: &str,
        params: Value,
        handler: crate::Handler,
    ) -> Result<Value> {
        let (scope, permissions) = self.guest_context(guest)?;
        let check = {
            let scope = scope.clone();
            let guest = guest.clone();
            let method = method.to_owned();
            let params = params.clone();
            tokio::task::spawn_blocking(move || {
                guest_policy::authorize(&scope, &guest, permissions, &method, &params)
                    .map(|rule| rule.access)
            })
            .await
            .map_err(|error| RpcError::internal(error.to_string()))?
        };
        let audited = !matches!(check, Ok(guest_policy::Access::Allowed));
        let outcome = match check {
            Err(error) => Err(error),
            Ok(_) => {
                self.run_guest(guest, &scope, method, &params, handler)
                    .await
            }
        };
        if audited {
            self.audit(guest, method, &params, &outcome);
        }
        outcome
    }

    async fn run_guest(
        &self,
        guest: &Arc<GuestIdentity>,
        scope: &Scope,
        method: &str,
        params: &Value,
        handler: crate::Handler,
    ) -> Result<Value> {
        match method {
            "host.hello" => return self.guest_hello(scope),
            "agents.send" => self.guest_send_check(scope, params)?,
            "share.participants" => return self.guest_participants(guest),
            "share.chatSend" | "share.openFile" => {
                let host = self.clone();
                let guest = guest.clone();
                let method = method.to_owned();
                let params = params.clone();
                return tokio::task::spawn_blocking(move || {
                    if method == "share.chatSend" {
                        host.chat(Some(&guest), parse(params)?)
                    } else {
                        host.open_file(Some(&guest), parse(params)?)
                    }
                    .and_then(crate::encode)
                })
                .await
                .map_err(|error| RpcError::internal(error.to_string()))?;
            }
            _ => {}
        }
        let mut result = handler(self, params.clone()).await?;
        match method {
            "fs.watch" => {
                if let Some(id) = result["watchId"].as_u64() {
                    guest.owned().watches.insert(id);
                }
            }
            "fs.unwatch" => {
                if let Some(id) = params["watchId"].as_u64() {
                    guest.owned().watches.remove(&id);
                }
            }
            "search.start" => {
                if let Some(id) = result["searchId"].as_str() {
                    guest.owned().searches.insert(id.into());
                }
            }
            "pty.list" => {
                if let Some(sessions) = result["sessions"].as_array_mut() {
                    sessions.retain(|item| {
                        item["ptyId"]
                            .as_str()
                            .is_some_and(|id| scope.terminals.contains(id))
                    });
                }
            }
            "agents.listSessions" => {
                if let Some(sessions) = result.as_array_mut() {
                    sessions.retain(|item| {
                        item["id"]
                            .as_str()
                            .is_some_and(|id| scope.sessions.contains(id))
                    });
                } else if let Some(sessions) = result["sessions"].as_array_mut() {
                    sessions.retain(|item| {
                        item["id"]
                            .as_str()
                            .is_some_and(|id| scope.sessions.contains(id))
                    });
                }
            }
            _ => {}
        }
        Ok(result)
    }

    /// Hard rule: a guest request never reaches a subscription-backed agent. Only
    /// `http-api` sessions on a funded, metered account can be sent to directly.
    fn guest_send_check(&self, scope: &Scope, params: &Value) -> Result<()> {
        let session_id = params["sessionId"]
            .as_str()
            .ok_or_else(|| RpcError::invalid_params("sessionId is required"))?;
        if !scope.sessions.contains(session_id) {
            return Err(RpcError::permission_denied("This session is not shared"));
        }
        let session = self.agents.session(session_id)?;
        let kind = self.agents.descriptor(&session.adapter_id)?.kind;
        if kind != "http-api" {
            return Err(RpcError::permission_denied(
                "This agent runs on the host's own sign-in. Propose the prompt for the host to send.",
            )
            .with_details(json!({ "proposeInstead": true })));
        }
        self.funded_send_check(&session)
    }

    /// `metered_direct` funding is configured by the owner; without it a guest cannot send.
    pub(crate) fn funded_send_check(&self, session: &AgentSession) -> Result<()> {
        let _ = session;
        Err(RpcError::permission_denied(
            "The host has not funded an API account for guests in this share",
        ))
    }
}

fn parse<T: serde::de::DeserializeOwned>(params: Value) -> Result<T> {
    serde_json::from_value(params).map_err(|error| RpcError::invalid_params(error.to_string()))
}

/// Namespaces a guest UI may use, derived from the policy table.
pub(crate) fn guest_capabilities() -> Vec<String> {
    let mut names = guest_policy::POLICY
        .methods
        .iter()
        .filter(|(_, rule)| rule.access != guest_policy::Access::Denied)
        .filter_map(|(method, _)| method.split_once('.').map(|(namespace, _)| namespace))
        .map(str::to_owned)
        .collect::<Vec<_>>();
    names.push("codeshare-guest".into());
    names.sort();
    names.dedup();
    names
}

fn audit_target(params: &Value) -> Option<String> {
    ["path", "from", "root", "sessionId", "ptyId"]
        .iter()
        .find_map(|key| params.get(*key).and_then(Value::as_str))
        .map(|text| text.chars().take(512).collect())
}

/// Share-scoped events (collaboration, presence, chat) for this guest's share only.
pub(crate) fn share_event(
    scope: &Scope,
    guest: &GuestIdentity,
    event: &EventEnvelope,
) -> Option<EventEnvelope> {
    let payload = &event.payload;
    if payload["shareId"].as_str() != Some(scope.share_id.as_str()) {
        return None;
    }
    match event.event.as_str() {
        SHARE_PARTICIPANTS => {
            let mut payload = payload.clone();
            if let Some(list) = payload["participants"].as_array_mut() {
                for item in list {
                    if item["id"].as_str() != Some(guest.guest_id.as_str())
                        && let Some(map) = item.as_object_mut()
                    {
                        map.remove("permissions");
                        map.remove("fingerprint");
                    }
                }
            }
            Some(EventEnvelope {
                event: event.event.clone(),
                payload,
            })
        }
        SHARE_GUEST_SCOPE | "share.proposal" => {
            (payload["guestId"].as_str() == Some(guest.guest_id.as_str())).then(|| event.clone())
        }
        "share.chat" | "collab.saved" | "share.ended" => Some(event.clone()),
        "collab.updated" | "collab.awareness" => {
            (payload["origin"].as_str() != Some(guest.guest_id.as_str())).then(|| event.clone())
        }
        _ => None,
    }
}
