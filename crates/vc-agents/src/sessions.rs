use crate::{
    AgentAdapter, EventSink, Outcome, TurnHandle, TurnRequest,
    adapters::{
        acp::{AcpAdapter, CUSTOM_KEY, stored_agents},
        claude_code::ClaudeCode,
        codex::Codex,
        http_api::HttpApi,
    },
    permission_mcp::Bridge,
    process,
};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::sync::mpsc;
use vc_protocol::*;
use vc_store::Store;

pub type SharedStore = Arc<Mutex<Store>>;
type Result<T> = std::result::Result<T, RpcError>;
// Entries dominate and are moved straight into the host's broadcast; boxing them would add an
// allocation per streamed delta.
#[allow(clippy::large_enum_variant)]
pub enum Event {
    Entry(AgentEventEnvelope),
    Session(Box<AgentSession>),
}

type BeforeTurn = dyn Fn(&AgentSession) -> Result<()> + Send + Sync;
/// What a turn holds while it runs: a slot of the host's process ceiling.
pub type Hold = Box<dyn std::any::Any + Send + Sync>;

pub struct SessionManager {
    store: SharedStore,
    accounts: Arc<vc_providers::Accounts>,
    emit: Arc<dyn Fn(Event) + Send + Sync>,
    jobs: Mutex<HashMap<String, Arc<Job>>>,
    before_turn: std::sync::OnceLock<Box<BeforeTurn>>,
    /// The environment decision last recorded in the audit log: withheld and profile names.
    exposure: Mutex<Option<serde_json::Value>>,
}

#[derive(Default)]
struct Job {
    started_at: String,
    /// What the turn holds while it runs (the host's process slot); released with the job
    /// unless a restart takes it over first.
    hold: Mutex<Option<Hold>>,
    cancelled: AtomicBool,
    process: Mutex<Option<Box<dyn TurnHandle>>>,
    bridge: Mutex<Option<Arc<Bridge>>>,
}
impl Job {
    fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
        if let Ok(bridge) = self.bridge.lock()
            && let Some(bridge) = bridge.as_ref()
        {
            bridge.cancel();
        }
        if let Ok(process) = self.process.lock()
            && let Some(process) = process.as_ref()
        {
            process.cancel();
        }
    }
}
enum Work {
    Event(AgentEvent),
    Closed(Outcome),
}

fn mutex<T>(m: &Mutex<T>) -> Result<MutexGuard<'_, T>> {
    m.lock()
        .map_err(|_| RpcError::internal("Agent state unavailable"))
}
fn db(error: vc_store::StoreError) -> RpcError {
    RpcError::io(error.to_string())
}
fn now() -> String {
    chrono::Utc::now().to_rfc3339()
}
fn missing() -> RpcError {
    RpcError::not_found("Agent session was not found")
}

fn adapter(store: &Store, id: &str) -> Result<Box<dyn AgentAdapter>> {
    let settings = store.get_all("user").map_err(db)?;
    let executable = |key: &str| {
        settings
            .get(key)
            .and_then(|value| value.as_str())
            .filter(|path| !path.trim().is_empty())
            .map(PathBuf::from)
    };
    let adapter: Box<dyn AgentAdapter> = match id {
        "claude-code" => Box::new(ClaudeCode {
            executable_override: executable("agents.claude.executable"),
        }),
        "codex" => Box::new(Codex {
            executable_override: executable("agents.codex.executable"),
        }),
        _ => Box::new(
            acp_adapters(&settings)?
                .into_iter()
                .find(|adapter| adapter.descriptor().id == id)
                .ok_or_else(|| RpcError::not_found("Unknown agent adapter"))?,
        ),
    };
    Ok(adapter)
}

fn acp_adapters(
    settings: &std::collections::BTreeMap<String, serde_json::Value>,
) -> Result<Vec<AcpAdapter>> {
    let mut adapters = AcpAdapter::builtins().to_vec();
    let builtins = adapters.len();
    if let Some(overrides) = settings.get(crate::adapters::acp::OVERRIDES_KEY) {
        AcpAdapter::apply_overrides(&mut adapters, overrides)?;
    }
    if let Some(custom) = settings.get(CUSTOM_KEY) {
        let custom = stored_agents(&mut adapters, custom, "The custom agent list in Settings")?;
        adapters.extend(custom);
    }
    if let Some(registry) = settings
        .get("extensions.registry")
        .and_then(serde_json::Value::as_object)
    {
        for entry in registry.values().filter(|entry| entry["enabled"] == true) {
            let allowed = entry["grantedPermissions"]
                .as_array()
                .is_some_and(|values| values.iter().any(|value| value == "process"));
            if allowed {
                let contributed = stored_agents(
                    &mut adapters[..builtins],
                    &entry["acpAgents"],
                    "An enabled extension",
                )?;
                for candidate in contributed {
                    if !adapters
                        .iter()
                        .any(|item| item.descriptor().id == candidate.descriptor().id)
                    {
                        adapters.push(candidate);
                    }
                }
            }
        }
    }
    Ok(adapters)
}

fn require_mode(adapter: &AdapterDescriptor, mode: &str) -> Result<()> {
    if adapter.permission_modes.iter().any(|m| m.id == mode) {
        Ok(())
    } else {
        Err(RpcError::invalid_params(
            "Unknown permission mode for this adapter",
        ))
    }
}
/// User setting: the address-space ceiling in MiB for each agent process (Linux only, via
/// `setrlimit(RLIMIT_AS)` before exec). Absent or 0: no ceiling.
pub const MEMORY_LIMIT_SETTING: &str = "agents.memoryLimitMiB";

/// The variables of the workspace's active environment profile (a workspace setting overrides
/// the user's, as in the UI). Empty when none is active or the settings cannot be read.
fn profile_env(store: &Store, workspace: &str) -> std::collections::BTreeMap<String, String> {
    let scoped = store
        .get_all(&format!("workspace:{workspace}"))
        .unwrap_or_default();
    let user = store.get_all("user").unwrap_or_default();
    let setting = |key: &str| scoped.get(key).or_else(|| user.get(key)).cloned();
    let Some(active) = setting("environments.active") else {
        return Default::default();
    };
    setting("environments.profiles")
        .and_then(|profiles| {
            serde_json::from_value::<Vec<vc_protocol::EnvironmentProfile>>(profiles).ok()
        })
        .and_then(|profiles| {
            profiles
                .into_iter()
                .find(|profile| active.as_str() == Some(&profile.id))
        })
        .and_then(|profile| profile.env)
        .unwrap_or_default()
}

