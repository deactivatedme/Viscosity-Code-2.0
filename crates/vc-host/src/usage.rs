use super::{Host, Result, lock, store_error};
use std::{path::PathBuf, time::Duration};
use vc_agents::adapters::codex_app_server;
use vc_protocol::*;

/// How long a Codex app-server read may take, start to close.
const CODEX_READ: Duration = Duration::from_secs(20);

/// Sign-in state of an API account from what the host knows: a stored key and the last
/// connection check made since the account last changed.
pub(super) fn account_auth(account: &ProviderAccount) -> AuthState {
    let last_check = account
        .status
        .as_ref()
        .filter(|status| status.checked_at >= account.updated_at);
    if last_check.is_some_and(|status| status.state == AccountStatusKind::AuthFailed)
        || account.auth_method != AccountAuth::None && !account.has_secret
    {
        AuthState::Unauthenticated
    } else if account.auth_method == AccountAuth::None
        || last_check.is_some_and(|status| status.state == AccountStatusKind::Ok)
    {
        AuthState::Authenticated
    } else {
        AuthState::Unknown
    }
}

impl Host {
    pub(super) fn usage_summary(&self, p: UsageSummaryParams) -> Result<UsageSummary> {
        lock(&self.store)?.usage_summary(p).map_err(store_error)
    }
    pub(super) fn usage_daily(&self, p: UsageDailyParams) -> Result<UsageDaily> {
        if !(1..=90).contains(&p.days) {
            return Err(RpcError::invalid_params("Choose 1–90 days"));
        }
        lock(&self.store)?.usage_daily(p.days).map_err(store_error)
    }
    pub(super) fn usage_active(&self, _: Empty) -> Result<UsageActive> {
        lock(&self.store)?
            .active_usage_sessions()
            .map_err(store_error)
    }
    pub(super) fn usage_limits(&self, _: Empty) -> Result<UsageLimits> {
        lock(&self.store)?.usage_limits().map_err(store_error)
    }
    pub(super) fn usage_clear(&self, p: UsageClear) -> Result<Empty> {
        if !p.confirm {
            return Err(RpcError::invalid_params("Confirm clearing all usage data"));
        }
        lock(&self.store)?.clear_usage().map_err(store_error)?;
        Ok(Empty {})
    }

    /// Reads Codex's account and plan limits through `codex app-server` and keeps the
    /// limits as Codex's latest report.
    pub(super) fn usage_codex(&self, _: Empty) -> Result<CodexAccount> {
        let requested = lock(&self.store)?
            .get_all("user")
            .map_err(store_error)?
            .get("agents.codex.executable")
            .and_then(|value| value.as_str())
            .filter(|path| !path.trim().is_empty())
            .map(PathBuf::from);
        let read_at = vc_store::now();
        let Some(path) = codex_app_server::executable(requested.as_deref()) else {
            return Ok(CodexAccount {
                read_at,
                installed: false,
                signed_in: None,
                method: None,
                plan: None,
                limits: Vec::new(),
                problem: Some("Codex executable was not found".into()),
            });
        };
        let read = tokio::runtime::Handle::current()
            .block_on(codex_app_server::read(&path, CODEX_READ, &read_at));
        // A completed read is Codex's whole report: earlier windows it no longer names go.
        if read.complete {
            lock(&self.store)?
                .replace_limits(codex_app_server::ADAPTER_ID, &read.limits)
                .map_err(store_error)?;
        }
        Ok(CodexAccount {
            read_at,
            installed: true,
            signed_in: read.signed_in,
            method: read.method,
            plan: read.plan,
            limits: read.limits,
            problem: read.problem,
        })
    }

    pub(super) fn usage_availability(&self, _: Empty) -> Result<ProviderAvailabilities> {
        let adapters = tokio::runtime::Handle::current()
            .block_on(self.agents.adapters())?
            .adapters;
        let mut accounts = self.accounts.list()?;
        accounts.retain(|account| chat_provider(&account.provider));
        Ok(ProviderAvailabilities {
            providers: self.availability(&adapters, &accounts)?,
        })
    }

    /// One status per agent adapter and API account, from facts: installed, signed in, the
    /// current limit report, the last rate-limit refusal and the last successful turn.
    pub(super) fn availability(
        &self,
        adapters: &[AgentAdapterInfo],
        accounts: &[ProviderAccount],
    ) -> Result<Vec<ProviderAvailability>> {
        let (limits, facts) = {
            let store = lock(&self.store)?;
            (
                store.usage_limits().map_err(store_error)?.limits,
                store.adapter_facts().map_err(store_error)?,
            )
        };
        let entries = adapters
            .iter()
            .filter(|a| a.descriptor.kind != "http-api")
            .map(|a| {
                (
                    a.descriptor.id.clone(),
                    a.status.installed,
                    a.status.auth.state,
                )
            })
            .chain(
                accounts
                    .iter()
                    .map(|a| (format!("api:{}", a.id), true, account_auth(a))),
            );
        Ok(entries
            .map(|(adapter_id, installed, auth)| {
                let key = limit_key(&adapter_id);
                let exhausted = limits.iter().filter(|limit| {
                    limit_key(&limit.adapter_id) == key
                        && limit_exhausted(limit.status.as_deref(), limit.utilization)
                });
                let limited_until = exhausted
                    .clone()
                    .filter(|limit| limit.current)
                    .filter_map(|limit| limit.resets_at)
                    .reduce(f64::max);
                let shared = facts.iter().filter(|(id, _)| limit_key(id) == key);
                let last_rate_limit_at = exhausted
                    .map(|limit| limit.observed_at.clone())
                    .chain(
                        shared
                            .clone()
                            .filter_map(|(_, f)| f.last_rate_limit_error_at.clone()),
                    )
                    .max();
                let last_success_at = shared.filter_map(|(_, f)| f.last_success_at.clone()).max();
                let state = if !installed {
                    AvailabilityState::NotInstalled
                } else if auth == AuthState::Unauthenticated {
                    AvailabilityState::SignedOut
                } else if limited_until.is_some() {
                    AvailabilityState::RateLimited
                } else if auth == AuthState::Authenticated {
                    AvailabilityState::Available
                } else {
                    AvailabilityState::Unknown
                };
                ProviderAvailability {
                    adapter_id,
                    state,
                    installed,
                    auth,
                    limited_until,
                    last_rate_limit_at,
                    last_success_at,
                }
            })
            .collect())
    }
}
