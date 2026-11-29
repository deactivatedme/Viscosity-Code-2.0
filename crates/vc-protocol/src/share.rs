//! Codeshare wire types. See docs/CODESHARE.md.
use crate::{ContextItem, HelloResult, Secret};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

macro_rules! dto {
    ($name:ident { $($(#[$attr:meta])* $field:ident : $ty:ty),* $(,)? }) => {
        #[derive(Clone, Debug, Deserialize, Serialize, TS)]
        #[serde(rename_all = "camelCase")]
        #[ts(export)]
        pub struct $name { $($(#[$attr])* pub $field: $ty),* }
    };
}

/// What a guest may do beyond reading the shared workspace.
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, TS, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SharePermissions {
    pub edit: bool,
    pub propose: bool,
    pub terminal: bool,
    pub git: bool,
    pub metered_direct: bool,
}

impl SharePermissions {
    pub const ALL: Self = Self {
        edit: true,
        propose: true,
        terminal: true,
        git: true,
        metered_direct: true,
    };
    pub fn has(&self, name: &str) -> bool {
        match name {
            "edit" => self.edit,
            "propose" => self.propose,
            "terminal" => self.terminal,
            "git" => self.git,
            "metered_direct" => self.metered_direct,
            _ => false,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, TS, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum ShareMode {
    Relay,
    Direct,
}

dto!(FundedAccount {
    account_id: String,
    budget_usd: f64
});
dto!(FundedAccountState {
    account_id: String,
    budget_usd: f64,
    spent_usd: f64
});

dto!(ShareStart {
    workspace_id: String,
    mode: ShareMode,
    #[serde(default)] #[ts(optional)] relay_url: Option<String>,
    #[serde(default)] #[ts(optional)] address: Option<String>,
    #[serde(default)] #[ts(optional)] port: Option<u16>,
    #[serde(default)] #[ts(optional)] allow_non_loopback: Option<bool>,
    display_name: String,
    permissions: SharePermissions,
    #[serde(default)] #[ts(optional)] share_new_sessions: Option<bool>,
    #[serde(default)] #[ts(optional)] funded_accounts: Option<Vec<FundedAccount>>,
    /// Glob patterns of files guests cannot see; fixed for the life of the share. Absent:
    /// the `share.hiddenFromGuests` setting, else the built-in list. `.git` is always hidden.
    #[serde(default)] #[ts(optional)] hidden_from_guests: Option<Vec<String>>,
});
dto!(ShareUpdate {
    #[serde(default)] #[ts(optional)] permissions: Option<SharePermissions>,
    #[serde(default)] #[ts(optional)] share_new_sessions: Option<bool>,
    #[serde(default)] #[ts(optional)] funded_accounts: Option<Vec<FundedAccount>>,
});

dto!(ShareEndpoint {
    kind: ShareMode,
    #[ts(optional)] #[serde(default, skip_serializing_if = "Option::is_none")] host: Option<String>,
    #[ts(optional)] #[serde(default, skip_serializing_if = "Option::is_none")] port: Option<u16>,
    #[ts(optional)] #[serde(default, skip_serializing_if = "Option::is_none")] url: Option<String>,
});

dto!(ShareState {
    share_id: String,
    workspace_id: String,
    root: String,
    display_name: String,
    /// `active` while accepting guests, `relay_lost` while the relay link is down.
    state: String,
    #[ts(optional)] #[serde(default, skip_serializing_if = "Option::is_none")] detail: Option<String>,
    endpoints: Vec<ShareEndpoint>,
    permissions: SharePermissions,
    share_new_sessions: bool,
    funded_accounts: Vec<FundedAccountState>,
    shared_sessions: Vec<String>,
    shared_terminals: Vec<String>,
    hidden_from_guests: Vec<String>,
    pending_invites: Vec<ShareInviteInfo>,
    join_requests: Vec<ShareJoinRequested>,
    started_at: String,
});
dto!(ShareStatus { share: Option<ShareState> });

dto!(ShareInviteInfo {
    invite_id: String,
    expires_at: String
});

/// Returned once by `share.createInvite`. The code is a bearer secret until a join is accepted.
#[derive(Clone, Debug, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ShareInvite {
    pub invite_id: String,
    #[ts(type = "string")]
    pub code: Secret,
    pub expires_at: String,
}
impl Serialize for ShareInvite {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut result = serializer.serialize_struct("ShareInvite", 3)?;
        result.serialize_field("inviteId", &self.invite_id)?;
        result.serialize_field("code", self.code.expose())?;
        result.serialize_field("expiresAt", &self.expires_at)?;
        result.end()
    }
}
dto!(ShareCreateInvite { #[serde(default)] #[ts(optional)] expires_in_minutes: Option<u32> });
dto!(ShareInviteId { invite_id: String });

dto!(ShareParticipant {
    /// `owner` for the host; otherwise the guest id.
    id: String,
    role: String,
    name: String,
    /// 1–4, mapped to `--vc-collab-N`.
    colour: u8,
    #[ts(optional)] #[serde(default, skip_serializing_if = "Option::is_none")] permissions: Option<SharePermissions>,
    #[ts(optional)] #[serde(default, skip_serializing_if = "Option::is_none")] fingerprint: Option<String>,
    #[ts(optional)] #[serde(default, skip_serializing_if = "Option::is_none")] open_file: Option<String>,
    connected: bool,
    #[ts(optional)] #[serde(default, skip_serializing_if = "Option::is_none")] joined_at: Option<String>,
});
dto!(ShareParticipants { share_id: String, participants: Vec<ShareParticipant> });

// `status` is `pending`, then `accepted`, `rejected`, or `expired`.
dto!(ShareJoinRequested {
    share_id: String,
    request_id: String,
    name: String,
    fingerprint: String,
    expires_at: String,
    status: String
});
dto!(ShareJoinRequestId { request_id: String });
dto!(ShareAcceptJoin { request_id: String, #[serde(default)] #[ts(optional)] permissions: Option<SharePermissions> });
dto!(ShareGuestId { guest_id: String });
dto!(ShareSetPermissions {
    guest_id: String,
    permissions: SharePermissions
});
dto!(ShareIdParams { share_id: String });
dto!(ShareMarkSession {
    session_id: String,
    shared: bool
});
dto!(ShareMarkTerminal {
    pty_id: String,
    shared: bool
});
dto!(ShareOpenFile { #[serde(default)] #[ts(optional)] path: Option<String> });

dto!(ShareAuditEntry {
    at: String,
    guest_id: String,
    guest_name: String,
    method: String,
    #[ts(optional)] #[serde(default, skip_serializing_if = "Option::is_none")] target: Option<String>,
    /// `ok`, `denied`, or `failed`.
    outcome: String,
    #[ts(optional)] #[serde(default, skip_serializing_if = "Option::is_none")] detail: Option<String>,
});
dto!(ShareAudit { share_id: String, entries: Vec<ShareAuditEntry> });
dto!(ShareAuditAppended {
    share_id: String,
    entry: ShareAuditEntry
});

dto!(ShareChatSend { text: String });
dto!(ShareChat {
    share_id: String,
    from_id: String,
    from_name: String,
    text: String,
    at: String
});

/// Guest side: join with an invite code on the guest's own host.
#[derive(Clone, Debug, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ShareJoin {
    #[ts(type = "string")]
    pub invite: Secret,
    pub name: String,
}
/// Only the authenticated join RPC may serialize this ephemeral credential.
#[derive(Clone, Debug, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ShareJoined {
    pub url: String,
    #[ts(type = "string")]
    pub token: Secret,
    pub hello: HelloResult,
    pub host_name: String,
    pub root: String,
    pub guest_id: String,
    pub permissions: SharePermissions,
}
impl Serialize for ShareJoined {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut result = serializer.serialize_struct("ShareJoined", 7)?;
        result.serialize_field("url", &self.url)?;
        result.serialize_field("token", self.token.expose())?;
        result.serialize_field("hello", &self.hello)?;
        result.serialize_field("hostName", &self.host_name)?;
        result.serialize_field("root", &self.root)?;
        result.serialize_field("guestId", &self.guest_id)?;
        result.serialize_field("permissions", &self.permissions)?;
        result.end()
    }
}
// Guest-side connection state (`joining`, `waiting`, `connected`, `disconnected`, `left`, `rejected`).
dto!(ShareGuestState {
    state: String,
    #[ts(optional)] #[serde(default, skip_serializing_if = "Option::is_none")] fingerprint: Option<String>,
    #[ts(optional)] #[serde(default, skip_serializing_if = "Option::is_none")] host_name: Option<String>,
    #[ts(optional)] #[serde(default, skip_serializing_if = "Option::is_none")] reason: Option<String>,
    #[ts(optional)] #[serde(default, skip_serializing_if = "Option::is_none")] resumable_until: Option<String>,
});
// Sent to a guest when the owner changes its permissions or the share's terminals and sessions.
dto!(ShareGuestScope {
    share_id: String,
    guest_id: String,
    permissions: SharePermissions,
    shared_sessions: Vec<String>,
    shared_terminals: Vec<String>,
    /// Funded API accounts and what is left of each budget.
    funded_accounts: Vec<FundedAccountState>,
});

// Co-editing (`collab.*`). Documents are Yjs (`yrs`) documents held by the host; updates
// and awareness states are Yjs v1 encodings in base64. The text is kept with `\n` line
// endings; `eol` is restored on save.
dto!(CollabPath { path: String });
dto!(CollabAwarenessState {
    origin: String,
    state_b64: String
});
dto!(CollabOpened {
    path: String,
    state_b64: String,
    state_vector_b64: String,
    encoding: String,
    has_bom: bool,
    /// `lf` or `crlf`.
    eol: String,
    /// Hash of the file on disk when last read or saved.
    hash: String,
    /// The shared text differs from what was last read or saved.
    dirty: bool,
    /// The file changed on disk while the shared text had unsaved edits.
    external_change: bool,
    awareness: Vec<CollabAwarenessState>,
});
dto!(CollabUpdate {
    path: String,
    update_b64: String
});
dto!(CollabUpdateResult { dirty: bool });
dto!(CollabAwareness {
    path: String,
    state_b64: String
});
dto!(CollabSave {
    path: String,
    /// Overwrite a file that changed on disk.
    #[serde(default)] #[ts(optional)] force: Option<bool>,
});
dto!(CollabSaved {
    path: String,
    hash: String
});
// `origin` is `owner`, a guest id, or `disk` for an external change applied to a clean document.
dto!(CollabUpdatedEvent {
    share_id: String,
    path: String,
    update_b64: String,
    origin: String,
    dirty: bool
});
// `stateB64` is a y-protocols awareness update; on disconnect the host sends one that
// removes the participant's states.
dto!(CollabAwarenessEvent {
    share_id: String,
    path: String,
    origin: String,
    state_b64: String
});
dto!(CollabSavedEvent {
    share_id: String,
    path: String,
    hash: String,
    origin: String
});
dto!(CollabExternalChange {
    share_id: String,
    path: String,
    hash: String
});

// Shared agent sessions: a guest proposes, the owner sends or dismisses.
dto!(AgentProposePrompt {
    session_id: String,
    text: String,
    #[serde(default)] #[ts(optional)] context: Option<Vec<ContextItem>>,
});
// `status` is `pending`, `sent`, or `dismissed`.
dto!(ShareProposal {
    id: String,
    share_id: String,
    session_id: String,
    guest_id: String,
    guest_name: String,
    text: String,
    context: Vec<ContextItem>,
    created_at: String,
    status: String,
    #[ts(optional)] #[serde(default, skip_serializing_if = "Option::is_none")] resolved_at: Option<String>,
});
dto!(AgentResolveProposal {
    id: String,
    /// `send` or `dismiss`.
    action: String,
    /// The owner's edited text; the guest's text when absent.
    #[serde(default)] #[ts(optional)] text: Option<String>,
});
dto!(AgentListProposals { #[serde(default)] #[ts(optional)] session_id: Option<String> });
dto!(ShareProposals { proposals: Vec<ShareProposal> });
