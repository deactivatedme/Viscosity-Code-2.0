use crate::{AgentAdapter, EventSink, Outcome, TurnHandle, TurnRequest, process};
use futures_util::StreamExt;
use std::{sync::Arc, time::Instant};
use tokio::sync::watch;
use vc_protocol::*;
use vc_providers::{Accounts, ChatChunk, ErrorKind, Message, ProviderError};

pub struct HttpApi {
    pub accounts: Arc<Accounts>,
    pub account: ProviderAccount,
    pub models: Vec<AccountModel>,
    pub history: Vec<Message>,
}
struct Stop(watch::Sender<bool>);
impl TurnHandle for Stop {
    fn cancel(&self) {
        self.0.send_replace(true);
    }
}
impl Drop for Stop {
    fn drop(&mut self) {
        self.cancel();
    }
}

#[async_trait::async_trait]
impl AgentAdapter for HttpApi {
    fn descriptor(&self) -> AdapterDescriptor {
        AdapterDescriptor {
            note: None,
            npm_package: None,
            id: format!("api:{}", self.account.id),
            name: self.account.alias.clone(),
            kind: "http-api".into(),
            permission_modes: vec![super::mode(
                "chat-only",
                "Chat only",
                "Text chat without file or command tools",
                false,
            )],
            default_mode: "chat-only".into(),
            capabilities: AdapterCapabilities {
                streaming: true,
                resume: true,
                permission_prompts: false,
                model_selection: true,
                persona_injection: PersonaInjection::System,
                // A chat over the provider's API: no tools, files, commands or approvals.
                manifest: CapabilityManifest {
                    model_discovery: CapabilitySupport::Supported,
                    tool_execution_events: CapabilitySupport::Unsupported,
                    filesystem_operations: CapabilitySupport::Unsupported,
                    terminal_commands: CapabilitySupport::Unsupported,
                    approval_requests: CapabilitySupport::Unsupported,
                    ..super::process_manifest()
                },
            },
            model_suggestions: self
                .models
                .iter()
                .map(|model| model.model_id.clone())
                .collect(),
        }
    }

    async fn probe(&self) -> AdapterStatus {
        let service = self.accounts.clone();
        let account = self.account.clone();
        let credential = tokio::task::spawn_blocking(move || service.credential(&account)).await;
        let mut auth = process::unknown_auth();
        let mut problems = Vec::new();
        match credential {
            Ok(Ok(_)) => auth.state = AuthState::Authenticated,
            Ok(Err(error)) => {
                auth.state = AuthState::Unauthenticated;
                problems.push(error.message);
            }
            Err(_) => problems.push("Credential lookup failed".into()),
        }
        AdapterStatus {
            install_hint: None,
            installed: self.account.enabled,
            executable_path: None,
            version: None,
            auth,
            problems,
        }
    }

