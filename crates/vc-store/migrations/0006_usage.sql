CREATE TABLE usage_records (
  id INTEGER PRIMARY KEY AUTOINCREMENT, ts TEXT NOT NULL, workspace_id TEXT, session_id TEXT,
  adapter_id TEXT NOT NULL, account_id TEXT, model TEXT, provenance TEXT NOT NULL,
  input_tokens INTEGER, output_tokens INTEGER, cache_read_tokens INTEGER, cache_write_tokens INTEGER,
  cost_usd REAL, cost_provenance TEXT, adapter_name TEXT,
  metered INTEGER NOT NULL DEFAULT 0, input_includes_cache INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX usage_records_by_ts ON usage_records(ts);
CREATE TABLE rate_limit_snapshots (
  adapter_id TEXT NOT NULL, window TEXT NOT NULL, status TEXT, resets_at INTEGER, utilization REAL,
  observed_at TEXT NOT NULL, PRIMARY KEY (adapter_id, window)
);
ALTER TABLE agent_sessions ADD COLUMN handoff_from TEXT;
ALTER TABLE agent_sessions ADD COLUMN handoff_json TEXT;
ALTER TABLE agent_sessions ADD COLUMN task_kind TEXT NOT NULL DEFAULT 'edit';
