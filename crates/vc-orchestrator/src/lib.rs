#![forbid(unsafe_code)]
mod actor;
mod contracts;
pub mod review_contract;
mod services;
mod slots;
mod worker;
pub use slots::{DEFAULT as DEFAULT_MAX_PROCESSES, SETTING as MAX_PROCESSES_SETTING, Slot, Slots};
pub use worker::validate_command;

use actor::{Actor, Message};
use services::Services;
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard},
};
use tokio::sync::{broadcast, mpsc, oneshot};
use vc_agents::sessions::SessionManager;
use vc_fs::PathPolicy;
use vc_git::Git;
use vc_protocol::*;
use vc_store::Store;

pub type Result<T> = std::result::Result<T, RpcError>;

pub enum Event {
    Mission(Box<MissionChanged>),
    Task(Box<MissionTaskChanged>),
    Log(MissionLogChanged),
}

pub enum Action {
    Update(Vec<MissionPlanStep>),
    ApprovePlan,
    Pause,
    Resume,
    Cancel,
    ApproveMerge(String),
    Reject(String, String),
    /// Continue a stopped task where it is: same worktree, branch, commits and session.
    Retry(String),
    /// Remove the task's worktree and branch and start it again (needs confirmation).
    Rebuild(String, bool),
    /// Run the planner again for a mission that has no tasks.
    Replan,
    /// Give a stopped task to another agent (already checked by `Orchestrator::reassign`).
    Reassign(String, Role, String),
    /// The user accepts the task's changes outside its declared scope.
    AcceptScope(String),
    Finish(MissionFinishAction, bool),
    Delete(bool),
}

pub struct Orchestrator {
    services: Arc<Services>,
    actors: Mutex<HashMap<String, mpsc::UnboundedSender<Message>>>,
}

pub struct Dependencies {
    pub data_dir: PathBuf,
    pub store: Arc<Mutex<Store>>,
    pub git: Arc<Mutex<Git>>,
    pub paths: Arc<Mutex<PathPolicy>>,
    pub agents: Arc<SessionManager>,
    pub events: broadcast::Sender<EventEnvelope>,
}

fn lock<T>(value: &Mutex<T>) -> Result<MutexGuard<'_, T>> {
    value
        .lock()
        .map_err(|_| RpcError::internal("Mission service state is unavailable"))
}

fn db(error: vc_store::StoreError) -> RpcError {
    RpcError::io(error.to_string())
}
fn now() -> String {
    chrono::Utc::now().to_rfc3339()
}
fn missing() -> RpcError {
    RpcError::not_found("Mission was not found")
}

impl Drop for Orchestrator {
    fn drop(&mut self) {
        let mut live = self
            .services
            .live
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *live = false;
    }
}

impl Orchestrator {
    pub fn new(
        dependencies: Dependencies,
        emit: impl Fn(Event) + Send + Sync + 'static,
    ) -> Result<Self> {
        let slots = Slots::new(&*lock(&dependencies.store)?);
        let services = Arc::new(Services {
            slots,
            deps: dependencies,
            live: Mutex::new(true),
            cancelled_turns: Mutex::default(),
            emit: Box::new(emit),
        });
        {
            let list = lock(&services.deps.store)?
                .recoverable_missions()
                .map_err(db)?;
            for mission in list {
                let mut snapshot = services.details(&mission.id)?;
                let mut interrupted = false;
                for task in &mut snapshot.tasks {
                    if matches!(
                        task.status,
                        MissionTaskStatus::Implementing
                            | MissionTaskStatus::Validating
                            | MissionTaskStatus::Reviewing
                            | MissionTaskStatus::Merging
                            | MissionTaskStatus::ChangesRequested
                    ) {
                        task.status = MissionTaskStatus::Interrupted;
                        task.waiting_for_permission = false;
                        task.error = Some("The host restarted during this step".into());
                        interrupted = true;
                    }
                }
                if mission.status == MissionStatus::Paused && !interrupted {
                    continue;
                }
                // A mission stopped while planning can plan again (Action::Replan).
                snapshot.mission.status = MissionStatus::NeedsAttention;
                snapshot.mission.error = Some(
                    if mission.status == MissionStatus::Planning {
                        "The host restarted while the mission was planning"
                    } else {
                        "The host restarted while the mission was active"
                    }
                    .into(),
                );
                services.save(
                    &mut snapshot,
                    None,
                    "recovery",
                    "Interrupted steps were preserved after host restart.",
                    None,
                )?;
            }
        }
        Ok(Self {
            services,
            actors: Mutex::new(HashMap::new()),
        })
    }