fn clean(value: Option<String>) -> Option<String> {
    value
        .filter(|v| !v.trim().is_empty())
        .map(|v| process::scrub(&v))
}

impl SessionManager {
    pub fn new(
        store: SharedStore,
        accounts: Arc<vc_providers::Accounts>,
        emit: impl Fn(Event) + Send + Sync + 'static,
    ) -> Result<Arc<Self>> {
        {
            let mut store = mutex(&store)?;
            for mut session in store.active_agents().map_err(db)? {
                session.status = AgentStatus::Interrupted;
                // Nobody can answer a request whose turn is gone: the host closes it, so
                // no client offers an answer that would fail.
                let mut open = Vec::new();
                for entry in store
                    .agent_events(&session.id, Some(0), None, u32::MAX)
                    .map_err(db)?
                {
                    match entry.event {
                        AgentEvent::PermissionRequested { request_id, .. } => open.push(request_id),
                        AgentEvent::PermissionResolved { request_id, .. } => {
                            open.retain(|id| *id != request_id);
                        }
                        _ => {}
                    }
                }
                for request_id in open {
                    store
                        .agent_append(
                            &mut session,
                            &AgentEvent::PermissionResolved {
                                request_id,
                                decision: Decision::Deny,
                                resolved_by: Some("host".into()),
                            },
                        )
                        .map_err(db)?;
                }
                store
                    .agent_append(
                        &mut session,
                        &AgentEvent::Error {
                            code: AgentErrorCode::ProcessExit,
                            message: "The host stopped while this turn was running.".into(),
                            recoverable: true,
                        },
                    )
                    .map_err(db)?;
            }
        }
        Ok(Arc::new(Self {
            store,
            accounts,
            emit: Arc::new(emit),
            jobs: Mutex::new(HashMap::new()),
            before_turn: std::sync::OnceLock::new(),
            exposure: Mutex::new(None),
        }))
    }
    /// Records which variables agent processes do not get (names and reasons, never values)
    /// and which the active environment profile adds, whenever that differs from the last
    /// record. Actor `host`: the policy decided it, not the user.
    fn record_exposure(
        &self,
        store: &Store,
        session: &AgentSession,
        profile: &std::collections::BTreeMap<String, String>,
        documented: &[&str],
    ) -> Result<()> {
        let (_, withheld) = vc_secrets::environment::filter(std::env::vars_os(), documented);
        let detail = serde_json::json!({
            "adapter": session.adapter_id,
            "withheld": withheld.iter().map(|(name, reason)| serde_json::json!({"name": name, "reason": format!("{reason:?}")})).collect::<Vec<_>>(),
            "profile": profile.keys().collect::<Vec<_>>(),
        });
        let mut last = mutex(&self.exposure)?;
        if last.as_ref() == Some(&detail) {
            return Ok(());
        }
        store
            .audit(
                &vc_store::AuditRecord::new(
                    "host",
                    "agent.environment",
                    &session.id,
                    "withheld",
                    detail.clone(),
                )
                .session(&session.id, &session.workspace_id),
            )
            .map_err(db)?;
        *last = Some(detail);
        Ok(())
    }

    pub fn set_before_turn(
        &self,
        hook: impl Fn(&AgentSession) -> Result<()> + Send + Sync + 'static,
    ) -> Result<()> {
        self.before_turn
            .set(Box::new(hook))
            .map_err(|_| RpcError::conflict("Agent turn hook already configured"))
    }

    fn http_adapter(
        &self,
        store: &Store,
        id: &str,
        history: Vec<vc_providers::Message>,
    ) -> Result<HttpApi> {
        let account = store
            .provider_account(id)
            .map_err(db)?
            .filter(|account| account.enabled && chat_provider(&account.provider))
            .ok_or_else(|| RpcError::unavailable("API account is unavailable"))?;
        let models = store.provider_models(id).map_err(db)?;
        Ok(HttpApi {
            accounts: self.accounts.clone(),
            account,
            models,
            history,
        })
    }

    fn resolve_adapter(&self, store: &Store, id: &str) -> Result<Box<dyn AgentAdapter>> {
        if let Some(id) = id.strip_prefix("api:") {
            Ok(Box::new(self.http_adapter(store, id, Vec::new())?))
        } else {
            adapter(store, id)
        }
    }

    pub fn effective_policy(&self, workspace: &str) -> Result<RoutingPolicy> {
        let store = mutex(&self.store)?;
        effective_policy(&store, workspace)
    }

    /// The handoff package the dialog shows before sending: built from the session's stored
    /// events and what the host observed in its working directory.
    pub fn handoff_preview(&self, id: &str, observed: HandoffPackage) -> Result<HandoffPackage> {
        let store = mutex(&self.store)?;
        let source = store.agent_session(id).map_err(db)?.ok_or_else(missing)?;
        let entries = store
            .agent_events(id, Some(0), None, u32::MAX)
            .map_err(db)?;
        let inherited = source.handoff.as_ref().map(|handoff| &handoff.package);
        Ok(crate::handoff::package(&entries, inherited, observed, None))
    }

    /// The stored handoffs from or to a session.
    pub fn handoffs(&self, id: &str) -> Result<HandoffList> {
        let store = mutex(&self.store)?;
        store.agent_session(id).map_err(db)?.ok_or_else(missing)?;
        Ok(HandoffList {
            handoffs: store.handoffs(id).map_err(db)?,
        })
    }

