use super::{Action, Result, contracts, db, lock, now, services::Services, short, worker};
use std::{collections::HashMap, future::Future, sync::Arc};
use tokio::{
    sync::{mpsc, oneshot},
    task::JoinHandle,
};
use vc_protocol::{MissionStatus as Status, MissionTaskStatus as Task, *};

pub enum Completion {
    Plan(String, std::result::Result<Vec<MissionPlanStep>, String>),
    Implement(String),
    Validation(MissionValidationResult),
    Review(std::result::Result<MissionReview, String>),
}
pub enum Message {
    Command(Action, oneshot::Sender<Result<()>>),
    Done(String, Result<Completion>),
    Permission(String, bool),
}

pub struct Actor {
    current: MissionDetails,
    services: Arc<Services>,
    sender: mpsc::WeakUnboundedSender<Message>,
    active: HashMap<String, JoinHandle<()>>,
    deferred: Vec<(String, Result<Completion>)>,
    next_implementer: usize,
    deleted: bool,
}

const PLANNER: &str = "";
/// How an implementer works in a task worktree: the orchestrator commits and merges.
const IMPLEMENT: &str = "Work only in the current task worktree. Make the requested change directly in the current directory. Do not commit or switch branches. Finish with a brief summary of what you changed.";

impl Actor {
    pub fn new(
        current: MissionDetails,
        services: Arc<Services>,
        sender: mpsc::WeakUnboundedSender<Message>,
    ) -> Self {
        let count = current
            .tasks
            .iter()
            .filter(|task| task.implementer_index.is_some())
            .count();
        Self {
            current,
            services,
            sender,
            active: HashMap::new(),
            deferred: Vec::new(),
            next_implementer: count,
            deleted: false,
        }
    }

    pub async fn run(mut self, mut receiver: mpsc::UnboundedReceiver<Message>) {
        match tokio::task::spawn_blocking(move || {
            if self.current.mission.status == Status::Planning
                && let Err(error) = self.start_plan()
            {
                self.mission_failure(error);
            }
            self
        })
        .await
        {
            Ok(actor) => self = actor,
            Err(error) => {
                tracing::error!(%error,"Mission startup failed");
                return;
            }
        }
        while let Some(message) = receiver.recv().await {
            match tokio::task::spawn_blocking(move || {
                self.handle(message);
                self
            })
            .await
            {
                Ok(actor) => self = actor,
                Err(error) => {
                    tracing::error!(%error,"Mission actor failed");
                    return;
                }
            }
            if self.deleted {
                break;
            }
        }
        let _ = tokio::task::spawn_blocking(move || self.stop()).await;
    }

    fn handle(&mut self, message: Message) {
        let result = match message {
            Message::Command(action, reply) => {
                let result = self.action(action);
                let _ = reply.send(result);
                if self.deleted {
                    return;
                }
                Ok(())
            }
            Message::Permission(key, waiting) => self.permission(&key, waiting),
            Message::Done(key, result) => {
                if self.active.remove(&key).is_none() {
                    return;
                }
                if self.current.mission.status == Status::Paused {
                    self.deferred.push((key, result));
                    return;
                }
                self.completed(&key, result)
            }
        };
        if let Err(error) = result {
            self.mission_failure(error);
        }
        if let Err(error) = self.schedule() {
            self.mission_failure(error);
        }
    }

    fn save(&mut self, key: Option<&str>, kind: &str, text: &str) -> Result<()> {
        self.services.save(&mut self.current, key, kind, text, None)
    }

    fn change(&mut self, index: usize, status: Task, kind: &str, text: &str) -> Result<()> {
        let t = &mut self.current.tasks[index];
        t.status = status;
        t.waiting_for_permission = false;
        if matches!(
            status,
            Task::Merged | Task::Failed | Task::Conflict | Task::Cancelled
        ) {
            t.finished_at = Some(now());
        }
        let key = t.key.clone();
        self.save(Some(&key), kind, text)
    }

