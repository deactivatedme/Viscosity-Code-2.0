-- A Devin API account's organisation id (entered by the user; the vendor may not report one).
ALTER TABLE provider_accounts ADD COLUMN org_id TEXT;
-- Devin cloud sessions this host polls: ones it created or the user pinned. The vendor's
-- answers are kept as last seen; nothing here is computed.
CREATE TABLE devin_sessions (
  id TEXT PRIMARY KEY,
  account_id TEXT NOT NULL REFERENCES provider_accounts(id) ON DELETE CASCADE,
  session_id TEXT NOT NULL,
  url TEXT NOT NULL,
  title TEXT,
  prompt TEXT,
  status TEXT NOT NULL,
  status_detail TEXT,
  -- ACUs as the vendor reported them, with the provenance of the figure.
  acus_consumed REAL,
  acus_provenance TEXT,
  pull_requests TEXT NOT NULL DEFAULT '[]',
  created_at TEXT,
  updated_at TEXT,
  polled_at TEXT,
  poll_error TEXT,
  -- When the user confirmed spending the account's allowance; NULL for a pinned session.
  confirmed_at TEXT,
  tracked_at TEXT NOT NULL,
  -- When the user last messaged a session that may report itself settled until Devin resumes
  -- it; it is polled again until an answer shows it active or ended.
  woken_at TEXT,
  UNIQUE (account_id, session_id)
);
