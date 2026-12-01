use super::{capabilities, diagnostic, mode, safe_value, str_at, title};
use crate::{AgentAdapter, EventSink, TurnHandle, TurnRequest, process};
use async_trait::async_trait;
use serde_json::{Value, json};
use std::path::PathBuf;
use vc_protocol::*;

pub struct ClaudeCode {
    pub executable_override: Option<PathBuf>,
}
#[derive(Default)]
pub struct ClaudeParser {
    message_id: Option<String>,
    /// The latest `rate_limit_event` of this turn said `rejected`.
    rejected: bool,
}

pub(crate) fn auth(text: &str, _: bool) -> AgentAuth {
    let Ok(result) = serde_json::from_str::<Value>(text) else {
        return process::unknown_auth();
    };
    let clean = |key: &str| {
        result[key]
            .as_str()
            .filter(|s| {
                s.len() <= 40
                    && s.chars()
                        .all(|c| c.is_ascii_alphanumeric() || ".-_".contains(c))
            })
            .map(str::to_owned)
    };
    AgentAuth {
        state: match result["loggedIn"].as_bool() {
            Some(true) => AuthState::Authenticated,
            Some(false) => AuthState::Unauthenticated,
            _ => AuthState::Unknown,
        },
        method: clean("authMethod"),
        plan: clean("subscriptionType"),
    }
}

/// Claude Code's own configuration and sign-in variables (`ANTHROPIC_API_KEY`,
/// `ANTHROPIC_BASE_URL`, `CLAUDE_CONFIG_DIR`, `CLAUDE_CODE_*`, ...).
pub const ENVIRONMENT: &[&str] = &["ANTHROPIC_", "CLAUDE_"];

#[async_trait]
impl AgentAdapter for ClaudeCode {
    fn environment(&self) -> &'static [&'static str] {
        ENVIRONMENT
    }
    fn descriptor(&self) -> AdapterDescriptor {
        AdapterDescriptor {
            note: None,
            npm_package: None,
            id: "claude-code".into(),
            name: "Claude Code (CLI)".into(),
            kind: "native-cli".into(),
            permission_modes: vec![
                mode(
                    "manual",
                    "Ask",
                    "Ask before tools that require approval.",
                    false,
                ),
                mode(
                    "acceptEdits",
                    "Accept Edits",
                    "Allow workspace file edits without prompting.",
                    false,
                ),
                mode("plan", "Plan", "Plan changes without applying them.", false),
                mode(
                    "bypassPermissions",
                    "Bypass",
                    "Skip Claude Code tool permission checks for this session.",
                    true,
                ),
            ],
            default_mode: "manual".into(),
            capabilities: capabilities(true, true),
            model_suggestions: vec!["haiku".into(), "sonnet".into(), "opus".into()],
        }
    }

    async fn probe(&self) -> AdapterStatus {
        process::probe(
            process::executable("claude", self.executable_override.as_deref()),
            "Claude Code",
            &["auth", "status"],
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
            "claude",
            req.executable_override
                .as_deref()
                .or(self.executable_override.as_deref()),
        )
        .ok_or_else(|| RpcError::not_found("Claude Code executable was not found"))?;
        let args = arguments(&req)?;
        process::start(req, path, args, ENVIRONMENT, sink, ClaudeParser::default())
    }
}

pub fn arguments(req: &TurnRequest) -> Result<Vec<String>, RpcError> {
    let mut args = [
        "-p",
        "--output-format",
        "stream-json",
        "--verbose",
        "--include-partial-messages",
        "--permission-mode",
    ]
    .map(str::to_owned)
    .to_vec();
    args.push(req.permission_mode.clone());
    if req.first_turn {
        args.extend(["--session-id".into(), uuid::Uuid::new_v4().to_string()]);
    } else if let Some(id) = &req.vendor_session_id {
        args.extend(["--resume".into(), id.clone()]);
    } else {
        return Err(RpcError::unavailable(
            "Claude Code did not report a session ID to resume",
        ));
    }
    if let Some(model) = &req.model {
        args.extend(["--model".into(), model.clone()]);
    }
    if let Some(instructions) = &req.instructions {
        args.extend(["--append-system-prompt".into(), instructions.clone()]);
    }
    if let Some(endpoint) = &req.permission_endpoint {
        let executable = std::env::current_exe()?;
        let config = json!({"mcpServers":{"viscosity":{
            "command":executable,"args":["--permission-mcp"],"env":{"VISCOSITY_PERMISSION_ADDR":endpoint.addr,"VISCOSITY_PERMISSION_TOKEN":endpoint.token.expose()}
        }}});
        args.extend([
            "--strict-mcp-config".into(),
            "--permission-prompt-tool".into(),
            "mcp__viscosity__approve".into(),
            "--mcp-config".into(),
            config.to_string(),
        ]);
    }
    Ok(args)
}