    fn mission_status(&mut self, status: Status, kind: &str, text: &str) -> Result<()> {
        let pause_changed =
            (self.current.mission.status == Status::Paused) != (status == Status::Paused);
        self.current.mission.status = status;
        self.save(None, kind, text)?;
        if pause_changed {
            // The task sessions' lifecycle (`paused`) follows the mission, and no session
            // event says so: publish them again so open clients do not keep the old one.
            for id in self
                .current
                .tasks
                .iter()
                .flat_map(|task| {
                    [
                        task.session_id.as_deref(),
                        task.review_session_id.as_deref(),
                    ]
                })
                .flatten()
            {
                if let Err(error) = self.services.republish_session(id) {
                    tracing::warn!(%error, "Could not publish a mission session's lifecycle");
                }
            }
        }
        Ok(())
    }

    fn mission_failure(&mut self, error: RpcError) {
        self.stop();
        let message = error.message;
        self.current.mission.error = Some(message.clone());
        if let Err(error) = self.mission_status(Status::Failed, "failed", &message) {
            tracing::error!(%error,"Could not persist mission failure");
        }
    }

    fn task_failure(&mut self, index: usize, error: &str) -> Result<()> {
        self.current.tasks[index].error = Some(error.into());
        self.change(index, Task::Failed, "failed", error)
    }

    fn spawn(
        &mut self,
        key: String,
        run: impl Future<Output = Result<Completion>> + Send + 'static,
    ) {
        let weak = self.sender.clone();
        let name = key.clone();
        self.active.insert(
            name,
            tokio::spawn(async move {
                let result = run.await;
                if let Some(tx) = weak.upgrade() {
                    let _ = tx.send(Message::Done(key, result));
                }
            }),
        );
    }

    fn start_plan(&mut self) -> Result<()> {
        let mission = &self.current.mission;
        let cwd = mission.integration_worktree.clone();
        let tracked = self.services.repo(&cwd, |repo| repo.tracked(200))?;
        let entries = std::fs::read_dir(&cwd)?
            .map(|entry| entry.map(|e| e.file_name().to_string_lossy().into_owned()))
            .collect::<std::io::Result<Vec<_>>>()?;
        let mut entries: Vec<_> = entries.into_iter().filter(|name| name != ".git").collect();
        entries.sort_unstable();
        let prompt = format!(
            "Mission goal:\n{}\n\nTop-level entries: {}\nTracked paths (up to 200):\n{}\n\n{}",
            mission.goal,
            entries.join(", "),
            tracked.join("\n"),
            contracts::PLAN
        );
        let session = self.services.session(
            mission,
            &mission.crew.planner,
            &cwd,
            format!("{} · Planning", mission.title),
        )?;
        self.current.mission.planner_session_id = Some(session.id.clone());
        self.save(None, "planning", "Planner session started.")?;
        self.spawn(
            PLANNER.into(),
            worker::plan(
                self.services.clone(),
                self.sender.clone(),
                session.id,
                prompt,
            ),
        );
        Ok(())
    }

    fn index(&self, key: &str) -> Result<usize> {
        self.current
            .tasks
            .iter()
            .position(|task| task.key == key)
            .ok_or_else(|| RpcError::not_found("Mission task was not found"))
    }

    fn permission(&mut self, key: &str, waiting: bool) -> Result<()> {
        let i = self.index(key)?;
        if self.active.contains_key(key) && self.current.tasks[i].waiting_for_permission != waiting
        {
            self.current.tasks[i].waiting_for_permission = waiting;
            self.save(
                Some(key),
                if waiting {
                    "permission"
                } else {
                    "permission_resolved"
                },
                if waiting {
                    "Agent is waiting for permission in its conversation."
                } else {
                    "The permission request was resolved."
                },
            )?;
        }
        Ok(())
    }

    fn replace_plan(&mut self, steps: Vec<MissionPlanStep>) {
        self.current.tasks = steps
            .into_iter()
            .enumerate()
            .map(|(i, t)| contracts::task(t, i as u32))
            .collect();
    }

