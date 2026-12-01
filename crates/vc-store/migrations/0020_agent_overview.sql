-- agents.overview reads one page of sessions newest first, then per row its usage and its arena
-- contestant: each by an index, not a scan of the ledger or the contestants.
CREATE INDEX agent_sessions_by_created ON agent_sessions(created_at DESC, id DESC);
CREATE INDEX usage_records_by_session ON usage_records(session_id);
CREATE INDEX arena_contestants_by_session ON arena_contestants(session_id);
-- The merge commit of an arena contestant merged into the workspace (its "merged" milestone).
ALTER TABLE arena_contestants ADD COLUMN merge_sha TEXT;
