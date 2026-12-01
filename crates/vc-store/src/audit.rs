//! The audit record: append-only rows, redacted on the way in, pruned only by retention.
use super::{Result, Store, StoreError, timestamp};
use chrono::{DateTime, SecondsFormat, Utc};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::Value;
use vc_protocol::{AuditEntry, AuditQuery, AuditResult};

/// One decision to record. `detail` is scrubbed by the store, whoever wrote it.
#[derive(Clone, Debug)]
pub struct AuditRecord {
    pub actor: String,
    pub action: String,
    pub subject: String,
    pub decision: String,
    pub detail: Value,
    pub session_id: Option<String>,
    pub workspace_id: Option<String>,
}

impl AuditRecord {
    pub fn new(actor: &str, action: &str, subject: &str, decision: &str, detail: Value) -> Self {
        Self {
            actor: actor.into(),
            action: action.into(),
            subject: subject.into(),
            decision: decision.into(),
            detail,
            session_id: None,
            workspace_id: None,
        }
    }
    pub fn session(mut self, session: &str, workspace: &str) -> Self {
        self.session_id = Some(session.into());
        self.workspace_id = Some(workspace.into());
        self
    }
}

pub(crate) fn append(connection: &Connection, record: &AuditRecord) -> Result<()> {
    let detail = vc_secrets::scrub_value(record.detail.clone());
    connection.execute(
        "INSERT INTO audit_log(ts,actor,action,subject,decision,detail_json,session_id,workspace_id)
         VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
        params![
            timestamp(),
            record.actor,
            record.action,
            vc_secrets::scrub(&record.subject),
            record.decision,
            serde_json::to_string(&detail)?,
            record.session_id,
            record.workspace_id
        ],
    )?;
    Ok(())
}

/// An RFC 3339 bound in the stored form (UTC, nanoseconds), so text order is time order.
/// A bound that does not parse is refused rather than dropped, which would widen the query.
fn bound(name: &str, value: Option<&str>) -> Result<Option<String>> {
    value
        .map(|value| {
            DateTime::parse_from_rfc3339(value.trim())
                .map(|time| {
                    time.with_timezone(&Utc)
                        .to_rfc3339_opts(SecondsFormat::Nanos, true)
                })
                .map_err(|_| {
                    StoreError::InvalidQuery(format!("{name} must be an RFC 3339 time: {value}"))
                })
        })
        .transpose()
}

/// Marks a stored detail that no longer parses instead of showing it as empty.
fn detail(stored: &str) -> Value {
    serde_json::from_str(stored).unwrap_or_else(|error| {
        serde_json::json!({"unreadable": format!("The stored detail is not valid JSON: {error}")})
    })
}

const SELECT: &str =
    "SELECT id,ts,actor,action,subject,decision,detail_json,session_id,workspace_id
 FROM audit_log
 WHERE (?1 IS NULL OR action IN (SELECT value FROM json_each(?1)))
 AND (?2 IS NULL OR actor=?2 OR (?2='guest' AND actor LIKE 'guest:%'))
 AND (?3 IS NULL OR ts>=?3) AND (?4 IS NULL OR ts<?4)
 AND (?5 IS NULL OR instr(lower(action||' '||subject||' '||decision||' '||detail_json),lower(?5))>0)
 AND (?6 IS NULL OR session_id=?6)
 AND (?7 IS NULL OR id<?7)
 ORDER BY id DESC LIMIT ?8";

impl Store {
    pub fn audit(&self, record: &AuditRecord) -> Result<()> {
        append(&self.connection, record)
    }

    /// Newest first, `limit + 1` read to tell whether another page exists.
    pub fn audit_query(&self, query: &AuditQuery, limit: Option<u32>) -> Result<AuditResult> {
        // The caller bounds the page; `None` reads every matching row.
        let limit = limit.map_or(u32::MAX - 1, |limit| limit.max(1)) as usize;
        let from = bound("from", query.from.as_deref())?;
        let to = bound("to", query.to.as_deref())?;
        let actions = query
            .actions
            .as_ref()
            .filter(|actions| !actions.is_empty())
            .map(serde_json::to_string)
            .transpose()?;
        let text = query
            .text
            .as_deref()
            .map(str::trim)
            .filter(|text| !text.is_empty());
        let mut statement = self.connection.prepare(SELECT)?;
        let mut entries = statement
            .query_map(
                params![
                    actions,
                    query.actor.as_deref().filter(|actor| !actor.is_empty()),
                    from,
                    to,
                    text,
                    query.session_id,
                    query.before_id,
                    (limit as u64 + 1).min(i64::MAX as u64) as i64
                ],
                |row| {
                    let stored: String = row.get(6)?;
                    Ok(AuditEntry {
                        id: row.get(0)?,
                        ts: row.get(1)?,
                        actor: row.get(2)?,
                        action: row.get(3)?,
                        subject: row.get(4)?,
                        decision: row.get(5)?,
                        detail: detail(&stored),
                        session_id: row.get(7)?,
                        workspace_id: row.get(8)?,
                    })
                },
            )?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let has_more = entries.len() > limit;
        entries.truncate(limit);
        Ok(AuditResult { entries, has_more })
    }

