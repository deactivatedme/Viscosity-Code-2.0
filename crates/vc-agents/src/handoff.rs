use std::collections::{BTreeMap, VecDeque};
use std::fmt::Write;
use vc_protocol::*;

const LIMIT: usize = 60 * 1024;

pub fn build(entries: Vec<AgentEventEntry>, source_id: &str, source_name: &str) -> HandoffPassport {
    let mut messages = VecDeque::new();
    let mut objective = None;
    let mut files = BTreeMap::new();
    let mut last_error = None;
    for entry in entries {
        match entry.event {
            AgentEvent::UserMessage { text, .. } => {
                objective.get_or_insert_with(|| text.clone());
                messages.push_back(HandoffMessage {
                    role: "user".into(),
                    text,
                });
            }
            AgentEvent::AssistantMessage { text, .. } => messages.push_back(HandoffMessage {
                role: "assistant".into(),
                text,
            }),
            AgentEvent::ToolFinished { file_changes, .. } => {
                for change in file_changes {
                    files.insert(change.path, change.kind);
                }
            }
            AgentEvent::Error { message, .. } => last_error = Some(message),
            _ => {}
        }
    }
    let cap = |text: String, limit: usize| text[..text.floor_char_boundary(limit)].to_owned();
    let objective = cap(objective.unwrap_or_default(), 8192);
    let last_error = last_error.map(|value| cap(value, 2048));
    let mut file_bytes = 0;
    let files = files
        .into_iter()
        .take_while(|(path, _)| {
            file_bytes += path.len() + 32;
            file_bytes <= 8192
        })
        .map(|(path, kind)| HandoffFile { path, kind })
        .collect::<Vec<_>>();
    let mut header = format!("# Context Passport — agent handoff\n\n## Objective\n{objective}\n");
    if !files.is_empty() {
        header.push_str("\n## Changed files\n");
        for file in &files {
            let _ = writeln!(header, "- {:?}: {}", file.kind, file.path);
        }
    }
    if let Some(error) = &last_error {
        let _ = writeln!(header, "\n## Last error\n{error}");
    }
    header.push_str("\n## Visible conversation\n");
    let len = |message: &HandoffMessage| message.text.len() + message.role.len() + 7;
    let mut bytes = messages.iter().map(len).sum::<usize>();
    let mut dropped = 0;
    let budget = LIMIT.saturating_sub(header.len() + 96);
    while bytes > budget {
        if let Some(message) = messages.pop_front() {
            bytes -= len(&message);
            dropped += 1;
        } else {
            break;
        }
    }
    if dropped > 0 {
        let _ = writeln!(
            header,
            "{dropped} older messages dropped to fit the 60 KiB handoff limit."
        );
    }
    let messages = messages.into_iter().collect::<Vec<_>>();
    for message in &messages {
        let _ = writeln!(header, "\n### {}\n{}", message.role, message.text);
    }
    HandoffPassport {
        objective,
        messages,
        dropped_messages: dropped,
        files,
        last_error,
        markdown: header,
        source_adapter_id: source_id.into(),
        source_adapter_name: source_name.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn includes_visible_history_and_drops_oldest_to_fit() {
        let entry = |event| AgentEventEntry {
            seq: 0,
            ts: String::new(),
            event,
        };
        let input = vec![
            entry(AgentEvent::UserMessage {
                text: "Objective text".into(),
                context: Vec::new(),
                proposed_by: None,
            }),
            entry(AgentEvent::AssistantMessage {
                message_id: "old".into(),
                text: "€".repeat(22_000),
            }),
            entry(AgentEvent::Thinking {
                message_id: "hidden".into(),
                text: Some("DO NOT TRANSFER".into()),
            }),
            entry(AgentEvent::ToolFinished {
                tool_call_id: "1".into(),
                status: ToolStatus::Ok,
                output: None,
                file_changes: vec![AgentFileChange {
                    path: "test.txt".into(),
                    kind: AgentChangeKind::Update,
                    patch: None,
                }],
            }),
            entry(AgentEvent::AssistantMessage {
                message_id: "last".into(),
                text: "Recent message".into(),
            }),
            entry(AgentEvent::Error {
                code: AgentErrorCode::RateLimit,
                message: "Too many requests".into(),
                recoverable: true,
            }),
        ];
        let passport = build(input, "codex", "Codex");
        assert_eq!(passport.objective, "Objective text");
        assert_eq!(passport.dropped_messages, 2);
        assert!(passport.markdown.len() <= LIMIT);
        assert!(passport.markdown.contains("2 older messages dropped"));
        assert!(passport.markdown.contains("Recent message"));
        assert!(passport.markdown.contains("test.txt"));
        assert!(passport.markdown.contains("Too many requests"));
        assert!(!passport.markdown.contains("DO NOT TRANSFER"));
    }
}
