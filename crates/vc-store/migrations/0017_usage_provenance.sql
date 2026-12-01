-- Where a limit snapshot came from: `reported` (the provider said so), `observed` (measured
-- by this app) or `estimated`. Snapshots stored before this column came from Claude Code's
-- own `rate_limit_event`, which is a report. `observed_at` already holds when it was received.
ALTER TABLE rate_limit_snapshots ADD COLUMN provenance TEXT NOT NULL DEFAULT 'reported';
-- A send on a metered API account that went past a spending limit because the user chose to.
CREATE TABLE spending_overrides (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  ts TEXT NOT NULL,
  session_id TEXT NOT NULL,
  workspace_id TEXT NOT NULL,
  adapter_id TEXT NOT NULL,
  limit_kind TEXT NOT NULL CHECK (limit_kind IN ('daily', 'monthly')),
  limit_usd REAL NOT NULL,
  spent_usd REAL NOT NULL
);
-- Rows recorded before the usage fixes: Codex's `input_tokens` already contains its cached
-- input, and Claude Code's `total_cost_usd` is the CLI's price-list estimate, not a charge.
UPDATE usage_records SET input_includes_cache = 1 WHERE adapter_id = 'codex';
UPDATE usage_records SET cost_provenance = 'estimated'
  WHERE adapter_id = 'claude-code' AND cost_provenance = 'reported';
