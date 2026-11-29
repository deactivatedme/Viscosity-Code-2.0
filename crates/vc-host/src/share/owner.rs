//! `share.*` methods for the owner of a share.

use std::sync::Arc;

use serde_json::Value;
use vc_protocol::*;

use super::{
    Active, GuestIdentity, SHARE_PARTICIPANTS,
    network::{self, Decision},
    now,
};
use crate::{Host, Result, emit};

const CHAT_LIMIT: usize = 2000;
pub(crate) const SHARE_CHAT: &str = "share.chat";
pub(crate) const SHARE_ENDED: &str = "share.ended";

fn display_name(name: &str) -> Result<String> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 40 {
        return Err(RpcError::invalid_params(
            "Display name must be 1–40 characters",
        ));
    }
    Ok(name.to_owned())
}

fn validate_funded(accounts: &[FundedAccount]) -> Result<()> {
    for account in accounts {
        if !account.budget_usd.is_finite()
            || account.budget_usd <= 0.0
            || account.budget_usd > 10_000.0
        {
            return Err(RpcError::invalid_params(
                "A funded budget must be between $0.01 and $10,000",
            ));
        }
    }
    Ok(())
}

impl Host {
    fn with_share<T>(&self, change: impl FnOnce(&mut Active) -> Result<T>) -> Result<T> {
        let mut state = self.share_state()?;
        let active = state
            .as_mut()
            .ok_or_else(|| RpcError::not_found("No share is running"))?;
        change(active)
    }

    pub(crate) fn share_start(&self, params: ShareStart) -> Result<ShareState> {
        let name = display_name(&params.display_name)?;
        validate_funded(params.funded_accounts.as_deref().unwrap_or_default())?;
        let host = self
            .weak
            .upgrade()
            .ok_or_else(|| RpcError::unavailable("Host is shutting down"))?;
        self.begin_share(
            &params.workspace_id,
            name,
            params.permissions,
            params.hidden_from_guests.clone(),
        )?;
        let net = tokio::runtime::Handle::current().block_on(network::open(&host, &params));
        let net = match net {
            Ok(net) => net,
            Err(error) => {
                *self.share_state()? = None;
                return Err(error);
            }
        };
        let funded = params
            .funded_accounts
            .unwrap_or_default()
            .into_iter()
            .map(|account| FundedAccountState {
                account_id: account.account_id,
                budget_usd: account.budget_usd,
                spent_usd: 0.0,
            })
            .collect();
        super::proposals::spawn_usage_listener(Arc::downgrade(&host), {
            let state = self.share_state()?;
            state
                .as_ref()
                .map(|active| active.scope.share_id.clone())
                .unwrap_or_default()
        });
        let status = self.with_share(|active| {
            active.net = Some(net);
            active.share_new_sessions = params.share_new_sessions.unwrap_or(false);
            active.funded = funded;
            Ok(active.status())
        })?;
        self.emit_share_state();
        Ok(status)
    }

    pub(crate) fn share_stop(&self, _: Empty) -> Result<Empty> {
        let active = self
            .share_state()?
            .take()
            .ok_or_else(|| RpcError::not_found("No share is running"))?;
        emit(
            &self.events,
            SHARE_ENDED,
            serde_json::json!({ "shareId": active.scope.share_id }),
        );
        for guest in active.guests.values() {
            guest.close.send_replace(true);
        }
        self.collab_release(active.collab);
        self.emit_share_state();
        Ok(Empty {})
    }

    pub(crate) fn share_status(&self, _: Empty) -> Result<ShareStatus> {
        Ok(self.share_status_value())
    }

    pub(crate) fn share_update(&self, params: ShareUpdate) -> Result<ShareState> {
        if let Some(accounts) = &params.funded_accounts {
            validate_funded(accounts)?;
        }
        let status = self.with_share(|active| {
            if let Some(permissions) = params.permissions {
                active.defaults = permissions;
            }
            if let Some(share) = params.share_new_sessions {
                active.share_new_sessions = share;
            }
            if let Some(accounts) = params.funded_accounts {
                let previous = std::mem::take(&mut active.funded);
                active.funded = accounts
                    .into_iter()
                    .map(|account| FundedAccountState {
                        spent_usd: previous
                            .iter()
                            .find(|old| old.account_id == account.account_id)
                            .map_or(0.0, |old| old.spent_usd),
                        account_id: account.account_id,
                        budget_usd: account.budget_usd,
                    })
                    .collect();
            }
            Ok(active.status())
        })?;
        self.emit_share_state();
        self.emit_all_guest_scopes();
        Ok(status)
    }

