-- The audit record (ARCHITECTURE 12.2): one append-only row per security-relevant decision.
-- No foreign keys: a decision outlives the session, server or account it was about.
CREATE TABLE audit_log (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    ts TEXT NOT NULL,
    actor TEXT NOT NULL,
    action TEXT NOT NULL,
    subject TEXT NOT NULL,
    decision TEXT NOT NULL,
    detail_json TEXT NOT NULL DEFAULT '{}',
    session_id TEXT,
    workspace_id TEXT
);
CREATE INDEX audit_log_by_ts ON audit_log(ts);
CREATE INDEX audit_log_by_session ON audit_log(session_id, id) WHERE session_id IS NOT NULL;
-- Rows are never changed; only retention removes the oldest.
CREATE TRIGGER audit_log_append_only BEFORE UPDATE ON audit_log
BEGIN
    SELECT RAISE(ABORT, 'audit_log is append-only');
END;