    pub fn crews(&self) -> Result<CrewList> {
        Ok(CrewList {
            crews: lock(&self.services.deps.store)?.crews().map_err(db)?,
        })
    }
    pub fn save_crew(&self, params: CrewSaveParams) -> Result<CrewRecord> {
        validate_crew(&params.crew)?;
        let name = params.name.trim();
        if name.is_empty() {
            return Err(RpcError::invalid_params("Enter a crew name"));
        }
        let id = params
            .id
            .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
        lock(&self.services.deps.store)?
            .crew_save(&id, name, &params.crew)
            .map_err(|error| {
                if error.to_string().contains("crews.name") {
                    RpcError::already_exists("A crew with that name already exists")
                } else {
                    db(error)
                }
            })
    }
    pub fn delete_crew(&self, id: &str) -> Result<()> {
        if lock(&self.services.deps.store)?
            .crew_delete(id)
            .map_err(db)?
        {
            Ok(())
        } else {
            Err(RpcError::not_found("Crew was not found"))
        }
    }
    pub fn list(&self, workspace: &str) -> Result<MissionList> {
        Ok(MissionList {
            missions: lock(&self.services.deps.store)?
                .missions(workspace)
                .map_err(db)?,
        })
    }
    pub fn get(&self, id: &str) -> Result<MissionDetails> {
        self.services.details(id)
    }
    pub fn passport(&self, id: &str, key: &str) -> Result<MissionPassport> {
        lock(&self.services.deps.store)?
            .mission_passport(id, key)
            .map_err(db)?
            .ok_or_else(|| {
                RpcError::not_found("No Context Passport has been recorded for this task")
            })
    }

    pub fn slots(&self) -> Arc<Slots> {
        self.services.slots.clone()
    }

    /// Everything waiting on the user across missions.
    pub fn queue(&self) -> Result<MissionQueue> {
        let missions = lock(&self.services.deps.store)?
            .open_missions()
            .map_err(db)?;
        let mut items = Vec::new();
        for mission in missions {
            let details = self.services.details(&mission.id)?;
            let item =
                |kind, task: Option<&MissionTask>, session: Option<String>, detail: String| {
                    MissionQueueItem {
                        kind,
                        mission_id: mission.id.clone(),
                        mission_title: mission.title.clone(),
                        workspace_id: mission.workspace_id.clone(),
                        task_key: task.map(|t| t.key.clone()),
                        task_title: task.map(|t| t.title.clone()),
                        session_id: session,
                        detail,
                    }
                };
            if mission.status == MissionStatus::AwaitingPlanApproval {
                items.push(item(
                    MissionQueueKind::PlanApproval,
                    None,
                    mission.planner_session_id.clone(),
                    format!("{} planned tasks wait for approval.", details.tasks.len()),
                ));
            }
            if mission.status == MissionStatus::Planning
                && let Some(planner) = &mission.planner_session_id
                && self
                    .services
                    .deps
                    .agents
                    .session(planner)
                    .is_ok_and(|state| state.status == AgentStatus::AwaitingPermission)
            {
                items.push(item(
                    MissionQueueKind::Permission,
                    None,
                    Some(planner.clone()),
                    "The planner is waiting for permission in its conversation.".into(),
                ));
            }
            for task in &details.tasks {
                if task.waiting_for_permission {
                    let session = if task.status == MissionTaskStatus::Reviewing {
                        task.review_session_id.clone()
                    } else {
                        task.session_id.clone()
                    };
                    items.push(item(
                        MissionQueueKind::Permission,
                        Some(task),
                        session,
                        "The agent is waiting for permission in its conversation.".into(),
                    ));
                }
                if task.status != MissionTaskStatus::AwaitingMergeApproval {
                    continue;
                }
                if !task.out_of_scope.is_empty() && !task.out_of_scope_accepted {
                    items.push(item(
                        MissionQueueKind::OutOfScope,
                        Some(task),
                        None,
                        format!(
                            "Changed outside its scope: {}",
                            task.out_of_scope.join(", ")
                        ),
                    ));
                } else {
                    items.push(item(
                        MissionQueueKind::MergeApproval,
                        Some(task),
                        None,
                        task.error
                            .clone()
                            .unwrap_or_else(|| "Merge is waiting for approval.".into()),
                    ));
                }
            }
        }
        Ok(MissionQueue { items })
    }