    async fn start_turn(
        &self,
        request: TurnRequest,
        sink: EventSink,
    ) -> Result<Box<dyn TurnHandle>, RpcError> {
        let accounts = self.accounts.clone();
        let account = self.account.clone();
        let models = self.models.clone();
        let mut history = self
            .history
            .iter()
            .map(|msg| Message {
                role: msg.role,
                content: msg.content.clone(),
            })
            .collect::<Vec<_>>();
        let (tx, mut stop) = watch::channel(false);
        tokio::spawn(async move {
            let start = Instant::now();
            let message_id = uuid::Uuid::new_v4().to_string();
            let mut text = String::new();
            let turn = async {
                let credential = tokio::task::spawn_blocking({
                    let accounts = accounts.clone();
                    let account = account.clone();
                    move || accounts.credential(&account)
                })
                .await
                .map_err(|_| {
                    ProviderError::auth("Could not resolve the API account credential")
                })??;
                let name = request
                    .model
                    .as_deref()
                    .or_else(|| (models.len() == 1).then(|| models[0].model_id.as_str()))
                    .ok_or_else(|| ProviderError {
                        kind: ErrorKind::InvalidRequest,
                        status: None,
                        message: "Choose an API model before sending a message".into(),
                        retry_after_secs: None,
                    })?;
                let metadata = models.iter().find(|model| model.model_id == name);
                history.push(Message {
                    role: vc_providers::Role::User,
                    content: request.prompt.clone(),
                });
                let mut response = accounts
                    .http
                    .chat(
                        &account,
                        credential,
                        name,
                        &history,
                        request.instructions.as_deref(),
                    )
                    .await?;
                sink.event(AgentEvent::SessionStarted {
                    vendor_session_id: request.session_id,
                    model: Some(name.into()),
                    permission_mode: Some("chat-only".into()),
                });
                let mut reason = None;
                let mut usage = None;
                while let Some(chunk) = response.next().await {
                    match chunk? {
                        ChatChunk::Text(delta) => {
                            text.push_str(&delta);
                            sink.event(AgentEvent::AssistantDelta {
                                message_id: message_id.clone(),
                                text: delta,
                            });
                        }
                        ChatChunk::Usage(value) => usage = Some(value),
                        ChatChunk::Finish(value) => reason = value,
                    }
                }
                Ok::<_, ProviderError>((reason, usage, metadata))
            };
            let result = tokio::select! {
                value=turn=>Some(value),
                _=stop.changed()=>None,
            };
            if !text.is_empty() {
                sink.event(AgentEvent::AssistantMessage { message_id, text });
            }
            let duration_ms = Some(start.elapsed().as_millis().min(u64::MAX as u128) as u64);
            let outcome = match result {
                Some(Ok((reason, usage, metadata))) => {
                    if let Some(usage) = usage {
                        // OpenAI/Gemini prompt totals already include cached tokens. Anthropic counts them separately.
                        let inclusive = account.provider != "anthropic";
                        let cost = metadata
                            .filter(|m| m.price_source.as_deref() == Some("provider"))
                            .and_then(|m| {
                                Some(
                                    (usage.input? as f64 * m.input_price_per_mtok?
                                        + usage.output? as f64 * m.output_price_per_mtok?)
                                        / 1_000_000.0,
                                )
                            });
                        sink.event(AgentEvent::Usage {
                            provenance: Provenance::Reported,
                            cost_provenance: cost.map(|_| Provenance::Estimated),
                            account_attribution: Some(UsageAttribution {
                                alias: account.alias.clone(),
                                metered: account.metered,
                            }),
                            input_tokens: usage.input,
                            input_tokens_include_cache: Some(inclusive),
                            output_tokens: usage.output,
                            cache_read_tokens: usage.cache_read,
                            cache_write_tokens: usage.cache_write,
                            cost_usd: cost,
                            context_window: metadata.and_then(|m| m.context_window),
                            share: None,
                        });
                    }
                    sink.event(AgentEvent::TurnCompleted {
                        stop_reason: reason,
                        duration_ms,
                        is_error: false,
                    });
                    Outcome::Completed
                }
                Some(Err(error)) => {
                    let code = match error.kind {
                        ErrorKind::Auth => AgentErrorCode::Auth,
                        ErrorKind::RateLimit => AgentErrorCode::RateLimit,
                        ErrorKind::Unreachable => AgentErrorCode::Unreachable,
                        _ => AgentErrorCode::VendorError,
                    };
                    let message = match error.retry_after_secs {
                        Some(seconds) if error.kind == ErrorKind::RateLimit => {
                            format!("{} (retryAfter: {seconds}s)", error.message)
                        }
                        _ => error.message,
                    };
                    sink.event(AgentEvent::Error {
                        code,
                        message,
                        recoverable: matches!(
                            error.kind,
                            ErrorKind::RateLimit | ErrorKind::Unreachable | ErrorKind::Overloaded
                        ),
                    });
                    Outcome::Error
                }
                None => {
                    sink.event(AgentEvent::TurnCompleted {
                        stop_reason: Some("cancelled".into()),
                        duration_ms,
                        is_error: false,
                    });
                    Outcome::Cancelled
                }
            };
            sink.close(outcome);
        });
        Ok(Box::new(Stop(tx)))
    }
}
