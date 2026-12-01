//! The audit record (ARCHITECTURE 12.2): written by the host at the point of decision, read
//! by `audit.query`, exported by `audit.export`, pruned in the background by retention.
use super::{Host, Result, lock, store_error};
use serde_json::{Value, json};
use std::{sync::Arc, time::Duration};
use vc_protocol::*;
use vc_store::AuditRecord;

pub(crate) const USER: &str = "user";
pub(crate) const HOST: &str = "host";

/// How often retention runs after the first pass at start.
const PRUNE_EVERY: Duration = Duration::from_secs(60 * 60);
/// The most rows one export carries, newest first; the store lock is held while they are
/// read, and the whole export travels in one reply.
pub(crate) const EXPORT_LIMIT: u32 = if cfg!(test) { 3 } else { 50_000 };

/// A query the store refused (an unparsable time bound) is the caller's mistake.
fn query_error(error: vc_store::StoreError) -> RpcError {
    match error {
        vc_store::StoreError::InvalidQuery(message) => RpcError::invalid_params(message),
        error => store_error(error),
    }
}

impl Host {
    /// Records a decision. A decision that cannot be recorded is not carried out: the caller
    /// returns this error before acting.
    pub(crate) fn record(&self, record: AuditRecord) -> Result<()> {
        lock(&self.store)?.audit(&record).map_err(store_error)
    }

    /// Records an operation the user confirmed, with how it ended, and returns its result.
    /// The row is written after the operation, so it can say how it ended: when that write
    /// fails the operation has already happened, and its own result is returned (reporting
    /// a failure would invite a retry that repeats it) while the lost row is logged.
    pub(crate) fn audited<T>(
        &self,
        action: &str,
        subject: &str,
        detail: Value,
        run: impl FnOnce() -> Result<T>,
    ) -> Result<T> {
        self.audited_as(action, detail, run, |_, _| subject.to_owned(), subject)
    }

    /// `audited` whose subject and further detail come from the operation's result (`named`),
    /// or are `failed_subject` when it failed.
    pub(crate) fn audited_as<T>(
        &self,
        action: &str,
        mut detail: Value,
        run: impl FnOnce() -> Result<T>,
        named: impl FnOnce(&T, &mut Value) -> String,
        failed_subject: &str,
    ) -> Result<T> {
        let result = run();
        let subject = match &result {
            Ok(value) => named(value, &mut detail),
            Err(error) => {
                detail["error"] = error.message.clone().into();
                failed_subject.to_owned()
            }
        };
        let subject = subject.as_str();
        let decision = if result.is_ok() { "executed" } else { "failed" };
        if let Err(error) = self.record(AuditRecord::new(USER, action, subject, decision, detail)) {
            tracing::error!(%error, action, decision, "The audit record of a completed operation could not be written");
        }
        result
    }

    /// Records this daemon starting or stopping (`started` / `stopped`), actor `host`.
    pub fn record_daemon(&self, decision: &str, detail: Value) -> Result<()> {
        self.record(AuditRecord::new(
            HOST,
            "daemon.lifecycle",
            &self.instance_id,
            decision,
            detail,
        ))
    }

    fn retention(&self) -> Result<(u32, u64)> {
        let user = lock(&self.store)?.get_all("user").map_err(store_error)?;
        let read = |key: &str, (min, max): (u64, u64), default: u64| {
            user.get(key)
                .and_then(Value::as_u64)
                .map_or(default, |value| value.clamp(min, max))
        };
        Ok((
            read(
                AUDIT_RETENTION_DAYS,
                AUDIT_RETENTION_DAYS_RANGE,
                AUDIT_RETENTION_DAYS_DEFAULT,
            ) as u32,
            read(AUDIT_MAX_ROWS, AUDIT_MAX_ROWS_RANGE, AUDIT_MAX_ROWS_DEFAULT),
        ))
    }

    pub(crate) fn audit_prune(&self) -> Result<usize> {
        let (days, rows) = self.retention()?;
        lock(&self.store)?
            .audit_prune(days, rows)
            .map_err(store_error)
    }

    pub(super) fn watch_audit(host: &Arc<Self>) {
        let weak = Arc::downgrade(host);
        tokio::spawn(async move {
            loop {
                let Some(host) = weak.upgrade() else { break };
                match tokio::task::spawn_blocking(move || host.audit_prune()).await {
                    Ok(Ok(0)) => {}
                    Ok(Ok(removed)) => tracing::info!(removed, "Audit retention pruned rows"),
                    Ok(Err(error)) => tracing::warn!(%error, "Audit retention failed"),
                    Err(_) => break,
                }
                tokio::time::sleep(PRUNE_EVERY).await;
            }
        });
    }

    pub(super) fn audit_query(&self, params: AuditQuery) -> Result<AuditResult> {
        let limit = params.limit.unwrap_or(200).clamp(1, 1000);
        lock(&self.store)?
            .audit_query(&params, Some(limit))
            .map_err(query_error)
    }

    pub(super) fn audit_export(&self, params: AuditQuery) -> Result<AuditExport> {
        let params = AuditQuery {
            before_id: None,
            ..params
        };
        let AuditResult { entries, has_more } = lock(&self.store)?
            .audit_query(&params, Some(EXPORT_LIMIT))
            .map_err(query_error)?;
        let count = u32::try_from(entries.len()).unwrap_or(EXPORT_LIMIT);
        let content = serde_json::to_string_pretty(&entries)
            .map_err(|error| RpcError::internal(error.to_string()))?;
        Ok(AuditExport {
            content,
            count,
            truncated: has_more,
        })
    }

    pub(super) fn audit_retention(&self, _: Empty) -> Result<AuditRetention> {
        let (retention_days, max_rows) = self.retention()?;
        let (rows, oldest) = lock(&self.store)?.audit_size().map_err(store_error)?;
        Ok(AuditRetention {
            retention_days,
            max_rows,
            min_retention_days: AUDIT_RETENTION_DAYS_RANGE.0 as u32,
            min_rows: AUDIT_MAX_ROWS_RANGE.0,
            rows,
            oldest,
        })
    }
}

/// Settings validation: the floors are stated in the UI and never undercut.
pub(crate) fn validate_setting(scope: &str, key: &str, value: &Value) -> Result<()> {
    let range = match key {
        AUDIT_RETENTION_DAYS => AUDIT_RETENTION_DAYS_RANGE,
        AUDIT_MAX_ROWS => AUDIT_MAX_ROWS_RANGE,
        _ => return Ok(()),
    };
    if scope == "user"
        && value
            .as_u64()
            .is_some_and(|value| (range.0..=range.1).contains(&value))
    {
        Ok(())
    } else {
        Err(RpcError::invalid_params(format!(
            "{key} is a user setting and must be a whole number from {} to {}",
            range.0, range.1
        ))
        .with_details(json!({"min": range.0, "max": range.1})))
    }
}