    fn completed(&mut self, key: &str, result: Result<Completion>) -> Result<()> {
        if key == PLANNER {
            let Completion::Plan(raw, plan) = result? else {
                return Err(RpcError::internal("Unexpected planner result"));
            };
            self.current.mission.plan_raw = Some(raw);
            match plan {
                Ok(steps) => {
                    self.replace_plan(steps);
                    let status = if self.current.mission.options.approve_plan {
                        Status::AwaitingPlanApproval
                    } else {
                        Status::Running
                    };
                    self.mission_status(status, "plan", "Planner contract validated.")
                }
                Err(error) => {
                    self.current.mission.error = Some(error.clone());
                    self.mission_status(Status::Failed, "plan_failed", &error)
                }
            }
        } else {
            let i = self.index(key)?;
            let result = match result {
                Ok(result) => result,
                Err(error) => return self.task_failure(i, &error.message),
            };
            self.current.tasks[i].waiting_for_permission = false;
            match result {
                Completion::Implement(summary) => {
                    if let Err(error) = self.commit(i, summary) {
                        self.task_failure(i, &error.message)?;
                    }
                    Ok(())
                }
                Completion::Validation(validation) => {
                    let failed = validation.exit_code != Some(0) || validation.timed_out;
                    self.current.tasks[i].validation = Some(validation);
                    self.save(
                        Some(key),
                        "validation_result",
                        if failed {
                            "Validation failed."
                        } else {
                            "Validation passed."
                        },
                    )?;
                    if failed {
                        self.request_changes(
                            i,
                            "Validation failed. Fix the cause recorded in the passport.",
                        )
                    } else {
                        self.after_validation(i)
                    }
                }
                Completion::Review(review) => match review {
                    Ok(review) => {
                        let requested = review.verdict == ReviewVerdict::RequestChanges;
                        let findings = review.findings.clone();
                        self.current.tasks[i].review = Some(review);
                        self.save(
                            Some(key),
                            "review_result",
                            if requested {
                                "Reviewer requested changes."
                            } else {
                                "Reviewer approved the task."
                            },
                        )?;
                        for finding in findings {
                            self.save(
                                Some(key),
                                "review_finding",
                                &format!(
                                    "{:?} {}:{} — {}",
                                    finding.severity, finding.file, finding.line, finding.message
                                ),
                            )?;
                        }
                        if requested && self.round_available(i) {
                            return self.request_changes(
                                i,
                                "Address the review findings in the passport.",
                            );
                        }
                        if requested && !self.current.mission.options.approve_merges {
                            return self
                                .task_failure(i, "review requested changes after the final round");
                        }
                        self.merge_gate(i, false)
                    }
                    Err(error) => {
                        let note = format!("review unavailable: {error}");
                        self.current.tasks[i].error = Some(note.clone());
                        self.save(Some(key), "review_unavailable", &note)?;
                        self.merge_gate(i, true)
                    }
                },
                Completion::Plan(..) => Err(RpcError::internal("Unexpected task result")),
            }
        }
    }

    fn round_available(&self, index: usize) -> bool {
        self.current.tasks[index].round < self.current.mission.options.max_review_rounds
    }

    fn request_changes(&mut self, index: usize, feedback: &str) -> Result<()> {
        if !self.round_available(index) {
            return self.task_failure(index, feedback);
        }
        let task = &mut self.current.tasks[index];
        task.round += 1;
        task.error = Some(feedback.into());
        self.change(index, Task::ChangesRequested, "changes_requested", feedback)
    }

