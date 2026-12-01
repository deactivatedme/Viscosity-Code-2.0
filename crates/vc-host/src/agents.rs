use super::{Host, Result, emit, lock};
use std::{collections::HashMap, io::Read, path::Path};
use vc_protocol::*;

/// The patch part of a handoff package: small enough to leave room for the conversation in
/// the 60 KiB handoff.
const HANDOFF_PATCH_LIMIT: usize = 16 * 1024;

/// The machine this host's sessions run on.
pub(super) fn environment() -> Option<String> {
    hostname::get().ok()?.into_string().ok()
}

impl Host {
    /// Adds what is observed when sessions are read, not stored: the host's name and the
    /// checkout of each working directory (asked of Git once per directory, and only
    /// inside the registered roots).
    fn observed(&self, mut sessions: Vec<AgentSession>) -> Vec<AgentSession> {
        let environment = environment();
        // A poisoned lock leaves the Git facts unobserved; the sessions are still returned.
        let paths = lock(&self.paths).ok().map(|paths| paths.clone());
        let mut checkouts = HashMap::new();
        for session in &mut sessions {
            session.environment.clone_from(&environment);
            let checkout = checkouts.entry(session.cwd.clone()).or_insert_with(|| {
                vc_git::Git::default().checkout(Path::new(&session.cwd), paths.as_ref()?)
            });
            if let Some(tree) = checkout {
                session.branch.clone_from(&tree.branch);
                session.worktree = (!tree.is_main).then(|| tree.path.clone());
            }
        }
        sessions
    }

    fn observe(&self, session: AgentSession) -> AgentSession {
        self.observed(vec![session]).remove(0)
    }
}

impl Host {
    pub(super) fn agents_adapters(&self, _: Empty) -> Result<AgentAdaptersResult> {
        tokio::runtime::Handle::current().block_on(self.agents.adapters())
    }
    pub(super) fn agents_create(&self, params: AgentCreateParams) -> Result<AgentSession> {
        let root = self.agents.root(&params.workspace_id)?;
        let cwd = lock(&self.paths)?.resolve(&root)?;
        if !cwd.is_dir() {
            return Err(RpcError::invalid_params(
                "Agent workspace must be a directory",
            ));
        }
        let cwd = cwd
            .into_os_string()
            .into_string()
            .map_err(|_| RpcError::invalid_params("Workspace path is not valid UTF-8"))?;
        let session = self.agents.create(params, cwd)?;
        self.share_new_session(&session);
        Ok(self.observe(session))
    }
    /// What the host observes in a session's working directory for its handoff package:
    /// the directory, its checkout, and the Git diff against HEAD. A directory that no longer
    /// exists cannot be handed off: the receiving session would start somewhere else.
    fn handoff_source(&self, session: &AgentSession) -> Result<(String, HandoffPackage)> {
        let paths = lock(&self.paths)?.clone();
        let dir = Path::new(&session.cwd);
        if !dir.is_dir() {
            return Err(RpcError::not_found(format!(
                "The session's working directory {} no longer exists, so its work cannot be handed off.",
                session.cwd
            ))
            .with_details(serde_json::json!({"kind": "cwd_missing", "cwd": session.cwd})));
        }
        let cwd = paths
            .resolve(dir)?
            .into_os_string()
            .into_string()
            .map_err(|_| RpcError::unsupported("Working directory path is not UTF-8"))?;
        let git = vc_git::Git::default();
        let checkout = git.checkout(dir, &paths);
        let mut observed = HandoffPackage {
            repository: Some(HandoffRepository {
                cwd: cwd.clone(),
                branch: checkout.as_ref().and_then(|tree| tree.branch.clone()),
                worktree: checkout
                    .as_ref()
                    .filter(|tree| !tree.is_main)
                    .map(|tree| tree.path.clone()),
                ..HandoffRepository::default()
            }),
            ..HandoffPackage::default()
        };
        if let Some(repo) = git.discover(dir, &paths)? {
            if let (Some(repository), Ok(head)) =
                (observed.repository.as_mut(), repo.resolve_ref("HEAD"))
            {
                repository.head = Some(head);
            }
            let diff = repo.diff_worktree(HANDOFF_PATCH_LIMIT)?;
            if !diff.files.is_empty() {
                observed.relevant_files = diff.files.iter().map(|f| f.path.clone()).collect();
                observed.changes = Some(HandoffChanges {
                    stat: diff
                        .files
                        .iter()
                        .map(|file| format!("{} {}", file.status, file.path))
                        .collect::<Vec<_>>()
                        .join("\n"),
                    patch: diff.patch,
                    truncated: diff.truncated,
                });
            }
        }
        Ok((cwd, observed))
    }

