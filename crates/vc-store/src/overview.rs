//! The agents overview: one page of sessions newest first, each with what its stored facts
//! say (mission task, arena contestant, recent actions, turn, permission, usage). The host
//! adds what is observed rather than stored: the adapter's name, the machine, the Git diff.
use crate::{Result, Store, agents, missions};
use chrono::{SecondsFormat, Utc};
use rusqlite::{Connection, OptionalExtension, params};
use vc_protocol::*;

/// Sessions updated this recently count as recently finished.
const RECENT_HOURS: i64 = 24;
/// Persisted tool events read per row to find its last actions.
const ACTION_SCAN: u32 = 12;
const ACTIONS: usize = 3;

pub struct OverviewQuery {
    pub before: Option<String>,
    pub before_id: Option<String>,
    pub limit: u32,
    pub ids: Option<Vec<String>>,
    /// Only this workspace's sessions; Devin sessions belong to no workspace.
    pub workspace_id: Option<String>,
}

/// A row and the directory and base its changed files are read from (by the host).
pub struct OverviewItem {
    pub row: AgentOverviewRow,
    pub diff: Option<(String, String)>,
}

const SHELL_TOOLS: [&str; 8] = [
    "bash",
    "shell",
    "terminal",
    "exec",
    "exec_command",
    "command_execution",
    "run_terminal_command",
    "run_command",
];

impl Store {
    pub fn agent_overview(&self, query: &OverviewQuery) -> Result<(Vec<OverviewItem>, bool)> {
        let since = (Utc::now() - chrono::Duration::hours(RECENT_HOURS))
            .to_rfc3339_opts(SecondsFormat::Nanos, true);
        let limit = query.limit.clamp(1, 200) as usize;
        // Asked by id: exactly those rows, by primary key and unpaged (the host bounds the count).
        let (sessions, has_more) = if let Some(ids) = &query.ids {
            let rows = self
                .connection
                .prepare(&format!(
                    "{} WHERE id IN (SELECT value FROM json_each(?1)) ORDER BY created_at DESC, id DESC",
                    agents::SESSION
                ))?
                .query_map([serde_json::to_string(ids)?], agents::row)?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            (rows, false)
        } else {
            let mut rows = self
                .connection
                .prepare(&format!(
                    "{} WHERE (status IN ('running','awaiting_permission') OR updated_at>=?1
                       OR mission_id IN (SELECT id FROM missions WHERE status NOT IN ('completed','failed','cancelled'))
                       OR arena_id IN (SELECT id FROM arenas WHERE status='running'))
                     AND (?2 IS NULL OR created_at<?2 OR (created_at=?2 AND ?3 IS NOT NULL AND id<?3))
                     AND (?5 IS NULL OR workspace_id=?5)
                     ORDER BY created_at DESC, id DESC LIMIT ?4",
                    agents::SESSION
                ))?
                .query_map(
                    params![
                        since,
                        query.before,
                        query.before_id,
                        (limit + 1) as u32,
                        query.workspace_id
                    ],
                    agents::row,
                )?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            let more = rows.len() > limit;
            rows.truncate(limit);
            (rows, more)
        };
        let mut items = sessions
            .into_iter()
            .map(|session| item(&self.connection, session))
            .collect::<Result<Vec<_>>>()?;
        // Devin sessions are a short tracked list: they come with the first page.
        if query.before.is_none() && query.workspace_id.is_none() {
            items.extend(
                self.devin_sessions()?
                    .into_iter()
                    .map(|session| {
                        let id = format!("devin:{}:{}", session.account_id, session.session_id);
                        (id, session)
                    })
                    .filter(|(id, session)| match &query.ids {
                        Some(ids) => ids.contains(id),
                        None => {
                            !devin_settled(&session.status, session.status_detail.as_deref())
                                || session.polled_at.as_deref() >= Some(since.as_str())
                        }
                    })
                    .map(|(id, session)| devin(id, session)),
            );
        }
        Ok((items, has_more))
    }
}

