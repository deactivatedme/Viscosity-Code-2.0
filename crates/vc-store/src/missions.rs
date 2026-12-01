use crate::{Result, Store, timestamp};
use rusqlite::{OptionalExtension, Row, TransactionBehavior, params};
use serde::{Serialize, de::DeserializeOwned};
use vc_protocol::*;

fn json(value: &impl Serialize) -> Result<String> {
    Ok(serde_json::to_string(value)?)
}
fn field<T: DeserializeOwned>(row: &Row<'_>, index: usize) -> rusqlite::Result<T> {
    parse(row.get::<_, String>(index)?, index)
}
fn optional<T: DeserializeOwned>(row: &Row<'_>, index: usize) -> rusqlite::Result<Option<T>> {
    row.get::<_, Option<String>>(index)?
        .map(|value| parse(value, index))
        .transpose()
}
fn parse<T: DeserializeOwned>(value: String, index: usize) -> rusqlite::Result<T> {
    serde_json::from_str(&value).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(
            index,
            rusqlite::types::Type::Text,
            Box::new(error),
        )
    })
}
fn label(value: &impl Serialize) -> Result<String> {
    Ok(json(value)?.trim_matches('"').to_owned())
}
fn state<T: DeserializeOwned>(row: &Row<'_>, index: usize) -> rusqlite::Result<T> {
    parse(format!("\"{}\"", row.get::<_, String>(index)?), index)
}

pub(crate) const SELECT: &str = "SELECT m.*, (SELECT count(*) FROM mission_tasks WHERE mission_id=m.id AND status='merged'), (SELECT count(*) FROM mission_tasks WHERE mission_id=m.id) FROM missions m";
pub(crate) fn mission(row: &Row<'_>) -> rusqlite::Result<Mission> {
    Ok(Mission {
        id: row.get(0)?,
        workspace_id: row.get(1)?,
        title: row.get(2)?,
        goal: row.get(3)?,
        status: state(row, 4)?,
        base_ref: row.get(5)?,
        base_sha: row.get(6)?,
        integration_branch: row.get(7)?,
        integration_worktree: row.get(8)?,
        crew: field(row, 9)?,
        options: field(row, 10)?,
        plan_raw: row.get(11)?,
        error: row.get(12)?,
        created_at: row.get(13)?,
        updated_at: row.get(14)?,
        planner_session_id: row.get(15)?,
        finish_action: optional(row, 16)?,
        merged: row.get(17)?,
        total: row.get(18)?,
    })
}
/// The `spec_json` column: what was added to a task after migration 0004.
#[derive(serde::Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct TaskExtra {
    #[serde(default)]
    spec: MissionTaskSpec,
    #[serde(default)]
    auto_retries: u32,
    #[serde(default)]
    out_of_scope: Vec<String>,
    #[serde(default)]
    out_of_scope_accepted: bool,
    #[serde(default)]
    previous_sessions: Vec<String>,
}

pub(crate) fn task(row: &Row<'_>) -> rusqlite::Result<MissionTask> {
    let extra: TaskExtra = field(row, 25)?;
    Ok(MissionTask {
        key: row.get(1)?,
        position: row.get(2)?,
        title: row.get(3)?,
        description: row.get(4)?,
        depends_on: field(row, 5)?,
        files: field(row, 6)?,
        status: state(row, 7)?,
        round: row.get(8)?,
        implementer_index: row.get(9)?,
        session_id: row.get(10)?,
        review_session_id: row.get(11)?,
        worktree_path: row.get(12)?,
        branch: row.get(13)?,
        commit_sha: row.get(14)?,
        merge_sha: row.get(15)?,
        validation: optional(row, 16)?,
        review: optional(row, 17)?,
        error: row.get(18)?,
        started_at: row.get(19)?,
        finished_at: row.get(20)?,
        base_sha: row.get(21)?,
        summary: row.get(22)?,
        waiting_for_permission: row.get(23)?,
        conflicts: field(row, 24)?,
        spec: extra.spec,
        auto_retries: extra.auto_retries,
        out_of_scope: extra.out_of_scope,
        out_of_scope_accepted: extra.out_of_scope_accepted,
        previous_sessions: extra.previous_sessions,
    })
}
fn crew(row: &Row<'_>) -> rusqlite::Result<CrewRecord> {
    Ok(CrewRecord {
        id: row.get(0)?,
        name: row.get(1)?,
        crew: field(row, 2)?,
        created_at: row.get(3)?,
        updated_at: row.get(4)?,
    })
}

