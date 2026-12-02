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

// Where a usage figure comes from, the owner's classes: `reported` is officially reported
// by the vendor's tool or API, `observed` is locally measured by this app, `estimated` is
// computed from a price list. "Unsupported" is not a figure: it is an integration whose
// manifest has `usageReporting: unsupported`.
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
    /// The adapter's manifest with every `per-session` entry settled by what the agent
    /// answered when this session started.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    capabilities: Option<CapabilityManifest>,
    /// The reasoning efforts the agent advertises as an ACP config option, when it does.
    #[serde(default)]
    efforts: Vec<AgentModelOption>,
    /// The effort the agent reported as current when the session started.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    effort: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    effort_config_id: Option<String>,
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
        /// The command's exit code, for agents that report one.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        exit_code: Option<i64>,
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
        /// `host` when the host closed the request itself (the turn was cancelled, or the
        /// host stopped while it was open). Absent when the request was answered.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        resolved_by: Option<String>,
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
/// Whether an integration delivers one capability of the manifest. `per-session` means the
/// agent only says so when a session starts; the settled value is on the session's options.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "kebab-case")]
#[ts(export)]
pub enum CapabilitySupport {
    Supported,
    #[default]
    Unsupported,
    PerSession,
}

/// What an integration delivers through this app, not what the vendor's product can do.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct CapabilityManifest {
    /// The host can tell whether the agent is signed in.
    pub authentication: CapabilitySupport,
    /// The agent reports its own model list. Suggested names are not discovery.
    pub model_discovery: CapabilitySupport,
    pub session_creation: CapabilitySupport,
    /// A later turn continues the vendor's session.
    pub session_resumption: CapabilitySupport,
    pub streaming_responses: CapabilitySupport,
    pub tool_execution_events: CapabilitySupport,
    /// The agent reads and changes files in the session's working directory.
    pub filesystem_operations: CapabilitySupport,
    /// The agent runs commands in the session's working directory.
    pub terminal_commands: CapabilitySupport,
    /// The agent asks through this app before it acts.
    pub approval_requests: CapabilitySupport,
    pub cancellation: CapabilitySupport,
    /// The host keeps the session's events and can show them again.
    pub conversation_history: CapabilitySupport,
    /// The agent reports token usage for a turn.
    pub usage_reporting: CapabilitySupport,
    /// The integration runs unchanged on a remote host.
    pub remote_execution: CapabilitySupport,
    /// Subagents of the vendor are driven or shown apart from the session.
    pub subagents: CapabilitySupport,
    /// The host can hand MCP servers to the agent.
    pub mcp_support: CapabilitySupport,
}

