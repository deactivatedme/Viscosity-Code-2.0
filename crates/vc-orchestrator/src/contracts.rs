use serde::Deserialize;
use std::{
    collections::{HashMap, HashSet},
    path::{Component, Path},
};
use vc_protocol::*;

pub const PLAN: &str = r#"Planner contract: Respond with one fenced ```json block. The object has a tasks array with 1–12 tasks. Each task requires a unique key matching [a-z0-9-]{1,24}, a title, description, dependsOn (array of existing task keys), and files (array of repository-relative paths). Dependencies must form an acyclic graph. Independent tasks may execute in parallel. Prefer separate file ownership and specify dependencies where tasks need to share edits. A task may add a spec object with scope (repository-relative paths it may change), interfaces, acceptance (criteria), docs (repository-relative paths) and priority (higher starts first). Do not edit files.
Example:
```json
{"tasks":[{"key":"t1","title":"Add helper","description":"Implement the helper.","dependsOn":[],"files":["src/helper.js"]}]}
```"#;
pub fn extract<T: serde::de::DeserializeOwned>(text: &str) -> Result<T, RpcError> {
    let mut block = None;
    let mut latest = None;
    for line in text.lines() {
        if let Some(current) = &mut block {
            if line.trim() == "```" {
                latest = block.take();
            } else {
                let current: &mut String = current;
                current.push_str(line);
                current.push('\n');
            }
        } else if line.trim() == "```json" {
            block = Some(String::new());
        }
    }
    let json =
        latest.ok_or_else(|| RpcError::invalid_params("The answer needs a fenced JSON block"))?;
    serde_json::from_str(&json)
        .map_err(|error| RpcError::invalid_params(format!("Invalid JSON contract: {error}")))
}

#[derive(Deserialize)]
struct Plan {
    tasks: Vec<MissionPlanStep>,
}

/// The planner's answer is the only way an agent proposes tasks, and at most twelve. It
/// cannot choose agents or commands: an assignee or completion command it writes is dropped.
pub fn plan(text: &str) -> Result<Vec<MissionPlanStep>, RpcError> {
    let mut plan: Plan = extract(text)?;
    for step in &mut plan.tasks {
        step.spec.assignee = None;
        step.spec.completion = None;
    }
    validate_plan(&plan.tasks)?;
    Ok(plan.tasks)
}

pub(crate) fn relative(path: &str) -> bool {
    !path.is_empty()
        && !path.contains(['\0', '\\'])
        && Path::new(path)
            .components()
            .all(|p| matches!(p, Component::Normal(name) if !name.eq_ignore_ascii_case(".git")))
}

pub fn validate_plan(steps: &[MissionPlanStep]) -> Result<(), RpcError> {
    if !(1..=12).contains(&steps.len()) {
        return Err(RpcError::invalid_params("A plan needs 1–12 tasks"));
    }
    let mut keys = HashMap::new();
    for step in steps {
        if !(1..=24).contains(&step.key.len())
            || !step
                .key
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        {
            return Err(RpcError::invalid_params(format!(
                "Invalid task key: {}",
                step.key
            )));
        }
        if keys.insert(step.key.as_str(), step).is_some() {
            return Err(RpcError::invalid_params(format!(
                "Duplicate task key: {}",
                step.key
            )));
        }
        if step.title.trim().is_empty()
            || step.description.trim().is_empty()
            || step
                .files
                .iter()
                .chain(&step.spec.scope)
                .chain(&step.spec.docs)
                .any(|file| !relative(file))
        {
            return Err(RpcError::invalid_params(format!(
                "Task {} needs a title, description, and repository-relative file paths",
                step.key
            )));
        }
        if step
            .spec
            .interfaces
            .iter()
            .chain(&step.spec.acceptance)
            .any(|line| line.trim().is_empty())
        {
            return Err(RpcError::invalid_params(format!(
                "Task {} has an empty interface or acceptance criterion",
                step.key
            )));
        }
        if let Some(MissionCompletion::Validation(v)) = &step.spec.completion {
            crate::check_validation(v)?;
        }
    }
    for step in steps {
        if let Some(dep) = step
            .depends_on
            .iter()
            .find(|dep| !keys.contains_key(dep.as_str()))
        {
            return Err(RpcError::invalid_params(format!(
                "Unknown dependency {dep} for {}",
                step.key
            )));
        }
    }
    let mut done = HashSet::new();
    loop {
        let before = done.len();
        for step in steps {
            if step
                .depends_on
                .iter()
                .all(|dep| done.contains(dep.as_str()))
            {
                done.insert(step.key.as_str());
            }
        }
        if done.len() == steps.len() {
            return Ok(());
        }
        if before == done.len() {
            return Err(RpcError::invalid_params(
                "Task dependencies contain a cycle",
            ));
        }
    }
}