    /// Gives a failed, interrupted or cancelled task to another agent. The role is checked
    /// here, where adapters can be read, then applied by the mission's actor.
    pub fn reassign(&self, params: MissionReassignParams) -> Result<()> {
        let details = self.get(&params.mission_id)?;
        let adapters = self.adapters()?;
        check_role(&adapters, RoleKind::Implementer, &params.role)?;
        self.services.deps.agents.authorize_metered(
            &params.role.adapter_id,
            &details.mission.workspace_id,
            params.confirm_metered.unwrap_or(false),
        )?;
        self.command(
            &params.mission_id,
            Action::Reassign(params.key, params.role, params.reason),
        )
    }

    /// Saves an edited plan; a task's assignee is checked like a crew implementer.
    pub fn update_plan(&self, id: &str, steps: Vec<MissionPlanStep>) -> Result<()> {
        if steps.iter().any(|step| step.spec.assignee.is_some()) {
            let adapters = self.adapters()?;
            for role in steps.iter().filter_map(|step| step.spec.assignee.as_ref()) {
                check_role(&adapters, RoleKind::Implementer, role)?;
            }
        }
        self.command(id, Action::Update(steps))
    }

    fn adapters(&self) -> Result<Vec<AgentAdapterInfo>> {
        Ok(tokio::runtime::Handle::current()
            .block_on(self.services.deps.agents.adapters())?
            .adapters)
    }

