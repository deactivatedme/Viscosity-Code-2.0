use super::*;
use crate::mission_tests::{Fixture, crew, direct, quick, step, terminal};
use serde_json::json;
use std::{fs, time::Duration};

async fn overview(f: &Fixture, params: Value) -> AgentOverview {
    serde_json::from_value(f.host.dispatch("agents.overview", params).await.unwrap()).unwrap()
}

fn mission_rows(page: &AgentOverview, mission: &str) -> Vec<AgentOverviewRow> {
    let mut rows: Vec<_> = page
        .rows
        .iter()
        .filter(|row| row.mission_id.as_deref() == Some(mission))
        .cloned()
        .collect();
    rows.sort_by(|a, b| a.task_key.cmp(&b.task_key));
    rows
}

fn reached(row: &AgentOverviewRow) -> Vec<MilestoneStep> {
    row.milestones
        .iter()
        .flatten()
        .filter(|step| step.reached)
        .map(|step| step.step)
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn three_agents_in_three_worktrees_report_their_own_files_milestones_and_validation() {
    let f = Fixture::new(Some(json!({"hold":true,"writeBeforeHold":true,
        "tasks":[step("t1","one.txt",&[]),step("t2","two.txt",&[]),step("t3","three.txt",&[])]})))
    .await;
    let mut events = f.host.subscribe();
    let failing = json!({"completion":{"kind":"validation",
        "argv":["python3","-c","raise SystemExit(3)"],"timeoutSecs":10}});
    let tasks = json!([
        direct("t1", "one.txt", json!({})),
        direct("t2", "two.txt", json!({})),
        direct("t3", "three.txt", failing),
    ]);
    let m = f
        .create(crew(), quick(json!({"maxParallel":3})), Some(tasks))
        .await
        .unwrap();
    for key in ["t1", "t2", "t3"] {
        f.wait_for_marker(&format!("{key}.started")).await;
    }
    // The stand-ins wrote their files and wait: three running agents, nothing committed.
    let page = tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            let page = overview(&f, json!({})).await;
            let rows = mission_rows(&page, &m.id);
            if rows.len() == 3
                && rows.iter().all(|row| {
                    row.files
                        .as_ref()
                        .is_some_and(|files| !files.files.is_empty())
                        && row.lifecycle == Some(SessionLifecycle::Running)
                })
            {
                break page;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("three running agents with changed files");
    let rows = mission_rows(&page, &m.id);
    let mut worktrees = BTreeSet::new();
    for (row, file) in rows.iter().zip(["one.txt", "two.txt", "three.txt"]) {
        assert_eq!(row.source, AgentSource::Mission);
        assert_eq!(row.role.as_deref(), Some("implementer"));
        assert_eq!(row.adapter_id, "claude-code");
        assert_eq!(row.adapter_name.as_deref(), Some("Claude Code (CLI)"));
        assert_eq!(row.integration.as_deref(), Some("native-cli"));
        assert_eq!(row.model.as_deref(), Some("haiku"));
        assert_eq!(row.environment, agents::environment());
        assert_eq!(row.mission_title.as_deref(), Some(m.title.as_str()));
        assert_eq!(
            row.task,
            Some(format!("Implement {}", row.task_key.as_deref().unwrap()))
        );
        assert!(row.turn_started_at.is_some() && row.turn_ended_at.is_none());
        let worktree = row.worktree.clone().unwrap();
        assert!(worktrees.insert(worktree.clone()), "worktrees are distinct");
        let files = row.files.as_ref().unwrap();
        assert_eq!(files.root, worktree);
        let listed: Vec<_> = files
            .files
            .iter()
            .map(|f| (f.path.as_str(), f.status.as_str()))
            .collect();
        assert_eq!(listed, [(file, "?")]);
        // The task's pipeline: started, nothing committed yet; t3 validates, none reviews.
        let steps: Vec<_> = row
            .milestones
            .as_ref()
            .unwrap()
            .iter()
            .map(|s| s.step)
            .collect();
        let mut expected = vec![
            MilestoneStep::TurnStarted,
            MilestoneStep::FirstOutput,
            MilestoneStep::Committed,
        ];
        if file == "three.txt" {
            expected.push(MilestoneStep::Validated);
        }
        expected.push(MilestoneStep::Merged);
        assert_eq!(steps, expected);
        assert_eq!(reached(row), [MilestoneStep::TurnStarted]);
    }
    // The change event names the rows to read again.
    let session = rows[0].session_id.clone().unwrap();
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let envelope = events.recv().await.unwrap();
            if envelope.event == "agents.overviewChanged" {
                let changed: AgentOverviewChanged =
                    serde_json::from_value(envelope.payload).unwrap();
                if changed.ids.contains(&session) {
                    break;
                }
            }
        }
    })
    .await
    .expect("agents.overviewChanged for a task session");
    let one = overview(&f, json!({"ids":[session]})).await;
    assert_eq!(one.rows.len(), 1);
    assert_eq!(one.rows[0].task_key.as_deref(), Some("t1"));

    fs::write(f.marker("release"), "").unwrap();
    let done = f.wait(&m.id, terminal).await;
    assert_eq!(
        done.tasks[2].validation.as_ref().unwrap().exit_code,
        Some(3)
    );
    let rows = mission_rows(&overview(&f, json!({})).await, &m.id);
    assert_eq!(rows.len(), 3);
    for row in &rows[..2] {
        assert_eq!(
            reached(row),
            [
                MilestoneStep::TurnStarted,
                MilestoneStep::FirstOutput,
                MilestoneStep::Committed,
                MilestoneStep::Merged
            ],
            "{:?}",
            row.task_key
        );
        assert_eq!(row.lifecycle, Some(SessionLifecycle::Completed));
        assert!(row.turn_ended_at.is_some());
    }
    let failed = &rows[2];
    assert_eq!(
        reached(failed),
        [
            MilestoneStep::TurnStarted,
            MilestoneStep::FirstOutput,
            MilestoneStep::Committed,
            MilestoneStep::Validated
        ]
    );
    let validated = failed
        .milestones
        .as_ref()
        .unwrap()
        .iter()
        .find(|step| step.step == MilestoneStep::Validated)
        .unwrap();
    assert_eq!(validated.exit_code, Some(3));
    let run = failed.validation.as_ref().unwrap();
    assert_eq!(run.exit_code, Some(3));
    assert_eq!(run.command, ["python3", "-c", "raise SystemExit(3)"]);
    assert!(failed.last_error.is_some());

    // The activity timeline across all workspaces includes the mission's validation result.
    let all: TimelineResult = serde_json::from_value(
        f.host
            .dispatch("timeline.query", json!({"kinds":["test"]}))
            .await
            .unwrap(),
    )
    .unwrap();
    assert!(
        all.entries
            .iter()
            .any(|e| e.mission_id.as_deref() == Some(m.id.as_str()))
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_task_completed_by_review_approval_has_no_validation_step() {
    let f = Fixture::new(Some(json!({"tasks":[step("t1","one.txt",&[])]}))).await;
    // The mission validates, but this task is finished by review approval: the
    // orchestrator never runs the mission's validation on it.
    let options = quick(json!({"validation":{"argv":["true"],"timeoutSecs":10}}));
    let tasks = json!([direct(
        "t1",
        "one.txt",
        json!({"completion":{"kind":"review_approval"}})
    )]);
    let m = f.create(crew(), options, Some(tasks)).await.unwrap();
    let waiting = f
        .wait(&m.id, |d| {
            d.tasks[0].status == MissionTaskStatus::AwaitingMergeApproval || terminal(d)
        })
        .await;
    assert!(waiting.tasks[0].validation.is_none());
    let page = overview(&f, json!({})).await;
    let row = &mission_rows(&page, &m.id)[0];
    let steps: Vec<_> = row
        .milestones
        .iter()
        .flatten()
        .map(|step| step.step)
        .collect();
    assert_eq!(
        steps,
        [
            MilestoneStep::TurnStarted,
            MilestoneStep::FirstOutput,
            MilestoneStep::Committed,
            MilestoneStep::Merged
        ]
    );
    assert_eq!(
        reached(row),
        [
            MilestoneStep::TurnStarted,
            MilestoneStep::FirstOutput,
            MilestoneStep::Committed
        ]
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn rows_asked_by_id_are_all_returned_and_too_many_are_refused() {
    let f = Fixture::new(None).await;
    let mut ids = Vec::new();
    for _ in 0..60 {
        let session = f
            .host
            .dispatch(
                "agents.createSession",
                json!({"workspaceId":f.workspace,"adapterId":"claude-code"}),
            )
            .await
            .unwrap();
        ids.push(session["id"].as_str().unwrap().to_owned());
    }
    // More rows than a page: an `ids` lookup is not paged.
    let asked = overview(&f, json!({"ids":ids})).await;
    assert_eq!(asked.rows.len(), 60);
    assert!(!asked.has_more);
    let too_many: Vec<_> = (0..=crate::overview::MAX_IDS)
        .map(|i| i.to_string())
        .collect();
    assert_eq!(
        f.host
            .dispatch("agents.overview", json!({"ids":too_many}))
            .await
            .unwrap_err()
            .code,
        ErrorCode::InvalidParams
    );
}

#[tokio::test]
async fn a_watcher_that_missed_events_tells_dashboards_to_reload() {
    let f = Fixture::new(None).await;
    // On this one thread the watcher cannot run while the bus overflows: it lags.
    for _ in 0..1000 {
        emit(&f.host.events, "test.noise", json!({}));
    }
    let mut events = f.host.subscribe();
    let changed: AgentOverviewChanged = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let envelope = events.recv().await.unwrap();
            if envelope.event == "agents.overviewChanged" {
                break serde_json::from_value(envelope.payload).unwrap();
            }
        }
    })
    .await
    .expect("agents.overviewChanged after the watcher lagged");
    assert!(changed.reload);
}
