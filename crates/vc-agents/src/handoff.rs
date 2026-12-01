use crate::process::scrub;
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::fmt::Write;
use vc_protocol::*;

const LIMIT: usize = 60 * 1024;
const COMMANDS: usize = 20;
const FAILURES: usize = 10;
/// Tool names that run a shell command, as the timeline counts them, plus ACP's `execute`.
const SHELL_TOOLS: [&str; 9] = [
    "bash",
    "shell",
    "terminal",
    "exec",
    "exec_command",
    "command_execution",
    "run_terminal_command",
    "run_command",
    "execute",
];

/// The tool runs a shell command.
pub fn is_shell_tool(name: &str) -> bool {
    SHELL_TOOLS.contains(&name.to_lowercase().as_str())
}

fn cap(text: &str, limit: usize) -> String {
    text[..text.floor_char_boundary(limit)].to_owned()
}

fn tail(text: &str, limit: usize) -> String {
    let mut start = text.len().saturating_sub(limit);
    while !text.is_char_boundary(start) {
        start += 1;
    }
    text[start..].to_owned()
}

fn command_text(input: &serde_json::Value, title: &str) -> String {
    let command = match &input["command"] {
        serde_json::Value::String(text) => text.clone(),
        serde_json::Value::Array(parts) => parts
            .iter()
            .filter_map(serde_json::Value::as_str)
            .collect::<Vec<_>>()
            .join(" "),
        _ => title.to_owned(),
    };
    cap(&command, 512)
}

/// The text the composer offers as a handed-off session's first prompt. It points at the
/// handoff the session received and is no objective of its own.
pub const CONTINUE_PROMPT: &str = "Continue from the handoff above.";