fn tool_changes(data: &Value) -> Vec<AgentFileChange> {
    let Some(path) = str_at(data, "filePath") else {
        return vec![];
    };
    let kind = match data["type"].as_str() {
        Some("create") => AgentChangeKind::Create,
        Some("delete") => AgentChangeKind::Delete,
        Some("update" | "edit" | "replace") => AgentChangeKind::Update,
        _ if data.get("structuredPatch").is_some() => AgentChangeKind::Update,
        _ => return vec![],
    };
    let patch = data["structuredPatch"]
        .as_array()
        .filter(|hunks| !hunks.is_empty())
        .map(|hunks| {
            let mut patch = format!("--- {path}\n+++ {path}\n");
            for hunk in hunks {
                use std::fmt::Write;
                let _ = writeln!(
                    patch,
                    "@@ -{},{} +{},{} @@",
                    hunk["oldStart"], hunk["oldLines"], hunk["newStart"], hunk["newLines"]
                );
                for line in hunk["lines"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                {
                    patch.push_str(line);
                    patch.push('\n');
                }
            }
            process::filtered(&patch)
        });
    vec![AgentFileChange { path, kind, patch }]
}

fn tool_output(value: &Value) -> Option<String> {
    value
        .as_str()
        .map(process::filtered)
        .or_else(|| (!value.is_null()).then(|| process::filtered(&value.to_string())))
}

impl process::Parser for ClaudeParser {
    fn parse(&mut self, line: &str) -> Vec<AgentEvent> {
        let Ok(row) = serde_json::from_str::<Value>(line) else {
            return diagnostic("Malformed Claude Code JSON line");
        };
        match (row["type"].as_str(), row["subtype"].as_str()) {
            (Some("system"), Some("init")) => {
                self.message_id = None;
                match str_at(&row, "session_id") {
                    Some(id) => vec![AgentEvent::SessionStarted {
                        vendor_session_id: id,
                        model: str_at(&row, "model"),
                        permission_mode: str_at(&row, "permissionMode"),
                    }],
                    None => diagnostic("Claude Code init did not include a session ID"),
                }
            }
            (Some("stream_event"), _) => {
                let event = &row["event"];
                match event["type"].as_str() {
                    Some("message_start") => {
                        self.message_id = str_at(&event["message"], "id");
                        vec![]
                    }
                    Some("content_block_delta") if event["delta"]["type"] == "text_delta" => {
                        match (self.message_id.clone(), str_at(&event["delta"], "text")) {
                            (Some(message_id), Some(text)) => {
                                vec![AgentEvent::AssistantDelta { message_id, text }]
                            }
                            _ => diagnostic("Claude Code emitted a text delta without a message"),
                        }
                    }
                    Some(
                        "content_block_start"
                        | "content_block_stop"
                        | "message_delta"
                        | "message_stop",
                    ) => vec![],
                    _ => diagnostic("Unmapped Claude Code stream event"),
                }
            }
            (Some("assistant"), _) => {
                let message = &row["message"];
                let Some(id) = str_at(message, "id") else {
                    return diagnostic("Claude Code assistant message has no ID");
                };
                let mut events = vec![];
                let mut final_text = String::new();
                for block in message["content"].as_array().into_iter().flatten() {
                    match block["type"].as_str() {
                        Some("text") => {
                            final_text.push_str(block["text"].as_str().unwrap_or_default())
                        }
                        Some("thinking" | "redacted_thinking") => {
                            events.push(AgentEvent::Thinking {
                                message_id: id.clone(),
                                text: str_at(block, "thinking"),
                            })
                        }
                        Some("tool_use") => {
                            if let (Some(tool_call_id), Some(name)) =
                                (str_at(block, "id"), str_at(block, "name"))
                            {
                                events.push(AgentEvent::ToolStarted {
                                    tool_call_id,
                                    title: title(&name, &block["input"]),
                                    name,
                                    input: safe_value(block["input"].clone()),
                                });
                            }
                        }
                        _ => events.push(AgentEvent::Diagnostic {
                            message: "Unknown Claude Code assistant content block".into(),
                        }),
                    }
                }
                if !final_text.is_empty() {
                    events.push(AgentEvent::AssistantMessage {
                        message_id: id,
                        text: process::scrub(&final_text),
                    });
                }
                events
            }
            (Some("user"), _) => {
                let mut events = vec![];
                for tool in row["message"]["content"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|b| b["type"] == "tool_result")
                {
                    let Some(id) = str_at(tool, "tool_use_id") else {
                        continue;
                    };
                    let output = tool_output(&tool["content"]);
                    let deny = row["tool_result_meta"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .find(|m| m["id"] == id)
                        .and_then(|m| m["permission_decision"]["decision"].as_str())
                        .is_some_and(|v| matches!(v, "reject" | "deny" | "denied"))
                        || (tool["is_error"] == true
                            && output
                                .as_ref()
                                .is_some_and(|s| s.to_lowercase().contains("permission denied")));
                    let status = if deny {
                        ToolStatus::Denied
                    } else if tool["is_error"] == true {
                        ToolStatus::Error
                    } else {
                        ToolStatus::Ok
                    };
                    events.push(AgentEvent::ToolFinished {
                        tool_call_id: id,
                        status,
                        output,
                        file_changes: if status == ToolStatus::Ok {
                            tool_changes(&row["tool_use_result"])
                        } else {
                            vec![]
                        },
                        exit_code: None,
                    });
                }
                if events.is_empty() {
                    diagnostic("Unmapped Claude Code user message")
                } else {
                    events
                }
            }
            (Some("rate_limit_event"), _) => {
                let info = &row["rate_limit_info"];
                self.rejected = info["status"] == "rejected";
                let window = str_at(info, "rateLimitType");
                let details = window
                    .as_ref()
                    .and_then(|key| info["unifiedWindows"].get(key));
                vec![AgentEvent::RateLimit {
                    provenance: Provenance::Reported,
                    status: str_at(info, "status").unwrap_or_else(|| "Unavailable".into()),
                    window: window.clone(),
                    resets_at: info["resetsAt"]
                        .as_f64()
                        .or_else(|| details.and_then(|v| v["resetsAt"].as_f64())),
                    utilization: info["utilization"]
                        .as_f64()
                        .or_else(|| details.and_then(|v| v["utilization"].as_f64())),
                }]
            }
            (Some("result"), _) => {
                let usage = &row["usage"];
                let event = AgentEvent::Usage {
                    provenance: Provenance::Reported,
                    // The CLI computes `total_cost_usd` from its own price list: an estimate,
                    // and for a subscription sign-in not a charge.
                    cost_provenance: row["total_cost_usd"]
                        .as_f64()
                        .map(|_| Provenance::Estimated),
                    account_attribution: None,
                    input_tokens_include_cache: None,
                    input_tokens: usage["input_tokens"].as_u64(),
                    output_tokens: usage["output_tokens"].as_u64(),
                    cache_read_tokens: usage["cache_read_input_tokens"].as_u64(),
                    cache_write_tokens: usage["cache_creation_input_tokens"].as_u64(),
                    cost_usd: row["total_cost_usd"].as_f64(),
                    context_window: row["modelUsage"]
                        .as_object()
                        .and_then(|v| v.values().filter_map(|v| v["contextWindow"].as_u64()).max()),
                    share: None,
                };
                let err = row["is_error"] == true;
                let rejected = std::mem::take(&mut self.rejected);
                let mut events = vec![event];
                if err {
                    let message = str_at(&row, "result")
                        .or_else(|| {
                            row["errors"].as_array().map(|errors| {
                                errors
                                    .iter()
                                    .filter_map(Value::as_str)
                                    .collect::<Vec<_>>()
                                    .join("\n")
                            })
                        })
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| "Claude Code reported a failed turn".into());
                    let code = if row["api_error_status"] == 401 || row["api_error_status"] == 403 {
                        AgentErrorCode::Auth
                    } else if row["api_error_status"] == 429 || rejected {
                        AgentErrorCode::RateLimit
                    } else {
                        AgentErrorCode::VendorError
                    };
                    events.push(AgentEvent::Error {
                        code,
                        message: process::filtered(&message),
                        recoverable: true,
                    });
                }
                events.push(AgentEvent::TurnCompleted {
                    stop_reason: str_at(&row, "stop_reason"),
                    duration_ms: row["duration_ms"].as_u64(),
                    is_error: err,
                });
                events
            }
            _ => diagnostic("Unknown Claude Code event"),
        }
    }
}
