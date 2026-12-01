use super::{capabilities, diagnostic, mode, safe_value, str_at, title};
use crate::{AgentAdapter, EventSink, TurnHandle, TurnRequest, process};
use async_trait::async_trait;
use serde_json::{Value, json};
use std::path::PathBuf;
use vc_protocol::*;
pub struct Codex {
    pub executable_override: Option<PathBuf>,
}
pub struct CodexParser {
    pub mode: String,
    pub model: Option<String>,
}

pub(crate) fn auth(text: &str, success: bool) -> AgentAuth {
    let s = text.to_ascii_lowercase();
    if s.contains("not logged in") {
        return AgentAuth {
            state: AuthState::Unauthenticated,
            method: None,
            plan: None,
        };
    }
    if success && s.contains("logged in") {
        let method = if s.contains("chatgpt") {
            Some("ChatGPT".into())
        } else if s.contains("api key") {
            Some("API key".into())
        } else {
            None
        };
        return AgentAuth {
            state: AuthState::Authenticated,
            method,
            plan: None,
        };
    }
    process::unknown_auth()
}
/// Codex's own configuration and sign-in variables (`OPENAI_API_KEY`, `CODEX_API_KEY`,
/// `CODEX_HOME`, `CODEX_ACCESS_TOKEN`, ...; docs/INTEGRATIONS.md).
pub const ENVIRONMENT: &[&str] = &["CODEX_", "OPENAI_"];

#[async_trait]
impl AgentAdapter for Codex {
    fn environment(&self) -> &'static [&'static str] {
        ENVIRONMENT
    }
    fn descriptor(&self) -> AdapterDescriptor {
        AdapterDescriptor {
            note: None,
            npm_package: None,
            id: "codex".into(),
            name: "Codex (CLI)".into(),
            kind: "native-cli".into(),
            permission_modes: vec![
                mode("read-only", "Read Only", "Prevent workspace writes.", false),
                mode(
                    "workspace-write",
                    "Workspace Write",
                    "Allow writes inside the workspace sandbox.",
                    false,
                ),
                mode(
                    "danger-full-access",
                    "Full Access",
                    "Allow commands outside the workspace sandbox without interactive approval.",
                    true,
                ),
            ],
            default_mode: "workspace-write".into(),
            capabilities: capabilities(false, false),
            model_suggestions: vec!["gpt-6.2".into(), "gpt-6.1".into()],
        }
    }
    async fn probe(&self) -> AdapterStatus {
        process::probe(
            process::executable("codex", self.executable_override.as_deref()),
            "Codex",
            &["login", "status"],
            &[],
            ENVIRONMENT,
            auth,
        )
        .await
    }
    async fn start_turn(
        &self,
        req: TurnRequest,
        sink: EventSink,
    ) -> Result<Box<dyn TurnHandle>, RpcError> {
        let path = process::executable(
            "codex",
            req.executable_override
                .as_deref()
                .or(self.executable_override.as_deref()),
        )
        .ok_or_else(|| RpcError::not_found("Codex executable was not found"))?;
        let parser = CodexParser {
            mode: req.permission_mode.clone(),
            model: req.model.clone(),
        };
        let args = arguments(&req)?;
        process::start(req, path, args, ENVIRONMENT, sink, parser)
    }
}
pub fn arguments(req: &TurnRequest) -> Result<Vec<String>, RpcError> {
    let cwd = req
        .cwd
        .to_str()
        .ok_or_else(|| RpcError::invalid_params("Workspace path is not valid UTF-8"))?;
    let mut args = vec![
        "exec".into(),
        "-C".into(),
        cwd.into(),
        "-s".into(),
        req.permission_mode.clone(),
    ];
    if let Some(instructions) = &req.instructions {
        args.extend([
            "-c".into(),
            format!("developer_instructions={}", json!(instructions)),
        ]);
    }
    if let Some(model) = &req.model {
        args.extend(["-m".into(), model.clone()]);
    }
    if !req.first_turn {
        args.push("resume".into());
    }
    args.extend(["--json".into(), "--skip-git-repo-check".into()]);
    if !req.first_turn {
        args.push(
            req.vendor_session_id.clone().ok_or_else(|| {
                RpcError::unavailable("Codex did not report a thread ID to resume")
            })?,
        );
    }
    args.push("-".into());
    Ok(args)
}

