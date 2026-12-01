-- Per-task contract written by the user or the planner (assignee, scope, interfaces,
-- acceptance, documentation, completion, priority) and the task's scheduling state
-- (automatic retries used, out-of-scope paths and whether the user accepted them).
ALTER TABLE mission_tasks ADD COLUMN spec_json TEXT NOT NULL DEFAULT '{}';