    fn schedule(&mut self) -> Result<()> {
        if self.current.mission.status != Status::Running {
            return Ok(());
        }
        for index in 0..self.current.tasks.len() {
            if self.active.len() >= self.current.mission.options.max_parallel as usize {
                break;
            }
            let task = &self.current.tasks[index];
            let ready = task.status == Task::Pending
                && task.depends_on.iter().all(|dep| {
                    self.current
                        .tasks
                        .iter()
                        .any(|task| task.key == *dep && task.status == Task::Merged)
                });
            if ready {
                self.change(
                    index,
                    Task::Ready,
                    "ready",
                    "All task dependencies have merged.",
                )?;
            }
            if matches!(
                self.current.tasks[index].status,
                Task::Ready | Task::ChangesRequested
            ) && let Err(error) = self.implement(index)
            {
                self.task_failure(index, &error.message)?;
            }
        }
        if self.current.tasks.iter().all(|t| t.status == Task::Merged)
            && !self.current.tasks.is_empty()
        {
            self.mission_status(
                Status::Completed,
                "completed",
                "All tasks merged into the integration branch.",
            )?;
        } else if self.active.is_empty()
            && !self
                .current
                .tasks
                .iter()
                .any(|t| t.status == Task::AwaitingMergeApproval)
        {
            self.mission_status(Status::NeedsAttention,"needs_attention","No runnable tasks remain. Resolve failed, conflicting, or interrupted tasks to continue.")?;
        }
        Ok(())
    }

    fn build_passport(&mut self, index: usize, review: bool) -> Result<MissionPassport> {
        let m = &self.current.mission;
        let task = &self.current.tasks[index];
        let cwd = task
            .worktree_path
            .as_deref()
            .ok_or_else(|| RpcError::internal("Task worktree is missing"))?;
        let head = self.services.repo(cwd, |repo| repo.resolve_ref("HEAD"))?;
        let mut completed_work = Vec::new();
        for dep in self
            .current
            .tasks
            .iter()
            .filter(|t| task.depends_on.contains(&t.key) && t.status == Task::Merged)
        {
            if let (Some(base), Some(commit)) = (&dep.base_sha, &dep.commit_sha) {
                let diff = self
                    .services
                    .repo(&m.integration_worktree, |repo| repo.diff_refs(base, commit))?;
                let files = diff
                    .files
                    .into_iter()
                    .map(|file| file.path)
                    .collect::<Vec<_>>();
                completed_work.push(format!(
                    "Task {} ({commit}) [{}]: {}",
                    dep.key,
                    files.join(", "),
                    dep.summary.as_deref().unwrap_or_default()
                ));
            }
        }
        let mut changes = None;
        if let Some(commit) = &task.commit_sha {
            let base = if review {
                self.services
                    .repo(&m.integration_worktree, |repo| repo.resolve_ref("HEAD"))?
            } else {
                task.base_sha.clone().unwrap_or_else(|| head.clone())
            };
            let diff = self
                .services
                .repo(cwd, |repo| repo.diff_refs(&base, commit))?;
            let cap = diff.patch.floor_char_boundary(200 * 1024);
            changes = Some(HandoffChanges {
                stat: diff
                    .files
                    .iter()
                    .map(|file| format!("{} {}", file.status, file.path))
                    .collect::<Vec<_>>()
                    .join("\n"),
                truncated: diff.truncated || cap < diff.patch.len(),
                patch: diff.patch[..cap].to_owned(),
            });
        }
        let mut known_failures: Vec<String> = task.error.iter().cloned().collect();
        known_failures.extend(task.review.iter().flat_map(|review| {
            review.findings.iter().map(|finding| {
                format!(
                    "Review {:?} — {}:{} — {}",
                    finding.severity, finding.file, finding.line, finding.message
                )
            })
        }));
        let validation = m.options.validation.as_ref();
        let passport = HandoffPackage {
            version: HANDOFF_VERSION,
            objective: Some(m.goal.clone()),
            requirements: Some(format!(
                "Task {}: {}\n{}",
                task.key, task.title, task.description
            )),
            // The mission's validation command is the check the orchestrator applies.
            acceptance_criteria: validation
                .map(|v| format!("`{}` exits with code 0", v.argv.join(" ")))
                .into_iter()
                .collect(),
            relevant_files: task.files.clone(),
            repository: Some(HandoffRepository {
                cwd: cwd.to_owned(),
                branch: task.branch.clone(),
                worktree: Some(cwd.to_owned()),
                head: Some(head),
                base_ref: Some(m.base_ref.clone()),
            }),
            changes,
            completed_steps: completed_work,
            tests: task
                .validation
                .iter()
                .map(|result| HandoffCommand {
                    command: result.command.join(" "),
                    exit_code: result.exit_code.map(i64::from),
                    status: if result.timed_out {
                        "timed out"
                    } else if result.exit_code == Some(0) {
                        "ok"
                    } else {
                        "error"
                    }
                    .into(),
                    output_tail: result.output_tail.clone(),
                })
                .collect(),
            known_failures,
            ..HandoffPackage::default()
        };
        let result = MissionPassport {
            markdown: vc_agents::handoff::render(&passport, None),
            passport,
        };
        let key = task.key.clone();
        self.services.save(
            &mut self.current,
            Some(&key),
            "passport",
            "Context Passport recorded.",
            Some(&result),
        )?;
        Ok(result)
    }