    pub fn create(&self, params: MissionCreateParams) -> Result<Mission> {
        validate_crew(&params.crew)?;
        if params.goal.trim().is_empty() {
            return Err(RpcError::invalid_params("Enter a mission goal"));
        }
        let options = &params.options;
        if !(1..=4).contains(&options.max_parallel) || options.max_review_rounds > 2 {
            return Err(RpcError::invalid_params(
                "Parallel tasks must be 1–4 and review rounds must be 0–2",
            ));
        }
        if [
            options.planner_timeout_secs,
            options.implementer_timeout_secs,
            options.reviewer_timeout_secs,
        ]
        .into_iter()
        .flatten()
        .any(|secs| !(1..=86_400).contains(&secs))
            || options.max_auto_retries.is_some_and(|n| n > 3)
        {
            return Err(RpcError::invalid_params(
                "Turn timeouts must be 1–86400 seconds and automatic retries 0–3",
            ));
        }
        if let Some(v) = &params.options.validation {
            check_validation(v)?;
        }
        if let Some(tasks) = &params.tasks {
            contracts::validate_plan(tasks)?;
        }
        let root = self.services.workspace(&params.workspace_id)?;
        let (base_ref, base_sha) = self
            .services
            .repo(&root, |repo| {
                let info = repo.info(String::new())?;
                if !info.has_commits {
                    return Err(RpcError::invalid_params(
                        "The Git repository has no commits",
                    ));
                }
                if !info.identity_configured {
                    return Err(RpcError::invalid_params(
                        "Git user.name and user.email are not configured",
                    ));
                }
                let reference = params.base_ref.clone().or(info.branch).ok_or_else(|| {
                    RpcError::invalid_params("Select a base branch for detached HEAD")
                })?;
                let sha = repo.resolve_ref(&reference).map_err(|error| {
                    RpcError::invalid_params(format!(
                        "Invalid mission base {reference}: {}",
                        error.message
                    ))
                })?;
                Ok((reference, sha))
            })
            .map_err(|e| {
                if e.code == ErrorCode::NotFound {
                    RpcError::invalid_params(e.message)
                } else {
                    e
                }
            })?;
        let adapters = self.adapters()?;
        // Tasks written by the user need no planner: its role is neither checked nor used.
        let planner = params.tasks.is_none().then_some(&params.crew.planner);
        let assignees = params
            .tasks
            .iter()
            .flatten()
            .filter_map(|task| task.spec.assignee.as_ref());
        // A role is only given to an adapter whose manifest says it can fill it.
        for (kind, role) in planner
            .map(|role| (RoleKind::Planner, role))
            .into_iter()
            .chain(
                params
                    .crew
                    .implementers
                    .iter()
                    .chain(assignees)
                    .map(|role| (RoleKind::Implementer, role)),
            )
            .chain(
                params
                    .crew
                    .reviewer
                    .iter()
                    .map(|role| (RoleKind::Reviewer, role)),
            )
        {
            check_role(&adapters, kind, role)?;
        }
        let assignees = params
            .tasks
            .iter()
            .flatten()
            .filter_map(|task| task.spec.assignee.as_ref());
        for role in planner
            .into_iter()
            .chain(&params.crew.reviewer)
            .chain(assignees)
        {
            let confirmed = params
                .confirm_metered
                .as_ref()
                .is_some_and(|ids| ids.contains(&role.adapter_id));
            self.services.deps.agents.authorize_metered(
                &role.adapter_id,
                &params.workspace_id,
                confirmed,
            )?;
        }
        let id = uuid::Uuid::new_v4().to_string();
        let name = format!("m-{}", short(&id));
        let tree = self
            .services
            .add(&params.workspace_id, &root, &name, &base_sha)?;
        let title = params
            .title
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| {
                params
                    .goal
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
                    .chars()
                    .take(80)
                    .collect()
            });
        let ts = now();
        let mut options = params.options;
        // Stored explicitly, so a later change of the defaults does not alter this mission.
        for (field, role) in [
            &mut options.planner_timeout_secs,
            &mut options.implementer_timeout_secs,
            &mut options.reviewer_timeout_secs,
        ]
        .into_iter()
        .zip(0..)
        {
            field.get_or_insert(TURN_TIMEOUTS[role]);
        }
        options.max_auto_retries.get_or_insert(0);
        let status = match &params.tasks {
            None => MissionStatus::Planning,
            Some(_) if options.approve_plan => MissionStatus::AwaitingPlanApproval,
            Some(_) => MissionStatus::Running,
        };
        let mission = Mission {
            id,
            workspace_id: params.workspace_id,
            title,
            goal: params.goal,
            status,
            base_ref,
            base_sha,
            integration_branch: tree.branch,
            integration_worktree: tree.path,
            crew: params.crew,
            options,
            plan_raw: None,
            error: None,
            created_at: ts.clone(),
            updated_at: ts,
            planner_session_id: None,
            finish_action: None,
            merged: 0,
            total: 0,
        };
        let direct = params.tasks.is_some();
        let mut snapshot = MissionDetails {
            mission,
            tasks: params
                .tasks
                .unwrap_or_default()
                .into_iter()
                .enumerate()
                .map(|(i, step)| contracts::task(step, i as u32))
                .collect(),
            log: Vec::new(),
        };
        self.services.save(
            &mut snapshot,
            None,
            "created",
            if direct {
                "Integration worktree created. Tasks were written by the user; no planner runs."
            } else {
                "Integration worktree created."
            },
            None,
        )?;
        let result = snapshot.mission.clone();
        self.start(snapshot)?;
        Ok(result)
    }

    fn start(&self, snapshot: MissionDetails) -> Result<mpsc::UnboundedSender<Message>> {
        let mut actors = lock(&self.actors)?;
        if let Some(sender) = actors.get(&snapshot.mission.id)
            && !sender.is_closed()
        {
            return Ok(sender.clone());
        }
        let (tx, rx) = mpsc::unbounded_channel();
        let weak = tx.downgrade();
        actors.insert(snapshot.mission.id.clone(), tx.clone());
        let services = self.services.clone();
        tokio::spawn(Actor::new(snapshot, services, weak).run(rx));
        Ok(tx)
    }

    pub fn command(&self, id: &str, action: Action) -> Result<()> {
        let details = self.get(id)?;
        let tx = self.start(details)?;
        let (reply, rx) = oneshot::channel();
        tx.send(Message::Command(action, reply))
            .map_err(|_| RpcError::unavailable("Mission actor is unavailable"))?;
        tokio::runtime::Handle::current()
            .block_on(rx)
            .map_err(|_| RpcError::unavailable("Mission actor stopped"))?
    }
}

