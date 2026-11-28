use super::{Result, Store, Value};
use rusqlite::{OptionalExtension, Row, params};
use vc_protocol::{Checkpoint, CheckpointReason};

const FIELDS: &str = "id,workspace_id,commit_sha,tree_sha,name,reason,session_id,mission_id,note,files,created_at,pinned,git_head,git_branch,git_dirty,turn_seq";
fn row(value: &Row<'_>) -> rusqlite::Result<Checkpoint> {
    let reason: String = value.get(5)?;
    Ok(Checkpoint {
        id: value.get(0)?,
        workspace_id: value.get(1)?,
        commit_sha: value.get(2)?,
        tree_sha: value.get(3)?,
        name: value.get(4)?,
        reason: match reason.as_str() {
            "before_agent_turn" => CheckpointReason::BeforeAgentTurn,
            "before_restore" => CheckpointReason::BeforeRestore,
            "before_merge" => CheckpointReason::BeforeMerge,
            _ => CheckpointReason::Manual,
        },
        session_id: value.get(6)?,
        mission_id: value.get(7)?,
        note: value.get(8)?,
        files: value.get(9)?,
        created_at: value.get(10)?,
        pinned: value.get(11)?,
        git_head: value.get(12)?,
        git_branch: value.get(13)?,
        git_dirty: value.get(14)?,
        turn_seq: value.get::<_, Option<i64>>(15)?.map(|seq| seq as u64),
    })
}
impl Store {
    pub fn checkpoints(&self, workspace: &str) -> Result<Vec<Checkpoint>> {
        let mut stmt = self.connection.prepare(&format!(
            "SELECT {FIELDS} FROM checkpoints WHERE workspace_id=?1 ORDER BY rowid DESC"
        ))?;
        Ok(stmt
            .query_map([workspace], row)?
            .collect::<rusqlite::Result<_>>()?)
    }
    pub fn checkpoint(&self, id: &str) -> Result<Option<Checkpoint>> {
        Ok(self
            .connection
            .query_row(
                &format!("SELECT {FIELDS} FROM checkpoints WHERE id=?1"),
                [id],
                row,
            )
            .optional()?)
    }
    pub fn checkpoint_insert(&self, checkpoint: &Checkpoint) -> Result<()> {
        let reason = serde_json::to_value(checkpoint.reason)?;
        self.connection.execute("INSERT INTO checkpoints VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16)",
            params![checkpoint.id,checkpoint.workspace_id,checkpoint.commit_sha,checkpoint.tree_sha,checkpoint.name,
            reason.as_str(),checkpoint.session_id,checkpoint.mission_id,checkpoint.note,checkpoint.files,
            checkpoint.created_at,checkpoint.pinned,checkpoint.git_head,checkpoint.git_branch,checkpoint.git_dirty,checkpoint.turn_seq.map(|seq| seq as i64)])?;
        Ok(())
    }
    pub fn checkpoint_rename(&self, id: &str, name: Option<String>) -> Result<()> {
        self.connection.execute(
            "UPDATE checkpoints SET name=?2 WHERE id=?1",
            params![id, name],
        )?;
        Ok(())
    }
    pub fn checkpoint_pin(&self, id: &str, pinned: bool) -> Result<()> {
        self.connection.execute(
            "UPDATE checkpoints SET pinned=?2 WHERE id=?1",
            params![id, pinned],
        )?;
        Ok(())
    }
    pub fn checkpoint_delete(&self, id: &str) -> Result<()> {
        self.connection
            .execute("DELETE FROM checkpoints WHERE id=?1", [id])?;
        Ok(())
    }
    pub fn checkpoint_link_turn(&self, id: &str, session: &str, seq: u64) -> Result<()> {
        self.connection.execute(
            "INSERT OR REPLACE INTO checkpoint_turns VALUES (?1,?2,?3)",
            params![id, session, seq as i64],
        )?;
        Ok(())
    }
    pub fn checkpoint_turns(&self, session: &str) -> Result<Vec<(u64, String)>> {
        let mut stmt = self.connection.prepare("SELECT turn_seq,checkpoint_id FROM checkpoint_turns WHERE session_id=?1 ORDER BY turn_seq")?;
        Ok(stmt
            .query_map([session], |row| {
                Ok((row.get::<_, i64>(0)? as u64, row.get(1)?))
            })?
            .collect::<rusqlite::Result<_>>()?)
    }
    pub fn checkpoint_settings(
        &self,
        workspace: &str,
    ) -> Result<std::collections::BTreeMap<String, Value>> {
        let mut settings = self.get_all("user")?;
        settings.extend(self.get_all(&format!("workspace:{workspace}"))?);
        Ok(settings)
    }
}
