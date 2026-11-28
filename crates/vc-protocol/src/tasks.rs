use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use ts_rs::TS;

macro_rules! dto {
    ($name:ident { $($(#[$attr:meta])* $field:ident : $ty:ty),* $(,)? }) => {
        #[derive(Clone, Deserialize, Serialize, TS)]
        #[serde(rename_all = "camelCase")]
        #[ts(export)]
        pub struct $name { $($(#[$attr])* pub $field: $ty,)* }
    };
}

dto!(EnvironmentProfile {
    id: String, name: String, #[ts(optional)] shell_id: Option<String>,
    #[ts(optional)] cwd: Option<String>, #[ts(optional)] env: Option<BTreeMap<String, String>>,
    #[ts(optional)] tasks: Option<Vec<EnvironmentTask>>, #[ts(optional)] preferred_agent: Option<String>,
});
dto!(EnvironmentTask { id: String, label: String, argv: Vec<String>, #[ts(optional)] cwd: Option<String>, #[ts(optional)] kind: Option<EnvironmentTaskKind> });
dto!(TaskRun {
    workspace_id: String, argv: Vec<String>, #[ts(optional)] cwd: Option<String>,
    #[ts(optional)] env: Option<BTreeMap<String, String>>,
});
dto!(TaskRunId {
    task_run_id: String
});
dto!(TaskOutput {
    task_run_id: String,
    workspace_id: String,
    text: String
});
dto!(TaskExit { task_run_id: String, workspace_id: String, exit_code: Option<i32>, #[ts(type = "number")] duration_ms: u64 });
dto!(HealthRun { workspace_id: String, #[ts(optional)] task_ids: Option<Vec<String>> });
dto!(HealthHistory { workspace_id: String, #[ts(optional)] limit: Option<u32> });
dto!(HealthResult {
    #[ts(type = "number")] id: i64, workspace_id: String, task_id: String, label: String,
    kind: Option<EnvironmentTaskKind>, argv: Vec<String>, exit_code: Option<i32>,
    #[ts(type = "number")] duration_ms: u64, output_tail: String, started_at: String, trigger: String,
});

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum EnvironmentTaskKind {
    Build,
    Test,
    Lint,
    Other,
}

dto!(HealthFacts {
    changed_files: Option<u32>, ahead: Option<u32>, behind: Option<u32>, open_missions: u32,
});
dto!(HealthOverview { results: Vec<HealthResult>, facts: HealthFacts });