fn devin(id: String, session: DevinSession) -> OverviewItem {
    OverviewItem {
        row: AgentOverviewRow {
            id,
            source: AgentSource::Devin,
            role: None,
            session_id: Some(session.session_id),
            workspace_id: None,
            workspace_name: None,
            adapter_id: DEVIN_PROVIDER.into(),
            adapter_name: Some("Devin".into()),
            integration: Some(DEVIN_KIND.into()),
            model: None,
            task: session.title.or(session.prompt),
            environment: Some(session.environment),
            cwd: None,
            worktree: None,
            branch: None,
            lifecycle: session.lifecycle,
            status_detail: Some(match session.status_detail {
                Some(detail) => format!("{} · {detail}", session.status),
                None => session.status,
            }),
            mission_id: None,
            mission_title: None,
            mission_status: None,
            task_key: None,
            arena_id: None,
            url: Some(session.url),
            actions: Vec::new(),
            files: None,
            milestones: None,
            turn_started_at: None,
            turn_ended_at: None,
            last_error: session.poll_error,
            usage: session.acus_consumed.map(|acus| AgentUsageTotals {
                input_tokens: None,
                output_tokens: None,
                cost_usd: None,
                cost_provenance: None,
                acus: Some(acus),
            }),
            validation: None,
            pending_permission: None,
            created_at: session.created_at.unwrap_or_default(),
            updated_at: session.updated_at,
        },
        diff: None,
    }
}

/// The mission a session belongs to and its role there, with the task it works on.
struct MissionFacts {
    mission: Mission,
    /// `None` for a session the mission no longer names (an earlier reviewer, a replaced
    /// implementer): what it did there is not stored.
    role: Option<&'static str>,
    task: Option<MissionTask>,
}

fn mission_facts(conn: &Connection, session: &AgentSession) -> Result<Option<MissionFacts>> {
    let Some(id) = &session.mission_id else {
        return Ok(None);
    };
    let Some(mission) = conn
        .query_row(
            &format!("{} WHERE m.id=?1", missions::SELECT),
            [id],
            missions::mission,
        )
        .optional()?
    else {
        return Ok(None);
    };
    let task = conn
        .query_row(
            "SELECT * FROM mission_tasks WHERE mission_id=?1 AND (session_id=?2 OR review_session_id=?2) LIMIT 1",
            params![id, session.id],
            missions::task,
        )
        .optional()?;
    let role = match &task {
        Some(task) if task.review_session_id.as_deref() == Some(session.id.as_str()) => {
            Some("reviewer")
        }
        Some(_) => Some("implementer"),
        None if mission.planner_session_id.as_deref() == Some(session.id.as_str()) => {
            Some("planner")
        }
        None => None,
    };
    Ok(Some(MissionFacts {
        mission,
        role,
        task,
    }))
}

fn milestone(step: MilestoneStep, reached: bool) -> AgentMilestone {
    AgentMilestone {
        step,
        reached,
        exit_code: None,
        verdict: None,
    }
}

/// The steps the host's pipeline has for a task, and which it reached.
fn task_milestones(
    mission: &Mission,
    task: &MissionTask,
    first_output: bool,
) -> Vec<AgentMilestone> {
    let mut steps = vec![
        milestone(MilestoneStep::TurnStarted, task.started_at.is_some()),
        milestone(MilestoneStep::FirstOutput, first_output),
        milestone(MilestoneStep::Committed, task.commit_sha.is_some()),
    ];
    // As the orchestrator decides whether a task's change is validated.
    let validates = match task.spec.completion {
        Some(MissionCompletion::Validation(_)) => true,
        Some(MissionCompletion::ReviewApproval) => false,
        None => mission.options.validation.is_some(),
    };
    if validates || task.validation.is_some() {
        steps.push(AgentMilestone {
            exit_code: task.validation.as_ref().and_then(|run| run.exit_code),
            ..milestone(MilestoneStep::Validated, task.validation.is_some())
        });
    }
    if mission.crew.reviewer.is_some() || task.review.is_some() {
        steps.push(AgentMilestone {
            verdict: task.review.as_ref().map(|review| review.verdict),
            ..milestone(MilestoneStep::Reviewed, task.review.is_some())
        });
    }
    steps.push(milestone(MilestoneStep::Merged, task.merge_sha.is_some()));
    steps
}

