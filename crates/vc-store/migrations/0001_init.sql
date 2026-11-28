CREATE TABLE settings (
  scope TEXT NOT NULL,              -- 'user' | 'workspace:<id>'
  key TEXT NOT NULL,
  value_json TEXT NOT NULL,
  updated_at TEXT NOT NULL,
  PRIMARY KEY (scope, key)
);
CREATE TABLE workspaces (
  id TEXT PRIMARY KEY,              -- uuid
  root_path TEXT NOT NULL UNIQUE,
  name TEXT NOT NULL,
  last_opened_at TEXT NOT NULL,
  state_json TEXT NOT NULL DEFAULT '{}'   -- open tabs, splits, panel sizes, expanded folders
);
CREATE TABLE recovery_buffers (
  workspace_id TEXT NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
  path TEXT NOT NULL,
  content TEXT NOT NULL,
  base_hash TEXT,                   -- hash of the on-disk file the buffer was edited from
  updated_at TEXT NOT NULL,
  PRIMARY KEY (workspace_id, path)
);