    fn implement(&mut self, index: usize) -> Result<()> {
        let m = &self.current.mission;
        let task = &self.current.tasks[index];
        let key = task.key.clone();
        if task.worktree_path.is_none() {
            let main = self.services.workspace(&m.workspace_id)?;
            let head = self
                .services
                .repo(&m.integration_worktree, |repo| repo.resolve_ref("HEAD"))?;
            let tree = self.services.add(
                &m.workspace_id,
                &main,
                &format!("m-{}-{key}", short(&m.id)),
                &head,
            )?;
            let task = &mut self.current.tasks[index];
            task.worktree_path = Some(tree.path);
            task.branch = Some(tree.branch);
            task.base_sha = Some(head);
            self.save(
                Some(&key),
                "worktree",
                "Task worktree created from the integration head.",
            )?;
        }
        let m = &self.current.mission;
        let task = &mut self.current.tasks[index];
        let implementer = *task.implementer_index.get_or_insert_with(|| {
            let next = self.next_implementer % m.crew.implementers.len();
            self.next_implementer += 1;
            next as u32
        }) as usize;
        let role = &m.crew.implementers[implementer];
        let cwd = task
            .worktree_path
            .as_deref()
            .ok_or_else(|| RpcError::internal("Task worktree is missing"))?;
        if task.session_id.is_none() {
            task.session_id = Some(
                self.services
                    .session(
                        m,
                        role,
                        cwd,
                        format!("{} · {key} · Implementation", m.title),
                    )?
                    .id,
            );
        }
        let session = task
            .session_id
            .clone()
            .ok_or_else(|| RpcError::internal("Task session is missing"))?;
        task.started_at.get_or_insert_with(now);
        self.change(
            index,
            Task::Implementing,
            "implementing",
            "Implementer turn started.",
        )?;
        let prompt = format!(
            "{}\n## Orchestrator instructions\n{IMPLEMENT}\n",
            self.build_passport(index, false)?.markdown
        );
        let services = self.services.clone();
        let tx = self.sender.clone();
        self.spawn(key.clone(), async move {
            worker::turn(services, tx, session, Some(key), prompt)
                .await
                .map(Completion::Implement)
        });
        Ok(())
    }

    fn commit(&mut self, index: usize, summary: String) -> Result<()> {
        let m = &self.current.mission;
        let task = &self.current.tasks[index];
        let cwd = task
            .worktree_path
            .as_deref()
            .ok_or_else(|| RpcError::internal("Task worktree is missing"))?;
        let adapter =
            &m.crew.implementers[task.implementer_index.unwrap_or_default() as usize].adapter_id;
        let name = self.services.deps.agents.descriptor(adapter)?.name;
        let message = format!(
            "{}\n\nMission: {} Task: {} Agent: {}",
            task.title, m.id, task.key, name
        );
        let commit = self
            .services
            .repo(cwd, |repo| repo.commit_all(&message))?
            .sha;
        let Some(commit) = commit else {
            return self.task_failure(index, "The agent made no changes");
        };
        let task = &mut self.current.tasks[index];
        task.commit_sha = Some(commit.clone());
        task.summary = Some(summary);
        task.error = None;
        let key = task.key.clone();
        self.save(Some(&key), "commit", &format!("Committed {commit}."))?;
        if let Some(options) = self.current.mission.options.validation.clone() {
            let cwd = self.current.tasks[index]
                .worktree_path
                .clone()
                .ok_or_else(|| RpcError::internal("Task worktree is missing"))?;
            self.change(
                index,
                Task::Validating,
                "validating",
                "Validation command started.",
            )?;
            self.spawn(key, worker::validate(options, cwd));
            Ok(())
        } else {
            self.after_validation(index)
        }
    }

