use crate::{Result, Store, timestamp};
use rusqlite::{Connection, OptionalExtension, Row, TransactionBehavior, params};
use vc_protocol::{AgentEvent, AgentEventEntry, AgentSession, AgentStatus, SessionLifecycle};

pub(crate) const SESSION: &str = "SELECT id,workspace_id,adapter_id,title,model,permission_mode,persona_id,instructions,cwd,vendor_session_id,status,created_at,updated_at,last_seq,mission_id,handoff_from,handoff_json,task_kind,review_of,arena_id,effort,archived_events FROM agent_sessions";

/// The stored facts a session's lifecycle is derived from.
#[derive(Clone, Copy, Debug, Default)]
pub struct Facts {
    /// A prompt was sent.
    pub turn: bool,
    /// The vendor confirmed its session in the newest turn.
    pub started: bool,
    /// How the newest turn ended, when it did: `(cancelled, is_error)`.
    pub ended: Option<(bool, bool)>,
    /// The session's mission is paused and its task is not finished.
    pub paused: bool,
}

/// `AgentStatus` says what the runtime is doing; the facts say what the idle states mean.
/// `Recovering` is never derived here: only a client that is catching up shows it.
pub fn lifecycle(status: AgentStatus, facts: Facts) -> SessionLifecycle {
    match status {
        AgentStatus::AwaitingPermission => SessionLifecycle::WaitingForApproval,
        AgentStatus::Running if facts.started => SessionLifecycle::Running,
        AgentStatus::Running => SessionLifecycle::Connecting,
        AgentStatus::Interrupted => SessionLifecycle::Interrupted,
        AgentStatus::Error => SessionLifecycle::Failed,
        AgentStatus::Idle if facts.paused => SessionLifecycle::Paused,
        AgentStatus::Idle if !facts.turn => SessionLifecycle::Created,
        AgentStatus::Idle => match facts.ended {
            Some((true, _)) => SessionLifecycle::Cancelled,
            Some((_, true)) => SessionLifecycle::Failed,
            _ => SessionLifecycle::Completed,
        },
    }
}