    /// Hands the session to another agent. The receiving session runs in the source's
    /// working directory (`cwd`, checked by the host), in `mode` when the host chose one
    /// (a review continues read-only), else the adapter's default. It is not linked to the
    /// source's mission or arena: no driver sends its prompts, so it is the user's session.
    /// The link stays readable through the stored handoff record's source session.
    pub fn handoff(
        &self,
        req: AgentHandoffParams,
        cwd: String,
        observed: HandoffPackage,
        mode: Option<String>,
    ) -> Result<AgentSession> {
        let jobs = mutex(&self.jobs)?;
        if jobs.contains_key(&req.session_id) {
            return Err(RpcError::conflict(
                "Finish the current turn before handing off",
            ));
        }
        let mut store = mutex(&self.store)?;
        let source = store
            .agent_session(&req.session_id)
            .map_err(db)?
            .ok_or_else(missing)?;
        if source.adapter_id == req.to_adapter_id {
            return Err(RpcError::invalid_params("Choose another agent"));
        }
        let adapter = self
            .resolve_adapter(&store, &req.to_adapter_id)?
            .descriptor();
        if req.fallback == Some(true) {
            let policy = effective_policy(&store, &source.workspace_id)?;
            if !policy.fallback.offer {
                return Err(RpcError::permission_denied(
                    "Fallback offers are turned off in the routing policy",
                )
                .with_details(serde_json::json!({"kind":"fallback_off"})));
            }
            let metered = match req.to_adapter_id.strip_prefix("api:") {
                Some(id) => store
                    .provider_account(id)
                    .map_err(db)?
                    .is_some_and(|account| account.metered),
                None => false,
            };
            if metered && !policy.fallback.allow_metered {
                return Err(RpcError::permission_denied(
                    "The routing policy does not allow falling back to metered API accounts",
                )
                .with_details(serde_json::json!({"kind":"fallback_metered"})));
            }
        }
        self.check_metered(
            &store,
            &req.to_adapter_id,
            &source.workspace_id,
            req.confirm_metered.unwrap_or(false),
        )?;
        let entries = store
            .agent_events(&source.id, Some(0), None, u32::MAX)
            .map_err(db)?;
        let name = self
            .resolve_adapter(&store, &source.adapter_id)
            .map_or_else(|_| source.adapter_id.clone(), |a| a.descriptor().name);
        let inherited = source.handoff.as_ref().map(|handoff| &handoff.package);
        let package = crate::handoff::package(&entries, inherited, observed, req.edits);
        let handoff = crate::handoff::build(entries, &source.adapter_id, &name, package.clone());
        let ts = now();
        let initiator = if req.fallback == Some(true) {
            "fallback"
        } else {
            "user"
        };
        let session = AgentSession {
            id: uuid::Uuid::new_v4().to_string(),
            workspace_id: source.workspace_id.clone(),
            adapter_id: req.to_adapter_id,
            title: label(&format!("Handoff: {}", source.title)),
            model: clean(req.model),
            permission_mode: mode.unwrap_or(adapter.default_mode),
            persona_id: None,
            instructions: None,
            cwd,
            vendor_session_id: None,
            status: AgentStatus::Idle,
            created_at: ts.clone(),
            updated_at: ts,
            last_seq: 0,
            mission_id: None,
            task_kind: source.task_kind,
            review_of: None,
            arena_id: None,
            handoff_from: Some(source.id.clone()),
            handoff: Some(Box::new(handoff)),
            effort: None,
            lifecycle: SessionLifecycle::Created,
            environment: None,
            branch: None,
            worktree: None,
            task: None,
            last_error: None,
            archived_events: 0,
        };
        let record = HandoffRecord {
            id: uuid::Uuid::new_v4().to_string(),
            source_session_id: source.id.clone(),
            target_session_id: session.id.clone(),
            package,
            created_at: session.created_at.clone(),
            initiator: initiator.into(),
        };
        store.handoff_insert(&session, &record).map_err(db)?;
        drop(store);
        drop(jobs);
        self.changed(&session);
        // The source's view lists its handoffs: tell it one was added.
        self.changed(&source);
        Ok(session)
    }

    pub fn authorize_metered(
        &self,
        adapter_id: &str,
        workspace: &str,
        confirmed: bool,
    ) -> Result<()> {
        let store = mutex(&self.store)?;
        self.check_metered(&store, adapter_id, workspace, confirmed)
    }

    fn check_metered(
        &self,
        store: &Store,
        adapter_id: &str,
        workspace: &str,
        confirmed: bool,
    ) -> Result<()> {
        let Some(id) = adapter_id.strip_prefix("api:") else {
            return Ok(());
        };
        let account = store
            .provider_account(id)
            .map_err(db)?
            .filter(|a| a.enabled)
            .ok_or_else(|| RpcError::unavailable("API account is unavailable"))?;
        if account.metered && !store.metered_account_confirmed(id, workspace).map_err(db)? {
            if !confirmed {
                let name = vc_providers::provider(&account.provider)?.info().name;
                return Err(RpcError::permission_denied(format!(
                    "{} is a metered API account. Requests are billed to you by {}.",
                    account.alias, name
                ))
                .with_details(serde_json::json!({"meteredAccount":adapter_id})));
            }
            store.confirm_metered_account(id, workspace).map_err(db)?;
        }
        Ok(())
    }

    pub fn descriptor(&self, id: &str) -> Result<AdapterDescriptor> {
        let store = mutex(&self.store)?;
        Ok(self.resolve_adapter(&store, id)?.descriptor())
    }

    pub async fn adapters(&self) -> Result<AgentAdaptersResult> {
        let adapters = {
            let store = mutex(&self.store)?;
            let settings = store.get_all("user").map_err(db)?;
            let mut adapters = vec![adapter(&store, "claude-code")?, adapter(&store, "codex")?];
            adapters.extend(
                acp_adapters(&settings)?
                    .into_iter()
                    .map(|adapter| Box::new(adapter) as Box<dyn AgentAdapter>),
            );
            for account in store
                .provider_accounts()
                .map_err(db)?
                .into_iter()
                .filter(|a| a.enabled && chat_provider(&a.provider))
            {
                adapters.push(Box::new(self.http_adapter(
                    &store,
                    &account.id,
                    Vec::new(),
                )?));
            }
            adapters
        };
        let probes = adapters
            .into_iter()
            .map(|adapter| tokio::spawn(probe(adapter)))
            .collect::<Vec<_>>();
        let mut adapters = Vec::with_capacity(probes.len());
        for probe in probes {
            adapters.push(
                probe
                    .await
                    .map_err(|_| RpcError::internal("An agent probe failed"))?,
            );
        }
        Ok(AgentAdaptersResult { adapters })
    }
    pub fn root(&self, workspace: &str) -> Result<String> {
        mutex(&self.store)?
            .workspace_root(workspace)
            .map_err(db)?
            .ok_or_else(|| RpcError::not_found("Workspace was not found"))
    }
    pub fn session(&self, id: &str) -> Result<AgentSession> {
        mutex(&self.store)?
            .agent_session(id)
            .map_err(db)?
            .ok_or_else(missing)
    }
    pub fn create(&self, req: AgentCreateParams, cwd: String) -> Result<AgentSession> {
        self.create_with_mission(req, cwd, None)
    }