    fn after_validation(&mut self, index: usize) -> Result<()> {
        let m = &self.current.mission;
        let Some(role) = &m.crew.reviewer else {
            return self.merge_gate(index, false);
        };
        let task = &self.current.tasks[index];
        let cwd = task
            .worktree_path
            .as_deref()
            .ok_or_else(|| RpcError::internal("Task worktree is missing"))?;
        let key = task.key.clone();
        let session = self
            .services
            .session(m, role, cwd, format!("{} · {key} · Review", m.title))?
            .id;
        self.current.tasks[index].review_session_id = Some(session.clone());
        self.change(
            index,
            Task::Reviewing,
            "reviewing",
            "Reviewer turn started.",
        )?;
        let prompt = format!(
            "{}\n## Orchestrator instructions\n{}\n",
            self.build_passport(index, true)?.markdown,
            crate::review_contract::REVIEW
        );
        self.spawn(
            key.clone(),
            worker::review(
                self.services.clone(),
                self.sender.clone(),
                session,
                key,
                prompt,
            ),
        );
        Ok(())
    }

    fn merge_gate(&mut self, index: usize, force_gate: bool) -> Result<()> {
        let m = &self.current.mission;
        let task = &self.current.tasks[index];
        let reference = task
            .commit_sha
            .as_deref()
            .ok_or_else(|| RpcError::internal("Task commit is missing"))?;
        let check = self.services.repo(&m.integration_worktree, |repo| {
            repo.merge_check("HEAD", reference)
        })?;
        if !check.clean {
            self.current.tasks[index].conflicts = check.conflicts;
            return self.change(
                index,
                Task::Conflict,
                "conflict",
                "Task conflicts with the current integration head.",
            );
        }
        if force_gate || m.options.approve_merges {
            self.change(
                index,
                Task::AwaitingMergeApproval,
                "awaiting_merge_approval",
                "Merge is waiting for approval.",
            )
        } else {
            self.merge(index)
        }
    }

    fn merge(&mut self, index: usize) -> Result<()> {
        self.change(
            index,
            Task::Merging,
            "merging",
            "Merging into the integration worktree.",
        )?;
        let m = &self.current.mission;
        let t = &self.current.tasks[index];
        let reference = t
            .commit_sha
            .as_deref()
            .ok_or_else(|| RpcError::internal("Task commit is missing"))?;
        match self.services.repo(&m.integration_worktree, |repo| {
            repo.merge(
                reference,
                true,
                Some(&format!("Merge mission task {}", t.title)),
            )
        }) {
            Ok(sha) => {
                self.current.tasks[index].merge_sha = Some(sha.sha);
                self.change(index, Task::Merged, "merged", "Task merged.")
            }
            Err(error) if error.code == ErrorCode::Conflict => {
                self.current.tasks[index].conflicts = error
                    .details
                    .and_then(|details| serde_json::from_value(details["conflicts"].clone()).ok())
                    .unwrap_or_default();
                self.current.tasks[index].error = Some(error.message.clone());
                self.change(index, Task::Conflict, "conflict", &error.message)
            }
            Err(error) => self.task_failure(index, &error.message),
        }
    }