/// Builds the handoff package from a session's stored events. `inherited` is the package
/// the session itself received in a handoff, so a chained handoff keeps the user's fields;
/// `observed` carries what the host read from Git (repository and changes); `edits` is
/// what the user wrote in the handoff dialog. Only visible messages, tool calls, plans and
/// errors are read: hidden reasoning never is. Git text and commands are scrubbed of keys.
pub fn package(
    entries: &[AgentEventEntry],
    inherited: Option<&HandoffPackage>,
    mut observed: HandoffPackage,
    edits: Option<HandoffEdits>,
) -> HandoffPackage {
    let mut first_prompt = None;
    let mut last_prompt = None;
    let mut files = BTreeSet::new();
    let mut plan = Vec::new();
    let mut started = HashMap::new();
    let mut commands = VecDeque::new();
    let mut failures = VecDeque::new();
    for entry in entries {
        match &entry.event {
            AgentEvent::UserMessage { text, .. } if text.trim() != CONTINUE_PROMPT => {
                first_prompt.get_or_insert_with(|| text.clone());
                last_prompt = Some(text.clone());
            }
            AgentEvent::PlanUpdated { entries } => plan.clone_from(entries),
            AgentEvent::ToolStarted {
                tool_call_id,
                name,
                title,
                input,
            } if is_shell_tool(name) => {
                started.insert(tool_call_id.clone(), commands.len());
                commands.push_back(HandoffCommand {
                    command: scrub(&command_text(input, title)),
                    exit_code: None,
                    status: "unknown".into(),
                    output_tail: String::new(),
                });
            }
            AgentEvent::ToolFinished {
                tool_call_id,
                status,
                output,
                file_changes,
                exit_code,
            } => {
                for change in file_changes {
                    files.insert(change.path.clone());
                }
                if let Some(command) = started
                    .remove(tool_call_id)
                    .and_then(|index| commands.get_mut(index))
                {
                    command.exit_code = *exit_code;
                    command.status = match status {
                        ToolStatus::Ok => "ok",
                        ToolStatus::Error => "error",
                        ToolStatus::Denied => "denied",
                    }
                    .into();
                    command.output_tail = tail(output.as_deref().unwrap_or_default(), 1024);
                }
            }
            AgentEvent::Error { message, .. } => failures.push_back(cap(message, 2048)),
            _ => {}
        }
    }
    for command in &commands {
        if command.status == "error" || command.exit_code.is_some_and(|code| code != 0) {
            let exit = command
                .exit_code
                .map_or_else(String::new, |code| format!(" (exit {code})"));
            failures.push_back(format!("`{}` failed{exit}", command.command));
        }
    }
    let mut package = HandoffPackage {
        version: HANDOFF_VERSION,
        objective: last_prompt.as_deref().map(|text| cap(text, 8192)),
        requirements: first_prompt
            .filter(|first| Some(first) != last_prompt.as_ref())
            .map(|text| cap(&text, 8192)),
        completed_steps: plan
            .iter()
            .filter(|entry| entry.status == AgentPlanStatus::Completed)
            .map(|entry| cap(&entry.content, 1024))
            .collect(),
        remaining_work: plan
            .iter()
            .filter(|entry| entry.status != AgentPlanStatus::Completed)
            .map(|entry| cap(&entry.content, 1024))
            .collect(),
        tests: commands.into_iter().rev().take(COMMANDS).rev().collect(),
        known_failures: failures.into_iter().rev().take(FAILURES).rev().collect(),
        ..HandoffPackage::default()
    };
    let mut inherited_files = Vec::new();
    if let Some(from) = inherited {
        // The task stays the one the first session was given; a new prompt in this session
        // becomes the objective, and the original task its requirements.
        if package.objective.is_none() {
            package.objective.clone_from(&from.objective);
            package.requirements.clone_from(&from.requirements);
        } else if let Some(original) = from.requirements.as_ref().or(from.objective.as_ref()) {
            package.requirements = Some(original.clone());
        }
        package
            .acceptance_criteria
            .clone_from(&from.acceptance_criteria);
        package.decisions.clone_from(&from.decisions);
        package.next_actions.clone_from(&from.next_actions);
        if plan.is_empty() {
            package.completed_steps.clone_from(&from.completed_steps);
            package.remaining_work.clone_from(&from.remaining_work);
        }
        inherited_files.clone_from(&from.relevant_files);
    }
    let mut file_bytes = 0;
    package.relevant_files = files
        .into_iter()
        .chain(inherited_files)
        .chain(
            observed
                .relevant_files
                .drain(..)
                .filter(|path| !path.is_empty()),
        )
        .map(|path| scrub(&path))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .take_while(|path| {
            file_bytes += path.len() + 4;
            file_bytes <= 8192
        })
        .collect();
    package.repository = observed.repository;
    package.changes = observed.changes.map(|changes| HandoffChanges {
        stat: scrub(&changes.stat),
        patch: scrub(&changes.patch),
        truncated: changes.truncated,
    });
    if let Some(edits) = edits {
        let text = |value: Option<String>| {
            value
                .map(|text| cap(text.trim(), 8192))
                .filter(|text| !text.is_empty())
        };
        let list = |value: Vec<String>| {
            value
                .iter()
                .map(|item| cap(item.trim(), 2048))
                .filter(|item| !item.is_empty())
                .take(50)
                .collect::<Vec<_>>()
        };
        if let Some(objective) = edits.objective {
            package.objective = text(Some(objective));
        }
        if let Some(requirements) = edits.requirements {
            package.requirements = text(Some(requirements));
        }
        if let Some(items) = edits.acceptance_criteria {
            package.acceptance_criteria = list(items);
        }
        if let Some(items) = edits.decisions {
            package.decisions = list(items);
        }
        if let Some(items) = edits.next_actions {
            package.next_actions = list(items);
        }
    }
    package
}