    pub fn create_with_mission(
        &self,
        req: AgentCreateParams,
        cwd: String,
        mission_id: Option<String>,
    ) -> Result<AgentSession> {
        self.create_scoped(req, cwd, mission_id, None, None)
    }

    pub fn create_review(
        &self,
        req: AgentCreateParams,
        cwd: String,
        source: String,
    ) -> Result<AgentSession> {
        self.create_scoped(req, cwd, None, Some(source), None)
    }

    pub fn create_arena(
        &self,
        req: AgentCreateParams,
        cwd: String,
        arena: String,
    ) -> Result<AgentSession> {
        self.create_scoped(req, cwd, None, None, Some(arena))
    }

    fn create_scoped(
        &self,
        req: AgentCreateParams,
        cwd: String,
        mission_id: Option<String>,
        review_of: Option<String>,
        arena_id: Option<String>,
    ) -> Result<AgentSession> {
        let store = mutex(&self.store)?;
        let info = self.resolve_adapter(&store, &req.adapter_id)?.descriptor();
        self.check_metered(
            &store,
            &req.adapter_id,
            &req.workspace_id,
            req.confirm_metered.unwrap_or(false),
        )?;
        let permission_mode = req.permission_mode.unwrap_or(info.default_mode.clone());
        require_mode(&info, &permission_mode)?;
        let ts = now();
        let session = AgentSession {
            id: uuid::Uuid::new_v4().to_string(),
            workspace_id: req.workspace_id,
            adapter_id: req.adapter_id,
            model: clean(req.model),
            title: clean(req.title).map_or_else(|| "New Chat".into(), |v| label(&v)),
            permission_mode,
            persona_id: clean(req.persona_id),
            instructions: clean(req.instructions),
            cwd,
            vendor_session_id: None,
            status: AgentStatus::Idle,
            created_at: ts.clone(),
            updated_at: ts,
            last_seq: 0,
            mission_id,
            review_of,
            arena_id,
            task_kind: req.task_kind.unwrap_or_default(),
            handoff_from: None,
            handoff: None,
            effort: None,
            lifecycle: SessionLifecycle::Created,
            environment: None,
            branch: None,
            worktree: None,
            task: None,
            last_error: None,
            archived_events: 0,
        };
        store.agent_insert(&session).map_err(db)?;
        drop(store);
        self.changed(&session);
        Ok(session)
    }
    pub fn list(&self, id: &str) -> Result<AgentListResult> {
        Ok(AgentListResult {
            sessions: mutex(&self.store)?.agent_sessions(id).map_err(db)?,
        })
    }
    pub fn get(&self, req: AgentGetParams) -> Result<AgentGetResult> {
        let store = mutex(&self.store)?;
        Ok(AgentGetResult {
            sharing: None,
            options: store.agent_session_options(&req.session_id).map_err(db)?,
            session: store
                .agent_session(&req.session_id)
                .map_err(db)?
                .ok_or_else(missing)?,
            events: store
                .agent_events(
                    &req.session_id,
                    req.after_seq,
                    req.before_seq,
                    req.limit.unwrap_or(300).min(20_000),
                )
                .map_err(db)?,
        })
    }
    pub fn update(&self, req: AgentUpdateParams) -> Result<AgentSession> {
        let jobs = mutex(&self.jobs)?;
        if jobs.contains_key(&req.session_id) {
            return Err(RpcError::conflict("An agent turn is running"));
        }
        let mut session = self.session(&req.session_id)?;
        let store = mutex(&self.store)?;
        if let Some(id) = req.adapter_id
            && id != session.adapter_id
        {
            if session.last_seq != 0 {
                return Err(RpcError::conflict(
                    "Adapter cannot change after the first message",
                ));
            }
            self.check_metered(
                &store,
                &id,
                &session.workspace_id,
                req.confirm_metered.unwrap_or(false),
            )?;
            session.adapter_id = id;
            session.permission_mode = self
                .resolve_adapter(&store, &session.adapter_id)?
                .descriptor()
                .default_mode;
        }
        if let Some(title) = clean(req.title) {
            session.title = label(&title);
        }
        if req.permission_mode.is_some() || req.model.is_some() {
            let descriptor = self
                .resolve_adapter(&store, &session.adapter_id)?
                .descriptor();
            let options = if descriptor.kind == "acp" {
                store.agent_session_options(&session.id).map_err(db)?
            } else {
                None
            };
            if let Some(mode) = req.permission_mode {
                if let Some(options) = &options {
                    if !options
                        .permission_modes
                        .iter()
                        .any(|choice| choice.id == mode)
                    {
                        return Err(RpcError::invalid_params("Unknown ACP permission mode"));
                    }
                } else {
                    require_mode(&descriptor, &mode)?;
                }
                session.permission_mode = mode;
            }
            if let Some(model) = req.model {
                let model = clean(Some(model));
                if let Some(choice) = &model
                    && descriptor.kind == "acp"
                    && !options.as_ref().is_some_and(|options| {
                        options.models.iter().any(|model| model.id == *choice)
                    })
                {
                    return Err(RpcError::invalid_params("Unknown ACP model"));
                }
                session.model = model;
            }
        }
        if let Some(effort) = req.effort {
            let effort = clean(Some(effort));
            if let Some(choice) = &effort
                && !store
                    .agent_session_options(&session.id)
                    .map_err(db)?
                    .is_some_and(|options| options.efforts.iter().any(|item| item.id == *choice))
            {
                return Err(RpcError::invalid_params(
                    "This agent did not offer that reasoning effort",
                ));
            }
            session.effort = effort;
        }
        if let Some(persona) = req.persona_id {
            session.persona_id = clean(Some(persona));
        }
        if let Some(instructions) = req.instructions {
            session.instructions = clean(Some(instructions));
        }
        if let Some(kind) = req.task_kind {
            session.task_kind = kind;
        }
        store.agent_update(&mut session).map_err(db)?;
        drop(store);
        self.changed(&session);
        Ok(session)
    }
    pub fn delete(&self, id: &str) -> Result<()> {
        let jobs = mutex(&self.jobs)?;
        if jobs.contains_key(id) {
            return Err(RpcError::conflict("An agent turn is running"));
        }
        let session = self.session(id)?;
        if let Some(arena) = session.arena_id.as_deref()
            && mutex(&self.store)?.arena_running(arena).map_err(db)?
        {
            return Err(RpcError::conflict(
                "Wait for the arena before deleting this session",
            ));
        }
        mutex(&self.store)?.agent_delete(id).map_err(db)?;
        Ok(())
    }
    fn clear_idle(
        &self,
        workspace: Option<&str>,
        clear: impl FnOnce(&Store) -> std::result::Result<(), vc_store::StoreError>,
    ) -> Result<()> {
        let jobs = mutex(&self.jobs)?;
        let store = mutex(&self.store)?;
        for id in jobs.keys() {
            if workspace.is_none()
                || store
                    .agent_session(id)
                    .map_err(db)?
                    .is_some_and(|session| Some(session.workspace_id.as_str()) == workspace)
            {
                return Err(RpcError::conflict(
                    "Stop active agent turns before deleting stored data",
                ));
            }
        }
        if store.has_active_missions(workspace).map_err(db)? {
            return Err(RpcError::conflict(
                "Finish or cancel active missions before deleting stored data",
            ));
        }
        if store.arena_active_in(workspace).map_err(db)? {
            return Err(RpcError::conflict(
                "Finish or cancel active arenas before deleting stored data",
            ));
        }
        clear(&store).map_err(db)
    }

