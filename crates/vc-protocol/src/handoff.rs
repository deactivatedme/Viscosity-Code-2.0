use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// The current handoff package version.
pub const HANDOFF_VERSION: u32 = 2;

/// The handoff package (version 2): one structure for standalone handoffs and mission
/// passports. Every field comes from a source: observed by the host (Git, recorded events,
/// validation runs) or written visibly by the user or an agent. A field with no source is
/// empty and is left out of the rendered prompt. Version 1 mission passports still read:
/// their remaining fields are ignored.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct HandoffPackage {
    pub version: u32,
    /// What the work is for now: the latest prompt, the mission goal, or the user's text.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub objective: Option<String>,
    /// The original task: the first prompt, or the mission task's title and description.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub requirements: Option<String>,
    pub acceptance_criteria: Vec<String>,
    pub relevant_files: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub repository: Option<HandoffRepository>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub changes: Option<HandoffChanges>,
    pub completed_steps: Vec<String>,
    pub remaining_work: Vec<String>,
    pub tests: Vec<HandoffCommand>,
    pub known_failures: Vec<String>,
    pub decisions: Vec<String>,
    pub next_actions: Vec<String>,
}

/// The working directory and its Git checkout, as observed when the package was built.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct HandoffRepository {
    pub cwd: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub branch: Option<String>,
    /// Set when the directory is in a linked worktree: its root.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub worktree: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub head: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub base_ref: Option<String>,
}

/// The Git diff: one `status path` line per file and the patch, capped.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct HandoffChanges {
    pub stat: String,
    pub patch: String,
    /// The patch was cut to fit the package.
    pub truncated: bool,
}

/// A command the session or a validation run executed.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct HandoffCommand {
    pub command: String,
    /// Absent when the agent did not report one.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub exit_code: Option<i64>,
    /// `ok`, `error`, or `unknown` when no result was recorded.
    pub status: String,
    pub output_tail: String,
}

/// A stored handoff, viewable from both sessions.
#[derive(Clone, Debug, Deserialize, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct HandoffRecord {
    pub id: String,
    pub source_session_id: String,
    pub target_session_id: String,
    pub package: HandoffPackage,
    pub created_at: String,
    /// `user` for a handoff chosen by hand, `fallback` for one taken from the offer after
    /// an error.
    pub initiator: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct HandoffList {
    pub handoffs: Vec<HandoffRecord>,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A version 1 mission passport stored before the package existed still reads.
    #[test]
    fn version_one_passports_read_as_packages() {
        let v1 = serde_json::json!({
            "version": 1, "objective": "Ship it",
            "task": {"key": "a", "title": "A", "description": "Do A"},
            "repository": {"baseRef": "main", "branch": "viscosity/m-a", "head": "abc"},
            "relevantFiles": ["src/a.rs"], "completedWork": [],
            "changes": {"stat": "M src/a.rs", "patch": "diff"},
            "decisions": [], "outstandingProblems": [], "testResults": null,
            "reviewFindings": [], "constraints": ["Work only in the current task worktree."],
            "nextAction": "Make the requested change"
        });
        let package: HandoffPackage = serde_json::from_value(v1).unwrap();
        assert_eq!(package.version, 1);
        assert_eq!(package.objective.as_deref(), Some("Ship it"));
        assert_eq!(package.relevant_files, ["src/a.rs"]);
        let repository = package.repository.unwrap();
        assert_eq!(repository.base_ref.as_deref(), Some("main"));
        assert_eq!(repository.head.as_deref(), Some("abc"));
        assert_eq!(package.changes.unwrap().patch, "diff");
        assert!(package.next_actions.is_empty());
    }
}