fn short(id: &str) -> &str {
    id.split('-').next().unwrap_or(id)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RoleKind {
    Planner,
    Implementer,
    Reviewer,
}

/// Why an adapter cannot fill a role in the given permission mode, read from its capability
/// manifest. `None` when it can.
pub fn role_gap(adapter: &AdapterDescriptor, role: RoleKind, mode: &str) -> Option<String> {
    use CapabilitySupport::{Supported, Unsupported};
    let manifest = &adapter.capabilities.manifest;
    let name = &adapter.name;
    if manifest.session_creation == Unsupported {
        return Some(format!("{name} cannot start sessions."));
    }
    match role {
        RoleKind::Planner => None,
        RoleKind::Implementer => (manifest.filesystem_operations == Unsupported)
            .then(|| format!("{name} cannot be an implementer: it has no filesystem operations.")),
        // A reviewer must not be able to change the files it reviews without the user:
        // it cannot write at all, runs in a read-only mode, or asks before each change.
        // `agent-managed` (every ACP agent before a session exists) is accepted on trust:
        // the agent supports approval requests, but whether its own configuration asks
        // before each change cannot be checked from here. The UI says so where such an
        // agent is chosen as planner or reviewer.
        RoleKind::Reviewer => {
            let read_only = matches!(
                mode,
                "plan" | "read-only" | "read_only" | "ask" | "chat-only"
            );
            let asks = manifest.approval_requests == Supported
                && matches!(mode, "manual" | "agent-managed");
            (manifest.filesystem_operations != Unsupported && !read_only && !asks).then(|| {
                format!(
                    "{name} cannot be a reviewer in permission mode {mode}: it could change files without asking and cannot run read-only that way. Choose a read-only mode or another adapter."
                )
            })
        }
    }
}

fn validate_crew(crew: &Crew) -> Result<()> {
    if !(1..=4).contains(&crew.implementers.len()) {
        return Err(RpcError::invalid_params("Choose 1–4 implementers"));
    }
    crew.implementers.iter().try_for_each(can_edit)
}

fn can_edit(role: &Role) -> Result<()> {
    if role.adapter_id.starts_with("api:")
        || matches!(
            role.permission_mode.as_str(),
            "plan" | "read-only" | "ask" | "chat-only"
        )
    {
        return Err(RpcError::invalid_params(format!(
            "Implementer {} needs a permission mode that can edit",
            role.adapter_id
        )));
    }
    Ok(())
}

pub(crate) fn check_validation(v: &MissionValidation) -> Result<()> {
    if v.argv
        .first()
        .is_none_or(|program| program.trim().is_empty())
        || v.argv.iter().any(|arg| arg.contains('\0'))
        || v.timeout_secs == 0
    {
        return Err(RpcError::invalid_params(
            "Validation requires a program, arguments without NUL, and a positive timeout",
        ));
    }
    Ok(())
}

/// The role is installed, offers its permission mode, and its manifest says the adapter can
/// fill it; otherwise a specific `invalid_params` (details `kind: role_unsupported` for a
/// manifest gap).
fn check_role(adapters: &[AgentAdapterInfo], kind: RoleKind, role: &Role) -> Result<()> {
    let adapter = adapters
        .iter()
        .find(|a| a.descriptor.id == role.adapter_id && a.status.installed)
        .ok_or_else(|| {
            RpcError::invalid_params(format!("Adapter {} is not installed", role.adapter_id))
        })?;
    if !adapter
        .descriptor
        .permission_modes
        .iter()
        .any(|m| m.id == role.permission_mode)
    {
        return Err(RpcError::invalid_params(format!(
            "{} does not offer permission mode {}",
            adapter.descriptor.name, role.permission_mode
        )));
    }
    if let Some(gap) = role_gap(&adapter.descriptor, kind, &role.permission_mode) {
        return Err(
            RpcError::invalid_params(gap).with_details(serde_json::json!({
                "kind": "role_unsupported",
                "adapterId": role.adapter_id,
                "role": format!("{kind:?}").to_lowercase(),
            })),
        );
    }
    if kind == RoleKind::Implementer {
        can_edit(role)?;
    }
    Ok(())
}
