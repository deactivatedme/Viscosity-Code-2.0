use serde::{Deserialize, Serialize};
use serde_json::Value;
use ts_rs::TS;

macro_rules! labels {
    ($name:ident { $($variant:ident),* $(,)? }) => {
        #[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
        #[serde(rename_all = "camelCase")]
        #[ts(export)]
        pub enum $name { $($variant),* }
    };
}

labels!(ToolStatus { Ok, Error, Denied });
labels!(AgentChangeKind {
    Create,
    Update,
    Delete
});
labels!(Decision { Allow, Deny });

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum AgentPermissionKind {
    AllowOnce,
    AllowAlways,
    RejectOnce,
    RejectAlways,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum AgentPlanStatus {
    Pending,
    InProgress,
    Completed,
}

labels!(Provenance {
    Reported,
    Observed,
    Estimated
});
labels!(AgentStatus {
    Idle,
    Running,
    AwaitingPermission,
    Interrupted,
    Error
});
labels!(AuthState {
    Authenticated,
    Unauthenticated,
    Unknown
});
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum AgentErrorCode {
    ProcessExit,
    SpawnFailed,
    VendorError,
    Protocol,
    Auth,
    RateLimit,
    Unreachable,
}

macro_rules! dto {
    ($name:ident { $($(#[$attr:meta])* $field:ident : $ty:ty),* $(,)? }) => {
        #[derive(Clone, Debug, Deserialize, Serialize, TS)]
        #[serde(rename_all = "camelCase")]
        #[ts(export)]
        pub struct $name { $($(#[$attr])* pub $field: $ty),* }
    };
}

#[derive(Clone, Debug, Deserialize, Serialize, TS)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
#[ts(export)]
pub enum ContextItem {
    File {
        path: String,
    },
    ProjectMemory {
        #[serde(rename = "itemIds")]
        item_ids: Vec<String>,
        text: String,
    },
    Selection {
        path: String,
        start_line: u32,
        end_line: u32,
        text: String,
    },
}

dto!(ProposedBy {
    share_id: String,
    guest_id: String,
    guest_name: String,
    host_name: String,
    /// `true` for a funded `metered_direct` send, `false` for a proposal the owner sent.
    direct: bool
});
dto!(UsageShare {
    share_id: String,
    guest_id: String
});
dto!(AgentPermissionOption {
    option_id: String,
    name: String,
    kind: AgentPermissionKind
});
dto!(AgentPlanEntry { content: String, status: AgentPlanStatus, priority: Option<String> });
dto!(AgentModelOption {
    id: String,
    name: String
});
dto!(AgentSessionOptions {
    resume: bool, models: Vec<AgentModelOption>, permission_modes: Vec<PermissionMode>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    model_config_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    mode_config_id: Option<String>,
});
dto!(AgentFileChange { path: String, kind: AgentChangeKind, patch: Option<String> });

#[derive(Clone, Debug, Deserialize, Serialize, TS)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
#[ts(export)]
pub enum AgentEvent {
    SessionStarted {
        vendor_session_id: String,
        model: Option<String>,
        permission_mode: Option<String>,
    },
    SessionOptions {
        options: AgentSessionOptions,
    },
    PlanUpdated {
        entries: Vec<AgentPlanEntry>,
    },
    UserMessage {
        text: String,
        context: Vec<ContextItem>,
        /// A Codeshare guest wrote this prompt (as a proposal the owner sent, or a
        /// funded direct send).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        proposed_by: Option<ProposedBy>,
    },
    AssistantDelta {
        message_id: String,
        text: String,
    },
    AssistantMessage {
        message_id: String,
        text: String,
    },
    Thinking {
        message_id: String,
        text: Option<String>,
    },
    ToolStarted {
        tool_call_id: String,
        name: String,
        title: String,
        input: Value,
    },
    ToolFinished {
        tool_call_id: String,
        status: ToolStatus,
        output: Option<String>,
        file_changes: Vec<AgentFileChange>,
    },
    PermissionRequested {
        request_id: String,
        tool_name: String,
        title: String,
        input: Value,
        #[serde(default)]
        options: Vec<AgentPermissionOption>,
    },
    PermissionResolved {
        request_id: String,
        decision: Decision,
    },
    Usage {
        provenance: Provenance,
        #[ts(type = "number | null")]
        input_tokens: Option<u64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        input_tokens_include_cache: Option<bool>,
        #[ts(type = "number | null")]
        output_tokens: Option<u64>,
        #[ts(type = "number | null")]
        cache_read_tokens: Option<u64>,
        #[ts(type = "number | null")]
        cache_write_tokens: Option<u64>,
        cost_usd: Option<f64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        cost_provenance: Option<Provenance>,
        #[serde(skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        account_attribution: Option<UsageAttribution>,
        #[ts(type = "number | null")]
        context_window: Option<u64>,
        /// The Codeshare share and guest whose funded send caused this usage.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        share: Option<UsageShare>,
    },
    RateLimit {
        provenance: Provenance,
        status: String,
        window: Option<String>,
        resets_at: Option<f64>,
        utilization: Option<f64>,
    },
    TurnCompleted {
        stop_reason: Option<String>,
        #[ts(type = "number | null")]
        duration_ms: Option<u64>,
        is_error: bool,
    },
    Error {
        code: AgentErrorCode,
        message: String,
        recoverable: bool,
    },
    ReviewCompleted {
        #[ts(type = "number")]
        turn_seq: u64,
        review_session_id: String,
        reviewer_adapter_name: String,
        verdict: crate::ReviewVerdict,
        findings: Vec<crate::ReviewFinding>,
    },
    ReviewFailed {
        #[ts(type = "number")]
        turn_seq: u64,
        reason: String,
        raw_answer: String,
    },
    Diagnostic {
        message: String,
    },
}

impl AgentEvent {
    pub fn kind(&self) -> &'static str {
        match self {
            Self::SessionStarted { .. } => "sessionStarted",
            Self::SessionOptions { .. } => "sessionOptions",
            Self::PlanUpdated { .. } => "planUpdated",
            Self::UserMessage { .. } => "userMessage",
            Self::AssistantDelta { .. } => "assistantDelta",
            Self::AssistantMessage { .. } => "assistantMessage",
            Self::Thinking { .. } => "thinking",
            Self::ToolStarted { .. } => "toolStarted",
            Self::ToolFinished { .. } => "toolFinished",
            Self::PermissionRequested { .. } => "permissionRequested",
            Self::PermissionResolved { .. } => "permissionResolved",
            Self::Usage { .. } => "usage",
            Self::RateLimit { .. } => "rateLimit",
            Self::TurnCompleted { .. } => "turnCompleted",
            Self::Error { .. } => "error",
            Self::ReviewCompleted { .. } => "reviewCompleted",
            Self::ReviewFailed { .. } => "reviewFailed",
            Self::Diagnostic { .. } => "diagnostic",
        }
    }
}

dto!(PermissionMode {
    id: String,
    label: String,
    description: String,
    dangerous: bool
});
#[derive(Clone, Copy, Debug, Deserialize, Serialize, TS)]
#[serde(rename_all = "kebab-case")]
#[ts(export)]
pub enum PersonaInjection {
    SystemAppend,
    System,
    PromptPrefix,
    None,
}
dto!(AdapterCapabilities {
    streaming: bool,
    resume: bool,
    permission_prompts: bool,
    model_selection: bool,
    persona_injection: PersonaInjection
});
dto!(AdapterDescriptor {
    #[serde(default, skip_serializing_if = "Option::is_none")] #[ts(optional)] note: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")] #[ts(optional)] npm_package: Option<String>,
    id: String, name: String, kind: String, permission_modes: Vec<PermissionMode>,
    default_mode: String, capabilities: AdapterCapabilities, model_suggestions: Vec<String>,
});
dto!(AgentAuth { state: AuthState, method: Option<String>, plan: Option<String> });
/// How the host can install a missing adapter. The UI branches on this, never on problem text.
#[derive(Clone, Debug, Deserialize, Serialize, TS, PartialEq, Eq)]
#[serde(
    tag = "kind",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
#[ts(export)]
pub enum InstallHint {
    NpmPackage {
        package: String,
        node_required: bool,
    },
}
dto!(AdapterStatus {
    installed: bool, executable_path: Option<String>, version: Option<String>, auth: AgentAuth, problems: Vec<String>,
    #[serde(default)] install_hint: Option<InstallHint>,
});
dto!(AgentAdapterInfo {
    descriptor: AdapterDescriptor,
    status: AdapterStatus
});
dto!(AgentAdaptersResult { adapters: Vec<AgentAdapterInfo> });
dto!(AgentSession {
    id: String, workspace_id: String, adapter_id: String, title: String, model: Option<String>,
    permission_mode: String, persona_id: Option<String>, instructions: Option<String>,
    cwd: String, vendor_session_id: Option<String>, status: AgentStatus, created_at: String, updated_at: String,
    #[ts(type = "number")] last_seq: u64,
    #[serde(skip_serializing_if = "Option::is_none")] #[ts(optional)] mission_id: Option<String>,
    #[serde(default)] task_kind: super::TaskKind,
    #[serde(skip_serializing_if="Option::is_none")] #[ts(optional)] handoff_from:Option<String>,
    #[serde(skip_serializing_if="Option::is_none")] #[ts(optional)] handoff:Option<Box<HandoffPassport>>,
    #[serde(default,skip_serializing_if="Option::is_none")] #[ts(optional)] review_of: Option<String>,
    #[serde(default,skip_serializing_if="Option::is_none")] #[ts(optional)] arena_id: Option<String>,
});
dto!(AgentEventEntry {
    #[ts(type = "number")]
    seq: u64,
    ts: String,
    event: AgentEvent
});
dto!(AgentEventEnvelope { session_id: String, #[ts(type = "number | null")] seq: Option<u64>, ts: String, event: AgentEvent });
dto!(AgentSessionChanged {
    session: AgentSession
});
dto!(AgentCreateParams {
    workspace_id: String, adapter_id: String, #[ts(optional)] title: Option<String>, #[ts(optional)] model: Option<String>,
    #[ts(optional)] permission_mode: Option<String>, #[ts(optional)] persona_id: Option<String>, #[ts(optional)] instructions: Option<String>,
    #[ts(optional)] confirm_metered: Option<bool>,
    #[ts(optional)] task_kind:Option<super::TaskKind>,
});
dto!(AgentWorkspaceParams {
    workspace_id: String
});
dto!(AgentSessionId { session_id: String });
dto!(AgentListResult { sessions: Vec<AgentSession> });
dto!(AgentGetParams {
    session_id: String, #[ts(type = "number", optional)] after_seq: Option<u64>,
    /// Only events with a lower `seq`: the cursor for paging backwards from the oldest loaded event.
    #[serde(default)] #[ts(type = "number", optional)] before_seq: Option<u64>,
    #[ts(optional)] limit: Option<u32>,
});
dto!(AgentGetResult {
    session: AgentSession, events: Vec<AgentEventEntry>, #[serde(skip_serializing_if = "Option::is_none")] #[ts(optional)] options: Option<AgentSessionOptions>,
    /// Codeshare guests only: how prompts reach this shared session.
    #[serde(default, skip_serializing_if = "Option::is_none")] #[ts(optional)] sharing: Option<SharedSessionInfo>,
});
dto!(SharedSessionInfo {
    adapter_name: String,
    /// `http-api` sessions on a funded account accept direct sends within the budget.
    adapter_kind: String,
    host_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")] #[ts(optional)] funded: Option<super::FundedAccountState>,
});
dto!(AgentDeleteAllParams { #[ts(optional)] workspace_id: Option<String>, confirm: bool });
dto!(AgentSessionsCleared { workspace_id: Option<String> });
dto!(AgentSendParams {
    session_id: String, text: String, #[ts(optional)] context: Option<Vec<ContextItem>>, #[ts(optional)] override_spending_limit:Option<bool>,
    /// Set by the host for Codeshare guest prompts; never read from the wire.
    #[serde(skip)] #[ts(skip)] proposed_by: Option<ProposedBy>,
});
dto!(AgentPermissionParams { session_id: String, request_id: String, decision: Decision, #[ts(optional)] message: Option<String>, #[ts(optional)] option_id: Option<String> });
dto!(AgentUpdateParams {
    session_id: String, #[ts(optional)] adapter_id: Option<String>, #[ts(optional)] title: Option<String>, #[ts(optional)] model: Option<String>,
    #[ts(optional)] permission_mode: Option<String>, #[ts(optional)] persona_id: Option<String>, #[ts(optional)] instructions: Option<String>,
    #[ts(optional)] confirm_metered: Option<bool>,
    #[ts(optional)] task_kind:Option<super::TaskKind>,
});
labels!(ExportFormat { Markdown, Json });
dto!(AgentExportParams {
    session_id: String,
    format: ExportFormat
});
dto!(AgentExportResult { content: String });
dto!(AgentSearchParams {
    workspace_id: String,
    query: String
});

dto!(HandoffMessage {
    role: String,
    text: String
});
dto!(HandoffFile {
    path: String,
    kind: AgentChangeKind
});
dto!(HandoffPassport {
    objective:String, messages:Vec<HandoffMessage>, dropped_messages:u32, files:Vec<HandoffFile>,
    last_error:Option<String>, markdown:String, source_adapter_id:String, source_adapter_name:String,
});
dto!(AgentHandoffParams {
    session_id:String, to_adapter_id:String, #[ts(optional)] model:Option<String>, #[ts(optional)] confirm_metered:Option<bool>,
});

dto!(UsageAttribution {
    alias: String,
    metered: bool
});
