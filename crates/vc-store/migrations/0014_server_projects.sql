-- Project directories the user opened or added on a server, most recent first in the UI.
CREATE TABLE server_projects (
  server_id TEXT NOT NULL REFERENCES servers(id) ON DELETE CASCADE,
  path TEXT NOT NULL,
  last_opened_at TEXT NOT NULL,
  PRIMARY KEY (server_id, path)
);
