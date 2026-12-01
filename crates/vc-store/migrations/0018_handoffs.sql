-- A handoff from one agent session to another: the handoff package (version 2) as it was
-- sent, and who started it (`user` by hand, `fallback` from the offer after an error).
CREATE TABLE handoffs (
  id TEXT PRIMARY KEY,
  source_session_id TEXT NOT NULL REFERENCES agent_sessions(id) ON DELETE CASCADE,
  target_session_id TEXT NOT NULL REFERENCES agent_sessions(id) ON DELETE CASCADE,
  package_json TEXT NOT NULL,
  created_at TEXT NOT NULL,
  initiator TEXT NOT NULL CHECK (initiator IN ('user', 'fallback'))
);
CREATE INDEX handoffs_by_source ON handoffs(source_session_id);
CREATE INDEX handoffs_by_target ON handoffs(target_session_id);
