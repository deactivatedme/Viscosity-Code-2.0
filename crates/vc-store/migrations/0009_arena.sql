ALTER TABLE agent_sessions ADD COLUMN review_of TEXT;
ALTER TABLE agent_sessions ADD COLUMN arena_id TEXT;

CREATE TABLE arenas (
  id TEXT PRIMARY KEY,
  workspace_id TEXT NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
  prompt TEXT NOT NULL,
  base_sha TEXT NOT NULL,
  validation_json TEXT,
  status TEXT NOT NULL,
  created_at TEXT NOT NULL,
  finished_at TEXT,
  picked_contestant INTEGER,
  pick_note TEXT
);
CREATE INDEX arenas_workspace ON arenas(workspace_id, created_at DESC);
CREATE TABLE arena_contestants (
  arena_id TEXT NOT NULL REFERENCES arenas(id) ON DELETE CASCADE,
  idx INTEGER NOT NULL,
  adapter_id TEXT NOT NULL,
  adapter_name TEXT NOT NULL,
  model TEXT,
  permission_mode TEXT NOT NULL,
  session_id TEXT NOT NULL,
  worktree_path TEXT,
  branch TEXT NOT NULL,
  commit_sha TEXT,
  status TEXT NOT NULL,
  error TEXT,
  duration_ms INTEGER,
  files_changed INTEGER,
  additions INTEGER,
  deletions INTEGER,
  validation_json TEXT,
  usage_json TEXT,
  PRIMARY KEY (arena_id, idx)
);