/// Fills the fields that are computed from the session's events and its mission.
fn derive(conn: &Connection, session: &mut AgentSession) -> rusqlite::Result<()> {
    let event = |kind: &str, after: i64, order: &str| {
        conn.query_row(
            &format!("SELECT seq,payload_json FROM agent_events WHERE session_id=?1 AND kind=?2 AND seq>?3 ORDER BY seq {order} LIMIT 1"),
            params![session.id, kind, after],
            |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?)),
        )
        .optional()
        .map(|found| found.and_then(|(seq, json)| Some((seq, serde_json::from_str(&json).ok()?))))
    };
    let turn = event("userMessage", 0, "DESC")?.map_or(0, |(seq, _)| seq);
    let mut facts = Facts {
        turn: turn > 0,
        started: event("sessionStarted", turn, "DESC")?.is_some(),
        ..Facts::default()
    };
    if let Some((
        _,
        AgentEvent::TurnCompleted {
            stop_reason,
            is_error,
            ..
        },
    )) = event("turnCompleted", turn, "DESC")?
    {
        facts.ended = Some((stop_reason.as_deref() == Some("cancelled"), is_error));
    }
    session.last_error = match event("error", turn, "DESC")? {
        Some((_, AgentEvent::Error { message, .. })) => Some(message),
        _ => None,
    };
    let mission_task: Option<(String, bool)> = match &session.mission_id {
        Some(mission) => conn
            .query_row(
                "SELECT t.title, m.status='paused' AND t.status NOT IN ('merged','failed','cancelled')
                 FROM mission_tasks t JOIN missions m ON m.id=t.mission_id
                 WHERE t.mission_id=?1 AND (t.session_id=?2 OR t.review_session_id=?2) LIMIT 1",
                params![mission, session.id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?,
        None => None,
    };
    facts.paused = mission_task.as_ref().is_some_and(|(_, paused)| *paused);
    session.task = match mission_task {
        Some((title, _)) => Some(title),
        None => match event("userMessage", 0, "ASC")? {
            Some((_, AgentEvent::UserMessage { text, .. })) => {
                Some(text.chars().take(300).collect())
            }
            _ => None,
        },
    };
    session.lifecycle = lifecycle(session.status, facts);
    Ok(())
}

pub(crate) fn derived(
    conn: &Connection,
    mut session: AgentSession,
) -> rusqlite::Result<AgentSession> {
    derive(conn, &mut session)?;
    Ok(session)
}

pub fn row(row: &Row<'_>) -> rusqlite::Result<AgentSession> {
    let status: String = row.get(10)?;
    let status = match status.as_str() {
        "idle" => AgentStatus::Idle,
        "running" => AgentStatus::Running,
        "awaiting_permission" => AgentStatus::AwaitingPermission,
        "interrupted" => AgentStatus::Interrupted,
        _ => AgentStatus::Error,
    };
    Ok(AgentSession {
        id: row.get(0)?,
        review_of: row.get(18)?,
        arena_id: row.get(19)?,
        workspace_id: row.get(1)?,
        adapter_id: row.get(2)?,
        title: row.get(3)?,
        model: row.get(4)?,
        permission_mode: row.get(5)?,
        persona_id: row.get(6)?,
        instructions: row.get(7)?,
        cwd: row.get(8)?,
        vendor_session_id: row.get(9)?,
        status,
        created_at: row.get(11)?,
        updated_at: row.get(12)?,
        last_seq: row.get::<_, i64>(13)? as u64,
        mission_id: row.get(14)?,
        handoff_from: row.get(15)?,
        handoff: row
            .get::<_, Option<String>>(16)?
            .map(|json| serde_json::from_str(&json))
            .transpose()
            .map_err(|error| {
                rusqlite::Error::FromSqlConversionFailure(
                    16,
                    rusqlite::types::Type::Text,
                    Box::new(error),
                )
            })?,
        task_kind: match row.get::<_, String>(17)?.as_str() {
            "chat" => vc_protocol::TaskKind::Chat,
            "plan" => vc_protocol::TaskKind::Plan,
            "review" => vc_protocol::TaskKind::Review,
            _ => vc_protocol::TaskKind::Edit,
        },
        effort: row.get(20)?,
        lifecycle: SessionLifecycle::Created,
        environment: None,
        branch: None,
        worktree: None,
        task: None,
        last_error: None,
        archived_events: row.get::<_, i64>(21)? as u64,
    })
}
fn status(value: AgentStatus) -> &'static str {
    match value {
        AgentStatus::Idle => "idle",
        AgentStatus::Running => "running",
        AgentStatus::AwaitingPermission => "awaiting_permission",
        AgentStatus::Interrupted => "interrupted",
        AgentStatus::Error => "error",
    }
}
fn task_kind(kind: vc_protocol::TaskKind) -> &'static str {
    match kind {
        vc_protocol::TaskKind::Chat => "chat",
        vc_protocol::TaskKind::Edit => "edit",
        vc_protocol::TaskKind::Plan => "plan",
        vc_protocol::TaskKind::Review => "review",
    }
}
fn update(conn: &Connection, session: &AgentSession) -> Result<()> {
    conn.execute(
        "UPDATE agent_sessions SET adapter_id=?2,title=?3,model=?4,permission_mode=?5,persona_id=?6,instructions=?7,vendor_session_id=?8,status=?9,updated_at=?10,last_seq=?11,task_kind=?12,effort=?13 WHERE id=?1",
        params![session.id, session.adapter_id, session.title, session.model, session.permission_mode, session.persona_id,
            session.instructions, session.vendor_session_id, status(session.status), session.updated_at, session.last_seq as i64,task_kind(session.task_kind),session.effort],
    )?;
    Ok(())
}