    fn action(&mut self, action: Action) -> Result<()> {
        let status = self.current.mission.status;
        let finished = self.current.mission.finish_action.is_some();
        match action {
            Action::Update(steps) if status == Status::AwaitingPlanApproval => {
                contracts::validate_plan(&steps)?;
                self.replace_plan(steps);
                self.save(None, "plan_updated", "Edited plan saved.")
            }
            Action::ApprovePlan if status == Status::AwaitingPlanApproval => {
                self.mission_status(Status::Running, "plan_approved", "Plan approved.")
            }
            Action::Pause if status == Status::Running => {
                self.mission_status(Status::Paused, "paused", "New steps are paused.")
            }
            Action::Resume if status == Status::Paused => {
                self.mission_status(Status::Running, "resumed", "Mission resumed.")?;
                for (key, result) in std::mem::take(&mut self.deferred) {
                    self.completed(&key, result)?;
                }
                Ok(())
            }
            Action::Cancel
                if !matches!(
                    status,
                    Status::Completed | Status::Cancelled | Status::Failed
                ) && !finished =>
            {
                self.stop();
                self.deferred.clear();
                for i in 0..self.current.tasks.len() {
                    if !matches!(
                        self.current.tasks[i].status,
                        Task::Merged | Task::Conflict | Task::Failed | Task::Cancelled
                    ) {
                        self.change(
                            i,
                            Task::Cancelled,
                            "cancelled",
                            "Task cancelled. Its worktree was kept.",
                        )?;
                    }
                }
                self.mission_status(
                    Status::Cancelled,
                    "cancelled",
                    "Mission cancelled. Worktrees were kept.",
                )
            }
            Action::ApproveMerge(key)
                if matches!(status, Status::Running | Status::NeedsAttention) && !finished =>
            {
                let i = self.index(&key)?;
                if self.current.tasks[i].status != Task::AwaitingMergeApproval {
                    return Err(RpcError::conflict("Task is not waiting for merge approval"));
                }
                if status == Status::NeedsAttention {
                    self.mission_status(
                        Status::Running,
                        "resumed",
                        "Merge approval resumed the mission.",
                    )?;
                }
                self.merge(i)
            }
            Action::Reject(key, feedback)
                if matches!(status, Status::Running | Status::NeedsAttention) && !finished =>
            {
                let i = self.index(&key)?;
                if self.current.tasks[i].status != Task::AwaitingMergeApproval {
                    return Err(RpcError::conflict("Task is not waiting for merge approval"));
                }
                if feedback.trim().is_empty() {
                    return Err(RpcError::invalid_params(
                        "Enter feedback for the implementer",
                    ));
                }
                if status == Status::NeedsAttention {
                    self.mission_status(
                        Status::Running,
                        "resumed",
                        "Task feedback resumed the mission.",
                    )?;
                }
                self.request_changes(i, &format!("User requested changes: {feedback}"))
            }
            Action::Retry(key)
                if matches!(status, Status::NeedsAttention | Status::Running) && !finished =>
            {
                let i = self.index(&key)?;
                let task = &self.current.tasks[i];
                if !matches!(
                    task.status,
                    Task::Failed | Task::Conflict | Task::Interrupted
                ) {
                    return Err(RpcError::conflict(
                        "Only a failed, conflicting, or interrupted task can be retried",
                    ));
                }
                if let (Some(path), Some(branch)) = (&task.worktree_path, &task.branch) {
                    self.refuse_handed_off(path)?;
                    self.services
                        .remove(&self.current.mission, path, branch, true, true)?;
                }
                self.current.tasks[i] = contracts::reset(task);
                self.current.mission.error = None;
                self.current.mission.status = Status::Running;
                self.save(
                    Some(&key),
                    "retried",
                    "Task reset to rebuild from the latest integration head.",
                )
            }
            Action::Finish(action, confirm) if !finished => self.finish(action, confirm),
            Action::Delete(confirm) => {
                if !confirm {
                    return Err(RpcError::invalid_params(
                        "Confirm deletion of the mission and its branches",
                    ));
                }
                if !finished && status != Status::Cancelled {
                    return Err(RpcError::conflict(
                        "Only a finished or cancelled mission can be deleted",
                    ));
                }
                self.cleanup(true)?;
                lock(&self.services.deps.store)?
                    .mission_delete(&self.current.mission.id)
                    .map_err(db)?;
                self.deleted = true;
                Ok(())
            }
            _ => Err(RpcError::conflict(
                "The mission state does not allow this action",
            )),
        }
    }