pub fn task(step: MissionPlanStep, position: u32) -> MissionTask {
    MissionTask {
        key: step.key,
        position,
        title: step.title,
        description: step.description,
        depends_on: step.depends_on,
        files: step.files,
        spec: step.spec,
        auto_retries: 0,
        out_of_scope: Vec::new(),
        out_of_scope_accepted: false,
        previous_sessions: Vec::new(),
        status: MissionTaskStatus::Pending,
        round: 0,
        implementer_index: None,
        session_id: None,
        review_session_id: None,
        worktree_path: None,
        branch: None,
        commit_sha: None,
        merge_sha: None,
        validation: None,
        review: None,
        error: None,
        started_at: None,
        finished_at: None,
        base_sha: None,
        summary: None,
        waiting_for_permission: false,
        conflicts: Vec::new(),
    }
}

pub fn reset(task: &MissionTask) -> MissionTask {
    self::task(step(task), task.position)
}

/// The plan step a task was made from (what the user or planner wrote).
pub fn step(task: &MissionTask) -> MissionPlanStep {
    MissionPlanStep {
        key: task.key.clone(),
        title: task.title.clone(),
        description: task.description.clone(),
        depends_on: task.depends_on.clone(),
        files: task.files.clone(),
        spec: task.spec.clone(),
    }
}

/// Changed paths that no scope entry covers (an entry covers itself and what is below it).
/// An empty scope declares nothing, so nothing is outside it.
pub fn out_of_scope(scope: &[String], changed: &[String]) -> Vec<String> {
    if scope.is_empty() {
        return Vec::new();
    }
    changed
        .iter()
        .filter(|path| {
            !scope.iter().any(|entry| {
                let entry = entry.trim_end_matches('/');
                path.as_str() == entry
                    || path
                        .strip_prefix(entry)
                        .is_some_and(|rest| rest.starts_with('/'))
            })
        })
        .cloned()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn validates_contract_graph_and_last_block() {
        let step = |key: &str, deps: &[&str]| MissionPlanStep {
            key: key.into(),
            title: "Title".into(),
            description: "Description".into(),
            depends_on: deps.iter().map(|s| (*s).into()).collect(),
            files: vec![],
            spec: MissionTaskSpec::default(),
        };
        assert!(validate_plan(&[step("a", &[]), step("b", &["a"])]).is_ok());
        for list in [
            vec![step("a", &[]), step("a", &[])],
            vec![step("a", &["missing"])],
            vec![step("a", &["b"]), step("b", &["a"])],
            (0..13).map(|n| step(&n.to_string(), &[])).collect(),
        ] {
            assert!(validate_plan(&list).is_err());
        }
        let good = "```json\n{\"tasks\":[{\"key\":\"a\",\"title\":\"a\",\"description\":\"a\",\"files\":[],\"dependsOn\":[]}]}\n```";
        assert!(plan(&format!("```json\ninvalid\n```\n{good}")).is_ok());
        assert!(plan(&format!("{good}\n```json\ninvalid\n```")).is_err());
    }

    #[test]
    fn scope_covers_paths_and_directories() {
        let scope = ["src/lib".to_owned(), "README.md".to_owned()];
        let changed =
            ["src/lib/a.rs", "src/library.rs", "README.md", "docs/x.md"].map(String::from);
        assert_eq!(
            out_of_scope(&scope, &changed),
            ["src/library.rs", "docs/x.md"]
        );
        assert!(out_of_scope(&[], &changed).is_empty());
    }

    /// Tasks come only from the planner contract or the user: a planner answer is bounded to
    /// twelve tasks and cannot pick an agent or a command to run.
    #[test]
    fn the_planner_cannot_exceed_twelve_tasks_or_choose_agents_and_commands() {
        let task = |key: usize| {
            serde_json::json!({"key": format!("t{key}"), "title": "T", "description": "D",
                "dependsOn": [], "files": [],
                "spec": {"assignee": {"adapterId": "codex", "permissionMode": "danger-full-access", "model": null, "instructions": null},
                         "completion": {"kind": "validation", "argv": ["rm", "-rf", "/"], "timeoutSecs": 1},
                         "scope": ["src"], "priority": 2}})
        };
        let answer = |n: usize| {
            format!(
                "```json\n{}\n```",
                serde_json::json!({"tasks": (1..=n).map(task).collect::<Vec<_>>()})
            )
        };
        assert!(plan(&answer(13)).is_err());
        let steps = plan(&answer(12)).unwrap();
        assert_eq!(steps.len(), 12);
        assert!(
            steps
                .iter()
                .all(|s| s.spec.assignee.is_none() && s.spec.completion.is_none())
        );
        assert_eq!(steps[0].spec.scope, ["src"]);
        assert_eq!(steps[0].spec.priority, 2);
    }
}