    pub(crate) fn share_create_invite(&self, params: ShareCreateInvite) -> Result<ShareInvite> {
        let minutes = params.expires_in_minutes.unwrap_or(30).clamp(1, 24 * 60);
        let invite = self.with_share(|active| {
            let net = active
                .net
                .as_ref()
                .ok_or_else(|| RpcError::unavailable("The share has no transport"))?;
            Ok(network::create_invite(
                net,
                &active.scope.share_id,
                &active.display_name,
                minutes,
            ))
        })?;
        self.emit_share_state();
        Ok(invite)
    }

    pub(crate) fn share_revoke_invite(&self, params: ShareInviteId) -> Result<Empty> {
        self.with_share(|active| {
            if let Some(net) = &active.net {
                net.tickets.remove_where(|kind| {
                    matches!(kind, vc_share::TicketKind::Invite { invite_id } if *invite_id == params.invite_id)
                });
            }
            Ok(())
        })?;
        self.emit_share_state();
        Ok(Empty {})
    }

    pub(crate) fn share_participants(&self, _: Empty) -> Result<ShareParticipants> {
        self.with_share(|active| Ok(active.participants()))
    }

    fn decide(&self, request_id: &str, decision: Decision) -> Result<Empty> {
        let join = self.with_share(|active| {
            active
                .joins
                .remove(request_id)
                .ok_or_else(|| RpcError::not_found("This join request is no longer pending"))
        })?;
        join.decide
            .send(decision)
            .map_err(|_| RpcError::not_found("This join request is no longer pending"))?;
        Ok(Empty {})
    }

    pub(crate) fn share_accept_join(&self, params: ShareAcceptJoin) -> Result<Empty> {
        self.decide(&params.request_id, Decision::Accept(params.permissions))
    }

    pub(crate) fn share_reject_join(&self, params: ShareJoinRequestId) -> Result<Empty> {
        self.decide(&params.request_id, Decision::Reject)
    }

    pub(crate) fn share_set_permissions(
        &self,
        params: ShareSetPermissions,
    ) -> Result<ShareParticipants> {
        let (participants, scope) = self.with_share(|active| {
            let guest = active
                .guests
                .get_mut(&params.guest_id)
                .ok_or_else(|| RpcError::not_found("No such participant"))?;
            guest.permissions = params.permissions;
            Ok((active.participants(), active.scope.clone()))
        })?;
        emit(&self.events, SHARE_PARTICIPANTS, &participants);
        self.emit_guest_scope(&scope, &params.guest_id, params.permissions);
        Ok(participants)
    }

    pub(crate) fn share_kick(&self, params: ShareGuestId) -> Result<Empty> {
        if !self.remove_guest(&params.guest_id) {
            return Err(RpcError::not_found("No such participant"));
        }
        Ok(Empty {})
    }

    pub(crate) fn share_audit(&self, params: ShareIdParams) -> Result<ShareAudit> {
        self.with_share(|active| {
            if active.scope.share_id != params.share_id {
                return Err(RpcError::not_found("This share is not running"));
            }
            Ok(ShareAudit {
                share_id: params.share_id.clone(),
                entries: active.audit.clone(),
            })
        })
    }

    pub(crate) fn share_mark_session(&self, params: ShareMarkSession) -> Result<Empty> {
        let session = self.agents.session(&params.session_id)?;
        let workspace = self.with_share(|active| Ok(active.scope.workspace_id.clone()))?;
        if session.workspace_id != workspace {
            return Err(RpcError::invalid_params(
                "Only sessions of the shared workspace can be shared",
            ));
        }
        self.mark_shared(Some(&params.session_id), None, params.shared)?;
        self.emit_share_state();
        Ok(Empty {})
    }