/// The package as the prompt section the receiving agent reads. Empty fields are left out.
/// With a `limit`, only the patch and the command output tails shrink to fit it: the
/// user-written fields, known failures and the rest are never cut. The diff comes last.
pub fn render(p: &HandoffPackage, limit: Option<usize>) -> String {
    let Some(limit) = limit else {
        return render_cut(p, usize::MAX, usize::MAX);
    };
    let outputs = p
        .tests
        .iter()
        .map(|test| test.output_tail.trim_end().len())
        .filter(|len| *len > 0)
        .collect::<Vec<_>>();
    // 16 bytes per fenced block covers its fence lines.
    let spare = limit.saturating_sub(render_cut(p, 0, 0).len() + 16 * (outputs.len() + 1));
    let patch = p
        .changes
        .as_ref()
        .map_or(0, |changes| changes.patch.trim_end().len());
    // The outputs get up to half, or all the patch leaves; the patch gets the rest.
    let tails = outputs
        .iter()
        .sum::<usize>()
        .min(spare / 2)
        .max(spare.saturating_sub(patch));
    render_cut(
        p,
        patch.min(spare - tails),
        tails.checked_div(outputs.len()).unwrap_or(0),
    )
}

/// Renders with the patch cut to `patch_limit` bytes and each command output to its last
/// `tail_limit` bytes.
fn render_cut(p: &HandoffPackage, patch_limit: usize, tail_limit: usize) -> String {
    let mut out = format!("# Handoff package v{}\n", p.version);
    let mut text = |title: &str, value: &Option<String>| {
        if let Some(value) = value {
            let _ = write!(out, "\n## {title}\n{value}\n");
        }
    };
    text("Objective", &p.objective);
    text("Original requirements", &p.requirements);
    fn list(out: &mut String, title: &str, items: &[String]) {
        if items.is_empty() {
            return;
        }
        let _ = writeln!(out, "\n## {title}");
        for item in items {
            let _ = writeln!(out, "- {item}");
        }
    }
    list(&mut out, "Acceptance criteria", &p.acceptance_criteria);
    list(&mut out, "Next actions", &p.next_actions);
    list(&mut out, "Decisions", &p.decisions);
    list(&mut out, "Known failures", &p.known_failures);
    if let Some(repo) = &p.repository {
        let _ = writeln!(out, "\n## Working directory\n{}", repo.cwd);
        for (label, value) in [
            ("Worktree", &repo.worktree),
            ("Branch", &repo.branch),
            ("Head", &repo.head),
            ("Base", &repo.base_ref),
        ] {
            if let Some(value) = value {
                let _ = writeln!(out, "{label}: {value}");
            }
        }
    }
    list(&mut out, "Relevant files", &p.relevant_files);
    list(&mut out, "Completed steps", &p.completed_steps);
    list(&mut out, "Remaining work", &p.remaining_work);
    if !p.tests.is_empty() {
        out.push_str("\n## Commands and tests executed\n");
        for test in &p.tests {
            let exit = test.exit_code.map_or_else(
                || "exit code not reported".to_owned(),
                |c| format!("exit {c}"),
            );
            let _ = writeln!(out, "- `{}`: {} ({exit})", test.command, test.status);
            let output = tail(test.output_tail.trim_end(), tail_limit);
            if !output.trim().is_empty() {
                let _ = writeln!(out, "```\n{output}\n```");
            }
        }
    }
    if let Some(changes) = &p.changes
        && !(changes.stat.is_empty() && changes.patch.is_empty())
    {
        let _ = writeln!(out, "\n## Git diff\n{}", changes.stat);
        let full = changes.patch.trim_end();
        let patch = cap(full, patch_limit);
        if !patch.is_empty() {
            let _ = writeln!(out, "```diff\n{patch}\n```");
        }
        if changes.truncated || patch.len() < full.len() {
            out.push_str("The patch was cut to fit the handoff.\n");
        }
    }
    out
}