    fn finish(&mut self, action: MissionFinishAction, confirm: bool) -> Result<()> {
        let mission = &self.current.mission;
        if !matches!(
            mission.status,
            Status::Completed | Status::Failed | Status::NeedsAttention | Status::Cancelled
        ) {
            return Err(RpcError::conflict(
                "Finish is available after active steps have ended",
            ));
        }
        if action == MissionFinishAction::Discard && !confirm {
            return Err(RpcError::invalid_params(
                "Confirm discarding the mission and its branches",
            ));
        }
        if action == MissionFinishAction::MergeIntoBase {
            if mission.status != Status::Completed {
                return Err(RpcError::conflict(
                    "Only a completed mission can merge into its base",
                ));
            }
            let root = self.services.workspace(&mission.workspace_id)?;
            self.services.repo(&root, |repo| {
                let status = repo.status()?;
                if status.branch.as_deref() != Some(&mission.base_ref) {
                    return Err(RpcError::conflict(format!(
                        "Switch the main worktree to {}",
                        mission.base_ref
                    )));
                }
                if !status.files.is_empty() {
                    return Err(RpcError::conflict(
                        "The main worktree has uncommitted changes",
                    ));
                }
                repo.merge(
                    &mission.integration_branch,
                    true,
                    Some(&format!("Merge mission {}", mission.title)),
                )?;
                Ok(())
            })?;
        }
        self.cleanup(action == MissionFinishAction::Discard)?;
        self.current.mission.finish_action = Some(action);
        self.save(
            None,
            "finished",
            match action {
                MissionFinishAction::Discard => "Mission worktrees and branches discarded.",
                MissionFinishAction::KeepBranch => "Integration branch kept.",
                MissionFinishAction::MergeIntoBase => "Integration branch merged into the base.",
            },
        )
    }

    /// A session handed off out of the mission works in `path` for the user, and no
    /// driver knows of it: a forced removal would delete its work.
    fn refuse_handed_off(&self, path: &str) -> Result<()> {
        if !std::path::Path::new(path).exists() {
            return Ok(());
        }
        let sessions = lock(&self.services.deps.store)?
            .handed_off_into(path)
            .map_err(db)?;
        if sessions.is_empty() {
            return Ok(());
        }
        Err(RpcError::conflict(format!(
            "{} works in {path} after a handoff. Delete that session, or keep its changes elsewhere, first: this removes the worktree with any uncommitted work.",
            sessions.join(", ")
        ))
        .with_details(serde_json::json!({"kind": "handed_off_worktree", "sessions": sessions})))
    }

    fn cleanup(&self, discard: bool) -> Result<()> {
        let mission = &self.current.mission;
        if discard {
            for path in self
                .current
                .tasks
                .iter()
                .filter_map(|t| t.worktree_path.as_deref())
            {
                self.refuse_handed_off(path)?;
            }
            // A handed-off planner works in the integration worktree.
            self.refuse_handed_off(&mission.integration_worktree)?;
        }
        for task in &self.current.tasks {
            if (discard || task.status == Task::Merged)
                && let (Some(path), Some(branch)) = (&task.worktree_path, &task.branch)
            {
                self.services
                    .remove(mission, path, branch, discard, discard)?;
            }
        }
        self.services.remove(
            mission,
            &mission.integration_worktree,
            &mission.integration_branch,
            discard,
            discard,
        )
    }

    fn stop(&mut self) {
        for (key, handle) in self.active.drain() {
            handle.abort();
            let ids = if key == PLANNER {
                vec![self.current.mission.planner_session_id.as_deref()]
            } else if let Some(task) = self.current.tasks.iter().find(|t| t.key == key) {
                vec![
                    task.session_id.as_deref(),
                    task.review_session_id.as_deref(),
                ]
            } else {
                Vec::new()
            };
            for id in ids.into_iter().flatten() {
                if let Err(error) = self.services.cancel_turn(id) {
                    tracing::warn!(%error,"Could not cancel a mission session");
                }
            }
        }
    }
}