    pub fn delete_all(&self, workspace: Option<&str>) -> Result<()> {
        self.clear_idle(workspace, |store| store.agent_delete_all(workspace))
    }

    pub fn forget_workspaces(&self) -> Result<()> {
        self.clear_idle(None, Store::forget_all)
    }

    pub fn active_workspace(&self, id: &str) -> Result<bool> {
        let jobs = mutex(&self.jobs)?;
        let store = mutex(&self.store)?;
        let sessions = store.agent_sessions(id).map_err(db)?;
        Ok(store.arena_active_in(Some(id)).map_err(db)?
            || sessions
                .iter()
                .any(|session| jobs.contains_key(&session.id)))
    }

    pub fn search(&self, req: AgentSearchParams) -> Result<AgentListResult> {
        let query = req.query.to_lowercase();
        let store = mutex(&self.store)?;
        let sessions = store.agent_sessions(&req.workspace_id).map_err(db)?;
        let mut found = Vec::new();
        for session in sessions {
            if session.title.to_lowercase().contains(&query)
                || store
                    .agent_events(&session.id, Some(0), None, u32::MAX)
                    .map_err(db)?
                    .iter()
                    .any(|entry| match &entry.event {
                        AgentEvent::UserMessage { text, .. }
                        | AgentEvent::AssistantMessage { text, .. } => {
                            text.to_lowercase().contains(&query)
                        }
                        _ => false,
                    })
            {
                found.push(session);
            }
        }
        Ok(AgentListResult { sessions: found })
    }
    pub fn export(&self, req: AgentExportParams) -> Result<AgentExportResult> {
        let store = mutex(&self.store)?;
        let session = store
            .agent_session(&req.session_id)
            .map_err(db)?
            .ok_or_else(missing)?;
        let events = store
            .agent_events(&session.id, Some(0), None, u32::MAX)
            .map_err(db)?;
        let content = match req.format {
            ExportFormat::Json => {
                let options = store.agent_session_options(&session.id).map_err(db)?;
                serde_json::to_string_pretty(&AgentGetResult {
                    session,
                    events,
                    options,
                    sharing: None,
                })
                .map_err(|error| RpcError::internal(error.to_string()))?
            }
            ExportFormat::Markdown => {
                let mut content = format!("# {}\n\n", session.title);
                for entry in events {
                    use std::fmt::Write;
                    match entry.event {
                        AgentEvent::UserMessage { text, .. } => {
                            let _ = writeln!(content, "## User\n\n{text}\n");
                        }
                        AgentEvent::AssistantMessage { text, .. } => {
                            let _ = writeln!(content, "## Assistant\n\n{text}\n");
                        }
                        AgentEvent::ToolStarted { name, title, .. } => {
                            let _ = writeln!(content, "### {name}\n\n{title}\n");
                        }
                        AgentEvent::ToolFinished {
                            output: Some(output),
                            ..
                        } => {
                            let _ = writeln!(content, "{}\n", fenced(&output));
                        }
                        AgentEvent::Error { message, .. } => {
                            let _ = writeln!(content, "Error: {message}\n");
                        }
                        _ => {}
                    }
                }
                content
            }
        };
        Ok(AgentExportResult { content })
    }

    pub fn send(self: &Arc<Self>, req: AgentSendParams) -> Result<()> {
        self.send_with_files(req, HashMap::new(), None)
    }