pub fn build(
    entries: Vec<AgentEventEntry>,
    source_id: &str,
    source_name: &str,
    package: HandoffPackage,
) -> HandoffPassport {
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
    let objective = cap(&objective.unwrap_or_default(), 8192);
    let last_error = last_error.map(|value| cap(&value, 2048));
    let mut file_bytes = 0;
    let files = files
        .into_iter()
        .take_while(|(path, _)| {
            file_bytes += path.len() + 32;
            file_bytes <= 8192
        })
        .map(|(path, kind)| HandoffFile { path, kind })
        .collect::<Vec<_>>();
    let mut header = render(&package, Some(LIMIT / 2));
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
        package,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn entry(event: AgentEvent) -> AgentEventEntry {
        AgentEventEntry {
            seq: 0,
            ts: String::new(),
            event,
        }
    }

    #[test]
    fn includes_visible_history_and_drops_oldest_to_fit() {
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
                exit_code: None,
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
        let package = package(&input, None, HandoffPackage::default(), None);
        let passport = build(input, "codex", "Codex", package);
        assert_eq!(passport.objective, "Objective text");
        assert_eq!(passport.dropped_messages, 2);
        assert!(passport.markdown.len() <= LIMIT);
        assert!(passport.markdown.contains("2 older messages dropped"));
        assert!(passport.markdown.contains("Recent message"));
        assert!(passport.markdown.contains("test.txt"));
        assert!(passport.markdown.contains("Too many requests"));
        assert!(!passport.markdown.contains("DO NOT TRANSFER"));
    }

    #[test]
    fn fields_are_present_exactly_when_their_source_is() {
        let empty = package(&[], None, HandoffPackage::default(), None);
        assert_eq!(
            empty,
            HandoffPackage {
                version: HANDOFF_VERSION,
                ..HandoffPackage::default()
            }
        );
        let markdown = render(&empty, None);
        assert_eq!(markdown, "# Handoff package v2\n");

        let input = vec![
            entry(AgentEvent::UserMessage {
                text: "Add a parser".into(),
                context: Vec::new(),
                proposed_by: None,
            }),
            entry(AgentEvent::PlanUpdated {
                entries: vec![
                    AgentPlanEntry {
                        content: "Write the parser".into(),
                        status: AgentPlanStatus::Completed,
                        priority: None,
                    },
                    AgentPlanEntry {
                        content: "Add tests".into(),
                        status: AgentPlanStatus::Pending,
                        priority: None,
                    },
                ],
            }),
            entry(AgentEvent::ToolStarted {
                tool_call_id: "t1".into(),
                name: "command_execution".into(),
                title: "cargo test".into(),
                input: serde_json::json!({"command": "cargo test"}),
            }),
            entry(AgentEvent::ToolFinished {
                tool_call_id: "t1".into(),
                status: ToolStatus::Error,
                output: Some("test parser ... FAILED".into()),
                file_changes: Vec::new(),
                exit_code: Some(101),
            }),
            entry(AgentEvent::UserMessage {
                text: "Fix the failing test".into(),
                context: Vec::new(),
                proposed_by: None,
            }),
        ];
        let observed = HandoffPackage {
            repository: Some(HandoffRepository {
                cwd: "/repo".into(),
                branch: Some("main".into()),
                ..HandoffRepository::default()
            }),
            ..HandoffPackage::default()
        };
        let edits = HandoffEdits {
            objective: None,
            requirements: None,
            acceptance_criteria: Some(vec!["cargo test passes".into(), " ".into()]),
            decisions: Some(vec!["Keep the parser in one module".into()]),
            next_actions: Some(vec!["Run cargo test".into()]),
        };
        let p = package(&input, None, observed, Some(edits));
        assert_eq!(p.objective.as_deref(), Some("Fix the failing test"));
        assert_eq!(p.requirements.as_deref(), Some("Add a parser"));
        assert_eq!(p.completed_steps, ["Write the parser"]);
        assert_eq!(p.remaining_work, ["Add tests"]);
        assert_eq!(p.tests.len(), 1);
        assert_eq!(p.tests[0].command, "cargo test");
        assert_eq!(p.tests[0].exit_code, Some(101));
        assert_eq!(p.known_failures, ["`cargo test` failed (exit 101)"]);
        assert_eq!(p.acceptance_criteria, ["cargo test passes"]);
        assert_eq!(p.decisions, ["Keep the parser in one module"]);
        assert_eq!(p.next_actions, ["Run cargo test"]);
        assert!(p.changes.is_none());
        let markdown = render(&p, None);
        for section in [
            "## Objective\nFix the failing test",
            "## Original requirements\nAdd a parser",
            "## Working directory\n/repo\nBranch: main",
            "## Remaining work\n- Add tests",
            "- `cargo test`: error (exit 101)",
            "## Decisions",
            "## Next actions\n- Run cargo test",
        ] {
            assert!(
                markdown.contains(section),
                "{section} missing from {markdown}"
            );
        }
        assert!(!markdown.contains("## Git diff"));
        assert!(!markdown.contains("## Relevant files"));
    }

    fn fences_closed(markdown: &str) -> bool {
        markdown.lines().filter(|l| l.starts_with("```")).count() % 2 == 0
    }

    #[test]
    fn the_limit_cuts_only_the_patch_and_output_tails() {
        let line = "+".repeat(99) + "\n";
        let p = HandoffPackage {
            version: HANDOFF_VERSION,
            objective: Some("Finish the parser".into()),
            known_failures: vec!["Review Major — src/a.rs:1 — REVIEW FINDING".into()],
            decisions: vec!["USER DECISION".into()],
            next_actions: vec!["USER NEXT ACTION".into()],
            changes: Some(HandoffChanges {
                stat: "M src/a.rs".into(),
                patch: line.repeat(380),
                truncated: false,
            }),
            tests: (0..COMMANDS)
                .map(|i| HandoffCommand {
                    command: format!("cargo test {i}"),
                    exit_code: Some(1),
                    status: "error".into(),
                    output_tail: format!("{}VALIDATION OUTPUT {i}", "x".repeat(1000)),
                })
                .collect(),
            ..HandoffPackage::default()
        };
        // Standalone: the header fits its share of the 60 KiB handoff.
        let cut = render(&p, Some(LIMIT / 2));
        assert!(cut.len() <= LIMIT / 2, "{}", cut.len());
        assert!(fences_closed(&cut));
        for part in [
            "## Next actions\n- USER NEXT ACTION",
            "## Decisions\n- USER DECISION",
            "REVIEW FINDING",
            "VALIDATION OUTPUT 19",
            "- `cargo test 0`: error (exit 1)",
            "The patch was cut to fit the handoff.",
        ] {
            assert!(cut.contains(part), "{part} missing");
        }
        // Missions are not capped: the whole 38 KiB patch and every output are there.
        let full = render(&p, None);
        assert!(full.contains(&line.repeat(380).trim_end().to_owned()));
        assert!(full.contains(&p.tests[0].output_tail));
        assert!(fences_closed(&full));
        assert!(!full.contains("cut to fit"));
        // A header too small for any patch still keeps every written field.
        let tiny = render(&p, Some(10));
        assert!(tiny.contains("USER NEXT ACTION") && tiny.contains("REVIEW FINDING"));
        assert!(!tiny.contains("```diff") && fences_closed(&tiny));
    }

    #[test]
    fn a_chained_handoff_keeps_what_the_first_one_carried() {
        let first = HandoffPackage {
            version: HANDOFF_VERSION,
            objective: Some("Fix the failing test".into()),
            requirements: Some("Add a parser".into()),
            acceptance_criteria: vec!["cargo test passes".into()],
            relevant_files: vec!["src/parser.rs".into()],
            remaining_work: vec!["Add tests".into()],
            decisions: vec!["Keep one module".into()],
            next_actions: vec!["Run cargo test".into()],
            ..HandoffPackage::default()
        };
        let prompt = |text: &str| {
            entry(AgentEvent::UserMessage {
                text: text.into(),
                context: Vec::new(),
                proposed_by: None,
            })
        };
        let p = package(
            &[prompt(CONTINUE_PROMPT)],
            Some(&first),
            HandoffPackage::default(),
            None,
        );
        assert_eq!(p, first);
        // A new instruction in the second session becomes the objective; the original task
        // stays the requirements.
        let p = package(
            &[prompt(CONTINUE_PROMPT), prompt("Also document it")],
            Some(&first),
            HandoffPackage::default(),
            None,
        );
        assert_eq!(p.objective.as_deref(), Some("Also document it"));
        assert_eq!(p.requirements.as_deref(), Some("Add a parser"));
        assert_eq!(p.next_actions, first.next_actions);
    }
}
