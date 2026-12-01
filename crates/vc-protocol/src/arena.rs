use crate::{AgentEvent, MissionValidation, MissionValidationResult};
use serde::{Deserialize, Serialize};
use ts_rs::TS;
macro_rules! dto {
    ($name:ident { $($(#[$attr:meta])* $field:ident: $ty:ty),* $(,)? }) => {
        #[derive(Clone,Debug,Deserialize,Serialize,TS)]
        #[serde(rename_all="camelCase")]
        #[ts(export)]
        pub struct $name { $($(#[$attr])* pub $field: $ty,)* }
    };
}
dto!(ArenaOptions { workspace_id:String,prompt:String,contestants:Vec<ArenaCandidate>,#[ts(optional)] validation:Option<MissionValidation> });
dto!(ArenaCandidate { adapter_id:String,#[ts(optional)] model:Option<String>,permission_mode:String });
dto!(ArenaId { arena_id: String });
dto!(ArenaPick { arena_id:String,contestant:u32,#[ts(optional)] note:Option<String> });
dto!(ArenaMerge {
    arena_id: String,
    contestant: u32,
    /// The merge changes the current branch of the workspace: refused unless `true`.
    #[ts(optional)] confirm: Option<bool>
});
dto!(ArenaCleanup { arena_id:String,#[ts(optional)] confirm:Option<bool> });
dto!(ArenaScoreQuery { #[ts(optional)] workspace_id:Option<String> });
dto!(ArenaSummary {
    id:String,workspace_id:String,prompt:String,base_sha:String,validation:Option<MissionValidation>,
    status:String,created_at:String,finished_at:Option<String>,picked_contestant:Option<u32>,pick_note:Option<String>,
});
dto!(ArenaContestant {
    idx:u32,adapter_id:String,adapter_name:String,model:Option<String>,permission_mode:String,
    session_id:String,worktree_path:Option<String>,branch:String,commit_sha:Option<String>,status:String,error:Option<String>,
    #[ts(type="number | null")] duration_ms:Option<u64>,files_changed:Option<u32>,additions:Option<u32>,deletions:Option<u32>,
    validation:Option<MissionValidationResult>,usage:Option<AgentEvent>,
});
dto!(ArenaDetails { arena:ArenaSummary,contestants:Vec<ArenaContestant> });
dto!(ArenaChanged {
    arena_id: String,
    workspace_id: String,
    status: String
});
dto!(ArenaScore {
    adapter_id:String,adapter_name:String,model:Option<String>,arenas_entered:u32,completed:u32,
    validation_runs:u32,validation_passed:u32,picked:u32,median_duration_ms:Option<f64>,
});
