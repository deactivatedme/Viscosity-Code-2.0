pub mod claude_code;
pub mod codex;
pub mod http_api;
use crate::process::{cap, scrub};
use serde_json::Value;
use vc_protocol::{AdapterCapabilities, AgentEvent, PermissionMode, PersonaInjection};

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

fn capabilities(streaming: bool, permission_prompts: bool) -> AdapterCapabilities {
    AdapterCapabilities {
        streaming,
        resume: true,
        permission_prompts,
        model_selection: true,
        persona_injection: PersonaInjection::SystemAppend,
    }
}

pub mod acp;
