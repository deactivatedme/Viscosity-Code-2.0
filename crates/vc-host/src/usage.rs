use super::{Host, Result, lock, store_error};
use vc_protocol::*;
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
}
