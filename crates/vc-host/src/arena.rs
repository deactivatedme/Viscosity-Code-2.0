use super::{Host, Result, emit, lock, store_error};
use std::{path::Path, time::Instant};
use vc_protocol::*;

impl Host {
    fn announce_arena(&self, arena: &ArenaSummary) {
        emit(
            &self.events,
            "arena.changed",
            ArenaChanged {
                arena_id: arena.id.clone(),
                workspace_id: arena.workspace_id.clone(),
                status: arena.status.clone(),
            },
        );
    }
    fn arena_details(&self, id: &str) -> Result<ArenaDetails> {
        lock(&self.store)?
            .arena_get(id)
            .map_err(store_error)?
            .ok_or_else(|| RpcError::not_found("Arena not found"))
    }
    pub(super) fn arena_get(&self, req: ArenaId) -> Result<ArenaDetails> {
        self.arena_details(&req.arena_id)
    }
    pub(super) fn arena_list(&self, req: AgentWorkspaceParams) -> Result<Vec<ArenaSummary>> {
        lock(&self.store)?
            .arena_list(Some(&req.workspace_id))
            .map_err(store_error)
    }
    pub(super) fn arena_scoreboard(&self, req: ArenaScoreQuery) -> Result<Vec<ArenaScore>> {
        lock(&self.store)?
            .arena_scoreboard(req.workspace_id.as_deref())
            .map_err(store_error)
    }
    pub(super) fn arena_create(&self, req: ArenaOptions) -> Result<ArenaDetails> {
        let _changes = lock(&self.arena_changes)?;
        if req.prompt.trim().is_empty() {
            return Err(RpcError::invalid_params("Enter an arena prompt"));
        }
        if !(2..=4).contains(&req.contestants.len()) {
            return Err(RpcError::invalid_params(
                "An arena needs two to four contestants",
            ));
        }
        if req.validation.as_ref().is_some_and(|validation| {
            validation.argv.is_empty()
                || validation.argv[0].trim().is_empty()
                || validation.argv.iter().any(|arg| arg.contains('\0'))
                || !(1..=3600).contains(&validation.timeout_secs)
        }) {
            return Err(RpcError::invalid_params(
                "Arena validation requires an argument vector and a timeout between 1 and 3600 seconds",
            ));
        }
        let root = self.agents.root(&req.workspace_id)?;
        let base = self.git_repo(&root, |repo, _| {
            if !vc_platform::paths_equal(repo.root(), Path::new(&root)) {
                return Err(RpcError::invalid_params(
                    "Open the Git repository root before starting an arena",
                ));
            }
            let info = repo.info(String::new())?;
            if !info.has_commits {
                return Err(RpcError::invalid_params(
                    "The repository needs a commit before starting an arena",
                ));
            }
            if !info.identity_configured {
                return Err(RpcError::invalid_params(
                    "Configure your Git identity before starting an arena",
                ));
            }
            repo.resolve_ref("HEAD")
        })?;
        let adapters = tokio::runtime::Handle::current().block_on(self.agents.adapters())?;
        let mut configured = Vec::new();
        for candidate in req.contestants {
            let selected = adapters
                .adapters
                .iter()
                .find(|item| item.descriptor.id == candidate.adapter_id && item.status.installed)
                .ok_or_else(|| {
                    RpcError::invalid_params(format!(
                        "Adapter {} is not installed",
                        candidate.adapter_id
                    ))
                })?;
            if selected.descriptor.kind == "http-api"
                || matches!(
                    candidate.permission_mode.as_str(),
                    "plan" | "read-only" | "read_only"
                )
                || !selected
                    .descriptor
                    .permission_modes
                    .iter()
                    .any(|mode| mode.id == candidate.permission_mode)
            {
                return Err(RpcError::invalid_params(
                    "Arena contestants need an editing-capable adapter and permission mode",
                ));
            }
            configured.push((candidate, selected.descriptor.name.clone()));
        }
        let id = uuid::Uuid::new_v4().to_string();
        let mut details = ArenaDetails {
            arena: ArenaSummary {
                id: id.clone(),
                workspace_id: req.workspace_id,
                prompt: req.prompt,
                base_sha: base.clone(),
                validation: req.validation,
                status: "running".into(),
                created_at: chrono::Utc::now().to_rfc3339(),
                finished_at: None,
                picked_contestant: None,
                pick_note: None,
            },
            contestants: Vec::new(),
        };
        let mut worktrees = Vec::new();
        let setup = (|| -> Result<()> {
            for (index, (candidate, adapter_name)) in configured.into_iter().enumerate() {
                let added = self.git_worktree_add(GitWorktreeAddParams {
                    root: root.clone(),
                    name: format!("arena-{}-{}", &id[..8], index + 1),
                    base_ref: Some(base.clone()),
                })?;
                worktrees.push(added.path.clone());
                let session = self.agents.create_arena(
                    AgentCreateParams {
                        workspace_id: details.arena.workspace_id.clone(),
                        adapter_id: candidate.adapter_id.clone(),
                        title: Some(format!("Arena · {adapter_name}")),
                        model: candidate.model.clone(),
                        permission_mode: Some(candidate.permission_mode.clone()),
                        persona_id: None,
                        instructions: None,
                        confirm_metered: None,
                        task_kind: Some(TaskKind::Edit),
                    },
                    added.path.clone(),
                    id.clone(),
                )?;
                details.contestants.push(ArenaContestant {
                    idx: index as u32,
                    adapter_id: candidate.adapter_id,
                    adapter_name,
                    model: candidate.model,
                    permission_mode: candidate.permission_mode,
                    session_id: session.id,
                    worktree_path: Some(added.path),
                    branch: added.branch,
                    commit_sha: None,
                    status: "running".into(),
                    error: None,
                    duration_ms: None,
                    files_changed: None,
                    additions: None,
                    deletions: None,
                    validation: None,
                    usage: None,
                });
            }
            lock(&self.store)?
                .arena_insert(&details)
                .map_err(store_error)?;
            Ok(())
        })();
        if let Err(error) = setup {
            for item in &details.contestants {
                if let Err(cleanup) = self.agents.delete(&item.session_id) {
                    tracing::warn!(%cleanup,"Could not remove unused arena session");
                }
            }
            for path in worktrees {
                // Rolls back what this call just created: no user decision to record.
                if let Err(cleanup) = self.worktree_remove(&GitWorktreeRemoveParams {
                    root: root.clone(),
                    path,
                    delete_branch: Some(true),
                    force: Some(true),
                    confirm: None,
                }) {
                    tracing::warn!(%cleanup,"Could not remove unused arena worktree");
                }
            }
            return Err(error);
        }
        self.announce_arena(&details.arena);
        for item in details.contestants.clone() {
            let host = self.clone();
            let arena = details.arena.clone();
            let root = root.clone();
            tokio::spawn(async move {
                host.run_contestant(arena, root, item).await;
            });
        }
        Ok(details)
    }
    async fn run_contestant(
        &self,
        arena: ArenaSummary,
        root: String,
        mut contestant: ArenaContestant,
    ) {
        let mut events = self.events.subscribe();
        // Contestants count against the host-wide ceiling shared with missions.
        let slots = self.missions.slots();
        let _slot = tokio::select! {
            slot = slots.acquire() => slot,
            _ = wait_cancelled(&mut events, &arena.id) => return,
        };
        let start = Instant::now();
        let result = tokio::select! {
            result=self.contestant_result(&arena,&root,&mut contestant)=>result,
            _=wait_cancelled(&mut events,&arena.id)=>return,
        };
        contestant.duration_ms = Some(start.elapsed().as_millis() as u64);
        match result {
            Ok(status) => contestant.status = status.to_owned(),
            Err(error) => {
                contestant.status = if error.code == ErrorCode::Cancelled {
                    "cancelled"
                } else {
                    "failed"
                }
                .into();
                contestant.error = Some(error.message);
            }
        }
        let host = self.clone();
        let saved = blocking(move || {
            let stored = lock(&host.store)?
                .arena_finish_contestant(&arena.id, &contestant)
                .map_err(store_error)?;
            if stored {
                host.announce_arena(&host.arena_details(&arena.id)?.arena);
            }
            Ok(())
        })
        .await;
        if let Err(error) = saved {
            tracing::warn!(%error,"Could not retain arena contestant result");
        }
    }
    async fn contestant_result(
        &self,
        arena: &ArenaSummary,
        root: &str,
        item: &mut ArenaContestant,
    ) -> Result<&'static str> {
        let turn = self
            .agents
            .run_turn(
                AgentSendParams {
                    session_id: item.session_id.clone(),
                    text: arena.prompt.clone(),
                    context: None,
                    override_spending_limit: None,
                    proposed_by: None,
                },
                self.subscribe(),
            )
            .await?;
        item.model = turn.session.model.or_else(|| item.model.take());
        item.usage = turn
            .events
            .iter()
            .rev()
            .find(|event| matches!(event.event, AgentEvent::Usage { .. }))
            .map(|event| event.event.clone());
        if turn.events.iter().any(|entry|matches!(&entry.event,AgentEvent::TurnCompleted{stop_reason:Some(reason),..} if reason=="cancelled")){
            return Err(RpcError::cancelled("Contestant was cancelled"));
        }
        if turn.session.status != AgentStatus::Idle {
            let message = turn
                .events
                .iter()
                .rev()
                .find_map(|entry| {
                    if let AgentEvent::Error { message, .. } = &entry.event {
                        Some(message.as_str())
                    } else {
                        None
                    }
                })
                .unwrap_or("Contestant agent did not finish successfully");
            return Err(RpcError::io(message));
        }
        let worktree = item
            .worktree_path
            .clone()
            .ok_or_else(|| RpcError::not_found("Contestant worktree is unavailable"))?;
        let host = self.clone();
        let cwd = worktree.clone();
        let repo = root.to_owned();
        let (id, base) = (arena.id.clone(), arena.base_sha.clone());
        let result = blocking(move || {
            let _changes = lock(&host.arena_changes)?;
            if !lock(&host.store)?.arena_running(&id).map_err(store_error)? {
                return Err(RpcError::cancelled("Arena was cancelled"));
            }
            let commit = host
                .git_commit_all(GitCommitAllParams {
                    root: cwd,
                    message: format!("Arena contestant {id}"),
                })?
                .sha;
            let files = if let Some(sha) = &commit {
                host.git_diff_refs(GitDiffRefsParams {
                    root: repo,
                    base,
                    head: sha.clone(),
                })?
                .files
            } else {
                vec![]
            };
            Ok((commit, files))
        })
        .await?;
        item.commit_sha = result.0;
        let files = result.1;
        item.files_changed = Some(files.len() as u32);
        let sum = |numbers: Vec<Option<u32>>| {
            if numbers.is_empty() {
                Some(0)
            } else if numbers.iter().any(Option::is_none) {
                None
            } else {
                Some(numbers.into_iter().flatten().sum())
            }
        };
        item.additions = sum(files.iter().map(|row| row.additions).collect());
        item.deletions = sum(files.iter().map(|row| row.deletions).collect());
        if let Some(options) = arena.validation.clone() {
            let validation = vc_orchestrator::validate_command(options, worktree).await?;
            let passed = validation.exit_code == Some(0) && !validation.timed_out;
            item.validation = Some(validation);
            if !passed && item.commit_sha.is_some() {
                return Err(RpcError::io("Validation did not pass"));
            }
        }
        Ok(if item.commit_sha.is_some() {
            "completed"
        } else {
            "no_changes"
        })
    }
    pub(super) fn arena_cancel(&self, req: ArenaId) -> Result<Empty> {
        let _changes = lock(&self.arena_changes)?;
        let details = self.arena_details(&req.arena_id)?;
        if details.arena.status != "running" {
            return Err(RpcError::conflict("Arena is not running"));
        }
        lock(&self.store)?
            .arena_cancel(&req.arena_id)
            .map_err(store_error)?;
        self.announce_arena(&self.arena_details(&req.arena_id)?.arena);
        for item in details
            .contestants
            .iter()
            .filter(|item| item.status == "running")
        {
            if let Err(error) = self.agents.cancel(&item.session_id)
                && error.code != ErrorCode::Conflict
            {
                tracing::warn!(%error,"Could not cancel arena session");
            }
        }
        Ok(Empty {})
    }
    pub(super) fn arena_pick(&self, req: ArenaPick) -> Result<ArenaDetails> {
        let _changes = lock(&self.arena_changes)?;
        let details = self.arena_details(&req.arena_id)?;
        require_finished(&details.arena)?;
        let selected = details
            .contestants
            .iter()
            .find(|item| item.idx == req.contestant)
            .ok_or_else(|| RpcError::not_found("Arena contestant not found"))?;
        if selected.commit_sha.is_none() {
            return Err(RpcError::conflict("This contestant has no change to pick"));
        }
        lock(&self.store)?
            .arena_pick(&req.arena_id, req.contestant, req.note)
            .map_err(store_error)?;
        self.announce_arena(&details.arena);
        self.arena_details(&req.arena_id)
    }
    pub(super) fn arena_merge(&self, req: ArenaMerge) -> Result<GitSha> {
        super::git::confirmed(
            req.confirm,
            "Merging the picked result changes the current branch",
        )?;
        let _changes = lock(&self.arena_changes)?;
        let details = self.arena_details(&req.arena_id)?;
        require_finished(&details.arena)?;
        if details.arena.picked_contestant != Some(req.contestant) {
            return Err(RpcError::conflict("Pick the result before merging"));
        }
        let selected = details
            .contestants
            .into_iter()
            .find(|item| item.idx == req.contestant && item.worktree_path.is_some())
            .ok_or_else(|| RpcError::not_found("Contestant worktree has been cleaned up"))?;
        let root = self.agents.root(&details.arena.workspace_id)?;
        let detail = serde_json::json!({"branch": selected.branch, "noFf": true,
            "arena": req.arena_id, "contestant": req.contestant});
        self.audited("git.merge", &root, detail, || {
            self.git_repo(&root, |repo, _| {
                let status = repo.status()?;
                if status.branch.is_none() || !status.files.is_empty() {
                    return Err(RpcError::conflict(
                        "A clean working tree on a branch is required to merge an arena result",
                    ));
                }
                if repo.resolve_ref(&selected.branch)? != selected.commit_sha.unwrap_or_default() {
                    return Err(RpcError::conflict(
                        "The contestant branch has changed since the result was recorded",
                    ));
                }
                repo.merge(&selected.branch, true, None)
            })
            .and_then(|merged| {
                // The merge commit exists by now: a failure to record it must not read as a failed merge.
                lock(&self.store)
                    .and_then(|store| {
                        store
                            .arena_merged(&req.arena_id, req.contestant, &merged.sha)
                            .map_err(store_error)
                    })
                    .map_err(|error| {
                        RpcError::io(format!(
                            "Merged as {}, but recording the merge failed: {}",
                            merged.sha, error.message
                        ))
                    })?;
                self.announce_arena(&details.arena);
                Ok(merged)
            })
        })
    }
    pub(super) fn arena_cleanup(&self, req: ArenaCleanup) -> Result<ArenaDetails> {
        let _changes = lock(&self.arena_changes)?;
        let details = self.arena_details(&req.arena_id)?;
        require_finished(&details.arena)?;
        if details.arena.picked_contestant.is_none() && !req.confirm.unwrap_or(false) {
            return Err(RpcError::permission_denied(
                "Confirm removal of all contestant worktrees before picking",
            ));
        }
        // A session handed off out of the arena works in a contestant worktree for the user:
        // removing it would delete that work.
        for path in details
            .contestants
            .iter()
            .filter_map(|c| c.worktree_path.as_deref())
        {
            let sessions = lock(&self.store)?
                .handed_off_into(path)
                .map_err(store_error)?;
            if !sessions.is_empty() {
                return Err(RpcError::conflict(format!(
                    "{} works in {path} after a handoff. Delete that session, or keep its changes elsewhere, before removing the contestant worktrees.",
                    sessions.join(", ")
                ))
                .with_details(serde_json::json!({"kind": "handed_off_worktree", "sessions": sessions})));
            }
        }
        let root = self.agents.root(&details.arena.workspace_id)?;
        for item in details.contestants {
            if let Some(path) = item.worktree_path {
                // The user asked for the cleanup (confirmed before a pick): recorded per worktree.
                self.git_worktree_remove(GitWorktreeRemoveParams {
                    root: root.clone(),
                    path,
                    delete_branch: Some(true),
                    force: Some(true),
                    confirm: Some(true),
                })?;
                lock(&self.store)?
                    .arena_removed_worktree(&req.arena_id, item.idx)
                    .map_err(store_error)?;
                self.announce_arena(&details.arena);
            }
        }
        self.arena_details(&req.arena_id)
    }
}
fn require_finished(arena: &ArenaSummary) -> Result<()> {
    if arena.status == "running" {
        Err(RpcError::conflict(
            "Wait for the arena to finish or cancel it",
        ))
    } else {
        Ok(())
    }
}
async fn blocking<T: Send + 'static>(
    task: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T> {
    tokio::task::spawn_blocking(task)
        .await
        .map_err(|error| RpcError::internal(error.to_string()))?
}
async fn wait_cancelled(events: &mut tokio::sync::broadcast::Receiver<EventEnvelope>, id: &str) {
    loop {
        match events.recv().await {
            Ok(event)
                if event.event == "arena.changed"
                    && event.payload["arenaId"] == id
                    && event.payload["status"] == "cancelled" =>
            {
                return;
            }
            Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
            _ => {}
        }
    }
}
