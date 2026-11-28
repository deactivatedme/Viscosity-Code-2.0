CREATE TABLE health_runs (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  workspace_id TEXT NOT NULL,
  task_id TEXT NOT NULL,
  label TEXT NOT NULL,
  kind TEXT,
  argv_json TEXT NOT NULL,
  exit_code INTEGER,
  duration_ms INTEGER,
  output_tail TEXT,
  started_at TEXT NOT NULL,
  trigger TEXT NOT NULL
);
CREATE INDEX health_runs_workspace_task ON health_runs (workspace_id, task_id, id DESC);
