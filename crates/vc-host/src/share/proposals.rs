//! Shared agent sessions: guest proposals the owner sends or dismisses, and funded
//! `metered_direct` sends on metered API accounts. A guest request never reaches a
//! subscription-backed agent; only the owner's `agents.resolveProposal` sends a proposal.

use std::sync::Weak;

use serde_json::{Value, json};
use vc_protocol::*;

use super::{Active, GuestIdentity, Scope, now};
use crate::{Host, Result, emit, lock};

pub(crate) const SHARE_PROPOSAL: &str = "share.proposal";
const PENDING_LIMIT: usize = 20;
const TEXT_LIMIT: usize = 16 * 1024;
const CONTEXT_LIMIT: usize = 32;
/// Resolved proposals kept for display.
const KEEP: usize = 500;

fn as_owner(guest: Option<&GuestIdentity>) -> Result<()> {
    if guest.is_some() {
        return Err(RpcError::permission_denied(
            "Only the host sends or dismisses proposals",
        ));
    }
    Ok(())
}

impl Host {
    /// Context a guest attaches must stay inside the shared folder and off hidden files.
    fn proposal_context(scope: &Scope, context: &[ContextItem]) -> Result<()> {
        if context.len() > CONTEXT_LIMIT {
            return Err(RpcError::invalid_params("Too many context items"));
        }
        for item in context {
            let path = match item {
                ContextItem::File { path } | ContextItem::Selection { path, .. } => path,
                ContextItem::ProjectMemory { .. } => {
                    return Err(RpcError::permission_denied(
                        "Guests cannot attach the host's project memory",
                    ));
                }
            };
            // Resolved, so `..` and symlinks cannot point the host's agent outside the share.
            let path = std::path::Path::new(path);
            let inside = vc_platform::path_within(path, &scope.root)
                && vc_platform::canonicalize(path)
                    .is_ok_and(|resolved| vc_platform::path_within(&resolved, &scope.root));
            if !inside || scope.hidden.is_hidden_resolving(&scope.root, path) {
                return Err(super::hidden::not_found());
            }
        }
        Ok(())
    }

    pub(crate) fn propose_prompt(
        &self,
        guest: Option<&GuestIdentity>,
        params: AgentProposePrompt,
    ) -> Result<ShareProposal> {
        let guest = guest.ok_or_else(|| {
            RpcError::invalid_params(
                "Proposals come from Codeshare guests; send the prompt instead",
            )
        })?;
        let text = params.text.trim().to_owned();
        if text.is_empty() {
            return Err(RpcError::invalid_params("Enter a prompt"));
        }
        if text.len() > TEXT_LIMIT {
            return Err(RpcError::too_large("A proposal is at most 16 KiB"));
        }
        let context = params.context.unwrap_or_default();
        let (scope, _) = self.guest_context(guest)?;
        if !scope.sessions.contains(&params.session_id) {
            return Err(RpcError::permission_denied("This session is not shared"));
        }
        Self::proposal_context(&scope, &context)?;
        let proposal = {
            let mut state = self.share_state()?;
            let active = state
                .as_mut()
                .filter(|active| active.scope.share_id == guest.share_id)
                .ok_or_else(|| RpcError::permission_denied("This share has ended"))?;
            let pending = active
                .proposals
                .iter()
                .filter(|item| item.guest_id == guest.guest_id && item.status == "pending")
                .count();
            if pending >= PENDING_LIMIT {
                return Err(RpcError::conflict(format!(
                    "You have {PENDING_LIMIT} proposals waiting. Wait for the host to send or dismiss some."
                )));
            }
            let proposal = ShareProposal {
                id: uuid::Uuid::new_v4().to_string(),
                share_id: active.scope.share_id.clone(),
                session_id: params.session_id,
                guest_id: guest.guest_id.clone(),
                guest_name: guest.name.clone(),
                text,
                context,
                created_at: now(),
                status: "pending".into(),
                resolved_at: None,
            };
            active.proposals.push(proposal.clone());
            trim(active);
            proposal
        };
        emit(&self.events, SHARE_PROPOSAL, &proposal);
        Ok(proposal)
    }