impl process::Parser for CodexParser {
    fn parse(&mut self, line: &str) -> Vec<AgentEvent> {
        let Ok(row) = serde_json::from_str::<Value>(line) else {
            return diagnostic("Malformed Codex JSON line");
        };
        match row["type"].as_str() {
            Some("thread.started") => match str_at(&row, "thread_id") {
                Some(vendor_session_id) => vec![AgentEvent::SessionStarted {
                    vendor_session_id,
                    model: self.model.clone(),
                    permission_mode: Some(self.mode.clone()),
                }],
                None => diagnostic("Codex did not include a thread ID"),
            },
            Some("turn.started") => vec![],
            Some("turn.completed") => {
                let usage = &row["usage"];
                vec![
                    AgentEvent::Usage {
                        provenance: Provenance::Reported,
                        cost_provenance: None,
                        account_attribution: None,
                        // `input_tokens` already contains `cached_input_tokens` (OpenAI semantics).
                        input_tokens_include_cache: Some(true),
                        input_tokens: usage["input_tokens"].as_u64(),
                        output_tokens: usage["output_tokens"].as_u64(),
                        cache_read_tokens: usage["cached_input_tokens"].as_u64(),
                        cache_write_tokens: usage["cache_write_input_tokens"].as_u64(),
                        cost_usd: None,
                        context_window: None,
                        share: None,
                    },
                    AgentEvent::TurnCompleted {
                        stop_reason: str_at(&row, "stop_reason"),
                        duration_ms: row["duration_ms"].as_u64(),
                        is_error: false,
                    },
                ]
            }
            Some("turn.failed" | "error") => {
                let message = str_at(&row, "message")
                    .or_else(|| str_at(&row["error"], "message"))
                    .unwrap_or_else(|| "Codex reported a turn error".into());
                let auth = message.to_lowercase().contains("not logged in");
                vec![AgentEvent::Error {
                    code: if auth {
                        AgentErrorCode::Auth
                    } else {
                        AgentErrorCode::VendorError
                    },
                    message: process::filtered(&message),
                    recoverable: true,
                }]
            }
            Some(event @ ("item.started" | "item.updated" | "item.completed")) => {
                let item = &row["item"];
                let Some(id) = str_at(item, "id") else {
                    return diagnostic("Codex item has no ID");
                };
                let kind = item["type"].as_str().unwrap_or("unknown");
                let done = event == "item.completed";
                match kind {
                    "agent_message" if done => vec![AgentEvent::AssistantMessage {
                        message_id: id,
                        text: str_at(item, "text").unwrap_or_default(),
                    }],
                    "reasoning" if done => vec![AgentEvent::Thinking {
                        message_id: id,
                        text: str_at(item, "text"),
                    }],
                    "agent_message" | "reasoning" => vec![],
                    _ if event == "item.started" => {
                        let label = item["changes"]
                            .as_array()
                            .and_then(|c| c.first())
                            .and_then(|c| str_at(c, "path"))
                            .unwrap_or_else(|| title(kind, item));
                        vec![AgentEvent::ToolStarted {
                            tool_call_id: id,
                            name: kind.into(),
                            title: label,
                            input: safe_value(item.clone()),
                        }]
                    }
                    _ if done => {
                        let status = if item["status"] == "failed"
                            || item["exit_code"].as_i64().is_some_and(|code| code != 0)
                        {
                            ToolStatus::Error
                        } else {
                            ToolStatus::Ok
                        };
                        let file_changes = item["changes"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(|change| {
                                let path = str_at(change, "path")?;
                                let kind = match change["kind"].as_str()? {
                                    "add" | "create" => AgentChangeKind::Create,
                                    "update" => AgentChangeKind::Update,
                                    "delete" => AgentChangeKind::Delete,
                                    _ => return None,
                                };
                                Some(AgentFileChange {
                                    path,
                                    kind,
                                    patch: str_at(change, "patch")
                                        .map(|text| process::filtered(&text)),
                                })
                            })
                            .collect();
                        vec![AgentEvent::ToolFinished {
                            tool_call_id: id,
                            status,
                            output: str_at(item, "aggregated_output")
                                .or_else(|| str_at(item, "output"))
                                .map(|text| process::filtered(&text)),
                            file_changes,
                            exit_code: item["exit_code"].as_i64(),
                        }]
                    }
                    _ => vec![],
                }
            }
            _ => diagnostic("Unknown Codex event"),
        }
    }
}