fn item(conn: &Connection, session: AgentSession) -> Result<OverviewItem> {
    let session = agents::derived(conn, session)?;
    let event = |kinds: &str, order: &str| -> rusqlite::Result<Option<(u64, String, String)>> {
        conn.query_row(
            &format!("SELECT seq,ts,payload_json FROM agent_events WHERE session_id=?1 AND kind IN ({kinds}) ORDER BY seq {order} LIMIT 1"),
            [&session.id],
            |row| Ok((row.get::<_, i64>(0)? as u64, row.get(1)?, row.get(2)?)),
        )
        .optional()
    };
    let turn = event("'userMessage'", "DESC")?;
    let turn_ended_at = match &turn {
        Some((seq, _, _)) => conn
            .query_row(
                "SELECT ts FROM agent_events WHERE session_id=?1 AND kind='turnCompleted' AND seq>?2 ORDER BY seq LIMIT 1",
                params![session.id, *seq as i64],
                |row| row.get(0),
            )
            .optional()?,
        None => None,
    };
    let first_output = event("'assistantMessage','toolStarted','planUpdated'", "ASC")?.is_some();
    let model = session
        .model
        .clone()
        .or(match event("'sessionStarted'", "DESC")? {
            Some((_, _, json)) => match serde_json::from_str(&json) {
                Ok(AgentEvent::SessionStarted { model, .. }) => model,
                _ => None,
            },
            None => None,
        });
    let pending_permission = if session.status == AgentStatus::AwaitingPermission {
        pending(conn, &session.id)?
    } else {
        None
    };
    let usage = conn.query_row(
        "SELECT count(*),sum(input_tokens),sum(output_tokens),sum(cost_usd),
           CASE WHEN count(DISTINCT cost_provenance)=1 THEN max(cost_provenance)
                WHEN count(cost_provenance)>0 THEN 'estimated' END
         FROM usage_records WHERE session_id=?1",
        [&session.id],
        |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, Option<i64>>(1)?,
                row.get::<_, Option<i64>>(2)?,
                row.get::<_, Option<f64>>(3)?,
                row.get::<_, Option<String>>(4)?,
            ))
        },
    )?;
    let usage = (usage.0 > 0).then(|| AgentUsageTotals {
        input_tokens: usage.1.map(|n| n.max(0) as u64),
        output_tokens: usage.2.map(|n| n.max(0) as u64),
        cost_usd: usage.3,
        cost_provenance: usage
            .4
            .and_then(|value| serde_json::from_value(serde_json::Value::String(value)).ok()),
        acus: None,
    });
    let workspace_name: Option<String> = conn
        .query_row(
            "SELECT name FROM workspaces WHERE id=?1",
            [&session.workspace_id],
            |row| row.get(0),
        )
        .optional()?;
    let actions = actions(conn, &session.id)?;

    let facts = mission_facts(conn, &session)?;
    let contestant: Option<(ArenaContestant, String, bool, bool)> = match &session.arena_id {
        Some(arena) => conn
            .query_row(
                &format!(
                    "SELECT {}, a.base_sha, a.validation_json IS NOT NULL, c.merge_sha IS NOT NULL FROM arena_contestants c JOIN arenas a ON a.id=c.arena_id WHERE c.arena_id=?1 AND c.session_id=?2",
                    crate::arena::CONTESTANTS
                        .split(',')
                        .map(|column| format!("c.{column}"))
                        .collect::<Vec<_>>()
                        .join(",")
                ),
                params![arena, session.id],
                |row| {
                    Ok((
                        crate::arena::contestant(row)?,
                        row.get(17)?,
                        row.get(18)?,
                        row.get(19)?,
                    ))
                },
            )
            .optional()?,
        None => None,
    };
    let source = if facts.is_some() {
        AgentSource::Mission
    } else if contestant.is_some() || session.arena_id.is_some() {
        AgentSource::Arena
    } else if session.review_of.is_some() || session.task_kind == TaskKind::Review {
        AgentSource::Review
    } else {
        AgentSource::Standalone
    };
    let mut row = AgentOverviewRow {
        id: session.id.clone(),
        source,
        role: None,
        session_id: Some(session.id.clone()),
        workspace_id: Some(session.workspace_id.clone()),
        workspace_name,
        adapter_id: session.adapter_id.clone(),
        adapter_name: None,
        integration: None,
        model,
        task: session.task.clone(),
        environment: None,
        cwd: Some(session.cwd.clone()),
        worktree: None,
        branch: None,
        lifecycle: Some(session.lifecycle),
        status_detail: None,
        mission_id: None,
        mission_title: None,
        mission_status: None,
        task_key: None,
        arena_id: session.arena_id.clone(),
        url: None,
        actions,
        files: None,
        milestones: None,
        turn_started_at: turn.map(|(_, ts, _)| ts),
        turn_ended_at,
        last_error: session.last_error.clone(),
        usage,
        validation: None,
        pending_permission,
        created_at: session.created_at.clone(),
        updated_at: Some(session.updated_at.clone()),
    };
    let mut diff = Some((session.cwd.clone(), "HEAD".to_owned()));
    if let Some(MissionFacts {
        mission,
        role,
        task,
    }) = facts
    {
        row.role = role.map(str::to_owned);
        if role.is_none() {
            // Its base is not stored: a diff against HEAD would claim changes it did not make.
            diff = None;
        }
        row.mission_id = Some(mission.id.clone());
        row.mission_title = Some(mission.title.clone());
        row.mission_status = serde_json::to_value(mission.status)?
            .as_str()
            .map(str::to_owned);
        if role == Some("planner") {
            row.worktree = Some(mission.integration_worktree.clone());
            row.branch = Some(mission.integration_branch.clone());
            diff = Some((
                mission.integration_worktree.clone(),
                mission.base_sha.clone(),
            ));
        }
        if let Some(task) = task {
            row.task_key = Some(task.key.clone());
            row.worktree.clone_from(&task.worktree_path);
            row.branch.clone_from(&task.branch);
            if row.last_error.is_none() {
                row.last_error.clone_from(&task.error);
            }
            diff = task
                .worktree_path
                .clone()
                .zip(task.base_sha.clone().or(Some(mission.base_sha.clone())));
            if role == Some("implementer") {
                row.milestones = Some(task_milestones(&mission, &task, first_output));
                row.validation.clone_from(&task.validation);
            }
        }
    } else if let Some((contestant, base, validates, merged)) = contestant {
        row.worktree.clone_from(&contestant.worktree_path);
        row.branch = Some(contestant.branch.clone());
        if row.last_error.is_none() {
            row.last_error.clone_from(&contestant.error);
        }
        diff = contestant.worktree_path.clone().map(|tree| (tree, base));
        let mut steps = vec![
            milestone(MilestoneStep::TurnStarted, row.turn_started_at.is_some()),
            milestone(MilestoneStep::FirstOutput, first_output),
            milestone(MilestoneStep::Committed, contestant.commit_sha.is_some()),
        ];
        if validates {
            steps.push(AgentMilestone {
                exit_code: contestant.validation.as_ref().and_then(|run| run.exit_code),
                ..milestone(MilestoneStep::Validated, contestant.validation.is_some())
            });
        }
        // A contestant's change reaches the workspace when it is picked and merged.
        steps.push(milestone(MilestoneStep::Merged, merged));
        row.milestones = Some(steps);
        row.validation = contestant.validation;
    }
    Ok(OverviewItem { row, diff })
}