impl Store {
    pub fn crews(&self) -> Result<Vec<CrewRecord>> {
        Ok(self
            .connection
            .prepare("SELECT * FROM crews ORDER BY name")?
            .query_map([], crew)?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn crew_save(&self, id: &str, name: &str, value: &Crew) -> Result<CrewRecord> {
        Ok(self.connection.query_row("INSERT INTO crews VALUES (?1,?2,?3,?4,?4)
             ON CONFLICT(id) DO UPDATE SET name=excluded.name,crew_json=excluded.crew_json,updated_at=excluded.updated_at RETURNING *",
             params![id,name,json(value)?,timestamp()],crew)?)
    }

    pub fn crew_delete(&self, id: &str) -> Result<bool> {
        Ok(self
            .connection
            .execute("DELETE FROM crews WHERE id=?1", [id])?
            != 0)
    }

    pub fn missions(&self, workspace: &str) -> Result<Vec<Mission>> {
        Ok(self
            .connection
            .prepare(&format!(
                "{SELECT} WHERE workspace_id=?1 ORDER BY updated_at DESC,id"
            ))?
            .query_map([workspace], mission)?
            .collect::<rusqlite::Result<_>>()?)
    }

    /// Missions that can still wait on the user, in every workspace.
    pub fn open_missions(&self) -> Result<Vec<Mission>> {
        Ok(self
            .connection
            .prepare(&format!(
                "{SELECT} WHERE finish_action IS NULL AND status IN ('awaiting_plan_approval','running','paused','needs_attention') ORDER BY updated_at DESC,id"
            ))?
            .query_map([], mission)?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn recoverable_missions(&self) -> Result<Vec<Mission>> {
        Ok(self
            .connection
            .prepare(&format!(
                "{SELECT} WHERE status IN ('planning','running','paused')"
            ))?
            .query_map([], mission)?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn mission_get(&self, id: &str) -> Result<Option<MissionDetails>> {
        let Some(mission) = self
            .connection
            .query_row(&format!("{SELECT} WHERE m.id=?1"), [id], mission)
            .optional()?
        else {
            return Ok(None);
        };
        let tasks = self
            .connection
            .prepare("SELECT * FROM mission_tasks WHERE mission_id=?1 ORDER BY position")?
            .query_map([id], task)?
            .collect::<rusqlite::Result<_>>()?;
        let mut log: Vec<_> = self.connection.prepare("SELECT seq,ts,task_key,kind,message FROM mission_log WHERE mission_id=?1 ORDER BY seq DESC LIMIT 200")?
            .query_map([id], |r| Ok(MissionEntry{seq:r.get::<_, i64>(0)? as u64,ts:r.get(1)?,task_key:r.get(2)?,kind:r.get(3)?,message:r.get(4)?}))?
            .collect::<rusqlite::Result<_>>()?;
        log.reverse();
        Ok(Some(MissionDetails {
            mission,
            tasks,
            log,
        }))
    }

    pub fn mission_passport(&self, id: &str, key: &str) -> Result<Option<MissionPassport>> {
        Ok(self.connection.query_row("SELECT passport_json FROM mission_log WHERE mission_id=?1 AND task_key=?2 AND passport_json IS NOT NULL ORDER BY seq DESC LIMIT 1",
            [id,key],|row| field(row,0)).optional()?)
    }

    pub fn mission_delete(&self, id: &str) -> Result<()> {
        self.connection
            .execute("DELETE FROM missions WHERE id=?1", [id])?;
        Ok(())
    }

    pub fn mission_save(
        &mut self,
        m: &Mission,
        tasks: &[MissionTask],
        entry: &mut MissionEntry,
        passport: Option<&MissionPassport>,
    ) -> Result<()> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute("INSERT INTO missions VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17)
            ON CONFLICT(id) DO UPDATE SET status=excluded.status, plan_raw=excluded.plan_raw,error=excluded.error,
            updated_at=excluded.updated_at,planner_session_id=excluded.planner_session_id, finish_action=excluded.finish_action",
            params![m.id,m.workspace_id,m.title,m.goal,label(&m.status)?,m.base_ref,m.base_sha,m.integration_branch,m.integration_worktree,
            json(&m.crew)?,json(&m.options)?,m.plan_raw,m.error,m.created_at,m.updated_at,m.planner_session_id,m.finish_action.as_ref().map(json).transpose()?])?;
        tx.execute("DELETE FROM mission_tasks WHERE mission_id=?1", [&m.id])?;
        for t in tasks {
            let extra = TaskExtra {
                spec: t.spec.clone(),
                auto_retries: t.auto_retries,
                out_of_scope: t.out_of_scope.clone(),
                out_of_scope_accepted: t.out_of_scope_accepted,
                previous_sessions: t.previous_sessions.clone(),
            };
            tx.execute("INSERT INTO mission_tasks VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22,?23,?24,?25,?26)",
                params![m.id,t.key,t.position,t.title,t.description,json(&t.depends_on)?,json(&t.files)?,label(&t.status)?,t.round,
                t.implementer_index,t.session_id,t.review_session_id,t.worktree_path,t.branch,t.commit_sha,t.merge_sha,
                t.validation.as_ref().map(json).transpose()?,t.review.as_ref().map(json).transpose()?,t.error,t.started_at,t.finished_at,t.base_sha,t.summary,
                t.waiting_for_permission,json(&t.conflicts)?,json(&extra)?])?;
        }
        entry.seq = tx.query_row(
            "SELECT coalesce(max(seq),0)+1 FROM mission_log WHERE mission_id=?1",
            [&m.id],
            |r| r.get::<_, i64>(0),
        )? as u64;
        tx.execute(
            "INSERT INTO mission_log VALUES (?1,?2,?3,?4,?5,?6,?7)",
            params![
                m.id,
                entry.seq as i64,
                entry.ts,
                entry.task_key,
                entry.kind,
                entry.message,
                passport.map(json).transpose()?
            ],
        )?;
        tx.commit()?;
        Ok(())
    }
}