    /// Starts a turn. `hold` is kept until the turn ends (a slot of the host's ceiling).
    pub fn send_with_files(
        self: &Arc<Self>,
        req: AgentSendParams,
        files: HashMap<String, String>,
        hold: Option<Hold>,
    ) -> Result<()> {
        if req.text.trim().is_empty() {
            return Err(RpcError::invalid_params("Enter a message"));
        }
        let mut jobs = mutex(&self.jobs)?;
        if jobs.contains_key(&req.session_id) {
            return Err(RpcError::conflict("An agent turn is running"));
        }
        let mut session = self.session(&req.session_id)?;
        if let Some(arena) = session.arena_id.as_deref()
            && !mutex(&self.store)?.arena_running(arena).map_err(db)?
        {
            return Err(RpcError::cancelled("Arena is no longer running"));
        }
        let (selected, session_options, env, memory_limit) = {
            let store = mutex(&self.store)?;
            let selected: Box<dyn AgentAdapter> = if let Some(id) =
                session.adapter_id.strip_prefix("api:")
            {
                self.check_metered(&store, &session.adapter_id, &session.workspace_id, false)?;
                let account = store
                    .provider_account(id)
                    .map_err(db)?
                    .ok_or_else(|| RpcError::unavailable("API account is unavailable"))?;
                if account.metered {
                    let policy = effective_policy(&store, &session.workspace_id)?;
                    let (today, month) = store.metered_spend().map_err(db)?;
                    if let Err(refusal) = vc_routing::enforce(&policy, true, today, month, false) {
                        if req.override_spending_limit != Some(true) {
                            return Err(refusal);
                        }
                        // The user chose to send past the limit: keep a record of it.
                        let details = refusal.details.unwrap_or_default();
                        store
                            .spending_override(
                                &session,
                                details["limit"].as_str().unwrap_or_default(),
                                details["limitUsd"].as_f64().unwrap_or_default(),
                                details["spentUsd"].as_f64().unwrap_or_default(),
                            )
                            .map_err(db)?;
                        tracing::info!(session = %session.id, "metered spending limit overridden by the user");
                    }
                }

                let history = store
                    .agent_events(&session.id, Some(0), None, u32::MAX)
                    .map_err(db)?
                    .into_iter()
                    .filter_map(|entry| match entry.event {
                        AgentEvent::UserMessage { text, context, .. } => {
                            Some(vc_providers::Message {
                                role: vc_providers::Role::User,
                                content: format_prompt(&text, &context, Path::new(&session.cwd)),
                            })
                        }
                        AgentEvent::AssistantMessage { text, .. } => Some(vc_providers::Message {
                            role: vc_providers::Role::Assistant,
                            content: text,
                        }),
                        _ => None,
                    })
                    .collect();
                let mut history: Vec<vc_providers::Message> = history;
                if let (Some(first), Some(passport)) =
                    (history.first_mut(), session.handoff.as_ref())
                {
                    first.content = format!("{}\n\n{}", passport.markdown, first.content);
                }
                Box::new(self.http_adapter(&store, id, history)?)
            } else {
                self.resolve_adapter(&store, &session.adapter_id)?
            };
            let options = store.agent_session_options(&session.id).map_err(db)?;
            let env = profile_env(&store, &session.workspace_id);
            let memory_limit = store
                .get_all("user")
                .ok()
                .and_then(|user| {
                    user.get(MEMORY_LIMIT_SETTING)
                        .and_then(serde_json::Value::as_u64)
                })
                .filter(|mib| *mib > 0)
                .map(|mib| mib.saturating_mul(1024 * 1024));
            if selected.descriptor().kind != "http-api" {
                self.record_exposure(&store, &session, &env, selected.environment())?;
            }
            (selected, options, env, memory_limit)
        };
        let selected_acp = selected.descriptor().kind == "acp";
        let context = req.context.unwrap_or_default();
        let text = process::scrub(&req.text);
        let mut prompt = prompt_with_files(&text, &context, Path::new(&session.cwd), &files);
        if session.last_seq == 0
            && let Some(handoff) = &session.handoff
        {
            prompt = format!("{}\n\n{prompt}", handoff.markdown);
        }
        let prompt_bridge = session.adapter_id == "claude-code"
            && matches!(session.permission_mode.as_str(), "manual" | "acceptEdits");
        let request = TurnRequest {
            session_id: session.id.clone(),
            cwd: PathBuf::from(&session.cwd),
            prompt,
            model: session.model.clone(),
            permission_mode: session.permission_mode.clone(),
            effort: session.effort.clone(),
            instructions: session.instructions.clone(),
            vendor_session_id: session.vendor_session_id.clone(),
            first_turn: session.vendor_session_id.is_none(),
            executable_override: None,
            permission_endpoint: None,
            session_options,
            env,
            memory_limit,
        };
        if session.last_seq == 0 && session.title == "New Chat" {
            session.title = label(&text);
        }
        let checkpoint_error = if session.mission_id.is_none()
            && session.review_of.is_none()
            && session.arena_id.is_none()
            && selected.descriptor().kind != "http-api"
            // Only a native CLI's read-only mode skips the checkpoint: the host itself
            // launches it in that mode. An ACP mode id is the agent's own word, whoever
            // chose it, and proves nothing about writes.
            && (selected_acp || !matches!(session.permission_mode.as_str(), "plan" | "read-only"))
            && let Some(before) = self.before_turn.get()
        {
            before(&session).err()
        } else {
            None
        };
        session.status = AgentStatus::Running;
        self.append(
            &mut session,
            AgentEvent::UserMessage {
                text,
                context,
                proposed_by: req.proposed_by.clone(),
            },
        )?;
        if let Some(error) = checkpoint_error {
            self.append(
                &mut session,
                AgentEvent::Diagnostic {
                    message: format!("Automatic checkpoint failed: {}", error.message),
                },
            )?;
        }
        let job = Arc::new(Job {
            started_at: chrono::Utc::now().to_rfc3339(),
            hold: Mutex::new(hold),
            ..Job::default()
        });
        jobs.insert(session.id.clone(), job.clone());
        drop(jobs);
        self.changed(&session);
        let manager = self.clone();
        let (tx, mut rx) = mpsc::unbounded_channel();
        let events = tx.clone();
        let sink = EventSink::new(
            move |event| {
                let _ = events.send(Work::Event(event));
            },
            move |outcome| {
                let _ = tx.send(Work::Closed(outcome));
            },
        );
        let launch_job = job.clone();
        let launch_sink = sink.clone();
        tokio::spawn(async move {
            let mut request = request;
            let run = async {
                if prompt_bridge {
                    let bridge = Arc::new(Bridge::start(launch_sink.clone()).await?);
                    request.permission_endpoint = Some(bridge.endpoint.clone());
                    *mutex(&launch_job.bridge)? = Some(bridge);
                }
                if launch_job.cancelled.load(Ordering::Acquire) {
                    launch_job.cancel();
                    cancelled(&launch_sink);
                    return Ok(());
                }
                let process = selected.start_turn(request, launch_sink.clone()).await?;
                let mut handle = mutex(&launch_job.process)?;
                if launch_job.cancelled.load(Ordering::Acquire) {
                    process.cancel();
                }
                *handle = Some(process);
                Ok::<(), RpcError>(())
            };
            if let Err(error) = run.await {
                launch_sink.event(AgentEvent::Error {
                    code: AgentErrorCode::SpawnFailed,
                    message: error.message,
                    recoverable: true,
                });
                launch_sink.close(Outcome::Error);
            }
        });
        drop(sink);
        // Usage from a Codeshare guest's funded send is attributed to that guest.
        let share_usage = req
            .proposed_by
            .as_ref()
            .filter(|author| author.direct)
            .map(|author| UsageShare {
                share_id: author.share_id.clone(),
                guest_id: author.guest_id.clone(),
            });
        tokio::spawn(async move {
            let id = session.id.clone();
            let mut permissions = HashSet::new();
            let mut completed = false;
            while let Some(work) = rx.recv().await {
                match work {
                    Work::Event(mut event) => {
                        if let AgentEvent::Usage { share, .. } = &mut event {
                            share.clone_from(&share_usage);
                        }
                        let was_completed = completed;
                        let finishes = matches!(event, AgentEvent::TurnCompleted { .. });
                        if was_completed && !matches!(event, AgentEvent::Diagnostic { .. }) {
                            continue;
                        }
                        match &event {
                            AgentEvent::SessionStarted {
                                vendor_session_id,
                                model,
                                permission_mode,
                            } => {
                                session.vendor_session_id = Some(vendor_session_id.clone());
                                if model.is_some() {
                                    session.model = model.clone();
                                }
                                if selected_acp && let Some(mode) = permission_mode {
                                    session.permission_mode = mode.clone();
                                }
                            }
                            AgentEvent::PermissionRequested { request_id, .. } => {
                                permissions.insert(request_id.clone());
                                session.status = AgentStatus::AwaitingPermission;
                            }
                            AgentEvent::PermissionResolved { request_id, .. } => {
                                permissions.remove(request_id);
                                if permissions.is_empty() {
                                    session.status = AgentStatus::Running;
                                }
                            }
                            AgentEvent::TurnCompleted { is_error, .. } => {
                                session.status = if *is_error {
                                    AgentStatus::Error
                                } else {
                                    AgentStatus::Idle
                                };
                            }
                            _ => {}
                        }
                        let persist = manager.clone();
                        let result = tokio::task::spawn_blocking(move || {
                            let result: Result<()> = (|| {
                                let mut jobs = mutex(&persist.jobs)?;
                                if was_completed {
                                    let current = mutex(&persist.store)?
                                        .agent_session(&session.id)
                                        .map_err(db)?;
                                    let Some(current) = current else {
                                        return Ok(());
                                    };
                                    session = current;
                                }
                                persist.append(&mut session, event)?;
                                if finishes {
                                    jobs.remove(&session.id);
                                }
                                Ok(())
                            })();
                            (session, result)
                        })
                        .await;
                        match result {
                            Ok((next, Ok(()))) => {
                                session = next;
                                completed |= finishes;
                            }
                            Ok((next, Err(error))) => {
                                session = next;
                                tracing::error!(%error,"Could not persist agent event");
                                job.cancel();
                            }
                            Err(error) => {
                                tracing::error!(%error,"Agent store worker failed");
                                job.cancel();
                                return;
                            }
                        }
                    }
                    Work::Closed(outcome) => {
                        job.cancel();
                        if completed {
                            break;
                        }
                        let persist = manager.clone();
                        let mut final_session = session;
                        final_session.status = if outcome == Outcome::Error {
                            AgentStatus::Error
                        } else {
                            AgentStatus::Idle
                        };
                        let result = tokio::task::spawn_blocking(move || {
                            let mut jobs = mutex(&persist.jobs)?;
                            mutex(&persist.store)?
                                .agent_update(&mut final_session)
                                .map_err(db)?;
                            jobs.remove(&id);
                            drop(jobs);
                            persist.changed(&final_session);
                            Ok::<(), RpcError>(())
                        })
                        .await;
                        if !matches!(result, Ok(Ok(()))) {
                            tracing::error!("Could not close agent turn");
                        }
                        break;
                    }
                }
            }
        });
        Ok(())
    }

