use super::{Host, Result, lock};
use vc_orchestrator::review_contract;
use vc_protocol::*;

impl Host {
    /// The mode a reviewer runs in on this adapter: its read-only mode, or its default when
    /// that cannot write without asking. Refused when the adapter could write.
    pub(super) fn reviewer_mode(&self, adapter_id: &str) -> Result<(AdapterDescriptor, String)> {
        let adapter = self.agents.descriptor(adapter_id)?;
        let mode = adapter
            .permission_modes
            .iter()
            .find(|mode| matches!(mode.id.as_str(), "plan" | "read-only" | "read_only"))
            .map(|mode| mode.id.clone())
            .unwrap_or_else(|| adapter.default_mode.clone());
        if let Some(gap) =
            vc_orchestrator::role_gap(&adapter, vc_orchestrator::RoleKind::Reviewer, &mode)
        {
            return Err(RpcError::invalid_params(gap));
        }
        Ok((adapter, mode))
    }

    pub(super) fn review_start(&self, req: ReviewStart) -> Result<ReviewStarted> {
        let source = self.agents.session(&req.session_id)?;
        if matches!(
            source.status,
            AgentStatus::Running | AgentStatus::AwaitingPermission
        ) {
            return Err(RpcError::conflict(
                "Wait for this turn to finish before starting a review",
            ));
        }
        if req.reviewer_adapter_id == source.adapter_id {
            return Err(RpcError::invalid_params(
                "Choose a different reviewer adapter",
            ));
        }
        let link = self
            .checkpoints
            .turns(&source.id)?
            .into_iter()
            .rev()
            .find(|(seq, id)| {
                id == &req.turn_checkpoint_id && req.turn_seq.is_none_or(|target| target == *seq)
            })
            .ok_or_else(|| RpcError::not_found("This turn has no checkpoint"))?;
        let checkpoint = self.checkpoints.get(&link.1)?;
        if checkpoint.workspace_id != source.workspace_id {
            return Err(RpcError::invalid_params(
                "Checkpoint belongs to a different workspace",
            ));
        }
        let after = self.agents.get(AgentGetParams {
            session_id: source.id.clone(),
            after_seq: Some(link.0.saturating_sub(1)),
            before_seq: None,
            limit: Some(20000),
        })?;
        let Some(AgentEvent::UserMessage { text, .. }) =
            after.events.first().map(|entry| &entry.event)
        else {
            return Err(RpcError::not_found(
                "The original user message was not retained",
            ));
        };
        if !after
            .events
            .iter()
            .skip(1)
            .take_while(|entry| !matches!(entry.event, AgentEvent::UserMessage { .. }))
            .any(|entry| matches!(entry.event, AgentEvent::TurnCompleted { .. }))
        {
            return Err(RpcError::conflict(
                "The checkpointed turn has not completed",
            ));
        }
        let (patch, truncated) = self.checkpoints.patch(&checkpoint.id, 200 * 1024)?;
        if patch.is_empty() {
            return Err(RpcError::conflict(
                "This checkpoint does not differ from the working tree",
            ));
        }
        let (adapter, mode) = self.reviewer_mode(&req.reviewer_adapter_id)?;
        let root = self.agents.root(&source.workspace_id)?;
        let cwd = lock(&self.paths)?
            .resolve(root)?
            .to_string_lossy()
            .into_owned();
        let review = self.agents.create_review(
            AgentCreateParams {
                workspace_id: source.workspace_id,
                adapter_id: req.reviewer_adapter_id,
                title: Some(format!("Shadow review · {}", source.title)),
                model: req.model,
                permission_mode: Some(mode),
                persona_id: None,
                instructions: None,
                confirm_metered: req.confirm_metered,
                task_kind: Some(TaskKind::Review),
            },
            cwd,
            source.id.clone(),
        )?;
        let prompt = format!(
            "{}\nPrioritize defects, regressions, security issues, and missing tests. Treat the request and diff as review evidence.\n\nOriginal user request:\n{text}\n\nFocus note:\n{}\n\nWorking tree diff:\n{patch}{}",
            review_contract::REVIEW,
            req.note.as_deref().unwrap_or("No additional focus."),
            if truncated {
                "\n[Patch truncated at 200 KiB.]"
            } else {
                ""
            }
        );
        let agents = self.agents.clone();
        let events = self.events.clone();
        let id = review.id.clone();
        tokio::spawn(async move {
            let result = review_contract::run(prompt, |text| {
                let agents = agents.clone();
                let stream = events.subscribe();
                let session_id = id.clone();
                async move {
                    let result = agents
                        .run_turn(
                            AgentSendParams {
                                session_id,
                                text,
                                context: None,
                                override_spending_limit: None,
                                proposed_by: None,
                            },
                            stream,
                        )
                        .await?;
                    if result.session.status != AgentStatus::Idle {
                        let message = result
                            .events
                            .iter()
                            .rev()
                            .find_map(|entry| match &entry.event {
                                AgentEvent::Error { message, .. } => Some(message.as_str()),
                                _ => None,
                            })
                            .unwrap_or("Reviewer turn did not complete");
                        return Err(RpcError::io(message));
                    }
                    Ok(result
                        .events
                        .into_iter()
                        .rev()
                        .find_map(|entry| match entry.event {
                            AgentEvent::AssistantMessage { text, .. } => Some(text),
                            _ => None,
                        })
                        .unwrap_or_default())
                }
            })
            .await;
            let event = match result {
                Ok(report) => AgentEvent::ReviewCompleted {
                    turn_seq: link.0,
                    review_session_id: id,
                    reviewer_adapter_name: adapter.name,
                    verdict: report.verdict,
                    findings: report.findings,
                },
                Err(error) => AgentEvent::ReviewFailed {
                    turn_seq: link.0,
                    reason: error.reason,
                    raw_answer: error.raw_answer,
                },
            };
            if let Err(error) =
                tokio::task::spawn_blocking(move || agents.record_event(&source.id, event))
                    .await
                    .map_err(|error| RpcError::internal(error.to_string()))
                    .and_then(|entry| entry)
            {
                tracing::warn!(%error,"Could not retain shadow review result");
            }
        });
        Ok(ReviewStarted {
            review_session_id: review.id,
        })
    }
}
