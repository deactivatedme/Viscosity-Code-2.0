use super::{Action, Result, Slot, contracts, db, lock, now, services::Services, short, worker};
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
    /// A job ended; its host slot comes back so the same task's next step can reuse it.
    Done(String, Result<Completion>, Slot),
    Permission(String, bool),
    /// Ready tasks waited in line for a host slot, and this is it.
    Wake(Slot),
}

pub struct Actor {
    current: MissionDetails,
    services: Arc<Services>,
    sender: mpsc::WeakUnboundedSender<Message>,
    active: HashMap<String, JoinHandle<()>>,
    deferred: Vec<(String, Result<Completion>)>,
    next_implementer: usize,
    deleted: bool,
    /// A slot for the next job started in this message: the one a job of the same task
    /// just returned, or the one this mission waited in line for.
    handover: Option<Slot>,
    /// Ready tasks wait in line for a host slot; it arrives as `Message::Wake`.
    slot_wait: bool,
    /// The host limit was logged for the current wait; one entry per wait, not per slot.
    limit_noted: bool,
    /// The planner's turn waits on a permission prompt.
    planner_waiting: bool,
}

const PLANNER: &str = "";
const REMOVES: &str = "this removes the worktree with any uncommitted work";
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
            handover: None,
            slot_wait: false,
            limit_noted: false,
            planner_waiting: false,
        }
    }

    pub async fn run(mut self, mut receiver: mpsc::UnboundedReceiver<Message>) {
        match tokio::task::spawn_blocking(move || {
            let started = if self.current.mission.status == Status::Planning {
                self.start_plan()
            } else {
                // A mission created with its tasks and no plan approval starts at once.
                self.schedule()
            };
            if let Err(error) = started {
                self.mission_failure(error);
            }
            self.handover = None;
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
            Message::Wake(slot) => {
                self.slot_wait = false;
                self.handover = Some(slot);
                Ok(())
            }
            Message::Done(key, result, slot) => {
                if self.active.remove(&key).is_none() {
                    return;
                }
                if self.current.mission.status == Status::Paused {
                    self.deferred.push((key, result));
                    return;
                }
                self.handover = Some(slot);
                let result = self.completed(&key, result);
                // Not used by this task's next step: the slot goes to whoever waits in line
                // first (another mission or arena), not to this mission's other tasks.
                self.handover = None;
                result
            }
        };
        if let Err(error) = result {
            self.mission_failure(error);
        }
        if let Err(error) = self.schedule() {
            self.mission_failure(error);
        }
        self.handover = None;
    }

    fn save(&mut self, key: Option<&str>, kind: &str, text: &str) -> Result<()> {
        self.services.save(&mut self.current, key, kind, text, None)
    }

    /// Records a decision the user made on this mission, before it takes effect.
    fn audit(
        &self,
        key: Option<&str>,
        action: &str,
        decision: &str,
        mut detail: serde_json::Value,
    ) -> Result<()> {
        let mission = &self.current.mission;
        detail["mission"] = mission.title.clone().into();
        detail["taskKey"] = key.into();
        let mut record = vc_store::AuditRecord::new("user", action, &mission.id, decision, detail);
        record.workspace_id = Some(mission.workspace_id.clone());
        lock(&self.services.deps.store)?.audit(&record).map_err(db)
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

    /// Runs a job under a host slot: the one handed over, or the next free one.
    fn spawn(
        &mut self,
        key: String,
        run: impl Future<Output = Result<Completion>> + Send + 'static,
    ) {
        if key == PLANNER {
            // A new planner turn has no permission request yet, whatever the last one had.
            self.planner_waiting = false;
        }
        let weak = self.sender.clone();
        let name = key.clone();
        let held = self.handover.take();
        let slots = self.services.slots.clone();
        self.active.insert(
            name,
            tokio::spawn(async move {
                let slot = match held {
                    Some(slot) => slot,
                    None => slots.acquire().await,
                };
                let result = run.await;
                if let Some(tx) = weak.upgrade() {
                    let _ = tx.send(Message::Done(key, result, slot));
                }
            }),
        );
    }

    /// Ready tasks wait while the host runs its maximum: this mission takes one place in
    /// the host's line, and the slot it gets wakes this actor.
    fn wait_for_slot(&mut self) -> Result<()> {
        if self.slot_wait {
            return Ok(());
        }
        self.slot_wait = true;
        let slots = self.services.slots.clone();
        let weak = self.sender.clone();
        tokio::spawn(async move {
            let slot = slots.acquire().await;
            // A mission that is gone drops the slot here, which passes it on.
            if let Some(tx) = weak.upgrade() {
                let _ = tx.send(Message::Wake(slot));
            }
        });
        if std::mem::replace(&mut self.limit_noted, true) {
            return Ok(());
        }
        let limit = self.services.slots.limit();
        self.save(
            None,
            "host_limit",
            &format!("Ready tasks wait: this host already runs its limit of {limit} agent turns and checks across missions and arenas."),
        )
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
        let timeout = self.current.mission.options.turn_timeout(0);
        self.spawn(
            PLANNER.into(),
            worker::plan(
                self.services.clone(),
                self.sender.clone(),
                session.id,
                prompt,
                timeout,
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
        if key == PLANNER {
            // The queue reads the planner session's state; the log entry announces it.
            if self.active.contains_key(PLANNER) && self.planner_waiting != waiting {
                self.planner_waiting = waiting;
                self.save(
                    None,
                    if waiting {
                        "permission"
                    } else {
                        "permission_resolved"
                    },
                    if waiting {
                        "The planner is waiting for permission in its conversation."
                    } else {
                        "The planner's permission request was resolved."
                    },
                )?;
            }
            return Ok(());
        }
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
                Err(error) => return self.job_failed(i, error),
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
                        if requested
                            && (!self.current.mission.options.approve_merges
                                || matches!(
                                    self.current.tasks[i].spec.completion,
                                    Some(MissionCompletion::ReviewApproval)
                                ))
                        {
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

    /// A job ended with an error. A cancelled turn stops the task as cancelled with nothing
    /// committed. A transient implementer failure is retried in place while the mission's
    /// retry policy allows; a failed validation or a rejected review never comes here.
    fn job_failed(&mut self, index: usize, error: RpcError) -> Result<()> {
        if error.code == ErrorCode::Cancelled {
            self.current.tasks[index].error = Some(error.message);
            let text = if self.current.tasks[index].status == Task::Reviewing {
                "The reviewer turn was cancelled. Nothing was merged; the worktree was kept."
            } else {
                "The agent turn was cancelled. Nothing was committed; the worktree was kept."
            };
            return self.change(index, Task::Cancelled, "cancelled", text);
        }
        let kind = error
            .details
            .as_ref()
            .and_then(|details| details["kind"].as_str())
            .unwrap_or_default();
        let task = &mut self.current.tasks[index];
        let allowed = self.current.mission.options.auto_retries();
        if task.status == Task::Implementing
            && matches!(kind, "process_exit" | "timeout" | "unreachable")
            && task.auto_retries < allowed
        {
            task.auto_retries += 1;
            let text = format!(
                "Automatic retry {} of {allowed} in the same worktree after: {}",
                task.auto_retries, error.message
            );
            task.error = Some(error.message);
            return self.change(index, Task::Ready, "auto_retry", &text);
        }
        self.task_failure(index, &error.message)
    }

    /// The role that works on a task: its own assignee, or the crew's implementer.
    fn role(&self, index: usize) -> &Role {
        let task = &self.current.tasks[index];
        let crew = &self.current.mission.crew;
        task.spec.assignee.as_ref().unwrap_or_else(|| {
            &crew.implementers
                [task.implementer_index.unwrap_or_default() as usize % crew.implementers.len()]
        })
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
        // Ready tasks start by priority (higher first), then in plan order.
        let mut order: Vec<usize> = (0..self.current.tasks.len()).collect();
        order.sort_by_key(|&i| std::cmp::Reverse(self.current.tasks[i].spec.priority));
        for index in order {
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
            if !matches!(
                self.current.tasks[index].status,
                Task::Ready | Task::ChangesRequested
            ) {
                continue;
            }
            if self.handover.is_none() {
                self.handover = self.services.slots.try_acquire();
            }
            if self.handover.is_none() {
                self.wait_for_slot()?;
                break;
            }
            if let Err(error) = self.implement(index) {
                self.task_failure(index, &error.message)?;
            }
        }
        if !self.slot_wait {
            self.limit_noted = false;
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
            && !self.slot_wait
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

    /// `earlier` adds what the previous agent's session shows: only for the first turn of a
    /// reassigned task's new session, which keeps it in its own history after that.
    fn build_passport(
        &mut self,
        index: usize,
        review: bool,
        earlier: bool,
    ) -> Result<MissionPassport> {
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
        let dirty = !review
            && !self
                .services
                .repo(cwd, |repo| repo.status())?
                .files
                .is_empty();
        if dirty {
            // Work an earlier turn left uncommitted (a failed, cancelled or reassigned task).
            let diff = self
                .services
                .repo(cwd, |repo| repo.diff_worktree(200 * 1024))?;
            changes = Some(HandoffChanges {
                stat: diff
                    .files
                    .iter()
                    .map(|file| format!("{} {}", file.status, file.path))
                    .collect::<Vec<_>>()
                    .join("\n"),
                truncated: diff.truncated,
                patch: diff.patch,
            });
        } else if let Some(commit) = &task.commit_sha {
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
        let spec = &task.spec;
        let mut requirements = format!("Task {}: {}\n{}", task.key, task.title, task.description);
        for (heading, lines) in [
            ("Scope (the only paths this task may change)", &spec.scope),
            ("Required interfaces", &spec.interfaces),
            ("Relevant documentation", &spec.docs),
        ] {
            if !lines.is_empty() {
                requirements.push_str(&format!("\n\n{heading}:\n- {}", lines.join("\n- ")));
            }
        }
        // The user's criteria, then the check the orchestrator applies.
        let mut acceptance_criteria = spec.acceptance.clone();
        acceptance_criteria.extend(match &spec.completion {
            Some(MissionCompletion::ReviewApproval) => {
                Some("The review approves the change.".to_owned())
            }
            Some(MissionCompletion::Validation(v)) => {
                Some(format!("`{}` exits with code 0", v.argv.join(" ")))
            }
            None => m
                .options
                .validation
                .as_ref()
                .map(|v| format!("`{}` exits with code 0", v.argv.join(" "))),
        });
        let mut tests: Vec<HandoffCommand> = Vec::new();
        let mut completed_steps = completed_work;
        let mut remaining_work = Vec::new();
        // After a reassignment: what the previous agent's own session shows.
        if earlier && let Some(previous) = task.previous_sessions.last() {
            match self
                .services
                .deps
                .agents
                .handoff_preview(previous, HandoffPackage::default())
            {
                Ok(seen) => {
                    completed_steps.extend(seen.completed_steps);
                    remaining_work = seen.remaining_work;
                    tests = seen.tests;
                    for failure in seen.known_failures {
                        if !known_failures.contains(&failure) {
                            known_failures.push(failure);
                        }
                    }
                }
                // The user deleted the earlier conversation: the worktree still holds its work.
                Err(error) if error.code == ErrorCode::NotFound => known_failures.push(format!(
                    "The earlier agent's conversation {previous} was deleted; its history is unavailable. Its changes are in the worktree."
                )),
                Err(error) => return Err(error),
            }
        }
        let passport = HandoffPackage {
            version: HANDOFF_VERSION,
            objective: Some(m.goal.clone()),
            requirements: Some(requirements),
            acceptance_criteria,
            relevant_files: task.files.iter().chain(&spec.docs).cloned().collect(),
            repository: Some(HandoffRepository {
                cwd: cwd.to_owned(),
                branch: task.branch.clone(),
                worktree: Some(cwd.to_owned()),
                head: Some(head),
                base_ref: Some(m.base_ref.clone()),
            }),
            changes,
            completed_steps,
            remaining_work,
            tests: tests
                .into_iter()
                .chain(task.validation.iter().map(|result| {
                    HandoffCommand {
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
                    }
                }))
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
        if task.spec.assignee.is_none() {
            task.implementer_index.get_or_insert_with(|| {
                let next = self.next_implementer % m.crew.implementers.len();
                self.next_implementer += 1;
                next as u32
            });
        }
        let role = self.role(index).clone();
        let m = &self.current.mission;
        let task = &mut self.current.tasks[index];
        let cwd = task
            .worktree_path
            .as_deref()
            .ok_or_else(|| RpcError::internal("Task worktree is missing"))?;
        // The user may have deleted the task's conversation: continue in a new one.
        let deleted = match &task.session_id {
            Some(id) => matches!(
                self.services.deps.agents.session(id),
                Err(error) if error.code == ErrorCode::NotFound
            ),
            None => false,
        };
        let fresh = task.session_id.is_none() || deleted;
        if fresh {
            task.session_id = Some(
                self.services
                    .session(
                        m,
                        &role,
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
        if deleted {
            self.save(
                Some(&key),
                "session",
                "The task's conversation was deleted; the turn continues in a new one.",
            )?;
        }
        self.change(
            index,
            Task::Implementing,
            "implementing",
            "Implementer turn started.",
        )?;
        let prompt = format!(
            "{}\n## Orchestrator instructions\n{IMPLEMENT}\n",
            self.build_passport(index, false, fresh)?.markdown
        );
        let services = self.services.clone();
        let tx = self.sender.clone();
        let timeout = self.current.mission.options.turn_timeout(1);
        self.spawn(key.clone(), async move {
            worker::turn(services, tx, session, Some(key), prompt, timeout)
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
        let name = self
            .services
            .deps
            .agents
            .descriptor(&self.role(index).adapter_id)?
            .name;
        let message = format!(
            "{}\n\nMission: {} Task: {} Agent: {}",
            task.title, m.id, task.key, name
        );
        let commit = self
            .services
            .repo(cwd, |repo| repo.commit_all(&message))?
            .sha;
        let fresh = commit.is_some();
        // A task continued after an interruption may have nothing left to change.
        let Some(commit) = commit.or_else(|| task.commit_sha.clone()) else {
            return self.task_failure(index, "The agent made no changes");
        };
        let base = task.base_sha.clone().unwrap_or_default();
        // Every side of every change: a rename into the scope still deletes its source.
        let changed = self
            .services
            .repo(cwd, |repo| repo.changed_paths(&base, &commit))?;
        let task = &mut self.current.tasks[index];
        task.commit_sha = Some(commit.clone());
        task.summary = Some(summary);
        task.error = None;
        let key = task.key.clone();
        self.save(
            Some(&key),
            "commit",
            &if fresh {
                format!("Committed {commit}.")
            } else {
                format!("No new changes; continuing with {commit}.")
            },
        )?;
        let outside = contracts::out_of_scope(&self.current.tasks[index].spec.scope, &changed);
        let task = &mut self.current.tasks[index];
        if outside != task.out_of_scope {
            task.out_of_scope_accepted = false;
            task.out_of_scope = outside;
            if !task.out_of_scope.is_empty() {
                let text = format!(
                    "Changed outside the task scope: {}. The merge waits until you accept these changes.",
                    task.out_of_scope.join(", ")
                );
                self.save(Some(&key), "out_of_scope", &text)?;
            }
        }
        let validation = match &self.current.tasks[index].spec.completion {
            Some(MissionCompletion::Validation(v)) => Some(v.clone()),
            Some(MissionCompletion::ReviewApproval) => None,
            None => self.current.mission.options.validation.clone(),
        };
        if let Some(options) = validation {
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
            // "Review approval" without a reviewer: the user's merge approval is the review.
            let review = matches!(
                self.current.tasks[index].spec.completion,
                Some(MissionCompletion::ReviewApproval)
            );
            return self.merge_gate(index, review);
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
            self.build_passport(index, true, false)?.markdown,
            crate::review_contract::REVIEW
        );
        let timeout = self.current.mission.options.turn_timeout(2);
        self.spawn(
            key.clone(),
            worker::review(
                self.services.clone(),
                self.sender.clone(),
                session,
                key,
                prompt,
                timeout,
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
        let task = &self.current.tasks[index];
        let unaccepted = !task.out_of_scope.is_empty() && !task.out_of_scope_accepted;
        if force_gate || unaccepted || m.options.approve_merges {
            self.change(
                index,
                Task::AwaitingMergeApproval,
                "awaiting_merge_approval",
                if unaccepted {
                    "Merge is waiting: accept the changes outside the task scope, then approve."
                } else {
                    "Merge is waiting for approval."
                },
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
                let steps = self.current.tasks.len();
                self.audit(
                    None,
                    "mission.plan",
                    "approved",
                    serde_json::json!({"tasks": steps}),
                )?;
                self.mission_status(Status::Running, "plan_approved", "Plan approved.")
            }
            Action::Replan
                if matches!(status, Status::NeedsAttention | Status::Failed)
                    && self.current.tasks.is_empty()
                    && !finished =>
            {
                self.current.mission.error = None;
                self.current.mission.plan_raw = None;
                self.mission_status(Status::Planning, "replanning", "Planning again.")?;
                if let Err(error) = self.start_plan() {
                    self.mission_failure(error.clone());
                    return Err(error);
                }
                Ok(())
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
                if status == Status::AwaitingPlanApproval {
                    self.audit(None, "mission.plan", "rejected", serde_json::json!({}))?;
                }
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
                let task = &self.current.tasks[i];
                if task.status != Task::AwaitingMergeApproval {
                    return Err(RpcError::conflict("Task is not waiting for merge approval"));
                }
                if !task.out_of_scope.is_empty() && !task.out_of_scope_accepted {
                    return Err(RpcError::conflict(format!(
                        "Accept or reject the changes outside the task scope first: {}",
                        task.out_of_scope.join(", ")
                    ))
                    .with_details(
                        serde_json::json!({"kind": "out_of_scope", "paths": task.out_of_scope}),
                    ));
                }
                if status == Status::NeedsAttention {
                    self.mission_status(
                        Status::Running,
                        "resumed",
                        "Merge approval resumed the mission.",
                    )?;
                }
                let branch = self.current.tasks[i].branch.clone();
                self.audit(
                    Some(&key),
                    "mission.merge",
                    "approved",
                    serde_json::json!({"branch": branch, "into": self.current.mission.integration_branch}),
                )?;
                self.save(Some(&key), "merge_approved", "Merge approved by the user.")?;
                self.merge(i)
            }
            Action::AcceptScope(key)
                if matches!(
                    status,
                    Status::Running | Status::NeedsAttention | Status::Paused
                ) && !finished =>
            {
                let i = self.index(&key)?;
                let task = &mut self.current.tasks[i];
                if task.out_of_scope.is_empty() || task.out_of_scope_accepted {
                    return Err(RpcError::conflict(
                        "The task has no changes outside its scope waiting for a decision",
                    ));
                }
                task.out_of_scope_accepted = true;
                let text = format!(
                    "The user accepted changes outside the task scope: {}",
                    task.out_of_scope.join(", ")
                );
                let paths = task.out_of_scope.clone();
                self.audit(
                    Some(&key),
                    "mission.scope",
                    "approved",
                    serde_json::json!({"paths": paths}),
                )?;
                self.save(Some(&key), "scope_accepted", &text)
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
                self.audit(
                    Some(&key),
                    "mission.merge",
                    "rejected",
                    serde_json::json!({"feedback": feedback.trim()}),
                )?;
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
                let i = self.stopped(&key)?;
                self.resume_task(
                    i,
                    "retried",
                    "Retrying in place: the worktree, branch, commits and session were kept.",
                )
            }
            Action::Reassign(key, role, reason)
                if matches!(status, Status::NeedsAttention | Status::Running) && !finished =>
            {
                let i = self.stopped(&key)?;
                if reason.trim().is_empty() {
                    return Err(RpcError::invalid_params(
                        "Enter a reason for the reassignment",
                    ));
                }
                let name = |role: &Role| -> Result<String> {
                    let adapter = self.services.deps.agents.descriptor(&role.adapter_id)?.name;
                    Ok(match &role.model {
                        Some(model) => format!("{adapter} ({model})"),
                        None => adapter,
                    })
                };
                let from = name(self.role(i))?;
                let to = name(&role)?;
                let task = &mut self.current.tasks[i];
                // The new agent gets its own session in the same worktree and branch; the
                // previous one stays readable and feeds the handoff package.
                if let Some(previous) = task.session_id.take() {
                    task.previous_sessions.push(previous);
                }
                task.spec.assignee = Some(role);
                task.auto_retries = 0;
                self.resume_task(
                    i,
                    "reassigned",
                    &format!("Reassigned from {from} to {to}: {}", reason.trim()),
                )
            }
            Action::Rebuild(key, confirm)
                if matches!(status, Status::NeedsAttention | Status::Running) && !finished =>
            {
                if !confirm {
                    return Err(RpcError::invalid_params(
                        "Confirm rebuilding the task: its worktree, branch, commits and uncommitted work are removed",
                    ));
                }
                let i = self.index(&key)?;
                let task = &self.current.tasks[i];
                if !matches!(
                    task.status,
                    Task::Failed | Task::Conflict | Task::Interrupted | Task::Cancelled
                ) {
                    return Err(RpcError::conflict(
                        "Only a failed, conflicting, interrupted or cancelled task can be rebuilt",
                    ));
                }
                if let (Some(path), Some(branch)) = (&task.worktree_path, &task.branch) {
                    self.refuse_handed_off(
                        path,
                        "this removes the worktree with any uncommitted work",
                    )?;
                    self.audit(
                        Some(&key),
                        "git.worktreeRemove",
                        "approved",
                        serde_json::json!({"path": path, "branch": branch, "force": true, "deleteBranch": true}),
                    )?;
                    self.services
                        .remove(&self.current.mission, path, branch, true, true)?;
                }
                self.current.tasks[i] = contracts::reset(task);
                self.current.mission.error = None;
                self.current.mission.status = Status::Running;
                self.save(
                    Some(&key),
                    "rebuilt",
                    "Task removed and rebuilt from the latest integration head.",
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
                self.audit(
                    None,
                    "mission.delete",
                    "approved",
                    serde_json::json!({"deletesBranches": true}),
                )?;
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
        if action == MissionFinishAction::MergeIntoBase && !confirm {
            return Err(RpcError::invalid_params(format!(
                "Confirm merging the integration branch into {}",
                mission.base_ref
            ))
            .with_details(serde_json::json!({"kind": "confirm_required"})));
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
                Ok(())
            })?;
            let (base, integration) =
                (mission.base_ref.clone(), mission.integration_branch.clone());
            self.audit(
                None,
                "git.merge",
                "approved",
                serde_json::json!({"branch": integration, "into": base}),
            )?;
            let mission = &self.current.mission;
            self.services.repo(&root, |repo| {
                repo.merge(
                    &mission.integration_branch,
                    true,
                    Some(&format!("Merge mission {}", mission.title)),
                )?;
                Ok(())
            })?;
        } else if action == MissionFinishAction::Discard {
            self.audit(
                None,
                "mission.discard",
                "approved",
                serde_json::json!({"deletesBranches": true}),
            )?;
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

    /// A task that can continue: failed, interrupted or cancelled (a conflict is rebuilt).
    /// No session handed off out of the mission may still work in its worktree: two agents
    /// would edit the same files. Its changes stay in the worktree and the mission continues
    /// them once that session is deleted.
    fn stopped(&self, key: &str) -> Result<usize> {
        let i = self.index(key)?;
        let task = &self.current.tasks[i];
        if !matches!(
            task.status,
            Task::Failed | Task::Interrupted | Task::Cancelled
        ) {
            return Err(RpcError::conflict(
                "Only a failed, interrupted or cancelled task can continue; rebuild a conflicting task",
            ));
        }
        if let Some(path) = &task.worktree_path {
            self.refuse_handed_off(
                path,
                "the mission's agent would work in the same files; its changes stay in the worktree",
            )?;
        }
        Ok(i)
    }

    /// Puts a stopped task back in the queue where it is: worktree, branch and commits stay.
    fn resume_task(&mut self, index: usize, kind: &str, text: &str) -> Result<()> {
        let task = &mut self.current.tasks[index];
        task.finished_at = None;
        self.current.mission.error = None;
        if self.current.mission.status != Status::Running {
            self.mission_status(Status::Running, "resumed", "Mission resumed.")?;
        }
        self.change(index, Task::Ready, kind, text)
    }

    /// A session handed off out of the mission works in `path` for the user, and no
    /// driver knows of it: refused while it does (`why` says what the action would do).
    fn refuse_handed_off(&self, path: &str, why: &str) -> Result<()> {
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
            "{} works in {path} after a handoff. Delete that session first: {why}.",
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
                self.refuse_handed_off(path, REMOVES)?;
            }
            // A handed-off planner works in the integration worktree.
            self.refuse_handed_off(&mission.integration_worktree, REMOVES)?;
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
