-- Agent event retention (ARCHITECTURE 12.2): how many of a session's events were moved to
-- its archive file under the data directory and deleted here.
ALTER TABLE agent_sessions ADD COLUMN archived_events INTEGER NOT NULL DEFAULT 0;
