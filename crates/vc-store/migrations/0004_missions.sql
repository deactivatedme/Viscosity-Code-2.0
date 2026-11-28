CREATE TABLE crews (
  id TEXT PRIMARY KEY, name TEXT NOT NULL UNIQUE, crew_json TEXT NOT NULL,
  created_at TEXT NOT NULL, updated_at TEXT NOT NULL
);
CREATE TABLE missions (
  id TEXT PRIMARY KEY, workspace_id TEXT NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
  title TEXT NOT NULL, goal TEXT NOT NULL, status TEXT NOT NULL, base_ref TEXT NOT NULL,
  base_sha TEXT NOT NULL, integration_branch TEXT NOT NULL, integration_worktree TEXT NOT NULL,
  crew_json TEXT NOT NULL, options_json TEXT NOT NULL, plan_raw TEXT, error TEXT,
  created_at TEXT NOT NULL, updated_at TEXT NOT NULL, planner_session_id TEXT, finish_action TEXT
);
CREATE TABLE mission_tasks (
  mission_id TEXT NOT NULL REFERENCES missions(id) ON DELETE CASCADE,
  key TEXT NOT NULL, position INTEGER NOT NULL, title TEXT NOT NULL, description TEXT NOT NULL,
  depends_on_json TEXT NOT NULL, files_json TEXT NOT NULL, status TEXT NOT NULL,
  round INTEGER NOT NULL DEFAULT 0, implementer_index INTEGER, session_id TEXT, review_session_id TEXT,
  worktree_path TEXT, branch TEXT, commit_sha TEXT, merge_sha TEXT, validation_json TEXT, review_json TEXT,
  error TEXT, started_at TEXT, finished_at TEXT, base_sha TEXT, summary TEXT,
  waiting_for_permission INTEGER NOT NULL DEFAULT 0, conflicts_json TEXT NOT NULL DEFAULT '[]',
  PRIMARY KEY (mission_id, key)
);
CREATE TABLE mission_log (
  mission_id TEXT NOT NULL REFERENCES missions(id) ON DELETE CASCADE,
  seq INTEGER NOT NULL, ts TEXT NOT NULL, task_key TEXT, kind TEXT NOT NULL, message TEXT NOT NULL,
  passport_json TEXT, PRIMARY KEY (mission_id, seq)
);
CREATE INDEX missions_by_workspace ON missions(workspace_id, updated_at DESC);
ALTER TABLE agent_sessions ADD COLUMN mission_id TEXT;
