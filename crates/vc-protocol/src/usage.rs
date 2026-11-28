use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Clone, Copy, Debug, Deserialize, Serialize, TS)]
#[ts(export)]
pub enum UsageRange {
    #[serde(rename = "24h")]
    Hours24,
    #[serde(rename = "7d")]
    Days7,
    #[serde(rename = "30d")]
    Days30,
    #[serde(rename = "all")]
    All,
}
payload!(UsageSummaryParams { range:UsageRange, #[ts(optional)] workspace_id:Option<String> });
payload!(UsageRow {
    adapter_id:String, adapter_name:String, account_id:Option<String>, sessions:u32, turns:u32,
    #[ts(type="number | null")] input_tokens:Option<u64>,
    #[ts(type="number | null")] output_tokens:Option<u64>,
    #[ts(type="number | null")] cache_read_tokens:Option<u64>,
    #[ts(type="number | null")] cache_write_tokens:Option<u64>,
    token_provenance:Vec<String>, cost_reported_usd:Option<f64>, cost_estimated_usd:Option<f64>, turns_without_cost:u32,
});
payload!(UsageSummary { rows:Vec<UsageRow>, totals:UsageRow, first_recorded_at:Option<String>, #[ts(type="number | null")] total_tokens:Option<u64> });
payload!(UsageDailyParams { days: u32 });
payload!(UsageDailyAdapter {
    adapter_id: String,
    #[ts(type = "number")]
    tokens: u64,
    turns: u32
});
payload!(UsageDay { date:String, per_adapter:Vec<UsageDailyAdapter> });
payload!(UsageDaily { days:Vec<UsageDay> });
payload!(UsageActiveSession {
    session_id:String, title:String, adapter_id:String, adapter_name:String, model:Option<String>,
    workspace_id:String, workspace_name:String, started_at:String, status:super::AgentStatus,
});
payload!(UsageActive { sessions:Vec<UsageActiveSession> });
payload!(UsageLimit {
    adapter_id:String, window:String, status:Option<String>, resets_at:Option<f64>, utilization:Option<f64>, observed_at:String,
});
payload!(UsageLimits { limits:Vec<UsageLimit> });
payload!(UsageClear { confirm: bool });
