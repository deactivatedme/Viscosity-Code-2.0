use super::{Host, Result, emit, lock, store_error};
use std::{collections::HashSet, sync::Arc};
use vc_protocol::*;

impl Host {
    pub(super) fn health_run(&self, request: HealthRun) -> Result<Vec<HealthResult>> {
        self.run_health(&request.workspace_id, request.task_ids.as_deref(), "manual")
    }

    fn run_health(
        &self,
        workspace_id: &str,
        ids: Option<&[String]>,
        trigger: &str,
    ) -> Result<Vec<HealthResult>> {
        self.workspace_root(workspace_id)?;
        let Some(profile) = self.environment_profile(workspace_id)? else {
            return Ok(Vec::new());
        };
        let selected = profile
            .tasks
            .unwrap_or_default()
            .into_iter()
            .filter(|task| {
                matches!(
                    task.kind,
                    Some(
                        EnvironmentTaskKind::Build
                            | EnvironmentTaskKind::Test
                            | EnvironmentTaskKind::Lint
                    )
                ) && ids.is_none_or(|ids| ids.contains(&task.id))
                    && (trigger == "manual" || task.kind == Some(EnvironmentTaskKind::Test))
            });
        let mut results = Vec::new();
        for task in selected {
            let started_at = chrono::Utc::now().to_rfc3339();
            let started = std::time::Instant::now();
            let request = TaskRun {
                workspace_id: workspace_id.into(),
                argv: task.argv.clone(),
                cwd: task.cwd.or_else(|| profile.cwd.clone()),
                env: profile.env.clone(),
            };
            let (exit_code, duration_ms, output_tail) =
                match self.start_task(request, trigger != "manual") {
                    Ok((_, waiting)) => {
                        let completion = waiting
                            .blocking_recv()
                            .map_err(|_| RpcError::unavailable("Task runner stopped"))?;
                        (
                            completion.exit.exit_code,
                            completion.exit.duration_ms,
                            completion.tail,
                        )
                    }
                    Err(error) => (
                        None,
                        started.elapsed().as_millis().try_into().unwrap_or(u64::MAX),
                        error.message,
                    ),
                };
            let result = lock(&self.store)?
                .health_append(HealthResult {
                    id: 0,
                    workspace_id: workspace_id.into(),
                    task_id: task.id,
                    label: task.label,
                    kind: task.kind,
                    argv: task.argv,
                    exit_code,
                    duration_ms,
                    output_tail,
                    started_at,
                    trigger: trigger.into(),
                })
                .map_err(store_error)?;
            emit(
                &self.events,
                "health.changed",
                AgentWorkspaceParams {
                    workspace_id: workspace_id.into(),
                },
            );
            results.push(result);
        }
        Ok(results)
    }

    pub(super) fn health_history(&self, request: HealthHistory) -> Result<Vec<HealthResult>> {
        self.workspace_root(&request.workspace_id)?;
        lock(&self.store)?
            .health_history(
                &request.workspace_id,
                request.limit.unwrap_or(200).clamp(1, 2000),
            )
            .map_err(store_error)
    }

    pub(super) fn health_latest(&self, request: AgentWorkspaceParams) -> Result<HealthOverview> {
        let root = self
            .workspace_root(&request.workspace_id)?
            .to_string_lossy()
            .into_owned();
        let git = self.git_info(GitRoot { root: root.clone() });
        let status = git
            .as_ref()
            .ok()
            .filter(|info| info.is_repo)
            .and_then(|_| self.git_status(GitRoot { root }).ok());
        let missions = self.mission_list(MissionWorkspace {
            workspace_id: request.workspace_id.clone(),
        })?;
        let active = self
            .environment_profile(&request.workspace_id)?
            .and_then(|profile| profile.tasks)
            .unwrap_or_default();
        let results = lock(&self.store)?
            .health_latest(&request.workspace_id)
            .map_err(store_error)?
            .into_iter()
            .filter(|row| {
                active
                    .iter()
                    .any(|task| task.id == row.task_id && task.argv == row.argv)
            })
            .collect();
        Ok(HealthOverview {
            results,
            facts: HealthFacts {
                changed_files: status.and_then(|value| value.files.len().try_into().ok()),
                ahead: git.as_ref().ok().and_then(|info| info.ahead),
                behind: git.as_ref().ok().and_then(|info| info.behind),
                open_missions: missions
                    .missions
                    .iter()
                    .filter(|item| {
                        !matches!(
                            item.status,
                            MissionStatus::Completed
                                | MissionStatus::Failed
                                | MissionStatus::Cancelled
                        )
                    })
                    .count()
                    .try_into()
                    .unwrap_or(u32::MAX),
            },
        })
    }

    pub(super) fn watch_health(host: &Arc<Self>) {
        let weak = Arc::downgrade(host);
        let mut events = host.subscribe();
        tokio::spawn(async move {
            let mut changed = HashSet::new();
            loop {
                let envelope = match events.recv().await {
                    Ok(event) => event,
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                        changed.clear();
                        continue;
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                };
                if envelope.event != "agents.event" {
                    continue;
                }
                let Ok(event) = serde_json::from_value::<AgentEventEnvelope>(envelope.payload)
                else {
                    continue;
                };
                match event.event {
                    AgentEvent::UserMessage { .. } => {
                        changed.remove(&event.session_id);
                    }
                    AgentEvent::ToolFinished { file_changes, .. } if !file_changes.is_empty() => {
                        changed.insert(event.session_id);
                    }
                    AgentEvent::TurnCompleted { .. } if changed.remove(&event.session_id) => {
                        let Some(host) = weak.upgrade() else { break };
                        tokio::task::spawn_blocking(move || {
                            if let Err(error) = host.health_after_turn(&event.session_id) {
                                tracing::warn!(code = ?error.code, "Automatic health checks did not run");
                            }
                        });
                    }
                    AgentEvent::Error { .. } => {
                        changed.remove(&event.session_id);
                    }
                    _ => {}
                }
            }
        });
    }

    fn health_after_turn(&self, session: &str) -> Result<()> {
        let workspace = {
            let store = lock(&self.store)?;
            let Some(session) = store.agent_session(session).map_err(store_error)? else {
                return Ok(());
            };
            if session.mission_id.is_some() || session.arena_id.is_some() {
                return Ok(());
            }
            let workspace = store
                .get_all(&format!("workspace:{}", session.workspace_id))
                .map_err(store_error)?;
            let user = store.get_all("user").map_err(store_error)?;
            if !workspace
                .get("health.runAfterAgentTurn")
                .or_else(|| user.get("health.runAfterAgentTurn"))
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false)
            {
                return Ok(());
            }
            session.workspace_id
        };
        self.run_health(&workspace, None, "agent_turn")?;
        Ok(())
    }
}
