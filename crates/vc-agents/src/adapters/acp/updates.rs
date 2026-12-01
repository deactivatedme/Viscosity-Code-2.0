use super::super::{safe_value, str_at};
use crate::{EventSink, process};
use serde::Deserialize;
use serde_json::Value;
use std::collections::HashMap;
use vc_protocol::{AgentChangeKind, AgentEvent, AgentFileChange, AgentPlanEntry, ToolStatus};

#[derive(Deserialize)]
#[serde(
    tag = "sessionUpdate",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum Update {
    AgentMessageChunk {
        content: Content,
    },
    AgentThoughtChunk {
        content: Content,
    },
    ToolCall {
        tool_call_id: String,
        #[serde(flatten)]
        tool: Tool,
    },
    #[serde(rename = "tool_call_update")]
    ToolChanged {
        tool_call_id: String,
        #[serde(flatten)]
        tool: Tool,
    },
    Plan {
        entries: Vec<AgentPlanEntry>,
    },
    #[serde(other)]
    Other,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Content {
    Text {
        text: String,
    },
    #[serde(other)]
    Other,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Tool {
    pub title: Option<String>,
    pub name: Option<String>,
    pub kind: Option<String>,
    pub raw_input: Option<Value>,
    raw_output: Option<Value>,
    status: Option<String>,
    content: Option<Vec<ToolContent>>,
}

#[derive(Deserialize)]
#[serde(
    tag = "type",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
enum ToolContent {
    Content {
        content: Content,
    },
    Diff {
        path: String,
        old_text: Option<String>,
        new_text: Option<String>,
    },
    #[serde(other)]
    Other,
}

impl Tool {
    fn merge(&mut self, update: Self) {
        self.content = update.content.or(self.content.take());
        self.raw_output = update.raw_output.or(self.raw_output.take());
    }

    fn finish(&mut self, tool_call_id: String, status: ToolStatus) -> AgentEvent {
        let mut output = Vec::new();
        let mut file_changes = Vec::new();
        for content in self.content.take().into_iter().flatten() {
            match content {
                ToolContent::Content {
                    content: Content::Text { text },
                } => output.push(text),
                ToolContent::Diff {
                    path,
                    old_text,
                    new_text,
                } => {
                    let kind = match (&old_text, &new_text) {
                        (None, _) => AgentChangeKind::Create,
                        (_, None) => AgentChangeKind::Delete,
                        _ => AgentChangeKind::Update,
                    };
                    file_changes.push(AgentFileChange {
                        path: process::scrub(&path),
                        patch: Some(process::filtered(&unified_diff(
                            &path,
                            old_text.as_deref(),
                            new_text.as_deref(),
                        ))),
                        kind,
                    });
                }
                _ => {}
            }
        }
        let raw = self.raw_output.as_ref().and_then(|value| {
            value
                .as_str()
                .map(str::to_owned)
                .or_else(|| str_at(value, "output"))
        });
        AgentEvent::ToolFinished {
            tool_call_id,
            status,
            output: if output.is_empty() {
                raw
            } else {
                Some(output.join("\n"))
            }
            .map(|text| process::filtered(&text)),
            file_changes,
            exit_code: None,
        }
    }
}

fn unified_diff(path: &str, old: Option<&str>, new: Option<&str>) -> String {
    let old_name = old.map_or_else(|| "/dev/null".into(), |_| format!("a/{path}"));
    let new_name = new.map_or_else(|| "/dev/null".into(), |_| format!("b/{path}"));
    let range = |text: Option<&str>| {
        let length = text.map_or(0, |text| text.lines().count());
        format!("{},{length}", usize::from(length > 0))
    };
    let mut diff = format!(
        "--- {old_name}\n+++ {new_name}\n@@ -{} +{} @@\n",
        range(old),
        range(new)
    );
    for (prefix, text) in [('-', old), ('+', new)] {
        if let Some(text) = text {
            for line in text.lines() {
                diff.push(prefix);
                diff.push_str(line);
                diff.push('\n');
            }
            if !text.is_empty() && !text.ends_with('\n') {
                diff.push_str("\\ No newline at end of file\n");
            }
        }
    }
    diff
}

#[derive(Default)]
pub struct Updates {
    message: Option<(String, String)>,
    thought_id: Option<String>,
    tools: HashMap<String, Tool>,
}

impl Updates {
    pub fn flush(&mut self, sink: &EventSink) {
        if let Some((message_id, text)) = self.message.take() {
            sink.event(AgentEvent::AssistantMessage { message_id, text });
        }
        self.thought_id = None;
    }

    pub fn handle(&mut self, update: Value, sink: &EventSink) {
        let result = match serde_json::from_value::<Update>(update) {
            Ok(Update::AgentMessageChunk {
                content: Content::Text { text },
            }) => {
                let (id, accumulated) = self
                    .message
                    .get_or_insert_with(|| (uuid::Uuid::new_v4().to_string(), String::new()));
                let text = process::scrub(&text);
                accumulated.push_str(&text);
                AgentEvent::AssistantDelta {
                    message_id: id.clone(),
                    text,
                }
            }
            Ok(Update::AgentThoughtChunk {
                content: Content::Text { text },
            }) => AgentEvent::Thinking {
                message_id: self
                    .thought_id
                    .get_or_insert_with(|| uuid::Uuid::new_v4().to_string())
                    .clone(),
                text: Some(process::scrub(&text)),
            },
            Ok(Update::ToolCall {
                tool_call_id,
                mut tool,
            }) => {
                self.flush(sink);
                let name = tool
                    .name
                    .take()
                    .or_else(|| tool.kind.take())
                    .unwrap_or_else(|| "Tool".into());
                let title = tool.title.take().unwrap_or_else(|| name.clone());
                sink.event(AgentEvent::ToolStarted {
                    tool_call_id: tool_call_id.clone(),
                    name: process::filtered(&name),
                    title: process::filtered(&title),
                    input: safe_value(tool.raw_input.take().unwrap_or(Value::Null)),
                });
                if let Some(status) = terminal_status(tool.status.as_deref()) {
                    sink.event(tool.finish(tool_call_id, status));
                } else {
                    self.tools.insert(tool_call_id, tool);
                }
                return;
            }
            Ok(Update::ToolChanged { tool_call_id, tool }) => {
                let status = terminal_status(tool.status.as_deref());
                let saved = self.tools.entry(tool_call_id.clone()).or_default();
                saved.merge(tool);
                if let Some(status) = status {
                    let event = saved.finish(tool_call_id.clone(), status);
                    self.tools.remove(&tool_call_id);
                    event
                } else {
                    return;
                }
            }
            Ok(Update::Plan { mut entries }) => {
                for entry in &mut entries {
                    entry.content = process::filtered(&entry.content);
                }
                AgentEvent::PlanUpdated { entries }
            }
            // Kinds outside this client's ACP version (usage, commands, compaction and
            // whatever comes next) are not part of the conversation and are not stored.
            _ => return,
        };
        sink.event(result);
    }
}

fn terminal_status(status: Option<&str>) -> Option<ToolStatus> {
    match status {
        Some("completed") => Some(ToolStatus::Ok),
        Some("failed") => Some(ToolStatus::Error),
        _ => None,
    }
}