/// The open permission request of a session waiting for one.
fn pending(conn: &Connection, id: &str) -> Result<Option<AgentPendingPermission>> {
    let request: Option<(i64, String)> = conn
        .query_row(
            "SELECT seq,payload_json FROM agent_events WHERE session_id=?1 AND kind='permissionRequested' ORDER BY seq DESC LIMIT 1",
            [id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    let Some((seq, json)) = request else {
        return Ok(None);
    };
    let Ok(AgentEvent::PermissionRequested {
        request_id,
        title,
        options,
        ..
    }) = serde_json::from_str(&json)
    else {
        return Ok(None);
    };
    let resolved: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM agent_events WHERE session_id=?1 AND kind='permissionResolved' AND seq>?2 AND payload_json->>'$.requestId'=?3)",
        params![id, seq, request_id],
        |row| row.get(0),
    )?;
    Ok((!resolved).then_some(AgentPendingPermission {
        request_id,
        title,
        options,
    }))
}

/// The newest tool calls, commands and file edits, newest first.
fn actions(conn: &Connection, id: &str) -> Result<Vec<AgentAction>> {
    let mut statement = conn.prepare(
        "SELECT seq,ts,payload_json FROM agent_events WHERE session_id=?1 AND kind IN ('toolStarted','toolFinished') ORDER BY seq DESC LIMIT ?2",
    )?;
    let rows = statement
        .query_map(params![id, ACTION_SCAN], |row| {
            Ok((
                row.get::<_, i64>(0)? as u64,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut actions = Vec::new();
    for (seq, ts, json) in rows {
        // An event this build cannot read is not an action it can show.
        let Ok(event) = serde_json::from_str::<AgentEvent>(&json) else {
            continue;
        };
        let action = match event {
            AgentEvent::ToolStarted { name, title, .. } => AgentAction {
                seq,
                ts,
                kind: if SHELL_TOOLS.contains(&name.to_lowercase().as_str()) {
                    "command"
                } else {
                    "tool"
                }
                .into(),
                title: if title.is_empty() { name } else { title },
            },
            AgentEvent::ToolFinished { file_changes, .. } if !file_changes.is_empty() => {
                AgentAction {
                    seq,
                    ts,
                    kind: "file_edit".into(),
                    title: file_changes
                        .iter()
                        .map(|change| change.path.as_str())
                        .collect::<Vec<_>>()
                        .join(", "),
                }
            }
            _ => continue,
        };
        actions.push(action);
        if actions.len() == ACTIONS {
            break;
        }
    }
    Ok(actions)
}