impl CapabilityManifest {
    /// Every capability with its wire name, in the order of the owner's list.
    pub fn entries(&self) -> [(&'static str, CapabilitySupport); 15] {
        [
            ("authentication", self.authentication),
            ("modelDiscovery", self.model_discovery),
            ("sessionCreation", self.session_creation),
            ("sessionResumption", self.session_resumption),
            ("streamingResponses", self.streaming_responses),
            ("toolExecutionEvents", self.tool_execution_events),
            ("filesystemOperations", self.filesystem_operations),
            ("terminalCommands", self.terminal_commands),
            ("approvalRequests", self.approval_requests),
            ("cancellation", self.cancellation),
            ("conversationHistory", self.conversation_history),
            ("usageReporting", self.usage_reporting),
            ("remoteExecution", self.remote_execution),
            ("subagents", self.subagents),
            ("mcpSupport", self.mcp_support),
        ]
    }
}

dto!(AdapterCapabilities {
    streaming: bool,
    resume: bool,
    permission_prompts: bool,
    model_selection: bool,
    persona_injection: PersonaInjection,
    /// The fifteen capabilities of the manifest. Absent from hosts that predate it.
    #[serde(default)]
    manifest: CapabilityManifest,
});

/// Where a session is in its life, derived from stored facts. `AgentStatus` stays the
/// runtime state the scheduler uses.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum SessionLifecycle {
    /// No turn was sent yet.
    #[default]
    Created,
    /// A turn started and the vendor has not confirmed its session.
    Connecting,
    Running,
    WaitingForApproval,
    /// The session's mission is paused and its task is not finished.
    Paused,
    Interrupted,
    /// Never sent by a host: a client shows it while it reads the events it missed.
    Recovering,
    Completed,
    Failed,
    Cancelled,
}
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
    /// The reasoning effort chosen for the session, for agents that advertise one.
    #[serde(default,skip_serializing_if="Option::is_none")] #[ts(optional)] effort: Option<String>,
    /// Derived when the session is read; never written by a client.
    #[serde(default)] lifecycle: SessionLifecycle,
    /// The machine the session runs on (the host's name).
    #[serde(default,skip_serializing_if="Option::is_none")] #[ts(optional)] environment: Option<String>,
    /// The branch checked out in the working directory, observed when the session is read.
    #[serde(default,skip_serializing_if="Option::is_none")] #[ts(optional)] branch: Option<String>,
    /// Set when the working directory is a linked Git worktree: its root.
    #[serde(default,skip_serializing_if="Option::is_none")] #[ts(optional)] worktree: Option<String>,
    /// The mission task's title, otherwise the first prompt.
    #[serde(default,skip_serializing_if="Option::is_none")] #[ts(optional)] task: Option<String>,
    /// The error of the latest turn, when it had one.
    #[serde(default,skip_serializing_if="Option::is_none")] #[ts(optional)] last_error: Option<String>,
    /// Older events moved to the session's archive by retention (`agents.archive` reads it).
    #[serde(default)] #[ts(type = "number")] archived_events: u64,
});
/// User setting: stored agent events older than this many days move to the session's archive
/// (0, the default, keeps everything).
pub const AGENT_EVENT_RETENTION_DAYS: &str = "agents.eventRetentionDays";
pub const AGENT_EVENT_RETENTION_DAYS_RANGE: (u64, u64) = (0, 3650);
/// User setting: a session keeps at most this many stored events, older ones move to its
/// archive (0, the default, keeps everything; otherwise at least 1000).
pub const AGENT_EVENTS_PER_SESSION: &str = "agents.eventsPerSession";
pub const AGENT_EVENTS_PER_SESSION_RANGE: (u64, u64) = (1000, 10_000_000);
dto!(AgentArchiveParams { session_id: String });
dto!(AgentArchive {
    /// The archived events as JSON lines (`{"seq","ts","event"}`), oldest first.
    content: String,
    #[ts(type = "number")]
    count: u64,
    /// More events are archived than one reply carries (the oldest are returned).
    truncated: bool,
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
    #[serde(default)] #[ts(optional)] effort: Option<String>,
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
    /// `objective`, `files` and `lastError` are kept for older clients; `package` holds them all.
    objective:String, messages:Vec<HandoffMessage>, dropped_messages:u32, files:Vec<HandoffFile>,
    last_error:Option<String>, markdown:String, source_adapter_id:String, source_adapter_name:String,
    /// The handoff package (version 2). Absent from handoffs stored before it existed.
    #[serde(default)] package: crate::HandoffPackage,
});
dto!(AgentHandoffParams {
    session_id:String, to_adapter_id:String, #[ts(optional)] model:Option<String>, #[ts(optional)] confirm_metered:Option<bool>,
    /// The handoff was taken from the fallback offer after an error, not chosen by hand: the
    /// routing policy's `fallback` settings apply to it.
    #[serde(default)] #[ts(optional)] fallback:Option<bool>,
    /// Written by the user in the handoff dialog; each replaces the observed value when given.
    #[serde(default)] #[ts(optional)] edits:Option<HandoffEdits>,
});
dto!(HandoffEdits {
    #[serde(default)] #[ts(optional)] objective:Option<String>,
    #[serde(default)] #[ts(optional)] requirements:Option<String>,
    #[serde(default)] #[ts(optional)] acceptance_criteria:Option<Vec<String>>,
    #[serde(default)] #[ts(optional)] decisions:Option<Vec<String>>,
    #[serde(default)] #[ts(optional)] next_actions:Option<Vec<String>>,
});

dto!(UsageAttribution {
    alias: String,
    metered: bool
});
