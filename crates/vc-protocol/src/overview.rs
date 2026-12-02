//! `agents.overview`: one summary row per agent the host knows to be active or recently
//! finished, across standalone sessions, missions, arenas, shadow reviews and Devin.
use crate::{
    AgentPermissionOption, GitChangedFile, MissionValidationResult, Provenance, ReviewVerdict,
    SessionLifecycle,
};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

// A page of the overview, newest agent first. `ids` asks for those rows only (unpaged, at
// most 200): a client refreshes the rows an `agents.overviewChanged` named.
payload!(AgentOverviewParams {
    #[serde(default)] #[ts(optional)] before: Option<String>,
    #[serde(default)] #[ts(optional)] before_id: Option<String>,
    #[serde(default)] #[ts(optional)] limit: Option<u32>,
    #[serde(default)] #[ts(optional)] ids: Option<Vec<String>>,
    /// Only this workspace's agents (Devin cloud sessions belong to none and are left out).
    #[serde(default)] #[ts(optional)] workspace_id: Option<String>,
});

/// What an overview row stands for.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum AgentSource {
    Standalone,
    Mission,
    Arena,
    Review,
    Devin,
}

/// A step of a pipeline the host runs. Only mission tasks and arena contestants have one.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum MilestoneStep {
    TurnStarted,
    FirstOutput,
    Committed,
    Validated,
    Reviewed,
    Merged,
}

payload!(AgentMilestone {
    step: MilestoneStep,
    reached: bool,
    /// The validation command's exit code (`null` when it timed out or has not run).
    exit_code: Option<i32>,
    verdict: Option<ReviewVerdict>,
});

// A recorded tool call, command or file edit, newest first.
payload!(AgentAction {
    #[ts(type = "number")]
    seq: u64,
    ts: String,
    /// `command`, `tool` or `file_edit`.
    kind: String,
    title: String,
});

// The working tree of the agent's directory against `base`, with untracked files (status
// `?`). `root` is the directory Git ran in; paths are relative to it.
payload!(AgentFiles {
    root: String,
    base: String,
    files: Vec<GitChangedFile>,
    /// More changed files than listed.
    truncated: bool,
});

payload!(AgentPendingPermission {
    request_id: String,
    title: String,
    options: Vec<AgentPermissionOption>,
});

// Usage the agent's turns reported, summed. `null` fields were not reported.
payload!(AgentUsageTotals {
    #[ts(type = "number | null")] input_tokens: Option<u64>,
    #[ts(type = "number | null")] output_tokens: Option<u64>,
    cost_usd: Option<f64>,
    cost_provenance: Option<Provenance>,
    /// Devin ACUs as the vendor reported them.
    acus: Option<f64>,
});

payload!(AgentOverviewRow {
    /// The session id, or `devin:<accountId>:<sessionId>` for a Devin cloud session.
    id: String,
    source: AgentSource,
    /// Mission sessions: `planner`, `implementer` or `reviewer`.
    role: Option<String>,
    session_id: Option<String>,
    workspace_id: Option<String>,
    workspace_name: Option<String>,
    adapter_id: String,
    adapter_name: Option<String>,
    /// `native-cli`, `acp`, `http-api` or `cloud-api`.
    integration: Option<String>,
    model: Option<String>,
    task: Option<String>,
    /// The host's machine name, or "Devin cloud".
    environment: Option<String>,
    cwd: Option<String>,
    worktree: Option<String>,
    branch: Option<String>,
    lifecycle: Option<SessionLifecycle>,
    /// A Devin session's own status words.
    status_detail: Option<String>,
    mission_id: Option<String>,
    mission_title: Option<String>,
    mission_status: Option<String>,
    task_key: Option<String>,
    arena_id: Option<String>,
    url: Option<String>,
    actions: Vec<AgentAction>,
    /// `null` when the directory could not be asked (gone, not a repository, outside the roots).
    files: Option<AgentFiles>,
    /// `null` when the agent has no pipeline: its state is all there is.
    milestones: Option<Vec<AgentMilestone>>,
    turn_started_at: Option<String>,
    turn_ended_at: Option<String>,
    last_error: Option<String>,
    usage: Option<AgentUsageTotals>,
    validation: Option<MissionValidationResult>,
    pending_permission: Option<AgentPendingPermission>,
    created_at: String,
    updated_at: Option<String>,
});

payload!(AgentOverview { rows: Vec<AgentOverviewRow>, has_more: bool });

// Rows whose facts changed: these sessions (or Devin rows), and every row of these missions
// and arenas. `reload`: the host lost track of some changes; read the overview again.
payload!(AgentOverviewChanged {
    ids: Vec<String>,
    mission_ids: Vec<String>,
    arena_ids: Vec<String>,
    reload: bool,
});