/// The audit row of a permission answer, written with the event: the tool and a summary of
/// what was asked come from the request it answers.
fn permission_audit(
    tx: &Connection,
    session: &AgentSession,
    request_id: &str,
    decision: vc_protocol::Decision,
    resolved_by: &Option<String>,
) -> Result<()> {
    let request: Option<String> = tx
        .query_row(
            "SELECT payload_json FROM agent_events WHERE session_id=?1 AND kind='permissionRequested'
             AND payload_json->>'$.requestId'=?2 ORDER BY seq DESC LIMIT 1",
            params![session.id, request_id],
            |row| row.get(0),
        )
        .optional()?;
    let (tool, title, input) = match request
        .map(|json| serde_json::from_str(&json))
        .transpose()?
    {
        Some(AgentEvent::PermissionRequested {
            tool_name,
            title,
            input,
            ..
        }) => (Some(tool_name), Some(title), input),
        _ => (None, None, serde_json::Value::Null),
    };
    let actor = match resolved_by.as_deref() {
        Some("host") => "host",
        _ => "user",
    };
    let decision = match decision {
        vc_protocol::Decision::Allow => "allow",
        vc_protocol::Decision::Deny => "deny",
    };
    let summary = crate::request_summary(&input);
    crate::audit::append(
        tx,
        &crate::AuditRecord::new(
            actor,
            "agent.permission",
            &session.id,
            decision,
            serde_json::json!({
                "requestId": request_id, "tool": tool, "title": title, "request": summary,
                "adapterId": session.adapter_id, "sessionTitle": session.title,
            }),
        )
        .session(&session.id, &session.workspace_id),
    )
}

impl Store {
    pub fn workspace_root(&self, id: &str) -> Result<Option<String>> {
        Ok(self
            .connection
            .query_row(
                "SELECT root_path FROM workspaces WHERE id=?1",
                [id],
                |row| row.get(0),
            )
            .optional()?)
    }

    pub fn agent_insert(&self, session: &AgentSession) -> Result<()> {
        insert(&self.connection, session)
    }

    pub fn agent_session(&self, id: &str) -> Result<Option<AgentSession>> {
        let session = self
            .connection
            .query_row(&format!("{SESSION} WHERE id=?1"), [id], row)
            .optional()?;
        Ok(session
            .map(|session| derived(&self.connection, session))
            .transpose()?)
    }