    pub(crate) fn resolve_proposal(
        &self,
        guest: Option<&GuestIdentity>,
        params: AgentResolveProposal,
    ) -> Result<ShareProposal> {
        as_owner(guest)?;
        if !matches!(params.action.as_str(), "send" | "dismiss") {
            return Err(RpcError::invalid_params("Action must be send or dismiss"));
        }
        let (proposal, host_name) = {
            let state = self.share_state()?;
            let active = state
                .as_ref()
                .ok_or_else(|| RpcError::not_found("No share is running"))?;
            let proposal = active
                .proposals
                .iter()
                .find(|item| item.id == params.id)
                .cloned()
                .ok_or_else(|| RpcError::not_found("No such proposal"))?;
            (proposal, active.display_name.clone())
        };
        if proposal.status != "pending" {
            return Err(RpcError::conflict(format!(
                "This proposal was already {}",
                proposal.status
            )));
        }
        if params.action == "send" {
            let text = params
                .text
                .map(|text| text.trim().to_owned())
                .filter(|text| !text.is_empty())
                .unwrap_or_else(|| proposal.text.clone());
            // The owner's own send: the normal path, attributed to the guest who wrote it.
            self.agents_send(AgentSendParams {
                session_id: proposal.session_id.clone(),
                text,
                context: Some(proposal.context.clone()),
                override_spending_limit: None,
                proposed_by: Some(ProposedBy {
                    share_id: proposal.share_id.clone(),
                    guest_id: proposal.guest_id.clone(),
                    guest_name: proposal.guest_name.clone(),
                    host_name,
                    direct: false,
                }),
            })?;
        }
        let resolved = {
            let mut state = self.share_state()?;
            let active = state
                .as_mut()
                .ok_or_else(|| RpcError::not_found("No share is running"))?;
            let item = active
                .proposals
                .iter_mut()
                .find(|item| item.id == params.id)
                .ok_or_else(|| RpcError::not_found("No such proposal"))?;
            item.status = if params.action == "send" {
                "sent".into()
            } else {
                "dismissed".into()
            };
            item.resolved_at = Some(now());
            item.clone()
        };
        emit(&self.events, SHARE_PROPOSAL, &resolved);
        Ok(resolved)
    }

    pub(crate) fn list_proposals(
        &self,
        guest: Option<&GuestIdentity>,
        params: AgentListProposals,
    ) -> Result<ShareProposals> {
        let state = self.share_state()?;
        let Some(active) = state.as_ref() else {
            return Ok(ShareProposals {
                proposals: Vec::new(),
            });
        };
        Ok(ShareProposals {
            proposals: active
                .proposals
                .iter()
                .filter(|item| guest.is_none_or(|guest| item.guest_id == guest.guest_id))
                .filter(|item| {
                    params
                        .session_id
                        .as_deref()
                        .is_none_or(|id| item.session_id == id)
                })
                .cloned()
                .collect(),
        })
    }

    /// `metered_direct`: the session's account is metered, funded in this share with
    /// budget left, and its model has a known price. Returns the attribution for the send.
    pub(crate) fn funded_send(
        &self,
        guest: &GuestIdentity,
        session: &AgentSession,
    ) -> Result<ProposedBy> {
        let account_id = session
            .adapter_id
            .strip_prefix("api:")
            .ok_or_else(|| RpcError::permission_denied("This agent is not an API account"))?;
        let (account, models) = {
            let store = lock(&self.store)?;
            let account = store
                .provider_account(account_id)
                .map_err(crate::store_error)?
                .ok_or_else(|| RpcError::unavailable("The API account is unavailable"))?;
            let models = store
                .provider_models(account_id)
                .map_err(crate::store_error)?;
            (account, models)
        };
        if !account.metered {
            return Err(RpcError::permission_denied(
                "Only metered API accounts can be funded for guests",
            ));
        }
        let (funded, host_name) = {
            let state = self.share_state()?;
            let active = state
                .as_ref()
                .filter(|active| active.scope.share_id == guest.share_id)
                .ok_or_else(|| RpcError::permission_denied("This share has ended"))?;
            (
                active
                    .funded
                    .iter()
                    .find(|item| item.account_id == account_id)
                    .cloned(),
                active.display_name.clone(),
            )
        };
        let funded = funded.ok_or_else(|| {
            RpcError::permission_denied(format!(
                "{host_name} has not funded {} for guests in this share",
                account.alias
            ))
        })?;
        let priced = session.model.as_deref().is_some_and(|model| {
            models.iter().any(|item| {
                item.model_id == model
                    && item.input_price_per_mtok.is_some()
                    && item.output_price_per_mtok.is_some()
            })
        });
        if !priced {
            return Err(RpcError::unsupported(
                "cost cannot be measured for this account, so a budget cannot be enforced",
            ));
        }
        if funded.spent_usd >= funded.budget_usd {
            return Err(RpcError::conflict(format!(
                "The budget {host_name} set for {} is used up: ${:.2} of ${:.2}",
                account.alias, funded.spent_usd, funded.budget_usd
            ))
            .with_details(json!({
                "budgetUsd": funded.budget_usd,
                "spentUsd": funded.spent_usd,
                "accountId": account_id,
            })));
        }
        Ok(ProposedBy {
            share_id: guest.share_id.clone(),
            guest_id: guest.guest_id.clone(),
            guest_name: guest.name.clone(),
            host_name,
            direct: true,
        })
    }

