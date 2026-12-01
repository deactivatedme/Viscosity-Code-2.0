//! The audit record (ARCHITECTURE 12.2): append-only rows of security-relevant decisions.
use serde::{Deserialize, Serialize};
use serde_json::Value;
use ts_rs::TS;

/// User setting: rows older than this many days are pruned (floor 30, default 365).
pub const AUDIT_RETENTION_DAYS: &str = "audit.retentionDays";
/// User setting: the newest this many rows are kept (floor 10000, default 100000).
pub const AUDIT_MAX_ROWS: &str = "audit.maxRows";
pub const AUDIT_RETENTION_DAYS_RANGE: (u64, u64) = (30, 3650);
pub const AUDIT_MAX_ROWS_RANGE: (u64, u64) = (10_000, 1_000_000);
pub const AUDIT_RETENTION_DAYS_DEFAULT: u64 = 365;
pub const AUDIT_MAX_ROWS_DEFAULT: u64 = 100_000;

#[derive(Clone, Debug, Deserialize, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct AuditEntry {
    #[ts(type = "number")]
    pub id: i64,
    pub ts: String,
    /// `user`, `host` or `guest:<id>`.
    pub actor: String,
    /// What was decided, e.g. `agent.permission`, `git.discard`, `credential.create`.
    pub action: String,
    /// What it was decided about (a session, a repository, a server, an account id).
    pub subject: String,
    /// `allow`, `deny`, `approved`, `rejected`, `executed`, `failed`, `withheld`, ...
    pub decision: String,
    /// Redacted JSON; never a secret value.
    pub detail: Value,
    pub session_id: Option<String>,
    pub workspace_id: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct AuditQuery {
    /// Exact action names; absent or empty: every action.
    #[serde(default)]
    #[ts(optional)]
    pub actions: Option<Vec<String>>,
    /// `user`, `host`, or a `guest:<id>`; `guest` matches every guest.
    #[serde(default)]
    #[ts(optional)]
    pub actor: Option<String>,
    /// Inclusive lower bound on `ts` (RFC 3339).
    #[serde(default)]
    #[ts(optional)]
    pub from: Option<String>,
    /// Exclusive upper bound on `ts` (RFC 3339).
    #[serde(default)]
    #[ts(optional)]
    pub to: Option<String>,
    /// Substring of the action, subject, decision or detail.
    #[serde(default)]
    #[ts(optional)]
    pub text: Option<String>,
    #[serde(default)]
    #[ts(optional)]
    pub session_id: Option<String>,
    /// Cursor: only rows with a lower id (the last id of the previous page).
    #[serde(default)]
    #[ts(optional, type = "number")]
    pub before_id: Option<i64>,
    /// 1-1000, default 200.
    #[serde(default)]
    #[ts(optional)]
    pub limit: Option<u32>,
}

#[derive(Clone, Debug, Deserialize, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct AuditResult {
    pub entries: Vec<AuditEntry>,
    pub has_more: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct AuditExport {
    /// JSON array of the matching entries, newest first, at most 50000 (cursor and limit
    /// are ignored).
    pub content: String,
    pub count: u32,
    /// More entries matched than the export carries: narrow the filters to export the rest.
    #[serde(default)]
    pub truncated: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct AuditRetention {
    pub retention_days: u32,
    #[ts(type = "number")]
    pub max_rows: u64,
    pub min_retention_days: u32,
    #[ts(type = "number")]
    pub min_rows: u64,
    #[ts(type = "number")]
    pub rows: u64,
    pub oldest: Option<String>,
}
