//! Devin cloud sessions this host tracks (migration 0016).
use crate::{Result, Store, timestamp};
use rusqlite::{OptionalExtension, Row, params};
use vc_protocol::*;

/// How long a messaged session that still reports itself settled is asked again.
const WAKE_MINUTES: i64 = 10;

const COLUMNS: &str = "id,account_id,session_id,url,title,prompt,status,status_detail,acus_consumed,pull_requests,created_at,updated_at,polled_at,poll_error,acus_provenance";

fn session(row: &Row<'_>) -> rusqlite::Result<DevinSession> {
    let status: String = row.get(6)?;
    let status_detail: Option<String> = row.get(7)?;
    let acus_consumed: Option<f64> = row.get(8)?;
    let pull_requests = serde_json::from_str(&row.get::<_, String>(9)?).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(9, rusqlite::types::Type::Text, Box::new(e))
    })?;
    Ok(DevinSession {
        id: row.get(0)?,
        account_id: row.get(1)?,
        session_id: row.get(2)?,
        url: row.get(3)?,
        title: row.get(4)?,
        prompt: row.get(5)?,
        lifecycle: devin_lifecycle(&status, status_detail.as_deref()),
        status,
        status_detail,
        environment: DEVIN_ENVIRONMENT.into(),
        // The only provenance this table is ever written with.
        acus_provenance: row
            .get::<_, Option<String>>(14)?
            .map(|_| Provenance::Reported),
        acus_consumed,
        pull_requests,
        created_at: row.get(10)?,
        updated_at: row.get(11)?,
        structured_output: None,
        polled_at: row.get(12)?,
        poll_error: row.get(13)?,
    })
}
/// The time stamp to pass as `asked_at`, taken just before a request is sent.
pub fn now() -> String {
    timestamp()
}
impl Store {
    /// Tracked sessions, newest first.
    pub fn devin_sessions(&self) -> Result<Vec<DevinSession>> {
        Ok(self
            .connection
            .prepare(&format!(
                "SELECT {COLUMNS} FROM devin_sessions ORDER BY tracked_at DESC, id"
            ))?
            .query_map([], session)?
            .collect::<rusqlite::Result<_>>()?)
    }
    /// Tracked sessions of enabled accounts whose last status may still change by itself, or
    /// that the user messaged in the last few minutes.
    pub fn devin_active(&self) -> Result<Vec<DevinSession>> {
        let since = (chrono::Utc::now() - chrono::Duration::minutes(WAKE_MINUTES))
            .to_rfc3339_opts(chrono::SecondsFormat::Nanos, true);
        Ok(self
            .connection
            .prepare(&format!(
                "SELECT {COLUMNS},COALESCE(woken_at>?1,0) FROM devin_sessions WHERE account_id IN
                 (SELECT id FROM provider_accounts WHERE enabled=1) ORDER BY tracked_at, id"
            ))?
            .query_map([since], |row| Ok((session(row)?, row.get::<_, bool>(15)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?
            .into_iter()
            .filter(|(session, woken)| {
                *woken || !devin_settled(&session.status, session.status_detail.as_deref())
            })
            .map(|(session, _)| session)
            .collect())
    }
    /// The user messaged a tracked session: poll it even while it still reports itself settled.
    pub fn devin_wake(&self, account: &str, id: &str) -> Result<()> {
        self.connection.execute(
            "UPDATE devin_sessions SET woken_at=?3 WHERE account_id=?1 AND session_id=?2",
            params![account, id, timestamp()],
        )?;
        Ok(())
    }
    pub fn devin_session(&self, account: &str, id: &str) -> Result<Option<DevinSession>> {
        Ok(self
            .connection
            .query_row(
                &format!(
                    "SELECT {COLUMNS} FROM devin_sessions WHERE account_id=?1 AND session_id=?2"
                ),
                [account, id],
                session,
            )
            .optional()?)
    }
    /// Starts tracking a session as the vendor just reported it, or records that answer for
    /// one already tracked. `confirmed` marks a session this app created at the user's cost.
    /// `asked_at` is when the request that brought the answer was sent (see [`now`]): an answer
    /// to an older request than the stored one is not kept, and the stored row is returned.
    pub fn devin_track(
        &self,
        seen: &DevinSession,
        confirmed: bool,
        asked_at: &str,
    ) -> Result<DevinSession> {
        // An answer that shows the session active or ended ends the wake; a settled one that a
        // message may still resume keeps it.
        let awake = devin_settled(&seen.status, seen.status_detail.as_deref())
            && !devin_final(&seen.status);
        self.connection.execute(
            "INSERT INTO devin_sessions (id,account_id,session_id,url,title,prompt,status,status_detail,acus_consumed,pull_requests,created_at,updated_at,polled_at,confirmed_at,tracked_at,acus_provenance)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?17,?15)
             ON CONFLICT(account_id,session_id) DO UPDATE SET url=excluded.url,title=excluded.title,
               prompt=COALESCE(excluded.prompt,prompt),status=excluded.status,status_detail=excluded.status_detail,
               acus_consumed=excluded.acus_consumed,acus_provenance=excluded.acus_provenance,pull_requests=excluded.pull_requests,created_at=excluded.created_at,
               updated_at=excluded.updated_at,polled_at=excluded.polled_at,poll_error=NULL,
               woken_at=CASE WHEN ?16 THEN woken_at END
             WHERE devin_sessions.polled_at IS NULL OR excluded.polled_at>=devin_sessions.polled_at",
            params![
                uuid::Uuid::new_v4().to_string(),
                seen.account_id,
                seen.session_id,
                seen.url,
                seen.title,
                seen.prompt,
                seen.status,
                seen.status_detail,
                seen.acus_consumed,
                serde_json::to_string(&seen.pull_requests)?,
                seen.created_at,
                seen.updated_at,
                asked_at,
                confirmed.then_some(asked_at),
                seen.acus_consumed.map(|_| "reported"),
                awake,
                timestamp(),
            ],
        )?;
        self.devin_session(&seen.account_id, &seen.session_id)?
            .ok_or_else(|| rusqlite::Error::QueryReturnedNoRows.into())
    }
    /// Records the vendor's answer for a tracked session; `None` when it is not tracked.
    pub fn devin_seen(&self, seen: &DevinSession, asked_at: &str) -> Result<Option<DevinSession>> {
        if self
            .devin_session(&seen.account_id, &seen.session_id)?
            .is_none()
        {
            return Ok(None);
        }
        self.devin_track(seen, false, asked_at).map(Some)
    }
    /// A failed poll asked at `asked_at`; ignored when a newer answer is already stored.
    pub fn devin_poll_failed(
        &self,
        account: &str,
        id: &str,
        error: &str,
        asked_at: &str,
    ) -> Result<()> {
        self.connection.execute(
            "UPDATE devin_sessions SET polled_at=?3,poll_error=?4
             WHERE account_id=?1 AND session_id=?2 AND (polled_at IS NULL OR polled_at<=?3)",
            params![account, id, asked_at, error],
        )?;
        Ok(())
    }
    pub fn devin_untrack(&self, account: &str, id: &str) -> Result<bool> {
        Ok(self.connection.execute(
            "DELETE FROM devin_sessions WHERE account_id=?1 AND session_id=?2",
            [account, id],
        )? > 0)
    }
}
