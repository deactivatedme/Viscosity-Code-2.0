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
});
payload!(Mission {
    id: String, workspace_id: String, title: String, goal: String, status: MissionStatus,
    base_ref: String, base_sha: String, integration_branch: String, integration_worktree: String,
    crew: Crew, options: MissionOptions, plan_raw: Option<String>, error: Option<String>,
    created_at: String, updated_at: String, planner_session_id: Option<String>,
    finish_action: Option<MissionFinishAction>, merged: u32, total: u32,
});
payload!(MissionPlanStep {
    key: String, title: String, description: String, depends_on: Vec<String>, files: Vec<String>,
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
});
payload!(MissionEntry { #[ts(type = "number")] seq: u64, ts: String, task_key: Option<String>, kind: String, message: String });
payload!(PassportTask {
    key: String,
    title: String,
    description: String
});
payload!(PassportRepository {
    base_ref: String,
    branch: String,
    head: String
});
payload!(PassportCompleted { task: String, summary: String, commit: String, files_changed: Vec<String> });
payload!(PassportChanges {
    stat: String,
    patch: String
});
payload!(ContextPassport {
    version: u32, objective: String, task: PassportTask, repository: PassportRepository,
    relevant_files: Vec<String>, completed_work: Vec<PassportCompleted>, changes: PassportChanges,
    decisions: Vec<String>, outstanding_problems: Vec<String>, test_results: Option<MissionValidationResult>,
    review_findings: Vec<ReviewFinding>, constraints: Vec<String>, next_action: String,
});
payload!(MissionPassport {
    passport: ContextPassport,
    markdown: String
});
payload!(MissionCreateParams {
    workspace_id: String, #[ts(optional)] title: Option<String>, goal: String,
    #[ts(optional)] base_ref: Option<String>, crew: Crew, options: MissionOptions,
    #[ts(optional)] confirm_metered: Option<Vec<String>>,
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