    /// Row count and oldest timestamp.
    pub fn audit_size(&self) -> Result<(u64, Option<String>)> {
        Ok(self
            .connection
            .query_row("SELECT count(*),min(ts) FROM audit_log", [], |row| {
                Ok((row.get::<_, i64>(0)? as u64, row.get(1)?))
            })?)
    }

    /// Removes rows older than `days` and all but the newest `max_rows`. Returns how many.
    pub fn audit_prune(&self, days: u32, max_rows: u64) -> Result<usize> {
        let cutoff = (Utc::now() - chrono::Duration::days(days.into()))
            .to_rfc3339_opts(SecondsFormat::Nanos, true);
        let mut removed = self
            .connection
            .execute("DELETE FROM audit_log WHERE ts<?1", [cutoff])?;
        let keep_from: Option<i64> = self
            .connection
            .query_row(
                "SELECT id FROM audit_log ORDER BY id DESC LIMIT 1 OFFSET ?1",
                [max_rows.saturating_sub(1).min(i64::MAX as u64) as i64],
                |row| row.get(0),
            )
            .optional()?;
        if let Some(id) = keep_from {
            removed += self
                .connection
                .execute("DELETE FROM audit_log WHERE id<?1", [id])?;
        }
        Ok(removed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn appends_redacts_filters_pages_and_prunes() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path().join("db")).unwrap();
        vc_secrets::remember("audit-store-fixture-secret");
        store
            .audit(
                &AuditRecord::new(
                    "user",
                    "agent.permission",
                    "session",
                    "deny",
                    json!({"tool":"Bash","input":{"command":"echo audit-store-fixture-secret","apiKey":"x"}}),
                )
                .session("s1", "w1"),
            )
            .unwrap();
        for n in 0..4 {
            store
                .audit(&AuditRecord::new(
                    if n % 2 == 0 { "host" } else { "guest:g1" },
                    "git.discard",
                    "/repo",
                    "executed",
                    json!({"n": n}),
                ))
                .unwrap();
        }
        let all = store.audit_query(&AuditQuery::default(), Some(2)).unwrap();
        assert_eq!(all.entries.len(), 2);
        assert!(all.has_more);
        assert_eq!(all.entries[0].detail, json!({"n":3}));
        let next = store
            .audit_query(
                &AuditQuery {
                    before_id: Some(all.entries[1].id),
                    ..Default::default()
                },
                Some(10),
            )
            .unwrap();
        assert_eq!(next.entries.len(), 3);
        assert!(!next.has_more);
        let denied = &next.entries[2];
        assert_eq!(denied.session_id.as_deref(), Some("s1"));
        assert_eq!(
            denied.detail,
            json!({"tool":"Bash","input":{"command":"echo [redacted]","apiKey":"[redacted]"}})
        );
        let query = |query: AuditQuery| store.audit_query(&query, None).unwrap().entries.len();
        assert_eq!(
            query(AuditQuery {
                actor: Some("guest".into()),
                ..Default::default()
            }),
            2
        );
        assert_eq!(
            query(AuditQuery {
                actions: Some(vec!["agent.permission".into()]),
                text: Some("BASH".into()),
                ..Default::default()
            }),
            1
        );
        assert_eq!(
            query(AuditQuery {
                session_id: Some("s1".into()),
                from: Some("2000-01-01T00:00:00+02:00".into()),
                to: Some("2999-01-01T00:00:00Z".into()),
                ..Default::default()
            }),
            1
        );
        assert_eq!(
            query(AuditQuery {
                to: Some("2000-01-01T00:00:00Z".into()),
                ..Default::default()
            }),
            0
        );
        // Rows are never changed.
        assert!(
            store
                .connection
                .execute("UPDATE audit_log SET decision='allow'", [])
                .is_err()
        );
        store
            .connection
            .execute(
                "INSERT INTO audit_log(ts,actor,action,subject,decision) VALUES('2001-01-01T00:00:00.000000000Z','user','old','x','allow')",
                [],
            )
            .unwrap();
        // A bound that does not parse is refused, not dropped.
        assert!(matches!(
            store.audit_query(
                &AuditQuery {
                    to: Some("2026-13-01".into()),
                    ..Default::default()
                },
                None
            ),
            Err(StoreError::InvalidQuery(_))
        ));
        assert_eq!(store.audit_prune(30, 3).unwrap(), 3);
        assert_eq!(store.audit_size().unwrap().0, 3);
        // A corrupt stored detail is marked as such, not shown as empty.
        store
            .connection
            .execute(
                "INSERT INTO audit_log(ts,actor,action,subject,decision,detail_json) VALUES('2999-01-01T00:00:00.000000000Z','user','x','x','allow','{broken')",
                [],
            )
            .unwrap();
        let newest = store.audit_query(&AuditQuery::default(), Some(1)).unwrap();
        assert!(newest.entries[0].detail["unreadable"].is_string());
    }
}
