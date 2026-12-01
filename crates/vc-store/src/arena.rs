use super::{Result, Store, timestamp};
use rusqlite::{OptionalExtension, Row, params};
use std::collections::BTreeMap;
use vc_protocol::{ArenaContestant, ArenaDetails, ArenaScore, ArenaSummary};

const SUMMARY: &str = "id,workspace_id,prompt,base_sha,validation_json,status,created_at,finished_at,picked_contestant,pick_note";
pub(crate) const CONTESTANTS: &str = "idx,adapter_id,adapter_name,model,permission_mode,session_id,worktree_path,branch,commit_sha,status,error,duration_ms,files_changed,additions,deletions,validation_json,usage_json";
fn read_json<T: serde::de::DeserializeOwned>(
    row: &Row<'_>,
    index: usize,
) -> rusqlite::Result<Option<T>> {
    row.get::<_, Option<String>>(index)?
        .map(|value| serde_json::from_str(&value))
        .transpose()
        .map_err(|error| {
            rusqlite::Error::FromSqlConversionFailure(
                index,
                rusqlite::types::Type::Text,
                Box::new(error),
            )
        })
}
fn summary(row: &Row<'_>) -> rusqlite::Result<ArenaSummary> {
    Ok(ArenaSummary {
        id: row.get(0)?,
        workspace_id: row.get(1)?,
        prompt: row.get(2)?,
        base_sha: row.get(3)?,
        validation: read_json(row, 4)?,
        status: row.get(5)?,
        created_at: row.get(6)?,
        finished_at: row.get(7)?,
        picked_contestant: row.get(8)?,
        pick_note: row.get(9)?,
    })
}
pub(crate) fn contestant(row: &Row<'_>) -> rusqlite::Result<ArenaContestant> {
    Ok(ArenaContestant {
        idx: row.get(0)?,
        adapter_id: row.get(1)?,
        adapter_name: row.get(2)?,
        model: row.get(3)?,
        permission_mode: row.get(4)?,
        session_id: row.get(5)?,
        worktree_path: row.get(6)?,
        branch: row.get(7)?,
        commit_sha: row.get(8)?,
        status: row.get(9)?,
        error: row.get(10)?,
        duration_ms: row.get::<_, Option<i64>>(11)?.map(|value| value as u64),
        files_changed: row.get(12)?,
        additions: row.get(13)?,
        deletions: row.get(14)?,
        validation: read_json(row, 15)?,
        usage: read_json(row, 16)?,
    })
}
impl Store {
    pub fn arena_list(&self, workspace: Option<&str>) -> Result<Vec<ArenaSummary>> {
        let mut statement=self.connection.prepare(&format!("SELECT {SUMMARY} FROM arenas WHERE (?1 IS NULL OR workspace_id=?1) ORDER BY created_at DESC,id DESC"))?;
        Ok(statement
            .query_map([workspace], summary)?
            .collect::<rusqlite::Result<_>>()?)
    }
    pub fn arena_get(&self, id: &str) -> Result<Option<ArenaDetails>> {
        let Some(arena) = self
            .connection
            .query_row(
                &format!("SELECT {SUMMARY} FROM arenas WHERE id=?1"),
                [id],
                summary,
            )
            .optional()?
        else {
            return Ok(None);
        };
        let mut statement = self.connection.prepare(&format!(
            "SELECT {CONTESTANTS} FROM arena_contestants WHERE arena_id=?1 ORDER BY idx"
        ))?;
        Ok(Some(ArenaDetails {
            arena,
            contestants: statement
                .query_map([id], contestant)?
                .collect::<rusqlite::Result<_>>()?,
        }))
    }
    pub fn arena_active_in(&self, workspace: Option<&str>) -> Result<bool> {
        Ok(self.connection.query_row("SELECT EXISTS(SELECT 1 FROM arenas WHERE status='running' AND (?1 IS NULL OR workspace_id=?1))",[workspace],|row|row.get(0))?)
    }
    pub fn arena_running(&self, id: &str) -> Result<bool> {
        Ok(self.connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM arenas WHERE id=?1 AND status='running')",
            [id],
            |row| row.get(0),
        )?)
    }
    pub fn arena_insert(&self, details: &ArenaDetails) -> Result<()> {
        let tx = self.connection.unchecked_transaction()?;
        let arena = &details.arena;
        tx.execute(
            &format!("INSERT INTO arenas ({SUMMARY}) VALUES (?1,?2,?3,?4,?5,?6,?7,NULL,NULL,NULL)"),
            params![
                arena.id,
                arena.workspace_id,
                arena.prompt,
                arena.base_sha,
                arena
                    .validation
                    .as_ref()
                    .map(serde_json::to_string)
                    .transpose()?,
                arena.status,
                arena.created_at,
            ],
        )?;
        for item in &details.contestants {
            tx.execute("INSERT INTO arena_contestants (arena_id,idx,adapter_id,adapter_name,model,permission_mode,session_id,worktree_path,branch,status)
                VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,'running')",params![
                    arena.id,item.idx,item.adapter_id,item.adapter_name,item.model,item.permission_mode,item.session_id,item.worktree_path,item.branch,
                ])?;
        }
        tx.commit()?;
        Ok(())
    }
    pub fn arena_finish_contestant(&self, id: &str, item: &ArenaContestant) -> Result<bool> {
        let tx = self.connection.unchecked_transaction()?;
        let changed = tx.execute(
            "UPDATE arena_contestants SET model=?3,commit_sha=?4,status=?5,error=?6,duration_ms=?7,
            files_changed=?8,additions=?9,deletions=?10,validation_json=?11,usage_json=?12
            WHERE arena_id=?1 AND idx=?2 AND status='running'",
            params![
                id,
                item.idx,
                item.model,
                item.commit_sha,
                item.status,
                item.error,
                item.duration_ms.map(|value| value as i64),
                item.files_changed,
                item.additions,
                item.deletions,
                item.validation
                    .as_ref()
                    .map(serde_json::to_string)
                    .transpose()?,
                item.usage.as_ref().map(serde_json::to_string).transpose()?,
            ],
        )?;
        if changed > 0 {
            tx.execute("UPDATE arenas SET status='completed',finished_at=?2 WHERE id=?1 AND status='running'
                AND NOT EXISTS(SELECT 1 FROM arena_contestants WHERE arena_id=?1 AND status='running')",params![id,timestamp()])?;
        }
        tx.commit()?;
        Ok(changed > 0)
    }
    pub fn arena_cancel(&self, id: &str) -> Result<()> {
        let tx = self.connection.unchecked_transaction()?;
        tx.execute("UPDATE arena_contestants SET status='cancelled',error='Cancelled by user' WHERE arena_id=?1 AND status='running'",[id])?;
        tx.execute(
            "UPDATE arenas SET status='cancelled',finished_at=?2 WHERE id=?1 AND status='running'",
            params![id, timestamp()],
        )?;
        tx.commit()?;
        Ok(())
    }
    pub fn arena_interrupt(&self) -> Result<()> {
        let tx = self.connection.unchecked_transaction()?;
        tx.execute("UPDATE arena_contestants SET status='failed',error='The arena host was closed' WHERE status='running'",[])?;
        tx.execute(
            "UPDATE arenas SET status='completed',finished_at=?1 WHERE status='running'",
            [timestamp()],
        )?;
        tx.commit()?;
        Ok(())
    }
    pub fn arena_pick(&self, id: &str, index: u32, note: Option<String>) -> Result<()> {
        self.connection.execute(
            "UPDATE arenas SET picked_contestant=?2,pick_note=?3 WHERE id=?1",
            params![id, index, note],
        )?;
        Ok(())
    }
    pub fn arena_merged(&self, id: &str, index: u32, sha: &str) -> Result<()> {
        self.connection.execute(
            "UPDATE arena_contestants SET merge_sha=?3 WHERE arena_id=?1 AND idx=?2",
            params![id, index, sha],
        )?;
        Ok(())
    }
    pub fn arena_removed_worktree(&self, id: &str, index: u32) -> Result<()> {
        self.connection.execute(
            "UPDATE arena_contestants SET worktree_path=NULL WHERE arena_id=?1 AND idx=?2",
            params![id, index],
        )?;
        Ok(())
    }
    pub fn arena_scoreboard(&self, workspace: Option<&str>) -> Result<Vec<ArenaScore>> {
        #[derive(Default)]
        struct Counts {
            completed: bool,
            validation: bool,
            passed: bool,
            picked: bool,
        }
        struct Group {
            label: String,
            counts: BTreeMap<String, Counts>,
            durations: Vec<u64>,
        }
        let mut grouped: BTreeMap<(String, Option<String>), Group> = BTreeMap::new();
        for arena in self.arena_list(workspace)? {
            let Some(details) = self.arena_get(&arena.id)? else {
                continue;
            };
            for item in details.contestants {
                let group = grouped
                    .entry((item.adapter_id, item.model))
                    .or_insert_with(|| Group {
                        label: item.adapter_name,
                        counts: BTreeMap::new(),
                        durations: vec![],
                    });
                let counts = group.counts.entry(arena.id.clone()).or_default();
                counts.completed |= item.status == "completed";
                counts.validation |= arena.validation.is_some();
                counts.passed |= item
                    .validation
                    .is_some_and(|value| value.exit_code == Some(0) && !value.timed_out);
                counts.picked |= arena.picked_contestant == Some(item.idx);
                if let Some(duration) = item.duration_ms {
                    group.durations.push(duration);
                }
            }
        }
        Ok(grouped
            .into_iter()
            .map(|((adapter_id, model), mut group)| {
                group.durations.sort_unstable();
                let n = group.durations.len();
                let median_duration_ms = (n > 0).then(|| {
                    (group.durations[(n - 1) / 2] as f64 + group.durations[n / 2] as f64) / 2.0
                });
                ArenaScore {
                    adapter_id,
                    adapter_name: group.label,
                    model,
                    arenas_entered: group.counts.len() as u32,
                    completed: group
                        .counts
                        .values()
                        .filter(|count| count.completed)
                        .count() as u32,
                    validation_runs: group
                        .counts
                        .values()
                        .filter(|count| count.validation)
                        .count() as u32,
                    validation_passed: group.counts.values().filter(|count| count.passed).count()
                        as u32,
                    picked: group.counts.values().filter(|count| count.picked).count() as u32,
                    median_duration_ms,
                }
            })
            .collect())
    }
}