    /// What a guest sees about a shared session: how its prompts reach the agent.
    pub(crate) fn shared_session_info(
        &self,
        scope: &Scope,
        session: &Value,
    ) -> Option<SharedSessionInfo> {
        let adapter_id = session["adapterId"].as_str()?;
        let descriptor = self.agents.descriptor(adapter_id).ok()?;
        let state = self.share_state().ok()?;
        let active = state
            .as_ref()
            .filter(|active| active.scope.share_id == scope.share_id)?;
        let funded = adapter_id.strip_prefix("api:").and_then(|account| {
            active
                .funded
                .iter()
                .find(|item| item.account_id == account)
                .cloned()
        });
        Some(SharedSessionInfo {
            adapter_name: descriptor.name,
            adapter_kind: descriptor.kind,
            host_name: active.display_name.clone(),
            funded,
        })
    }

    /// Adds reported cost of guests' funded sends to the share's spend.
    pub(crate) fn funded_usage(&self, payload: &Value) {
        let event = &payload["event"];
        if event["type"] != "usage" {
            return;
        }
        let (Some(share_id), Some(cost)) = (
            event["share"]["shareId"].as_str(),
            event["costUsd"]
                .as_f64()
                .filter(|cost| cost.is_finite() && *cost >= 0.0),
        ) else {
            return;
        };
        let Some(session_id) = payload["sessionId"].as_str() else {
            return;
        };
        let Ok(session) = self.agents.session(session_id) else {
            return;
        };
        let Some(account) = session.adapter_id.strip_prefix("api:") else {
            return;
        };
        let changed = self.share_state().ok().and_then(|mut state| {
            let active = state
                .as_mut()
                .filter(|active| active.scope.share_id == share_id)?;
            let funded = active
                .funded
                .iter_mut()
                .find(|item| item.account_id == account)?;
            funded.spent_usd += cost;
            Some(())
        });
        if changed.is_some() {
            self.emit_share_state();
            self.emit_all_guest_scopes();
        }
    }

    pub(crate) fn emit_all_guest_scopes(&self) {
        let Ok(state) = self.share_state() else {
            return;
        };
        let Some(active) = state.as_ref() else {
            return;
        };
        let scope = active.scope.clone();
        let guests = active
            .guests
            .iter()
            .map(|(id, guest)| (id.clone(), guest.permissions))
            .collect::<Vec<_>>();
        drop(state);
        for (id, permissions) in guests {
            self.emit_guest_scope(&scope, &id, permissions);
        }
    }
}

fn trim(active: &mut Active) {
    if active.proposals.len() <= KEEP {
        return;
    }
    let excess = active.proposals.len() - KEEP;
    let mut removed = 0;
    active.proposals.retain(|item| {
        if removed < excess && item.status != "pending" {
            removed += 1;
            false
        } else {
            true
        }
    });
}

/// Follows agent usage for funded guest sends until the share ends.
pub(crate) fn spawn_usage_listener(host: Weak<Host>, share_id: String) {
    let Ok(runtime) = tokio::runtime::Handle::try_current() else {
        return;
    };
    let Some(strong) = host.upgrade() else {
        return;
    };
    let mut events = strong.subscribe();
    drop(strong);
    runtime.spawn(async move {
        loop {
            let event = match events.recv().await {
                Ok(event) => event,
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
            };
            if event.event == super::owner::SHARE_ENDED
                && event.payload["shareId"].as_str() == Some(share_id.as_str())
            {
                return;
            }
            if event.event != "agents.event" {
                continue;
            }
            let Some(host) = host.upgrade() else { return };
            let payload = event.payload;
            let _ = tokio::task::spawn_blocking(move || host.funded_usage(&payload)).await;
        }
    });
}

impl Host {
    pub(crate) fn owner_propose(&self, params: AgentProposePrompt) -> Result<ShareProposal> {
        self.propose_prompt(None, params)
    }
    pub(crate) fn owner_resolve(&self, params: AgentResolveProposal) -> Result<ShareProposal> {
        self.resolve_proposal(None, params)
    }
    pub(crate) fn owner_proposals(&self, params: AgentListProposals) -> Result<ShareProposals> {
        self.list_proposals(None, params)
    }
}
