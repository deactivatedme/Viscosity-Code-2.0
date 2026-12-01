use serde::{Deserialize, Serialize};
use ts_rs::TS;

macro_rules! states {
    ($name:ident { $($state:ident),* }) => {
        #[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
        #[serde(rename_all = "snake_case")]
        #[ts(export)]
        pub enum $name { $($state),* }
    };
}
states!(MissionStatus {
    Planning,
    AwaitingPlanApproval,
    Running,
    Paused,
    Completed,
    NeedsAttention,
    Failed,
    Cancelled
});
states!(MissionTaskStatus {
    Pending,
    Ready,
    Implementing,
    Validating,
    Reviewing,
    AwaitingMergeApproval,
    Merging,
    Merged,
    Conflict,
    Failed,
    ChangesRequested,
    Cancelled,
    Interrupted
});
states!(MissionFinishAction {
    MergeIntoBase,
    KeepBranch,
    Discard
});
states!(ReviewVerdict {
    Approve,
    RequestChanges
});
states!(FindingSeverity {
    Blocker,
    Major,
    Minor
});

payload!(Role { adapter_id: String, model: Option<String>, permission_mode: String, instructions: Option<String> });
payload!(Crew { planner: Role, implementers: Vec<Role>, reviewer: Option<Role> });
payload!(CrewRecord {
    id: String,
    name: String,
    crew: Crew,
    created_at: String,
    updated_at: String
});
payload!(CrewList { crews: Vec<CrewRecord> });
payload!(CrewSaveParams { #[ts(optional)] id: Option<String>, name: String, crew: Crew });
payload!(CrewId { id: String });

fn two() -> u32 {
    2
}
fn yes() -> bool {
    true
}
fn one() -> u32 {
    1
}
fn timeout() -> u32 {
    600
}
payload!(MissionValidation { argv: Vec<String>, #[serde(default = "timeout")] timeout_secs: u32 });
payload!(MissionOptions {
    #[serde(default = "two")] max_parallel: u32,
    #[serde(default = "yes")] approve_plan: bool,
    #[serde(default = "yes")] approve_merges: bool,
    validation: Option<MissionValidation>,
    #[serde(default = "one")] max_review_rounds: u32,
    // Absent in missions created before these options existed: `MissionOptions::turn_timeout`
    // and `auto_retries` give the defaults.
    #[serde(default, skip_serializing_if = "Option::is_none")] planner_timeout_secs: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")] implementer_timeout_secs: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")] reviewer_timeout_secs: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")] max_auto_retries: Option<u32>,
});

/// Default turn timeouts (seconds) per role: planner, implementer, reviewer.
pub const TURN_TIMEOUTS: [u32; 3] = [900, 3600, 900];

impl MissionOptions {
    /// The turn timeout in seconds for a role (0 planner, 1 implementer, 2 reviewer).
    pub fn turn_timeout(&self, role: usize) -> u32 {
        [
            self.planner_timeout_secs,
            self.implementer_timeout_secs,
            self.reviewer_timeout_secs,
        ][role]
            .unwrap_or(TURN_TIMEOUTS[role])
    }
    /// Automatic retries of a task after a transient failure (process exit, timeout,
    /// unreachable); none unless the mission asks.
    pub fn auto_retries(&self) -> u32 {
        self.max_auto_retries.unwrap_or(0)
    }
}

/// What finishes a task: its own validation command exits with 0, or a review approves it
/// (the reviewer's verdict; without a reviewer, the user's merge approval).
#[derive(Clone, Debug, Deserialize, Serialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[ts(export)]
pub enum MissionCompletion {
    Validation(MissionValidation),
    ReviewApproval,
}

/// What the user (or the planner) states about one task. Every field is optional.
#[derive(Clone, Debug, Default, Deserialize, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct MissionTaskSpec {
    /// Adapter, model and permission mode for this task, instead of the crew's rotation.
    #[serde(default)]
    pub assignee: Option<Role>,
    /// Repository-relative paths the task may change (a directory covers what is below it).
    #[serde(default)]
    pub scope: Vec<String>,
    #[serde(default)]
    pub interfaces: Vec<String>,
    #[serde(default)]
    pub acceptance: Vec<String>,
    /// Repository-relative documentation paths.
    #[serde(default)]
    pub docs: Vec<String>,
    #[serde(default)]
    pub completion: Option<MissionCompletion>,
    /// Ready tasks start highest priority first, then in plan order.
    #[serde(default)]
    pub priority: i32,
}

impl MissionTaskSpec {
    pub fn is_empty(&self) -> bool {
        self.assignee.is_none()
            && self.scope.is_empty()
            && self.interfaces.is_empty()
            && self.acceptance.is_empty()
            && self.docs.is_empty()
            && self.completion.is_none()
            && self.priority == 0
    }
}
payload!(Mission {
    id: String, workspace_id: String, title: String, goal: String, status: MissionStatus,
    base_ref: String, base_sha: String, integration_branch: String, integration_worktree: String,
    crew: Crew, options: MissionOptions, plan_raw: Option<String>, error: Option<String>,
    created_at: String, updated_at: String, planner_session_id: Option<String>,
    finish_action: Option<MissionFinishAction>, merged: u32, total: u32,
});
payload!(MissionPlanStep {
    key: String, title: String, description: String, depends_on: Vec<String>, files: Vec<String>,
    #[serde(default, skip_serializing_if = "MissionTaskSpec::is_empty")] spec: MissionTaskSpec,
});
payload!(MissionValidationResult {
    command: Vec<String>, exit_code: Option<i32>, output_tail: String,
    #[ts(type = "number")] duration_ms: u64, timed_out: bool,
});
payload!(ReviewFinding {
    severity: FindingSeverity,
    file: String,
    line: u32,
    message: String
});
payload!(MissionReview { verdict: ReviewVerdict, findings: Vec<ReviewFinding> });
payload!(MissionTask {
    key: String, position: u32, title: String, description: String, depends_on: Vec<String>, files: Vec<String>,
    status: MissionTaskStatus, round: u32, implementer_index: Option<u32>,
    session_id: Option<String>, review_session_id: Option<String>, worktree_path: Option<String>, branch: Option<String>,
    commit_sha: Option<String>, merge_sha: Option<String>, validation: Option<MissionValidationResult>,
    review: Option<MissionReview>, error: Option<String>, started_at: Option<String>, finished_at: Option<String>,
    base_sha: Option<String>, summary: Option<String>, waiting_for_permission: bool, conflicts: Vec<String>,
    #[serde(default)] spec: MissionTaskSpec,
    /// Automatic retries used after transient failures.
    #[serde(default)] auto_retries: u32,
    /// Changed paths outside `spec.scope`; they block the merge until the user accepts them.
    #[serde(default)] out_of_scope: Vec<String>,
    #[serde(default)] out_of_scope_accepted: bool,
    /// Sessions that worked on the task before it was reassigned, oldest first.
    #[serde(default)] previous_sessions: Vec<String>,
});
payload!(MissionEntry { #[ts(type = "number")] seq: u64, ts: String, task_key: Option<String>, kind: String, message: String });
payload!(MissionPassport {
    passport: crate::HandoffPackage,
    markdown: String
});
payload!(MissionCreateParams {
    workspace_id: String, #[ts(optional)] title: Option<String>, goal: String,
    #[ts(optional)] base_ref: Option<String>, crew: Crew, options: MissionOptions,
    #[ts(optional)] confirm_metered: Option<Vec<String>>,
    /// Tasks written by the user: no planner turn runs.
    #[ts(optional)] tasks: Option<Vec<MissionPlanStep>>,
});
payload!(MissionWorkspace {
    workspace_id: String
});
payload!(MissionList { missions: Vec<Mission> });
payload!(MissionId { mission_id: String });
payload!(MissionDetails { mission: Mission, tasks: Vec<MissionTask>, log: Vec<MissionEntry> });
payload!(MissionPlanParams { mission_id: String, tasks: Vec<MissionPlanStep> });
payload!(MissionTaskParams {
    mission_id: String,
    key: String
});
payload!(MissionRejectParams {
    mission_id: String,
    key: String,
    feedback: String
});
payload!(MissionReassignParams {
    mission_id: String, key: String, role: Role, reason: String,
    #[ts(optional)] confirm_metered: Option<bool>,
});
payload!(MissionConfirmTaskParams { mission_id: String, key: String, #[ts(optional)] confirm: Option<bool> });
states!(MissionQueueKind {
    PlanApproval,
    MergeApproval,
    OutOfScope,
    Permission
});
payload!(MissionQueueItem {
    kind: MissionQueueKind, mission_id: String, mission_title: String, workspace_id: String,
    task_key: Option<String>, task_title: Option<String>, session_id: Option<String>, detail: String,
});
payload!(MissionQueue { items: Vec<MissionQueueItem> });
payload!(MissionFinishParams { mission_id: String, action: MissionFinishAction, #[ts(optional)] confirm: Option<bool> });
payload!(MissionDeleteParams { mission_id: String, #[ts(optional)] confirm: Option<bool> });
payload!(MissionChanged { mission: Mission });
payload!(MissionTaskChanged {
    mission_id: String,
    task: MissionTask
});
payload!(MissionLogChanged {
    mission_id: String,
    entry: MissionEntry
});
