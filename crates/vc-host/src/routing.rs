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
        let mut accounts = self.accounts.list()?;
        accounts.retain(|account| chat_provider(&account.provider));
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
        let mut candidates = adapters
            .into_iter()
            .filter(|a| a.descriptor.kind != "http-api")
            .map(|a| {
                let id = a.descriptor.id;
                Candidate {
                    is_default: id == preferred,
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
            let alias = account.alias;
            let last_check = account
                .status
                .as_ref()
                .filter(|status| status.checked_at >= account.updated_at);
            let found = if last_check
                .is_some_and(|status| status.state == AccountStatusKind::AuthFailed)
                || account.auth_method != AccountAuth::None && !account.has_secret
            {
                AuthState::Unauthenticated
            } else if account.auth_method == AccountAuth::None
                || last_check.is_some_and(|status| status.state == AccountStatusKind::Ok)
            {
                AuthState::Authenticated
            } else {
                AuthState::Unknown
            };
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
        Ok(vc_routing::recommend(&params.task, &policy, &candidates))
    }
}