    /// Whether a turn of this session is running.
    pub fn running(&self, id: &str) -> Result<bool> {
        Ok(mutex(&self.jobs)?.contains_key(id))
    }
    /// The processes of running turns, as `(session id, pid, turn start)`.
    pub fn processes(&self) -> Result<Vec<(String, u32, String)>> {
        Ok(mutex(&self.jobs)?
            .iter()
            .filter_map(|(id, job)| {
                let pid = job.process.lock().ok()?.as_ref()?.pid()?;
                Some((id.clone(), pid, job.started_at.clone()))
            })
            .collect())
    }
    /// Takes what the running turn holds, so a restart carries the turn's slot into the
    /// next turn instead of competing for a new one. `None` when no turn runs.
    pub fn take_hold(&self, id: &str) -> Result<Option<Hold>> {
        let Some(job) = mutex(&self.jobs)?.get(id).cloned() else {
            return Ok(None);
        };
        Ok(mutex(&job.hold)?.take())
    }
    /// Gives a hold back to the turn still running in the session; with no turn, it is released.
    pub fn return_hold(&self, id: &str, hold: Hold) -> Result<()> {
        if let Some(job) = mutex(&self.jobs)?.get(id).cloned() {
            *mutex(&job.hold)? = Some(hold);
        }
        Ok(())
    }
    pub fn cancel(&self, id: &str) -> Result<()> {
        let jobs = mutex(&self.jobs)?;
        if let Some(job) = jobs.get(id) {
            job.cancel();
            return Ok(());
        }
        drop(jobs);
        self.session(id)?;
        Ok(())
    }
    pub fn respond(&self, req: AgentPermissionParams) -> Result<()> {
        let job = mutex(&self.jobs)?
            .get(&req.session_id)
            .cloned()
            .ok_or_else(missing)?;
        if let Some(bridge) = mutex(&job.bridge)?.clone() {
            return bridge.respond(
                &req.request_id,
                req.decision,
                req.message.map(|message| process::filtered(&message)),
            );
        }
        mutex(&job.process)?
            .as_ref()
            .ok_or_else(|| RpcError::not_found("No permission prompt is pending"))?
            .respond(req)
    }

    fn changed(&self, session: &AgentSession) {
        (self.emit)(Event::Session(Box::new(session.clone())));
    }
    /// Publishes a session as the store derives it now. For a change no session event
    /// carries: its mission was paused or resumed, which changes its lifecycle.
    pub fn republish(&self, id: &str) -> Result<()> {
        self.changed(&self.session(id)?);
        Ok(())
    }
    pub fn record_event(&self, id: &str, event: AgentEvent) -> Result<()> {
        let _jobs = mutex(&self.jobs)?;
        let entry = {
            let mut store = mutex(&self.store)?;
            let mut session = store.agent_session(id).map_err(db)?.ok_or_else(missing)?;
            store.agent_append(&mut session, &event).map_err(db)?
        };
        (self.emit)(Event::Entry(AgentEventEnvelope {
            session_id: id.into(),
            seq: Some(entry.seq),
            ts: entry.ts,
            event,
        }));
        Ok(())
    }

