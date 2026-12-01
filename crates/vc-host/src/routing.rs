use super::{Host, Result, lock, store_error, validate_scope};
use vc_protocol::*;
use vc_routing::Candidate;

impl Host {
    pub(super) fn routing_policy(&self, params: RoutingScope) -> Result<RoutingPolicy> {
        validate_scope(&params.scope)?;
        if let Some(workspace) = params.scope.strip_prefix("workspace:") {
            return self.agents.effective_policy(workspace);
        }
        lock(&self.store)?
            .get_all("user")
            .map_err(store_error)?
            .remove(vc_routing::POLICY_KEY)
            .map(vc_routing::parse)
            .transpose()
            .map(Option::unwrap_or_default)
    }

    pub(super) fn routing_set(&self, params: RoutingSet) -> Result<RoutingPolicy> {
        vc_routing::validate(&params.policy)?;
        self.set(SetSettingParams {
            scope: params.scope,
            key: vc_routing::POLICY_KEY.into(),
            value: serde_json::to_value(&params.policy)
                .map_err(|_| RpcError::internal("Could not encode routing policy"))?,
        })?;
        Ok(params.policy)
    }

    pub(super) fn routing_recommend(&self, params: RoutingRecommend) -> Result<RoutingResult> {
        self.agents.root(&params.workspace_id)?;
        let policy = self.agents.effective_policy(&params.workspace_id)?;
        let adapters = tokio::runtime::Handle::current()
            .block_on(self.agents.adapters())?
            .adapters;
        let offer = match &params.session_id {
            Some(id) => Some(self.handoff_offer(id, &adapters)?),
            None => None,
        };
        let mut accounts = self.accounts.list()?;
        accounts.retain(|account| chat_provider(&account.provider));
        let availability = self.availability(&adapters, &accounts)?;
        let store = lock(&self.store)?;
        let (today, month) = store.metered_spend().map_err(store_error)?;
        let settings = store.get_all("user").map_err(store_error)?;
        let scoped = store
            .get_all(&format!("workspace:{}", params.workspace_id))
            .map_err(store_error)?;
        let preferred = scoped
            .get("agents.defaultAdapter")
            .or_else(|| settings.get("agents.defaultAdapter"))
            .and_then(|value| value.as_str())
            .unwrap_or("claude-code");
        // A provider whose current limit report says it refuses work is not recommended
        // until the reported reset.
        let limited = |id: &str| {
            availability
                .iter()
                .find(|a| a.adapter_id == id)
                .and_then(|a| a.limited_until)
                .and_then(|until| chrono::DateTime::from_timestamp(until as i64, 0))
                .map(|until| until.to_rfc3339())
        };
        let mut candidates = adapters
            .into_iter()
            .filter(|a| a.descriptor.kind != "http-api")
            .map(|a| {
                let id = a.descriptor.id;
                Candidate {
                    is_default: id == preferred,
                    limited_until: limited(&id),
                    adapter_id: id,
                    name: a.descriptor.name,
                    kind: a.descriptor.kind,
                    installed: a.status.installed,
                    auth_state: a.status.auth.state,
                    enabled: true,
                    metered: false,
                    local: false,
                    can_edit_files: true,
                    cheapest_known_input_price: None,
                    spend_today: 0.0,
                    spend_month: 0.0,
                }
            })
            .collect::<Vec<_>>();
        for account in accounts {
            let found = super::usage::account_auth(&account);
            let alias = account.alias;
            let price = store
                .provider_models(&account.id)
                .map_err(store_error)?
                .into_iter()
                .filter(|model| model.price_source.as_deref() == Some("provider"))
                .filter_map(|model| model.input_price_per_mtok)
                .fold(None, |best: Option<f64>, price| {
                    Some(best.map_or(price, |n| n.min(price)))
                });
            let id = format!("api:{}", account.id);
            candidates.push(Candidate {
                is_default: id == preferred,
                limited_until: limited(&id),
                adapter_id: id,
                name: alias,
                kind: "http-api".into(),
                installed: true,
                auth_state: found,
                enabled: account.enabled,
                metered: account.metered,
                local: matches!(account.provider.as_str(), "ollama" | "lmstudio")
                    || vc_providers::is_loopback_base(&account.base_url),
                can_edit_files: false,
                cheapest_known_input_price: price,
                spend_today: today,
                spend_month: month,
            });
        }
        let mut result = vc_routing::recommend(&params.task, &policy, &candidates);
        if let Some(offer) = offer {
            let (ranked, refused): (Vec<_>, Vec<_>) = result
                .ranked
                .into_iter()
                .partition(|row| offer(&row.adapter_id).is_none());
            for row in refused {
                result.excluded.push(RoutingExcluded {
                    reason: offer(&row.adapter_id).unwrap_or_default(),
                    adapter_id: row.adapter_id,
                    name: row.name,
                    metered: row.metered,
                });
            }
            result.ranked = ranked;
            // Routing already excludes agents that are not signed in. One whose sign-in
            // cannot be read stays offered ("sign-in state unknown"), after confirmed ones.
            let unknown = |id: &str| {
                candidates
                    .iter()
                    .any(|c| c.adapter_id == id && c.auth_state == AuthState::Unknown)
            };
            result.ranked.sort_by_key(|row| unknown(&row.adapter_id));
        }
        Ok(result)
    }

    /// The handoff offer's rule for one session: why an agent cannot take it over, or
    /// `None` when it can. The session's own agent and one whose manifest lacks a capability
    /// the session used are not offered.
    fn handoff_offer(
        &self,
        session_id: &str,
        adapters: &[AgentAdapterInfo],
    ) -> Result<impl Fn(&str) -> Option<String> + use<>> {
        let session = self.agents.session(session_id)?;
        let events = lock(&self.store)?
            .agent_events(session_id, Some(0), None, u32::MAX)
            .map_err(store_error)?;
        let edited = events.iter().any(|entry| {
            matches!(&entry.event, AgentEvent::ToolFinished { file_changes, .. } if !file_changes.is_empty())
        });
        let ran = events.iter().any(|entry| {
            matches!(&entry.event, AgentEvent::ToolStarted { name, .. }
                if vc_agents::handoff::is_shell_tool(name))
        });
        let manifests = adapters
            .iter()
            .map(|a| (a.descriptor.id.clone(), a.descriptor.capabilities.manifest))
            .collect::<std::collections::HashMap<_, _>>();
        Ok(move |id: &str| {
            if id == session.adapter_id {
                return Some("the session's current agent".into());
            }
            let manifest = manifests.get(id)?;
            [
                (edited, manifest.filesystem_operations, "file changes"),
                (ran, manifest.terminal_commands, "terminal commands"),
            ]
            .into_iter()
            .find(|(used, support, _)| *used && *support == CapabilitySupport::Unsupported)
            .map(|(_, _, label)| format!("does not support {label}, which this session used"))
        })
    }
}