    pub fn agent_sessions(&self, workspace: &str) -> Result<Vec<AgentSession>> {
        let mut stmt = self.connection.prepare(&format!(
            "{SESSION} WHERE workspace_id=?1 ORDER BY updated_at DESC,id"
        ))?;
        Ok(stmt
            .query_map([workspace], row)?
            .map(|session| derived(&self.connection, session?))
            .collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn active_agents(&self) -> Result<Vec<AgentSession>> {
        let mut stmt = self.connection.prepare(&format!(
            "{SESSION} WHERE status IN ('running','awaiting_permission')"
        ))?;
        Ok(stmt
            .query_map([], row)?
            .collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn agent_update(&self, session: &mut AgentSession) -> Result<()> {
        session.updated_at = timestamp();
        update(&self.connection, session)?;
        Ok(derive(&self.connection, session)?)
    }

    pub fn agent_append(
        &mut self,
        session: &mut AgentSession,
        event: &AgentEvent,
    ) -> Result<AgentEventEntry> {
        let ts = timestamp();
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let previous: i64 = tx.query_row(
            "SELECT last_seq FROM agent_sessions WHERE id=?1",
            [&session.id],
            |r| r.get(0),
        )?;
        let next = previous + 1;
        let mut next_session = session.clone();
        next_session.last_seq = next as u64;
        next_session.updated_at = ts.clone();
        tx.execute(
            "INSERT INTO agent_events VALUES (?1,?2,?3,?4,?5)",
            params![
                session.id,
                next,
                ts,
                event.kind(),
                serde_json::to_string(event)?
            ],
        )?;
        update(&tx, &next_session)?;
        derive(&tx, &mut next_session)?;
        crate::usage::record(&tx, &next_session, event, &ts)?;
        if let AgentEvent::PermissionResolved {
            request_id,
            decision,
            resolved_by,
        } = event
        {
            permission_audit(&tx, &next_session, request_id, *decision, resolved_by)?;
        }
        tx.commit()?;
        *session = next_session;
        Ok(AgentEventEntry {
            seq: next as u64,
            ts,
            event: event.clone(),
        })
    }

    pub fn agent_session_options(
        &self,
        id: &str,
    ) -> Result<Option<vc_protocol::AgentSessionOptions>> {
        let payload: Option<String> = self.connection.query_row(
            "SELECT payload_json FROM agent_events WHERE session_id=?1 AND kind='sessionOptions' ORDER BY seq DESC LIMIT 1",
            [id],
            |row| row.get(0),
        ).optional()?;
        match payload {
            Some(payload) => match serde_json::from_str(&payload)? {
                AgentEvent::SessionOptions { options } => Ok(Some(options)),
                _ => Ok(None),
            },
            None => Ok(None),
        }
    }

    pub fn agent_events(
        &self,
        id: &str,
        after: Option<u64>,
        before: Option<u64>,
        limit: u32,
    ) -> Result<Vec<AgentEventEntry>> {
        let (operator, order) = if after.is_some() {
            (">", "ASC")
        } else {
            (">=", "DESC")
        };
        let mut stmt = self.connection.prepare(&format!("SELECT seq,ts,payload_json FROM agent_events WHERE session_id=?1 AND seq{operator}?2 AND (?4 IS NULL OR seq<?4) ORDER BY seq {order} LIMIT ?3"))?;
        let after_value = after.unwrap_or(0).min(i64::MAX as u64) as i64;
        let before_value = before.map(|seq| seq.min(i64::MAX as u64) as i64);
        let mut events = stmt
            .query_map(params![id, after_value, limit, before_value], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            })?
            .map(|raw| {
                let (seq, ts, payload) = raw?;
                Ok(AgentEventEntry {
                    seq: seq as u64,
                    ts,
                    event: serde_json::from_str(&payload)?,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        if after.is_none() {
            events.reverse();
        }
        Ok(events)
    }

    pub fn agent_delete_all(&self, workspace: Option<&str>) -> Result<()> {
        self.connection.execute(
            "DELETE FROM agent_sessions WHERE (?1 IS NULL OR workspace_id=?1)",
            [workspace],
        )?;
        Ok(())
    }

    pub fn has_active_missions(&self, workspace: Option<&str>) -> Result<bool> {
        Ok(self.connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM missions WHERE
             (?1 IS NULL OR workspace_id=?1) AND status NOT IN ('completed', 'failed', 'cancelled', 'needs_attention'))",
            [workspace],
            |row| row.get(0),
        )?)
    }

    pub fn agent_delete(&self, id: &str) -> Result<()> {
        self.connection
            .execute("DELETE FROM agent_sessions WHERE id=?1", [id])?;
        Ok(())
    }
}

pub(crate) fn insert(connection: &Connection, session: &AgentSession) -> Result<()> {
    connection.execute(
        "INSERT INTO agent_sessions VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,0,?14,?15,?16,?17,?18,?19,?20,0)",
        params![
            session.id,
            session.workspace_id,
            session.adapter_id,
            session.title,
            session.model,
            session.permission_mode,
            session.persona_id,
            session.instructions,
            session.cwd,
            session.vendor_session_id,
            status(session.status),
            session.created_at,
            session.updated_at,
            session.mission_id,session.handoff_from,session.handoff.as_ref().map(serde_json::to_string).transpose()?,
            task_kind(session.task_kind), session.review_of, session.arena_id, session.effort,
        ],
    )?;
    Ok(())
}
