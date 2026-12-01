//! Codeshare host state: the active share, its guests, and guest-scoped dispatch.
//! Transport lives in `vc-share`; policy evaluation in `guest_policy`.

pub(crate) mod collab;
mod guest_side;
pub(crate) mod hidden;
pub(crate) mod network;
mod owner;
pub(crate) mod proposals;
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
    /// Fixed for the life of the share.
    pub hidden: Arc<hidden::Hidden>,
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
    pub collab: BTreeMap<String, collab::CollabDoc>,
    pub collab_listener: bool,
    pub proposals: Vec<ShareProposal>,
}

impl Active {
    pub(crate) fn new(
        workspace_id: String,
        root: PathBuf,
        display_name: String,
        defaults: SharePermissions,
        hidden: hidden::Hidden,
    ) -> Self {
        Self {
            scope: Arc::new(Scope {
                share_id: uuid::Uuid::new_v4().to_string(),
                workspace_id,
                root,
                sessions: HashSet::new(),
                terminals: HashSet::new(),
                hidden: Arc::new(hidden),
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
            collab: BTreeMap::new(),
            collab_listener: false,
            proposals: Vec::new(),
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
        hidden: Option<Vec<String>>,
    ) -> Result<Arc<Scope>> {
        let root = self.workspace_root(workspace_id)?;
        let patterns = match hidden {
            Some(patterns) => patterns,
            None => self.default_hidden()?,
        };
        let hidden = hidden::Hidden::for_platform(&patterns)?;
        let mut state = self.share_state()?;
        if state.is_some() {
            return Err(RpcError::conflict("A share is already running"));
        }
        let active = Active::new(workspace_id.into(), root, display_name, defaults, hidden);
        let scope = active.scope.clone();
        *state = Some(active);
        Ok(scope)
    }

    /// The `share.hiddenFromGuests` user setting, or the built-in list.
    fn default_hidden(&self) -> Result<Vec<String>> {
        let values = crate::lock(&self.store)?
            .get_all("user")
            .map_err(crate::store_error)?;
        if let Some(Value::Array(items)) = values.get("share.hiddenFromGuests") {
            return Ok(items
                .iter()
                .filter_map(|item| item.as_str().map(str::to_owned))
                .collect());
        }
        Ok(hidden::DEFAULT_HIDDEN
            .iter()
            .map(|text| (*text).to_owned())
            .collect())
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
        let funded_accounts = self
            .share_state()
            .ok()
            .and_then(|state| state.as_ref().map(|active| active.funded.clone()))
            .unwrap_or_default();
        emit(
            &self.events,
            SHARE_GUEST_SCOPE,
            ShareGuestScope {
                share_id: scope.share_id.clone(),
                guest_id: guest_id.into(),
                permissions,
                shared_sessions: scope.sessions.iter().cloned().collect(),
                shared_terminals: scope.terminals.iter().cloned().collect(),
                funded_accounts,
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
        self.collab_participant_left(&guest.share_id, &guest.guest_id);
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
        instance_id: None,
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
        // What a guest commits, deletes or spends also goes to the owner's durable audit log.
        if matches!(
            method,
            "git.commit" | "git.commitAll" | "fs.delete" | "agents.send"
        ) && !matches!(&outcome, Err(error) if error.code == ErrorCode::PermissionDenied)
        {
            let mut detail =
                serde_json::json!({"target": audit_target(&params), "guestName": guest.name});
            if let Err(error) = &outcome {
                detail["error"] = error.message.clone().into();
            }
            let mut record = vc_store::AuditRecord::new(
                &format!("guest:{}", guest.guest_id),
                method,
                &scope.root.to_string_lossy(),
                if outcome.is_ok() {
                    "executed"
                } else {
                    "failed"
                },
                detail,
            );
            // A guest's prompt is listed with that conversation's decisions.
            record.workspace_id = Some(scope.workspace_id.clone());
            if method == "agents.send" {
                record.session_id = params["sessionId"].as_str().map(str::to_owned);
            }
            let host = self.clone();
            // The operation has happened: its own result goes back, a lost row is logged.
            match tokio::task::spawn_blocking(move || host.record(record)).await {
                Ok(Ok(())) => {}
                Ok(Err(error)) => {
                    tracing::error!(%error, method, "The audit record of a guest operation could not be written")
                }
                Err(error) => {
                    tracing::error!(%error, method, "The audit record of a guest operation could not be written")
                }
            }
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
            "agents.send" => {
                let author = self.guest_send_check(guest, scope, params)?;
                let mut request: AgentSendParams = parse(params.clone())?;
                request.proposed_by = Some(author);
                let host = self.clone();
                return tokio::task::spawn_blocking(move || {
                    crate::encode(host.agents_send(request)?)
                })
                .await
                .map_err(|error| RpcError::internal(error.to_string()))?;
            }
            "agents.proposePrompt" | "agents.listProposals" => {
                let host = self.clone();
                let guest = guest.clone();
                let method = method.to_owned();
                let params = params.clone();
                return tokio::task::spawn_blocking(move || {
                    if method == "agents.proposePrompt" {
                        crate::encode(host.propose_prompt(Some(&guest), parse(params)?)?)
                    } else {
                        crate::encode(host.list_proposals(Some(&guest), parse(params)?)?)
                    }
                })
                .await
                .map_err(|error| RpcError::internal(error.to_string()))?;
            }
            "share.participants" => return self.guest_participants(guest),
            "share.chatSend" | "share.openFile" | "collab.open" | "collab.update"
            | "collab.awareness" | "collab.save" | "collab.close" => {
                let host = self.clone();
                let guest = guest.clone();
                let method = method.to_owned();
                let params = params.clone();
                return tokio::task::spawn_blocking(move || {
                    let guest = Some(&*guest);
                    match method.as_str() {
                        "share.chatSend" => crate::encode(host.chat(guest, parse(params)?)?),
                        "share.openFile" => crate::encode(host.open_file(guest, parse(params)?)?),
                        "collab.open" => crate::encode(host.collab_open(guest, parse(params)?)?),
                        "collab.update" => {
                            crate::encode(host.collab_update(guest, parse(params)?)?)
                        }
                        "collab.awareness" => {
                            crate::encode(host.collab_awareness(guest, parse(params)?)?)
                        }
                        "collab.save" => crate::encode(host.collab_save(guest, parse(params)?)?),
                        _ => crate::encode(host.collab_close(guest, parse(params)?)?),
                    }
                })
                .await
                .map_err(|error| RpcError::internal(error.to_string()))?;
            }
            _ => {}
        }
        let mut result = handler(self, params.clone()).await?;
        hidden::filter_result(&scope.root, &scope.hidden, method, &mut result);
        if method == "agents.getSession" {
            let info = {
                let host = self.clone();
                let scope = scope.clone();
                let session = result["session"].clone();
                tokio::task::spawn_blocking(move || host.shared_session_info(&scope, &session))
                    .await
                    .map_err(|error| RpcError::internal(error.to_string()))?
            };
            if let Some(info) = info {
                result["sharing"] = crate::encode(info)?;
            }
        }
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
    fn guest_send_check(
        &self,
        guest: &GuestIdentity,
        scope: &Scope,
        params: &Value,
    ) -> Result<ProposedBy> {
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
        if params
            .get("overrideSpendingLimit")
            .is_some_and(|value| value == true)
        {
            return Err(RpcError::permission_denied(
                "Only the host can override a spending limit",
            ));
        }
        self.funded_send(guest, &session)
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
            redact_participants(scope, guest, &mut payload);
            Some(EventEnvelope {
                event: event.event.clone(),
                payload,
            })
        }
        SHARE_GUEST_SCOPE | proposals::SHARE_PROPOSAL => {
            (payload["guestId"].as_str() == Some(guest.guest_id.as_str())).then(|| event.clone())
        }
        "share.chat" | "collab.saved" | "collab.externalChange" | "share.ended" => {
            Some(event.clone())
        }
        "collab.updated" | "collab.awareness" => {
            (payload["origin"].as_str() != Some(guest.guest_id.as_str())).then(|| event.clone())
        }
        _ => None,
    }
}

/// What a guest may see of the participant list: names, colours, connection state, and
/// open files that are not hidden; permissions and fingerprints only for itself.
pub(crate) fn redact_participants(scope: &Scope, guest: &GuestIdentity, payload: &mut Value) {
    let Some(list) = payload["participants"].as_array_mut() else {
        return;
    };
    for item in list {
        let Some(map) = item.as_object_mut() else {
            continue;
        };
        if map.get("id").and_then(Value::as_str) != Some(guest.guest_id.as_str()) {
            map.remove("permissions");
            map.remove("fingerprint");
        }
        if map
            .get("openFile")
            .and_then(Value::as_str)
            .is_some_and(|path| scope.hidden.is_hidden_text(&scope.root, path))
        {
            map.remove("openFile");
        }
        map.retain(|key, _| {
            matches!(
                key.as_str(),
                "id" | "role"
                    | "name"
                    | "colour"
                    | "permissions"
                    | "fingerprint"
                    | "openFile"
                    | "connected"
                    | "joinedAt"
            )
        });
    }
}
