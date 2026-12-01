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
payload!(UsageSummary {
    rows:Vec<UsageRow>, totals:UsageRow, first_recorded_at:Option<String>, #[ts(type="number | null")] total_tokens:Option<u64>,
    /// Cloud agents whose usage is not counted per turn (Devin ACUs), one row per account.
    #[serde(default)] cloud: Vec<UsageCloudRow>,
});
// A cloud agent account's usage as the vendor reported it for the sessions this app follows.
payload!(UsageCloudRow {
    provider:String, account_id:String, account_name:String, sessions:u32,
    acus_consumed:Option<f64>, acus_provenance:Option<super::Provenance>,
});
payload!(UsageDailyParams { days: u32 });
payload!(UsageDailyAdapter {
    adapter_id: String,
    /// `null` when no turn of the day reported a token count.
    #[ts(type = "number | null")]
    tokens: Option<u64>,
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
    /// Who produced the figure. Absent from hosts that predate it.
    #[serde(default)] #[ts(optional)] provenance:Option<super::Provenance>,
    /// The snapshot is still the provider's last report for the window: its reset time is
    /// known and has not passed. A snapshot that is not current shows no value.
    #[serde(default)] current:bool,
});
payload!(UsageLimits { limits:Vec<UsageLimit> });
payload!(UsageClear { confirm: bool });

// Codex sign-in and plan limits read through `codex app-server` (`account/read`,
// `account/rateLimits/read`). Every field the server did not state is `null`.
payload!(CodexAccount {
    read_at:String, installed:bool, signed_in:Option<bool>,
    /// `ChatGPT` or `API key`, as `account/read` states it.
    method:Option<String>, plan:Option<String>, limits:Vec<UsageLimit>,
    /// Why the read stopped short, in words for the user.
    problem:Option<String>,
});
/// A provider's availability, derived from facts the host holds.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum AvailabilityState {
    Available,
    NotInstalled,
    SignedOut,
    /// A current limit report says the provider refuses work until `limitedUntil`.
    RateLimited,
    /// Installed, sign-in state unknown.
    Unknown,
}
payload!(ProviderAvailability {
    adapter_id:String, state:AvailabilityState, installed:bool, auth:super::AuthState,
    /// The reset time of the current exhausted limit report (Unix seconds).
    limited_until:Option<f64>,
    /// The last rate-limit refusal: an exhausted limit report or a turn ended by a rate-limit error.
    last_rate_limit_at:Option<String>,
    last_success_at:Option<String>,
});
payload!(ProviderAvailabilities { providers:Vec<ProviderAvailability> });

/// The key limit reports and availability are kept under: the ACP variant of a vendor's CLI
/// shares the vendor's account, so it shares the CLI's reports.
pub fn limit_key(adapter_id: &str) -> &str {
    match adapter_id {
        "claude-acp" => "claude-code",
        "codex-acp" => "codex",
        other => other,
    }
}

/// A limit report that says the provider refuses work: Claude Code's `rejected`, a Codex
/// `rateLimitReachedType`, or a window used up completely.
pub fn limit_exhausted(status: Option<&str>, utilization: Option<f64>) -> bool {
    status.is_some_and(|status| {
        status == "rejected" || status.ends_with("_reached") || status.ends_with("_depleted")
    }) || utilization.is_some_and(|used| used >= 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exhausted_reports_and_shared_keys() {
        for (status, used, exhausted) in [
            (Some("allowed"), Some(0.25), false),
            (Some("allowed_warning"), Some(0.95), false),
            (Some("rejected"), None, true),
            (Some("rate_limit_reached"), Some(0.4), true),
            (Some("workspace_member_credits_depleted"), None, true),
            (None, Some(1.0), true),
            (None, None, false),
        ] {
            assert_eq!(
                limit_exhausted(status, used),
                exhausted,
                "{status:?} {used:?}"
            );
        }
        assert_eq!(limit_key("codex-acp"), "codex");
        assert_eq!(limit_key("claude-acp"), "claude-code");
        assert_eq!(limit_key("grok-acp"), "grok-acp");
    }
}
