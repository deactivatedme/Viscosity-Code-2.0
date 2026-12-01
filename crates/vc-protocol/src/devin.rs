//! Devin cloud sessions (integration kind `cloud-api`). The work runs in Devin's cloud and is
//! driven through Devin's REST API v3; names on the vendor's side are in `docs/INTEGRATIONS.md`.
use super::{CapabilityManifest, CapabilitySupport, Provenance, SessionLifecycle};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use ts_rs::TS;

/// The provider id of a Devin API account in the accounts catalogue.
pub const DEVIN_PROVIDER: &str = "devin";
pub const DEVIN_KIND: &str = "cloud-api";
pub const DEVIN_ENVIRONMENT: &str = "Devin cloud";
/// Whether an API account of this provider drives chat turns. A Devin account drives cloud
/// sessions (`devin.*`) instead, so agents, routing and the HTTP adapter leave it out.
pub fn chat_provider(provider: &str) -> bool {
    provider != DEVIN_PROVIDER
}

const STATUSES: [&str; 7] = [
    "new",
    "claimed",
    "running",
    "exit",
    "error",
    "suspended",
    "resuming",
];
const DETAILS: [&str; 14] = [
    "working",
    "waiting_for_user",
    "waiting_for_approval",
    "finished",
    "inactivity",
    "user_request",
    "usage_limit_exceeded",
    "out_of_credits",
    "out_of_quota",
    "no_quota_allocation",
    "payment_declined",
    "org_usage_limit_exceeded",
    "total_session_limit_exceeded",
    "error",
];
fn known(values: &[&str], value: &str) -> String {
    if values.contains(&value) {
        value.into()
    } else {
        format!("unknown ({value})")
    }
}
/// A vendor `status` as shown: a value this app does not know is passed through marked unknown.
pub fn devin_status(value: &str) -> String {
    known(&STATUSES, value)
}
pub fn devin_status_detail(value: &str) -> String {
    known(&DETAILS, value)
}
/// The lifecycle a vendor status means, or `None` when it means none of them and the vendor's
/// own text is shown. `waiting_for_user` is not an approval request, so it maps to nothing.
pub fn devin_lifecycle(status: &str, detail: Option<&str>) -> Option<SessionLifecycle> {
    Some(match (status, detail) {
        ("new", _) => SessionLifecycle::Created,
        ("claimed" | "resuming", _) => SessionLifecycle::Connecting,
        ("running", None | Some("working")) => SessionLifecycle::Running,
        ("running", Some("waiting_for_approval")) => SessionLifecycle::WaitingForApproval,
        ("running", Some("finished")) => SessionLifecycle::Completed,
        ("error", _) => SessionLifecycle::Failed,
        _ => return None,
    })
}
/// Statuses after which the vendor reports nothing new until someone acts on the session. A
/// finished session that still says `running` counts: it waits for the user, not for Devin.
pub fn devin_settled(status: &str, detail: Option<&str>) -> bool {
    matches!(
        (status, detail),
        ("exit" | "error" | "suspended", _) | ("running", Some("finished"))
    )
}
/// Settled for good: no message brings these back.
pub fn devin_final(status: &str) -> bool {
    matches!(status, "exit" | "error")
}
/// What this integration delivers through this app, not what Devin can do.
pub fn devin_manifest() -> CapabilityManifest {
    use CapabilitySupport::{Supported as Yes, Unsupported as No};
    CapabilityManifest {
        authentication: Yes,
        model_discovery: No,
        session_creation: Yes,
        session_resumption: Yes,
        streaming_responses: No,
        tool_execution_events: No,
        filesystem_operations: No,
        terminal_commands: No,
        approval_requests: No,
        cancellation: Yes,
        conversation_history: Yes,
        usage_reporting: Yes,
        remote_execution: Yes,
        subagents: No,
        mcp_support: No,
    }
}

