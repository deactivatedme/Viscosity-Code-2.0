use crate::{Result, Store};
use rusqlite::{Row, params};
use vc_protocol::{AgentSession, HandoffRecord};

fn record(row: &Row<'_>) -> rusqlite::Result<HandoffRecord> {
    let package: String = row.get(3)?;
    Ok(HandoffRecord {
        id: row.get(0)?,
        source_session_id: row.get(1)?,
        target_session_id: row.get(2)?,
        package: serde_json::from_str(&package).map_err(|error| {
            rusqlite::Error::FromSqlConversionFailure(3, rusqlite::types::Type::Text, error.into())
        })?,
        created_at: row.get(4)?,
        initiator: row.get(5)?,
    })
}

impl Store {
    /// Inserts the receiving session and the handoff record together.
    pub fn handoff_insert(
        &mut self,
        session: &AgentSession,
        handoff: &HandoffRecord,
    ) -> Result<()> {
        let tx = self.connection.transaction()?;
        crate::agents::insert(&tx, session)?;
        tx.execute(
            "INSERT INTO handoffs(id,source_session_id,target_session_id,package_json,created_at,initiator) VALUES(?1,?2,?3,?4,?5,?6)",
            params![
                handoff.id,
                handoff.source_session_id,
                handoff.target_session_id,
                serde_json::to_string(&handoff.package)?,
                handoff.created_at,
                handoff.initiator,
            ],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Handoffs from or to the session, oldest first.
    pub fn handoffs(&self, session_id: &str) -> Result<Vec<HandoffRecord>> {
        let mut statement = self.connection.prepare(
            "SELECT id,source_session_id,target_session_id,package_json,created_at,initiator FROM handoffs
             WHERE source_session_id=?1 OR target_session_id=?1 ORDER BY created_at,id",
        )?;
        Ok(statement
            .query_map([session_id], record)?
            .collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Titles of the sessions handed off into `dir` or a directory under it. Their work is
    /// the user's: no mission or arena owns it, so it must not be removed with a worktree.
    pub fn handed_off_into(&self, dir: &str) -> Result<Vec<String>> {
        let mut statement = self.connection.prepare(
            "SELECT title FROM agent_sessions WHERE handoff_from IS NOT NULL
             AND (cwd=?1 OR substr(cwd,1,length(?1)+1)=?1||'/') ORDER BY created_at,id",
        )?;
        Ok(statement
            .query_map([dir.trim_end_matches('/')], |row| row.get(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Whether the session is a mission's planner or a task's reviewer: roles that must not write.
    pub fn is_mission_reader(&self, session_id: &str) -> Result<bool> {
        Ok(self.connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM missions WHERE planner_session_id=?1)
             OR EXISTS(SELECT 1 FROM mission_tasks WHERE review_session_id=?1)",
            [session_id],
            |row| row.get(0),
        )?)
    }
}
