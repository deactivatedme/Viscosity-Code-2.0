use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq, TS, Default)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum RoutingMode {
    #[default]
    Manual,
    Ordered,
    Cost,
    LocalFirst,
}
#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq, TS, Default)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum TaskKind {
    Chat,
    #[default]
    Edit,
    Plan,
    Review,
}

payload!(RoutingTask {
    kind: TaskKind,
    needs_file_access: bool
});
payload!(RoutingOverrides {
    #[ts(optional)] chat:Option<Vec<String>>,
    #[ts(optional)] edit:Option<Vec<String>>,
    #[ts(optional)] plan:Option<Vec<String>>,
    #[ts(optional)] review:Option<Vec<String>>,
});
payload!(RoutingFallback {
    #[serde(default = "yes")]
    offer: bool,
    #[serde(default)]
    allow_metered: bool,
});
payload!(RoutingSpending { daily_usd:Option<f64>, monthly_usd:Option<f64> });
payload!(RoutingPolicy {
    mode:RoutingMode,
    order:Vec<String>,
    per_task:RoutingOverrides,
    fallback:RoutingFallback,
    spending:RoutingSpending,
});
payload!(RoutingScope { scope: String });
payload!(RoutingSet {
    scope: String,
    policy: RoutingPolicy
});
payload!(RoutingRecommend {
    workspace_id: String,
    task: RoutingTask,
    /// A handoff offer for this session: its own agent is excluded, and so is every agent
    /// whose manifest lacks a capability the session used. Agents whose sign-in state is
    /// unknown are ranked after signed-in ones.
    #[serde(default)]
    #[ts(optional)]
    session_id: Option<String>,
});
payload!(RoutingRank { adapter_id:String, name:String, metered:bool, reasons:Vec<String> });
payload!(RoutingExcluded {
    adapter_id: String,
    name: String,
    metered: bool,
    reason: String
});
payload!(RoutingResult { ranked:Vec<RoutingRank>, excluded:Vec<RoutingExcluded> });
fn yes() -> bool {
    true
}
impl Default for RoutingPolicy {
    fn default() -> Self {
        Self {
            mode: RoutingMode::Manual,
            order: Vec::new(),
            per_task: RoutingOverrides {
                chat: None,
                edit: None,
                plan: None,
                review: None,
            },
            fallback: RoutingFallback {
                offer: true,
                allow_metered: false,
            },
            spending: RoutingSpending {
                daily_usd: None,
                monthly_usd: None,
            },
        }
    }
}
