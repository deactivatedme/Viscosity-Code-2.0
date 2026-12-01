pub mod claude_code;
pub mod codex;
pub mod codex_app_server;
pub mod http_api;
use crate::process::{cap, scrub};
use serde_json::Value;
use vc_protocol::{
    AdapterCapabilities, AgentEvent, CapabilityManifest,
    CapabilitySupport::{self, Supported, Unsupported},
    PermissionMode, PersonaInjection,
};

pub fn str_at(value: &Value, key: &str) -> Option<String> {
    value
        .get(key)?
        .as_str()
        .filter(|value| !value.is_empty())
        .map(scrub)
}

pub fn diagnostic(message: &str) -> Vec<AgentEvent> {
    vec![AgentEvent::Diagnostic {
        message: message.into(),
    }]
}

pub fn safe_value(mut value: Value) -> Value {
    match &mut value {
        Value::String(text) => *text = crate::process::filtered(text),
        Value::Array(items) => items
            .iter_mut()
            .for_each(|item| *item = safe_value(item.take())),
        Value::Object(entries) => {
            for (key, item) in entries {
                let key = key.to_lowercase();
                *item = if matches!(
                    key.as_str(),
                    "token"
                        | "api_key"
                        | "apikey"
                        | "access_token"
                        | "refresh_token"
                        | "authorization"
                ) {
                    Value::String("[redacted]".into())
                } else {
                    safe_value(item.take())
                };
            }
        }
        _ => {}
    }
    value
}

pub fn title(name: &str, input: &Value) -> String {
    let text = ["command", "file_path", "filePath", "path", "notebook_path"]
        .iter()
        .find_map(|key| str_at(input, key))
        .unwrap_or_else(|| name.into());
    cap(&text.replace(['\r', '\n'], " "), 500)
}

fn mode(id: &str, label: &str, description: &str, dangerous: bool) -> PermissionMode {
    PermissionMode {
        id: id.into(),
        label: label.into(),
        description: description.into(),
        dangerous,
    }
}

pub(crate) fn support(on: bool) -> CapabilitySupport {
    if on { Supported } else { Unsupported }
}

/// What an integration delivers when it runs a coding agent's own process in the working
/// directory and keeps its events. Each adapter overrides what differs.
fn process_manifest() -> CapabilityManifest {
    CapabilityManifest {
        authentication: Supported,
        // The model names a native CLI offers are suggestions, not a list it reported.
        model_discovery: Unsupported,
        session_creation: Supported,
        session_resumption: Supported,
        streaming_responses: Supported,
        tool_execution_events: Supported,
        filesystem_operations: Supported,
        terminal_commands: Supported,
        approval_requests: Supported,
        cancellation: Supported,
        conversation_history: Supported,
        usage_reporting: Supported,
        remote_execution: Supported,
        // Vendor subagents are not driven or told apart, and no MCP server is handed over.
        subagents: Unsupported,
        mcp_support: Unsupported,
    }
}

fn capabilities(streaming: bool, permission_prompts: bool) -> AdapterCapabilities {
    AdapterCapabilities {
        streaming,
        resume: true,
        permission_prompts,
        model_selection: true,
        persona_injection: PersonaInjection::SystemAppend,
        manifest: CapabilityManifest {
            streaming_responses: support(streaming),
            approval_requests: support(permission_prompts),
            ..process_manifest()
        },
    }
}

pub mod acp;