    pub async fn run_turn(
        self: &Arc<Self>,
        request: AgentSendParams,
        mut events: tokio::sync::broadcast::Receiver<vc_protocol::EventEnvelope>,
    ) -> Result<AgentGetResult> {
        let start = self.clone();
        let id = request.session_id.clone();
        let previously = tokio::task::spawn_blocking(move || -> Result<u64> {
            let previous = start.session(&request.session_id)?.last_seq;
            start.send(request)?;
            Ok(previous)
        })
        .await
        .map_err(|error| RpcError::internal(error.to_string()))??;
        loop {
            match events.recv().await {
                Ok(envelope)
                    if envelope.event == "agents.sessionChanged"
                        && envelope.payload["session"]["id"] == id => {}
                Ok(_) => continue,
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                Err(tokio::sync::broadcast::error::RecvError::Closed) => {
                    return Err(RpcError::unavailable("Agent event stream ended"));
                }
            }
            let agents = self.clone();
            let session_id = id.clone();
            let result = tokio::task::spawn_blocking(move || -> Result<Option<AgentGetResult>> {
                let state = agents.session(&session_id)?;
                if matches!(
                    state.status,
                    AgentStatus::Running | AgentStatus::AwaitingPermission
                ) || state.last_seq <= previously
                {
                    return Ok(None);
                }
                let result = agents.get(AgentGetParams {
                    session_id,
                    after_seq: Some(previously),
                    before_seq: None,
                    limit: Some(20000),
                })?;
                Ok(Some(result))
            })
            .await
            .map_err(|error| RpcError::internal(error.to_string()))??;
            if let Some(result) = result {
                return Ok(result);
            }
        }
    }

    fn append(&self, session: &mut AgentSession, mut event: AgentEvent) -> Result<()> {
        let (seq, ts) = if matches!(event, AgentEvent::AssistantDelta { .. }) {
            (None, now())
        } else {
            let mut store = mutex(&self.store)?;
            if let AgentEvent::Error { code, message, .. } = &mut event
                && matches!(
                    code,
                    AgentErrorCode::VendorError | AgentErrorCode::ProcessExit
                )
                && let Some(until) = limit_reached(&store, &session.adapter_id)?
            {
                *code = AgentErrorCode::RateLimit;
                message.push_str(&format!(
                    "\nThe agent's own limit report says its usage limit is reached until {until}."
                ));
            }
            let entry = store.agent_append(session, &event).map_err(db)?;
            (Some(entry.seq), entry.ts)
        };
        let change = matches!(
            event,
            AgentEvent::SessionStarted { .. }
                | AgentEvent::PermissionRequested { .. }
                | AgentEvent::PermissionResolved { .. }
                | AgentEvent::TurnCompleted { .. }
        );
        (self.emit)(Event::Entry(AgentEventEnvelope {
            session_id: session.id.clone(),
            seq,
            ts,
            event,
        }));
        if change {
            self.changed(session);
        }
        Ok(())
    }
}

/// A turn that failed while the agent's current limit report (its own, or its CLI's for an
/// ACP variant) says the limit is used up failed on that limit: the reset time, RFC 3339.
/// Codex and the ACP agents state no limit in their error messages, so the report is the
/// only source; without a current report the error stays a vendor error.
fn limit_reached(store: &Store, adapter_id: &str) -> Result<Option<String>> {
    let key = limit_key(adapter_id);
    Ok(store
        .usage_limits()
        .map_err(db)?
        .limits
        .into_iter()
        .filter(|limit| {
            limit.current
                && limit_key(&limit.adapter_id) == key
                && limit_exhausted(limit.status.as_deref(), limit.utilization)
        })
        .filter_map(|limit| limit.resets_at)
        .reduce(f64::max)
        .and_then(|until| chrono::DateTime::from_timestamp(until as i64, 0))
        .map(|until| until.to_rfc3339()))
}

fn effective_policy(store: &Store, workspace: &str) -> Result<RoutingPolicy> {
    let scoped = store
        .get_all(&format!("workspace:{workspace}"))
        .map_err(db)?;
    let user = store.get_all("user").map_err(db)?;
    scoped
        .get(vc_routing::POLICY_KEY)
        .or_else(|| user.get(vc_routing::POLICY_KEY))
        .cloned()
        .map(vc_routing::parse)
        .transpose()
        .map(Option::unwrap_or_default)
}

fn cancelled(sink: &EventSink) {
    sink.event(AgentEvent::TurnCompleted {
        stop_reason: Some("cancelled".into()),
        duration_ms: None,
        is_error: false,
    });
    sink.close(Outcome::Cancelled);
}

async fn probe(adapter: Box<dyn AgentAdapter>) -> AgentAdapterInfo {
    let descriptor = adapter.descriptor();
    let status = tokio::time::timeout(Duration::from_secs(10), adapter.probe())
        .await
        .unwrap_or_else(|_| AdapterStatus {
            install_hint: None,
            installed: false,
            executable_path: None,
            version: None,
            auth: process::unknown_auth(),
            problems: vec!["The CLI probe timed out after 10 seconds".into()],
        });
    AgentAdapterInfo { descriptor, status }
}

fn label(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(60)
        .collect()
}
fn fenced(text: &str) -> String {
    let max = text
        .split(|c: char| c != '`')
        .map(str::len)
        .max()
        .unwrap_or(0);
    let delimiter = "`".repeat(3.max(max + 1));
    format!("{delimiter}\n{text}\n{delimiter}")
}

pub fn format_prompt(text: &str, context: &[ContextItem], root: &Path) -> String {
    prompt_with_files(text, context, root, &HashMap::new())
}

fn prompt_with_files(
    text: &str,
    context: &[ContextItem],
    root: &Path,
    files: &HashMap<String, String>,
) -> String {
    if context.is_empty() {
        return text.to_owned();
    }
    use std::fmt::Write;
    let mut prompt = format!("{text}\n\n<viscosity-workspace-context>\n");
    for item in context {
        let (path, selection) = match item {
            ContextItem::File { path } => (path, None),
            ContextItem::ProjectMemory { text, .. } => {
                let _ = writeln!(prompt, "Project memory:\n{}", fenced(text));
                continue;
            }
            ContextItem::Selection {
                path,
                start_line,
                end_line,
                text,
            } => (path, Some((start_line, end_line, text))),
        };
        let content = files.get(path);
        let path = Path::new(path)
            .strip_prefix(root)
            .unwrap_or(Path::new(path))
            .to_string_lossy()
            .replace(['\r', '\n'], " ");
        if let Some((start, end, content)) = selection {
            let _ = writeln!(
                prompt,
                "Selection from {path}:{start}-{end}\n{}",
                fenced(content)
            );
        } else {
            let _ = writeln!(prompt, "File: {path}");
            if let Some(content) = content {
                let _ = writeln!(prompt, "{}", fenced(content));
            }
        }
    }
    prompt.push_str("</viscosity-workspace-context>");
    prompt
}
