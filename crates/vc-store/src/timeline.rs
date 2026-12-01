use super::{Result, Store};
use rusqlite::params;
use vc_protocol::{TimelineEntry, TimelineQuery, TimelineResult};

impl Store {
    pub fn timeline(&self, req: TimelineQuery) -> Result<TimelineResult> {
        let limit = req.limit.unwrap_or(200).clamp(1, 1000) as usize;
        let kinds = req
            .kinds
            .as_ref()
            .filter(|kinds| !kinds.is_empty())
            .map(serde_json::to_string)
            .transpose()?;
        let mut statement = self.connection.prepare(include_str!("timeline.sql"))?;
        let mut entries = statement
            .query_map(
                params![
                    req.workspace_id,
                    req.session_id,
                    req.mission_id,
                    kinds,
                    req.text.as_deref().map(str::trim),
                    req.before,
                    req.before_id,
                    (limit + 1) as u32
                ],
                |row| {
                    Ok(TimelineEntry {
                        id: row.get(0)?,
                        ts: row.get(1)?,
                        kind: row.get(2)?,
                        title: row.get(3)?,
                        detail: row.get(4)?,
                        session_id: row.get(5)?,
                        mission_id: row.get(6)?,
                        task_key: row.get(7)?,
                        path: row.get(8)?,
                        checkpoint_id: row.get(9)?,
                        workspace_id: row.get(10)?,
                    })
                },
            )?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let has_more = entries.len() > limit;
        entries.truncate(limit);
        Ok(TimelineResult { entries, has_more })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn combines_stored_sources_and_pages_same_timestamp() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path().join("db")).unwrap();
        let workspace = store.upsert_by_root(dir.path()).unwrap();
        let connection = &store.connection;
        connection.execute("INSERT INTO agent_sessions (id,workspace_id,adapter_id,title,permission_mode,cwd,status,created_at,updated_at) VALUES('session',?1,'claude-code','Fixture','acceptEdits','/work','idle','2026-11-28T01:00:00Z','2026-11-28T01:00:00Z')",[&workspace.id]).unwrap();
        for (seq, kind, payload) in [
            (
                1,
                "userMessage",
                json!({"text":"Hello timeline\nMore text"}),
            ),
            (2, "assistantMessage", json!({"text":"Response"})),
            (
                3,
                "toolStarted",
                json!({"name":"Bash","title":"echo Demo","toolCallId":"tool"}),
            ),
            (
                4,
                "toolFinished",
                json!({"status":"ok","toolCallId":"tool","fileChanges":[{"path":"src/one.rs","kind":"update"},{"path":"src/two.rs","kind":"create"}]}),
            ),
            (
                5,
                "permissionRequested",
                json!({"title":"Allow write","requestId":"one"}),
            ),
            (
                6,
                "permissionResolved",
                json!({"decision":"allow","requestId":"one"}),
            ),
            (
                7,
                "error",
                json!({"message":"Vendor error","code":"vendor_error"}),
            ),
        ] {
            connection
                .execute(
                    "INSERT INTO agent_events VALUES ('session',?1,'2026-11-28T01:00:00Z',?2,?3)",
                    params![seq, kind, payload.to_string()],
                )
                .unwrap();
        }
        connection.execute("INSERT INTO checkpoints(id,workspace_id,commit_sha,tree_sha,reason,name,files,created_at) VALUES('checkpoint',?1,'hash','tree','manual','Before changes',1,'2026-11-28T02:00:00Z')",[&workspace.id]).unwrap();
        connection.execute("INSERT INTO missions(id,workspace_id,title,goal,status,base_ref,base_sha,integration_branch,integration_worktree,crew_json,options_json,created_at,updated_at)
          VALUES('mission',?1,'Fixture mission','Tests','completed','main','sha','branch','/work','{}','{\"validation\":{\"argv\":[\"node\",\"--test\"]}}','2026-11-28T00:00:00Z','2026-11-28T03:00:00Z')",[&workspace.id]).unwrap();
        for (seq, kind, message) in [
            (1, "planning", "Mission opened"),
            (2, "plan_approved", "Plan approved"),
            (3, "validation_result", "Validation passed."),
        ] {
            connection.execute("INSERT INTO mission_log (mission_id,seq,ts,task_key,kind,message) VALUES('mission',?1,'2026-11-28T03:00:00Z','task',?2,?3)",params![seq,kind,message]).unwrap();
        }
        let base = TimelineQuery {
            workspace_id: Some(workspace.id),
            kinds: None,
            text: None,
            session_id: None,
            mission_id: None,
            before: None,
            before_id: None,
            limit: None,
        };
        let all = store.timeline(base.clone()).unwrap();
        assert!(!all.has_more);
        for kind in [
            "message",
            "tool",
            "file_change",
            "command",
            "test",
            "permission",
            "error",
            "approval",
            "mission",
            "checkpoint",
        ] {
            assert!(all.entries.iter().any(|row| row.kind == kind), "{kind}");
        }
        let page = store
            .timeline(TimelineQuery {
                limit: Some(2),
                ..base.clone()
            })
            .unwrap();
        assert!(page.has_more);
        let last = page.entries.last().unwrap();
        let more = store
            .timeline(TimelineQuery {
                before: Some(last.ts.clone()),
                before_id: Some(last.id.clone()),
                ..base.clone()
            })
            .unwrap();
        assert_eq!(more.entries.len() + 2, all.entries.len());
        let filtered = store
            .timeline(TimelineQuery {
                session_id: Some("session".into()),
                kinds: Some(vec!["file_change".into()]),
                text: Some("ONE.RS".into()),
                ..base.clone()
            })
            .unwrap();
        assert_eq!(filtered.entries[0].path.as_deref(), Some("src/one.rs"));
        assert_eq!(filtered.entries.len(), 1);
        let filtered = store
            .timeline(TimelineQuery {
                mission_id: Some("mission".into()),
                ..base
            })
            .unwrap();
        assert!(
            filtered
                .entries
                .iter()
                .all(|entry| entry.mission_id.as_deref() == Some("mission"))
        );
    }
}