payload!(DevinInfo {
    kind: String,
    environment: String,
    manifest: CapabilityManifest
});
payload!(DevinPullRequest {
    url: String,
    state: Option<String>
});
payload!(DevinSession {
    /// This host's id for a session it polls; `null` for one it does not track.
    id: Option<String>,
    account_id: String,
    /// The vendor's session id.
    session_id: String,
    url: String,
    title: Option<String>,
    /// The prompt this app sent; `null` for a session it did not create.
    prompt: Option<String>,
    /// As the vendor reported it, or `unknown (<value>)`.
    status: String,
    status_detail: Option<String>,
    lifecycle: Option<SessionLifecycle>,
    environment: String,
    acus_consumed: Option<f64>,
    /// `reported` whenever `acusConsumed` is present: the figure is the vendor's.
    acus_provenance: Option<Provenance>,
    created_at: Option<String>,
    updated_at: Option<String>,
    pull_requests: Vec<DevinPullRequest>,
    /// Only on answers read from the vendor (get, list, and a change notice that follows a
    /// read); not kept by this host, so `null` can also mean it was not read.
    #[ts(type = "unknown")]
    structured_output: Option<Value>,
    polled_at: Option<String>,
    /// Why the last poll of a tracked session failed.
    poll_error: Option<String>,
});
payload!(DevinSessionChanged {
    session: DevinSession
});
payload!(DevinSessions {
    sessions: Vec<DevinSession>
});
payload!(DevinSessionPage {
    items: Vec<DevinSession>,
    end_cursor: Option<String>,
    has_next_page: bool,
    #[ts(type = "number | null")]
    total: Option<u64>,
});
payload!(DevinMessage {
    event_id: String,
    /// `devin` or `user`, as the vendor reports it.
    source: String,
    message: String,
    created_at: Option<String>,
});
payload!(DevinMessagePage {
    items: Vec<DevinMessage>,
    end_cursor: Option<String>,
    has_next_page: bool,
    #[ts(type = "number | null")]
    total: Option<u64>,
});
payload!(DevinSessionRef {
    account_id: String,
    session_id: String
});

#[derive(Clone, Debug, Deserialize, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct DevinCreate {
    pub account_id: String,
    pub prompt: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub max_acu_limit: Option<f64>,
    /// A github.com issue URL the prompt delegates; the prompt must contain it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub issue_url: Option<String>,
    /// The user confirmed spending this account's Devin allowance.
    #[serde(default)]
    pub confirm: bool,
}
#[derive(Clone, Debug, Deserialize, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct DevinPageParams {
    pub account_id: String,
    /// Required for `devin.messages`; not used by `devin.listSessions`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub session_id: Option<String>,
    /// The vendor's `end_cursor` of the previous page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub after: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub first: Option<u32>,
}
payload!(DevinSend {
    account_id: String,
    session_id: String,
    message: String
});
#[derive(Clone, Debug, Deserialize, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct DevinTerminate {
    pub account_id: String,
    pub session_id: String,
    #[serde(default)]
    pub confirm: bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn vendor_statuses_are_passed_through_not_guessed() {
        assert_eq!(devin_status("running"), "running");
        assert_eq!(devin_status("hibernating"), "unknown (hibernating)");
        assert_eq!(
            devin_status_detail("contract_expired"),
            "unknown (contract_expired)"
        );
        use SessionLifecycle::*;
        for (status, detail, lifecycle) in [
            ("new", None, Some(Created)),
            ("claimed", None, Some(Connecting)),
            ("resuming", None, Some(Connecting)),
            ("running", None, Some(Running)),
            ("running", Some("working"), Some(Running)),
            (
                "running",
                Some("waiting_for_approval"),
                Some(WaitingForApproval),
            ),
            ("running", Some("finished"), Some(Completed)),
            ("error", Some("error"), Some(Failed)),
            // Waiting for the user's input is not an approval request.
            ("running", Some("waiting_for_user"), None),
            ("running", Some("unknown (napping)"), None),
            ("suspended", Some("inactivity"), None),
            ("exit", None, None),
            ("unknown (hibernating)", None, None),
        ] {
            assert_eq!(
                devin_lifecycle(status, detail),
                lifecycle,
                "{status} {detail:?}"
            );
        }
        for status in ["exit", "error", "suspended"] {
            assert!(devin_settled(status, None), "{status}");
        }
        assert!(devin_settled("running", Some("finished")));
        assert!(!devin_settled("running", Some("working")) && !devin_settled("running", None));
        assert!(!devin_settled("unknown (hibernating)", None));
        assert!(devin_final("exit") && !devin_final("suspended"));
        assert!(!chat_provider(DEVIN_PROVIDER) && chat_provider("openai"));
    }
}
