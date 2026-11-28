CREATE TABLE checkpoints (
  id TEXT PRIMARY KEY,
  workspace_id TEXT NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
  commit_sha TEXT NOT NULL,
  tree_sha TEXT NOT NULL,
  name TEXT,
  reason TEXT NOT NULL,
  session_id TEXT,
  mission_id TEXT,
  note TEXT,
  files INTEGER NOT NULL,
  created_at TEXT NOT NULL,
  pinned INTEGER NOT NULL DEFAULT 0,
  git_head TEXT,
  git_branch TEXT,
  git_dirty INTEGER,
  turn_seq INTEGER
);
CREATE INDEX checkpoints_by_workspace ON checkpoints(workspace_id, created_at DESC);
CREATE TABLE checkpoint_turns (
  checkpoint_id TEXT NOT NULL REFERENCES checkpoints(id) ON DELETE CASCADE,
  session_id TEXT NOT NULL,
  turn_seq INTEGER NOT NULL,
  PRIMARY KEY(session_id, turn_seq)
);
