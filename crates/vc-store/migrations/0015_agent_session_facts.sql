-- A session's derived fields (lifecycle, task, last error) read the newest event of a kind.
CREATE INDEX agent_events_by_kind ON agent_events(session_id, kind, seq);
-- The reasoning effort chosen for a session, for agents that advertise one.
ALTER TABLE agent_sessions ADD COLUMN effort TEXT;
