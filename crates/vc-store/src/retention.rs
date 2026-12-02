//! Agent event retention: which stored events may move to a session's archive, and their
//! removal once the archive holds them (ARCHITECTURE 12.2).
use crate::{Result, Store};
use rusqlite::params;

/// Event kinds retention never removes: what was said, which tools ran and what they
/// returned (handoff packages and routing read the calls), what was decided, and how turns
/// and reviews ended.
pub const KEPT_KINDS: &[&str] = &[
    "userMessage",
    "assistantMessage",
    "toolStarted",
    "toolFinished",
    "permissionRequested",
    "permissionResolved",
    "turnCompleted",
    "error",
    "reviewCompleted",
    "reviewFailed",
];

/// A stored event as retention reads it: `payload` is the event's stored JSON.
#[derive(Debug, Clone)]
pub struct StoredEvent {
    pub seq: u64,
    pub ts: String,
    pub payload: String,
}

/// What one retention pass may prune.
#[derive(Debug, Clone, Copy)]
pub struct RetentionPolicy<'a> {
    /// Events stored before this RFC 3339 time (same format as stored times) are old.
    pub before: Option<&'a str>,
    /// A session keeps at most this many events.
    pub max_events: Option<u64>,
    /// The most events one pass reads.
    pub budget: usize,
}

/// Event kinds whose newest event a session keeps: the current options, the current plan
/// (handoff packages read it) and the newest start (the dashboard reads its model).
pub const LATEST_KINDS: &[&str] = &["sessionOptions", "planUpdated", "sessionStarted"];

fn quoted(kinds: &[&str]) -> String {
    kinds
        .iter()
        .map(|kind| format!("'{kind}'"))
        .collect::<Vec<_>>()
        .join(",")
}

fn kept() -> String {
    quoted(KEPT_KINDS)
}

/// The sequence numbers of a session's newest event of each `LATEST_KINDS` kind; `session`
/// is the SQL expression naming the session.
fn latest(session: &str) -> String {
    format!(
        "(SELECT MAX(seq) FROM agent_events l WHERE l.session_id={session} AND l.kind IN ({}) GROUP BY l.kind)",
        quoted(LATEST_KINDS)
    )
}

/// Sessions that are not working and cannot be continued by a driver: idle or failed, and
/// not in a mission that is still open (whose tasks may resume them).
const SETTLED: &str = "status IN ('idle','error') AND (mission_id IS NULL OR mission_id IN
    (SELECT id FROM missions WHERE status IN ('completed','failed','cancelled')))";

impl Store {
    /// The events one retention pass may archive, by session. Never: a kind in
    /// `KEPT_KINDS`, anything of the newest turn (from the newest prompt on), the newest
    /// event of a `LATEST_KINDS` kind, or any event of a session that is not settled.
    pub fn retention_candidates(
        &self,
        policy: RetentionPolicy<'_>,
    ) -> Result<Vec<(String, Vec<StoredEvent>)>> {
        if policy.before.is_none() && policy.max_events.is_none() {
            return Ok(Vec::new());
        }
        let kept = kept();
        let max = policy.max_events.map(|max| max.min(i64::MAX as u64) as i64);
        let sessions = self
            .connection
            .prepare(&format!(
                "WITH s AS (SELECT id, updated_at, last_seq - archived_events AS stored,
                   (SELECT MAX(seq) FROM agent_events WHERE session_id=agent_sessions.id AND kind='userMessage') AS turn
                   FROM agent_sessions WHERE {SETTLED})
                 SELECT id, stored, turn FROM s WHERE turn IS NOT NULL AND EXISTS (
                   SELECT 1 FROM agent_events e WHERE e.session_id=s.id AND e.seq<s.turn
                     AND e.seq NOT IN {latest} AND e.kind NOT IN ({kept})
                     AND ((?1 IS NOT NULL AND e.ts<?1) OR (?2 IS NOT NULL AND s.stored>?2)))
                 ORDER BY updated_at, id LIMIT 50",
                latest = latest("s.id")
            ))?
            .query_map(params![policy.before, max], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, i64>(2)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut budget = policy.budget;
        let mut found = Vec::new();
        for (id, stored, turn) in sessions {
            if budget == 0 {
                break;
            }
            let mut excess = max.map_or(0, |max| (stored - max).max(0));
            let mut statement = self.connection.prepare_cached(&format!(
                "SELECT seq, ts, payload_json FROM agent_events WHERE session_id=?1 AND seq<?2
                 AND seq NOT IN {latest} AND kind NOT IN ({kept}) ORDER BY seq LIMIT ?3",
                latest = latest("?1")
            ))?;
            let rows = statement.query_map(params![id, turn, budget as i64], |row| {
                Ok(StoredEvent {
                    seq: row.get::<_, i64>(0)? as u64,
                    ts: row.get(1)?,
                    payload: row.get(2)?,
                })
            })?;
            let mut events = Vec::new();
            for event in rows {
                let event = event?;
                let old = policy
                    .before
                    .is_some_and(|before| event.ts.as_str() < before);
                // Events come oldest first: the first one that is neither old nor over the
                // count ends the session's share.
                if !old && excess == 0 {
                    break;
                }
                excess = (excess - 1).max(0);
                events.push(event);
            }
            budget -= events.len();
            if !events.is_empty() {
                found.push((id, events));
            }
        }
        Ok(found)
    }

    /// Deletes archived events, in one transaction that checks again that the session is
    /// settled; returns how many were deleted (0 when it no longer is).
    pub fn retention_delete(&mut self, session: &str, seqs: &[u64]) -> Result<usize> {
        let tx = self
            .connection
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let settled: bool = tx.query_row(
            &format!("SELECT EXISTS(SELECT 1 FROM agent_sessions WHERE id=?1 AND {SETTLED})"),
            [session],
            |row| row.get(0),
        )?;
        if !settled {
            return Ok(0);
        }
        let deleted = tx.execute(
            &format!(
                "DELETE FROM agent_events WHERE session_id=?1 AND kind NOT IN ({})
                 AND seq NOT IN {} AND seq IN (SELECT value FROM json_each(?2))",
                kept(),
                latest("?1")
            ),
            params![session, serde_json::to_string(seqs)?],
        )?;
        tx.execute(
            "UPDATE agent_sessions SET archived_events=archived_events+?2 WHERE id=?1",
            params![session, deleted as i64],
        )?;
        tx.commit()?;
        Ok(deleted)
    }

    /// The ids of every stored session (to find archive files whose session was deleted).
    pub fn agent_session_ids(&self) -> Result<std::collections::HashSet<String>> {
        Ok(self
            .connection
            .prepare("SELECT id FROM agent_sessions")?
            .query_map([], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?)
    }
}
