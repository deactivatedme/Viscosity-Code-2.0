use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Clone, Debug, Deserialize, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct TimelineQuery {
    /// Absent: every workspace (the dashboard's activity across all agents).
    #[serde(default)]
    #[ts(optional)]
    pub workspace_id: Option<String>,
    #[ts(optional)]
    pub kinds: Option<Vec<String>>,
    #[ts(optional)]
    pub text: Option<String>,
    #[ts(optional)]
    pub session_id: Option<String>,
    #[ts(optional)]
    pub mission_id: Option<String>,
    #[ts(optional)]
    pub before: Option<String>,
    #[ts(optional)]
    pub before_id: Option<String>,
    #[ts(optional)]
    pub limit: Option<u32>,
}
#[derive(Clone, Debug, Deserialize, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct TimelineEntry {
    pub id: String,
    pub ts: String,
    pub kind: String,
    pub title: String,
    pub detail: Option<String>,
    pub session_id: Option<String>,
    pub mission_id: Option<String>,
    pub task_key: Option<String>,
    pub path: Option<String>,
    pub checkpoint_id: Option<String>,
    /// The workspace the entry belongs to; an all-workspace query mixes them.
    pub workspace_id: String,
}
#[derive(Clone, Debug, Deserialize, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct TimelineResult {
    pub entries: Vec<TimelineEntry>,
    pub has_more: bool,
}
