CREATE TABLE servers (
  id TEXT PRIMARY KEY,
  name TEXT NOT NULL UNIQUE,
  host TEXT NOT NULL,
  port INTEGER NOT NULL DEFAULT 22,
  username TEXT NOT NULL,
  auth_method TEXT NOT NULL CHECK (auth_method IN ('key','agent','password')),
  key_path TEXT,
  jump_server_id TEXT REFERENCES servers(id) ON DELETE SET NULL,
  default_dir TEXT,
  connect_timeout_secs INTEGER NOT NULL DEFAULT 15,
  keepalive_secs INTEGER NOT NULL DEFAULT 30,
  auto_reconnect INTEGER NOT NULL DEFAULT 0,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL
);
CREATE TABLE connection_log (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  server_id TEXT,
  ts TEXT NOT NULL,
  level TEXT NOT NULL,
  message TEXT NOT NULL
);
CREATE INDEX connection_log_server_id ON connection_log(server_id,id DESC);
