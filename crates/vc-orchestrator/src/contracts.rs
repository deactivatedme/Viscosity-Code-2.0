use serde::Deserialize;
use std::{
    collections::{HashMap, HashSet},
    path::{Component, Path},
};
use vc_protocol::*;

pub const PLAN: &str = r#"Planner contract: Respond with one fenced ```json block. The object has a tasks array with 1–12 tasks. Each task requires a unique key matching [a-z0-9-]{1,24}, a title, description, dependsOn (array of existing task keys), and files (array of repository-relative paths). Dependencies must form an acyclic graph. Independent tasks may execute in parallel. Prefer separate file ownership and specify dependencies where tasks need to share edits. Do not edit files.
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

pub fn plan(text: &str) -> Result<Vec<MissionPlanStep>, RpcError> {
    let plan: Plan = extract(text)?;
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
            || step.files.iter().any(|file| !relative(file))
        {
            return Err(RpcError::invalid_params(format!(
                "Task {} needs a title, description, and repository-relative file paths",
                step.key
            )));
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
    self::task(
        MissionPlanStep {
            key: task.key.clone(),
            title: task.title.clone(),
            description: task.description.clone(),
            depends_on: task.depends_on.clone(),
            files: task.files.clone(),
        },
        task.position,
    )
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
}