    pub(super) fn agents_handoff(&self, req: AgentHandoffParams) -> Result<AgentSession> {
        let session = self.agents.session(&req.session_id)?;
        let (cwd, observed) = self.handoff_source(&session)?;
        // A review, a mission planner or reviewer, or a read-only session continues read-only:
        // the receiving agent must be unable to write.
        let read_only = session.task_kind == TaskKind::Review
            || matches!(
                session.permission_mode.as_str(),
                "plan" | "read-only" | "read_only" | "ask" | "chat-only"
            )
            || lock(&self.store)?
                .is_mission_reader(&session.id)
                .map_err(super::store_error)?;
        let mode = match read_only {
            true => Some(self.reviewer_mode(&req.to_adapter_id)?.1),
            false => None,
        };
        let detail = serde_json::json!({"from": session.adapter_id, "to": req.to_adapter_id,
            "model": req.model, "readOnly": read_only, "fallback": req.fallback});
        let mut record = vc_store::AuditRecord::new(
            super::audit::USER,
            "agent.handoff",
            &session.id,
            "executed",
            detail,
        )
        .session(&session.id, &session.workspace_id);
        let result = self.agents.handoff(req, cwd, observed, mode);
        match &result {
            Ok(target) => record.detail["newSession"] = target.id.clone().into(),
            Err(error) => {
                record.decision = "failed".into();
                record.detail["error"] = error.message.clone().into();
            }
        }
        // The handoff has happened by now: reporting a lost row as a failure would invite a
        // retry that hands off again, so the row's loss is logged and the result returned.
        if let Err(error) = self.record(record) {
            tracing::error!(%error, action = "agent.handoff", "The audit record of a completed handoff could not be written");
        }
        result.map(|session| self.observe(session))
    }
    pub(super) fn agents_handoff_preview(&self, req: AgentSessionId) -> Result<HandoffPackage> {
        let session = self.agents.session(&req.session_id)?;
        let (_, observed) = self.handoff_source(&session)?;
        self.agents.handoff_preview(&req.session_id, observed)
    }
    pub(super) fn agents_handoffs(&self, req: AgentSessionId) -> Result<HandoffList> {
        self.agents.handoffs(&req.session_id)
    }
    pub(super) fn agents_list(&self, params: AgentWorkspaceParams) -> Result<AgentListResult> {
        let mut result = self.agents.list(&params.workspace_id)?;
        result.sessions = self.observed(result.sessions);
        Ok(result)
    }
    pub(super) fn agents_get(&self, params: AgentGetParams) -> Result<AgentGetResult> {
        let mut result = self.agents.get(params)?;
        result.session = self.observe(result.session);
        Ok(result)
    }
    pub(super) fn agents_send(&self, mut params: AgentSendParams) -> Result<Empty> {
        let files = self.agents_context(&mut params)?;
        let slot = self.process_slot(&params.session_id)?;
        self.agents.send_with_files(params, files, slot)?;
        Ok(Empty {})
    }
    /// A slot of the host-wide ceiling on agent processes (`orchestrator.maxConcurrentProcesses`,
    /// shared with missions and arenas) for a turn the user starts. An API chat starts no
    /// process and takes none.
    pub(super) fn process_slot(
        &self,
        session: &str,
    ) -> Result<Option<Box<dyn std::any::Any + Send + Sync>>> {
        if self.agents.session(session)?.adapter_id.starts_with("api:") {
            return Ok(None);
        }
        let slots = self.missions.slots();
        match slots.try_acquire() {
            Some(slot) => Ok(Some(Box::new(slot))),
            None => {
                let limit = slots.limit();
                Err(RpcError::unavailable(format!(
                    "{limit} agent processes are already running or waiting on this host. Wait for one to finish, or raise Max Concurrent Agent Processes."
                ))
                .with_details(serde_json::json!({"kind": "host_limit", "limit": limit})))
            }
        }
    }
    /// Checks a prompt's context against the session's workspace and resolves its paths.
    /// Returns the file contents an API chat needs. Nothing is sent.
    pub(super) fn agents_context(
        &self,
        params: &mut AgentSendParams,
    ) -> Result<HashMap<String, String>> {
        let session = self.agents.session(&params.session_id)?;
        let policy = lock(&self.paths)?;
        let root = policy.resolve(&session.cwd)?;
        let mut files = HashMap::new();
        let http = session.adapter_id.starts_with("api:");
        for item in params.context.iter_mut().flatten() {
            if let ContextItem::ProjectMemory { item_ids, text } = item {
                let store = lock(&self.store)?;
                let scope = format!("workspace:{}", session.workspace_id);
                if !store
                    .get_all(&scope)
                    .map_err(super::store_error)?
                    .get("agents.includeProjectMemory")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false)
                {
                    return Err(RpcError::permission_denied(
                        "Project memory must be enabled for this workspace",
                    ));
                }
                let items = store
                    .memory_list(&session.workspace_id)
                    .map_err(super::store_error)?;
                let selected: Vec<_> = items
                    .into_iter()
                    .filter(|entry| entry.enabled && item_ids.contains(&entry.id))
                    .collect();
                if selected.len() != item_ids.len()
                    || render_memory(&selected).as_deref() != Some(text.as_str())
                {
                    return Err(RpcError::conflict(
                        "Project memory changed. Review the attachment before sending again.",
                    ));
                }
                continue;
            }
            let include = http && matches!(item, ContextItem::File { .. });
            let path = match item {
                ContextItem::File { path } => path,
                ContextItem::ProjectMemory { .. } => continue,
                ContextItem::Selection {
                    path,
                    start_line,
                    end_line,
                    ..
                } => {
                    if *start_line == 0 || *end_line < *start_line {
                        return Err(RpcError::invalid_params("Invalid selection line range"));
                    }
                    path
                }
            };
            let resolved = policy.resolve(root.join(Path::new(path)))?;
            if !resolved.starts_with(&root) {
                return Err(RpcError::path_outside_workspace(
                    "Context is outside the agent workspace",
                ));
            }
            if resolved.components().any(|part| {
                let name = part.as_os_str().to_string_lossy().to_lowercase();
                name == ".codex" || name.starts_with(".claude") || name == "keychains"
            }) {
                return Err(RpcError::permission_denied(
                    "Credential directories cannot be attached as agent context",
                ));
            }
            if include {
                const MAX: u64 = 256 * 1024;
                if !std::fs::metadata(&resolved)?.is_file() {
                    return Err(RpcError::invalid_params(
                        "API chat context needs a regular file",
                    ));
                }
                let file = std::fs::File::open(&resolved)?;
                let mut bytes = Vec::new();
                file.take(MAX + 1).read_to_end(&mut bytes)?;
                let truncated = bytes.len() > MAX as usize;
                bytes.truncate(MAX as usize);
                let (mut content, _, _) = vc_fs::decode(&bytes, None)?;
                if truncated || content.len() > MAX as usize {
                    const NOTICE: &str = "\n[File context truncated at 256 KiB]";
                    content.truncate(content.floor_char_boundary(MAX as usize - NOTICE.len()));
                    content.push_str(NOTICE);
                }
                files.insert(resolved.to_string_lossy().into_owned(), content);
            }
            *path = resolved
                .into_os_string()
                .into_string()
                .map_err(|_| RpcError::invalid_params("Context path is not valid UTF-8"))?;
        }
        Ok(files)
    }
    pub(super) fn agents_cancel(&self, params: AgentSessionId) -> Result<Empty> {
        self.agents.cancel(&params.session_id)?;
        Ok(Empty {})
    }
    pub(super) fn agents_permission(&self, params: AgentPermissionParams) -> Result<Empty> {
        self.agents.respond(params)?;
        Ok(Empty {})
    }
    pub(super) fn agents_update(&self, params: AgentUpdateParams) -> Result<AgentSession> {
        self.agents
            .update(params)
            .map(|session| self.observe(session))
    }
    pub(super) fn agents_delete(&self, params: AgentSessionId) -> Result<Empty> {
        self.agents.delete(&params.session_id)?;
        Ok(Empty {})
    }
    pub(super) fn agents_delete_all(&self, params: AgentDeleteAllParams) -> Result<Empty> {
        if !params.confirm {
            return Err(RpcError::invalid_params(
                "Deleting agent sessions requires confirmation",
            ));
        }
        self.agents.delete_all(params.workspace_id.as_deref())?;
        emit(
            &self.events,
            "agents.sessionsCleared",
            AgentSessionsCleared {
                workspace_id: params.workspace_id,
            },
        );
        Ok(Empty {})
    }

    pub(super) fn agents_export(&self, params: AgentExportParams) -> Result<AgentExportResult> {
        self.agents.export(params)
    }
    pub(super) fn agents_search(&self, params: AgentSearchParams) -> Result<AgentListResult> {
        let mut result = self.agents.search(params)?;
        result.sessions = self.observed(result.sessions);
        Ok(result)
    }
}
