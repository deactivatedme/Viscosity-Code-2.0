CREATE TABLE agent_sessions (
  id TEXT PRIMARY KEY, workspace_id TEXT NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
  adapter_id TEXT NOT NULL, title TEXT NOT NULL, model TEXT, permission_mode TEXT NOT NULL,
  persona_id TEXT, instructions TEXT, cwd TEXT NOT NULL, vendor_session_id TEXT,
  status TEXT NOT NULL, created_at TEXT NOT NULL, updated_at TEXT NOT NULL, last_seq INTEGER NOT NULL DEFAULT 0);
CREATE TABLE agent_events (
  session_id TEXT NOT NULL REFERENCES agent_sessions(id) ON DELETE CASCADE,
  seq INTEGER NOT NULL, ts TEXT NOT NULL, kind TEXT NOT NULL, payload_json TEXT NOT NULL, PRIMARY KEY (session_id, seq));
CREATE INDEX agent_sessions_by_workspace ON agent_sessions(workspace_id, updated_at DESC);
