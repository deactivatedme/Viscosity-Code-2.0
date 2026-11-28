use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum CheckpointReason {
    Manual,
    BeforeAgentTurn,
    BeforeRestore,
    BeforeMerge,
}

macro_rules! dto {
    ($name:ident { $($(#[$attr:meta])* $field:ident : $ty:ty),* $(,)? }) => {
        #[derive(Clone, Debug, Deserialize, Serialize, TS)]
        #[serde(rename_all = "camelCase")]
        #[ts(export)]
        pub struct $name { $($(#[$attr])* pub $field: $ty,)* }
    };
}
dto!(Checkpoint {
    id: String, workspace_id: String, commit_sha: String, tree_sha: String,
    name: Option<String>, reason: CheckpointReason, session_id: Option<String>,
    mission_id: Option<String>, note: Option<String>, files: u32, created_at: String,
    pinned: bool, git_head: Option<String>, git_branch: Option<String>, git_dirty: Option<bool>,
    #[ts(type = "number | null")] turn_seq: Option<u64>,
});
dto!(CheckpointCreate {
    workspace_id: String, reason: CheckpointReason, #[ts(optional)] name: Option<String>,
    #[ts(optional)] session_id: Option<String>, #[ts(optional)] mission_id: Option<String>, #[ts(optional)] note: Option<String>,
});
dto!(CheckpointId { id: String });
dto!(CheckpointRename { id: String, name: Option<String> });
dto!(CheckpointPin {
    id: String,
    pinned: bool
});
dto!(CheckpointDelete { id: String, #[ts(optional)] force: Option<bool> });
dto!(CheckpointDiff {
    id: String,
    against: String
});
dto!(CheckpointPath {
    id: String,
    path: String
});
dto!(CheckpointFile { content: Option<String>, binary: bool });
dto!(CheckpointChange { path: String, status: String, additions: Option<u32>, deletions: Option<u32>, binary: bool });
dto!(CheckpointChanges { files: Vec<CheckpointChange> });
dto!(CheckpointRestore {
    id: String, #[ts(optional)] paths: Option<Vec<String>>, confirm: bool,
    #[ts(optional)] dirty_paths: Option<Vec<String>>,
    #[ts(optional)] discard_unsaved_buffers: Option<bool>,
});
dto!(CheckpointRestored {
    restored: u32, removed: u32, not_removed: Vec<String>, safety_checkpoint_id: String,
});
dto!(CheckpointTurn {
    #[ts(type = "number")]
    seq: u64,
    checkpoint_id: String
});
dto!(CheckpointsChanged {
    workspace_id: String
});