    pub(crate) fn share_mark_terminal(&self, params: ShareMarkTerminal) -> Result<Empty> {
        if !self
            .pty
            .list()
            .iter()
            .any(|pty| pty.pty_id == params.pty_id)
        {
            return Err(RpcError::not_found("Terminal does not exist"));
        }
        self.mark_shared(None, Some(&params.pty_id), params.shared)?;
        self.emit_share_state();
        Ok(Empty {})
    }

    /// Marks a new session shared when the owner chose "share sessions I create".
    pub(crate) fn share_new_session(&self, session: &AgentSession) {
        let share = self.share_state().ok().and_then(|state| {
            state.as_ref().and_then(|active| {
                (active.share_new_sessions && active.scope.workspace_id == session.workspace_id)
                    .then_some(())
            })
        });
        if share.is_some() && self.mark_shared(Some(&session.id), None, true).is_ok() {
            self.emit_share_state();
        }
    }

    pub(crate) fn owner_collab_open(&self, params: CollabPath) -> Result<CollabOpened> {
        self.collab_open(None, params)
    }
    pub(crate) fn owner_collab_update(&self, params: CollabUpdate) -> Result<CollabUpdateResult> {
        self.collab_update(None, params)
    }
    pub(crate) fn owner_collab_awareness(&self, params: CollabAwareness) -> Result<Empty> {
        self.collab_awareness(None, params)
    }
    pub(crate) fn owner_collab_save(&self, params: CollabSave) -> Result<CollabSaved> {
        self.collab_save(None, params)
    }
    pub(crate) fn owner_collab_close(&self, params: CollabPath) -> Result<Empty> {
        self.collab_close(None, params)
    }

    pub(crate) fn share_chat_send(&self, params: ShareChatSend) -> Result<Empty> {
        self.chat(None, params)
    }

    pub(crate) fn chat(
        &self,
        guest: Option<&GuestIdentity>,
        params: ShareChatSend,
    ) -> Result<Empty> {
        let text = params.text.trim();
        if text.is_empty() || text.chars().count() > CHAT_LIMIT {
            return Err(RpcError::invalid_params(
                "Chat messages are 1–2,000 characters",
            ));
        }
        let message = self.with_share(|active| {
            let (from_id, from_name) = match guest {
                Some(guest) => (guest.guest_id.clone(), guest.name.clone()),
                None => ("owner".to_owned(), active.display_name.clone()),
            };
            Ok(ShareChat {
                share_id: active.scope.share_id.clone(),
                from_id,
                from_name,
                text: text.to_owned(),
                at: now(),
            })
        })?;
        emit(&self.events, SHARE_CHAT, message);
        Ok(Empty {})
    }

    pub(crate) fn share_open_file(&self, params: ShareOpenFile) -> Result<Empty> {
        self.open_file(None, params)
    }

    /// Presence: which file a participant has open.
    pub(crate) fn open_file(
        &self,
        guest: Option<&GuestIdentity>,
        params: ShareOpenFile,
    ) -> Result<Empty> {
        let participants = self.with_share(|active| {
            if let Some(path) = &params.path
                && !vc_platform::path_within(std::path::Path::new(path), &active.scope.root)
            {
                return Err(RpcError::invalid_params(
                    "The file is outside the shared folder",
                ));
            }
            match guest {
                Some(guest) => {
                    if let Some(record) = active.guests.get_mut(&guest.guest_id) {
                        record.open_file = params.path.clone();
                    }
                }
                None => active.owner_file = params.path.clone(),
            }
            Ok(active.participants())
        })?;
        emit(&self.events, SHARE_PARTICIPANTS, participants);
        Ok(Empty {})
    }

    /// The participant list a guest may see: names, colours, open files, and only its own permissions.
    pub(crate) fn guest_participants(&self, guest: &Arc<GuestIdentity>) -> Result<Value> {
        let (scope, _) = self.guest_context(guest)?;
        let participants = self.share_participants(Empty {})?;
        let mut value = crate::encode(participants)?;
        super::redact_participants(&scope, guest, &mut value);
        Ok(value)
    }
}
