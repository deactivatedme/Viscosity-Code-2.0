use super::*;
use serde_json::json;
use std::{fs, os::unix::fs::PermissionsExt, process::Command, time::Duration};

pub(crate) struct Fixture {
    _temp: tempfile::TempDir,
    pub(crate) root: PathBuf,
    data: PathBuf,
    pub(crate) host: Arc<Host>,
    pub(crate) workspace: String,
}

impl Fixture {
    pub(crate) async fn new(scenario: Option<Value>) -> Self {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("repo");
        let data = temp.path().join("data");
        fs::create_dir(&root).unwrap();
        for args in [
            vec!["init", "-b", "main"],
            vec!["config", "--local", "user.name", "Mission Fixture"],
            vec!["config", "--local", "user.email", "fixture@example.test"],
            vec!["config", "--local", "commit.gpgsign", "false"],
        ] {
            git(&root, &args);
        }
        fs::write(root.join("README.md"), "Base project\n").unwrap();
        let scripted = scenario.is_some();
        if let Some(mut scenario) = scenario {
            let markers = temp.path().join("markers");
            fs::create_dir(&markers).unwrap();
            scenario["markerDir"] = json!(markers);
            fs::write(root.join("mission-fixture.json"), scenario.to_string()).unwrap();
        } else {
            fs::write(root.join("math.js"), "exports.add = (a, b) => a + b;\n").unwrap();
            fs::write(root.join("math.test.js"),"const test = require('node:test');\nconst assert = require('node:assert/strict');\nconst {add} = require('./math');\ntest('adds', () => assert.equal(add(2,3),5));\n").unwrap();
        }
        git(&root, &["add", "-A", "--"]);
        git(&root, &["commit", "-m", "Base fixture"]);
        let host = engine(&root, &data);
        let workspace = host
            .dispatch("workspace.open", json!({"path":root}))
            .await
            .unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned();
        if scripted {
            let executable = temp.path().join("claude-fixture");
            fs::write(
                &executable,
                include_bytes!("../tests/fixtures/mission-agent.py"),
            )
            .unwrap();
            fs::set_permissions(&executable, fs::Permissions::from_mode(0o755)).unwrap();
            host.dispatch(
                "settings.set",
                json!({"scope":"user","key":"agents.claude.executable","value":executable}),
            )
            .await
            .unwrap();
        }
        Self {
            _temp: temp,
            root,
            data,
            host,
            workspace,
        }
    }

    pub(crate) fn marker(&self, name: &str) -> PathBuf {
        self._temp.path().join("markers").join(name)
    }

    pub(crate) async fn wait_for_marker(&self, name: &str) {
        tokio::time::timeout(Duration::from_secs(20), async {
            while !self.marker(name).exists() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("Missing mission fixture marker {name}"));
    }

    async fn start(&self, options: Value, reviewer: bool, real: bool) -> Mission {
        let claude =
            |mode: &str| json!({"adapterId":"claude-code","permissionMode":mode,"model":"haiku"});
        let mut implementers = vec![claude("acceptEdits")];
        if real {
            implementers.push(json!({"adapterId":"codex","permissionMode":"danger-full-access"}));
        }
        let res=self.host.dispatch("missions.create",json!({"workspaceId":self.workspace,"goal":if real {
            "Add a `double(n)` function to math.js with a test in math.test.js, and document both functions in README.md."
        }else{"Implement the fixture tasks."},"crew":{
            "planner":claude("plan"),"implementers":implementers,"reviewer":reviewer.then(||claude("plan"))
        },"options":options})).await.unwrap();
        serde_json::from_value(res).unwrap()
    }

    /// Creates a mission with any crew, options and (for direct assignment) tasks.
    pub(crate) async fn create(
        &self,
        crew: Value,
        options: Value,
        tasks: Option<Value>,
    ) -> Result<Mission> {
        let mut params = json!({"workspaceId":self.workspace,"goal":"Implement the fixture tasks.",
            "crew":crew,"options":options});
        if let Some(tasks) = tasks {
            params["tasks"] = tasks;
        }
        self.host
            .dispatch("missions.create", params)
            .await
            .map(|value| serde_json::from_value(value).unwrap())
    }

    /// The same stand-in, named so that it speaks the Codex CLI's `exec --json` stream.
    async fn install_codex(&self) {
        let executable = self._temp.path().join("codex-fixture");
        fs::write(
            &executable,
            include_bytes!("../tests/fixtures/mission-agent.py"),
        )
        .unwrap();
        fs::set_permissions(&executable, fs::Permissions::from_mode(0o755)).unwrap();
        self.host
            .dispatch(
                "settings.set",
                json!({"scope":"user","key":"agents.codex.executable","value":executable}),
            )
            .await
            .unwrap();
    }

    fn agents_trace(&self, key: &str) -> Vec<String> {
        fs::read_to_string(self.marker(&format!("{key}.agents")))
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect()
    }

    async fn call(&self, method: &str, params: Value) -> Result<Value> {
        self.host.dispatch(method, params).await
    }

    async fn get(&self, id: &str) -> MissionDetails {
        serde_json::from_value(
            self.host
                .dispatch("missions.get", json!({"missionId":id}))
                .await
                .unwrap(),
        )
        .unwrap()
    }

    pub(crate) async fn wait(
        &self,
        id: &str,
        criteria: impl Fn(&MissionDetails) -> bool,
    ) -> MissionDetails {
        let duration = if std::env::var("VISCOSITY_REAL_AGENTS").as_deref() == Ok("1") {
            Duration::from_secs(240)
        } else {
            Duration::from_secs(20)
        };
        tokio::time::timeout(duration, async {
            loop {
                let data = self.get(id).await;
                if criteria(&data) {
                    break data;
                }
                tokio::time::sleep(Duration::from_millis(30)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("Mission {id} did not reach the expected state"))
    }
}

fn engine(root: &Path, data: &Path) -> Arc<Host> {
    Host::new(HostConfig {
        data_dir: data.into(),
        launch_path: None,
        allowed_roots: Some(vec![root.into()]),
        remote: Default::default(),
        host_version: "test".into(),
    })
    .unwrap()
}

fn git(root: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

pub(crate) fn step(key: &str, file: &str, deps: &[&str]) -> Value {
    json!({"key":key,"title":format!("Implement {key}"),"description":format!("Write the {file} file"),"dependsOn":deps,"files":[file]})
}
pub(crate) fn terminal(data: &MissionDetails) -> bool {
    matches!(
        data.mission.status,
        MissionStatus::Completed | MissionStatus::NeedsAttention | MissionStatus::Failed
    )
}

#[tokio::test]
async fn missions_parallel_dependencies_passport_gates_and_finish() {
    let fixture = Fixture::new(Some(json!({
        "rendezvous":{"t1":"t2","t2":"t1"},
        "tasks":[step("t1","one.txt",&[]),step("t2","two.txt",&[]),step("t3","three.txt",&["t1","t2"])]
    }))).await;
    let original = fs::read(fixture.root.join(".git/index")).unwrap();
    let head = git(&fixture.root, &["rev-parse", "HEAD"]);
    let mission = fixture.start(json!({"maxParallel":2}), false, false).await;
    let id = &mission.id;
    let plan = fixture
        .wait(id, |data| {
            data.mission.status == MissionStatus::AwaitingPlanApproval
        })
        .await;
    assert_eq!(plan.tasks.len(), 3);
    assert!(plan.tasks.iter().all(|task| task.worktree_path.is_none()));
    fixture.host.dispatch("missions.updatePlan",json!({"missionId":id,"tasks":[step("t1","one.txt",&[]),step("t2","two.txt",&[]),step("t3","three.txt",&["t1","t2"])]})).await.unwrap();
    fixture
        .host
        .dispatch("missions.approvePlan", json!({"missionId":id}))
        .await
        .unwrap();
    let approval = fixture
        .wait(id, |data| {
            data.tasks
                .iter()
                .take(2)
                .all(|t| t.status == MissionTaskStatus::AwaitingMergeApproval)
        })
        .await;
    assert_eq!(approval.tasks[2].status, MissionTaskStatus::Pending);
    let mut active = 0;
    let mut peak = 0;
    for event in &approval.log {
        match event.kind.as_str() {
            "implementing" => {
                active += 1;
                peak = peak.max(active);
            }
            "commit" => active -= 1,
            _ => {}
        }
    }
    assert_eq!(peak, 2);
    assert!(fixture.marker("t1.observed-t2").is_file());
    assert!(fixture.marker("t2.observed-t1").is_file());

    for key in ["t1", "t2"] {
        fixture
            .host
            .dispatch("missions.approveMerge", json!({"missionId":id,"key":key}))
            .await
            .unwrap();
    }
    fixture
        .wait(id, |data| {
            data.tasks[2].status == MissionTaskStatus::AwaitingMergeApproval
        })
        .await;
    let passport = fixture
        .host
        .dispatch("missions.passport", json!({"missionId":id,"key":"t3"}))
        .await
        .unwrap();
    assert_eq!(
        passport["passport"]["completedSteps"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    // The package carries no stock sentences: nothing the user or an agent wrote, nothing
    // shown. The orchestrator's own instructions go to the agent outside the package.
    assert_eq!(passport["passport"]["version"], 2);
    assert_eq!(passport["passport"]["decisions"], json!([]));
    assert_eq!(passport["passport"]["nextActions"], json!([]));
    let markdown = passport["markdown"].as_str().unwrap();
    assert!(markdown.contains("## Original requirements\nTask t3:"));
    assert!(!markdown.contains("## Decisions") && !markdown.contains("Do not commit"));
    assert!(
        passport["markdown"]
            .as_str()
            .unwrap()
            .contains("Visible summary for t1")
    );
    assert!(
        !passport["markdown"]
            .as_str()
            .unwrap()
            .contains("mission-fixture.json")
    );
    assert!(
        !passport["markdown"]
            .as_str()
            .unwrap()
            .contains("fixture-private-marker")
    );

    fixture
        .host
        .dispatch("missions.approveMerge", json!({"missionId":id,"key":"t3"}))
        .await
        .unwrap();
    let end = fixture.wait(id, terminal).await;
    assert_eq!(end.mission.status, MissionStatus::Completed);
    assert_eq!(git(&fixture.root, &["rev-parse", "HEAD"]), head);
    assert_eq!(fs::read(fixture.root.join(".git/index")).unwrap(), original);
    assert_eq!(git(&fixture.root, &["status", "--porcelain"]), "");
    assert_eq!(
        git(
            &fixture.root,
            &[
                "rev-list",
                "--count",
                &format!("HEAD..{}", mission.integration_branch)
            ]
        )
        .trim(),
        "6"
    );
    assert_eq!(
        fixture
            .host
            .dispatch(
                "missions.finish",
                json!({"missionId":id,"action":"discard"})
            )
            .await
            .unwrap_err()
            .code,
        ErrorCode::InvalidParams
    );
    fs::write(fixture.root.join("README.md"), "dirty").unwrap();
    // Merging into the base branch is refused until the user confirmed it.
    let unconfirmed = fixture
        .host
        .dispatch(
            "missions.finish",
            json!({"missionId":id,"action":"merge_into_base"}),
        )
        .await
        .unwrap_err();
    assert_eq!(unconfirmed.code, ErrorCode::InvalidParams);
    assert_eq!(unconfirmed.details.unwrap()["kind"], "confirm_required");
    assert_eq!(
        fixture
            .host
            .dispatch(
                "missions.finish",
                json!({"missionId":id,"action":"merge_into_base","confirm":true})
            )
            .await
            .unwrap_err()
            .code,
        ErrorCode::Conflict
    );
    fs::write(fixture.root.join("README.md"), "Base project\n").unwrap();
    fixture
        .host
        .dispatch(
            "missions.finish",
            json!({"missionId":id,"action":"merge_into_base","confirm":true}),
        )
        .await
        .unwrap();
    assert!(fixture.root.join("three.txt").exists());
    // Each merge decision is in the audit log with the user as actor.
    let audit: AuditResult = serde_json::from_value(
        fixture
            .host
            .dispatch(
                "audit.query",
                json!({"actions":["git.merge","mission.merge","mission.plan"]}),
            )
            .await
            .unwrap(),
    )
    .unwrap();
    assert!(audit.entries.iter().all(|entry| entry.actor == "user"));
    // A merge refused before it could run (dirty tree) is not a decision that took effect.
    assert_eq!(
        audit
            .entries
            .iter()
            .filter(|entry| entry.action == "git.merge")
            .count(),
        1,
        "{:?}",
        audit.entries
    );
}

#[tokio::test]
async fn missions_max_parallel_one_waits_for_the_first_implementer() {
    let fixture = Fixture::new(Some(json!({
        "hold":true,"serialTrace":true,
        "tasks":[step("t1","one.txt",&[]),step("t2","two.txt",&[])]
    })))
    .await;
    let mission = fixture
        .start(
            json!({"maxParallel":1,"approvePlan":false,"approveMerges":false}),
            false,
            false,
        )
        .await;
    fixture.wait_for_marker("t1.started").await;
    let running = fixture.get(&mission.id).await;
    assert_eq!(running.tasks[0].status, MissionTaskStatus::Implementing);
    assert_eq!(running.tasks[1].status, MissionTaskStatus::Pending);
    fs::File::create(fixture.marker("release")).unwrap();
    assert_eq!(
        fixture.wait(&mission.id, terminal).await.mission.status,
        MissionStatus::Completed
    );
    assert_eq!(
        fs::read_to_string(fixture.marker("order")).unwrap(),
        "t1 started\nt1 finished\nt2 started\nt2 finished\n"
    );
}

#[tokio::test]
async fn missions_retry_invalid_plan_review_and_validation() {
    for (scenario, options, reviewer, wanted, status) in [
        (
            json!({"badPlan":true,"tasks":[]}),
            json!({"approvePlan":false}),
            false,
            "invalid planner answer",
            MissionStatus::Failed,
        ),
        (
            json!({"reviewChanges":true,"tasks":[step("t1","result.txt",&[])]}),
            json!({"approvePlan":false,"approveMerges":false}),
            true,
            "revised content",
            MissionStatus::Completed,
        ),
        (
            json!({"tasks":[step("t1","result.txt",&[])]}),
            json!({"approvePlan":false,"approveMerges":false,"validation":{"argv":["grep","-q","revised","result.txt"]}}),
            false,
            "revised content",
            MissionStatus::Completed,
        ),
        (
            json!({"alwaysInvalid":true,"tasks":[step("t1","result.txt",&[])]}),
            json!({"approvePlan":false,"approveMerges":false,"validation":{"argv":["grep","revised","missing.txt"]}}),
            false,
            "missing.txt",
            MissionStatus::NeedsAttention,
        ),
        (
            json!({"noChanges":true,"tasks":[step("t1","result.txt",&[])]}),
            json!({"approvePlan":false,"approveMerges":false}),
            false,
            "The agent made no changes",
            MissionStatus::NeedsAttention,
        ),
    ] {
        let fixture = Fixture::new(Some(scenario)).await;
        let m = fixture.start(options, reviewer, false).await;
        let result = fixture.wait(&m.id, terminal).await;
        assert_eq!(result.mission.status, status, "{:?}", result.tasks);
        if status == MissionStatus::Failed {
            assert_eq!(result.mission.plan_raw.as_deref(), Some(wanted));
            let session = result.mission.planner_session_id.unwrap();
            let history = fixture
                .host
                .dispatch("agents.getSession", json!({"sessionId":session}))
                .await
                .unwrap();
            assert_eq!(
                history["events"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter(|e| e["event"]["type"] == "userMessage")
                    .count(),
                2
            );
        } else if status == MissionStatus::Completed {
            assert_eq!(result.tasks[0].round, 1);
            assert!(
                fs::read_to_string(Path::new(&m.integration_worktree).join("result.txt"))
                    .unwrap()
                    .contains(wanted)
            );
        } else {
            let task = &result.tasks[0];
            assert!(
                task.error.as_deref() == Some(wanted)
                    || task
                        .validation
                        .as_ref()
                        .is_some_and(|v| v.output_tail.contains(wanted))
            );
        }
    }
    let fixture = Fixture::new(Some(
        json!({"badReview":true,"tasks":[step("t1","result.txt",&[])]}),
    ))
    .await;
    let m = fixture
        .start(
            json!({"approvePlan":false,"approveMerges":false}),
            true,
            false,
        )
        .await;
    let gate = fixture
        .wait(&m.id, |data| {
            data.tasks
                .first()
                .is_some_and(|t| t.status == MissionTaskStatus::AwaitingMergeApproval)
        })
        .await;
    assert!(
        gate.tasks[0]
            .error
            .as_deref()
            .unwrap()
            .starts_with("review unavailable:")
    );
}

#[tokio::test]
async fn missions_conflict_retry_cancel_and_restart() {
    let fixture = Fixture::new(Some(
        json!({"rendezvous":{"t1":"t2","t2":"t1"},"tasks":[step("t1","README.md",&[]),step("t2","README.md",&[])]}),
    ))
    .await;
    let m = fixture
        .start(
            json!({"approvePlan":false,"approveMerges":false,"maxParallel":2}),
            false,
            false,
        )
        .await;
    let stopped = fixture.wait(&m.id, terminal).await;
    assert_eq!(stopped.mission.status, MissionStatus::NeedsAttention);
    assert_eq!(stopped.mission.merged, 1);
    let conflict = stopped
        .tasks
        .iter()
        .find(|t| t.status == MissionTaskStatus::Conflict)
        .unwrap();
    assert_eq!(conflict.conflicts, ["README.md"]);
    // A conflict cannot continue in place; rebuilding removes the task's work and must be
    // confirmed.
    let task = json!({"missionId":m.id,"key":conflict.key});
    assert_eq!(
        fixture
            .call("missions.retryTask", task.clone())
            .await
            .unwrap_err()
            .code,
        ErrorCode::Conflict
    );
    assert_eq!(
        fixture
            .call("missions.rebuildTask", task.clone())
            .await
            .unwrap_err()
            .code,
        ErrorCode::InvalidParams
    );
    fixture
        .host
        .dispatch(
            "missions.rebuildTask",
            json!({"missionId":m.id,"key":conflict.key,"confirm":true}),
        )
        .await
        .unwrap();
    assert_eq!(
        fixture.wait(&m.id, terminal).await.mission.status,
        MissionStatus::Completed
    );

    let mut f = Fixture::new(Some(
        json!({"hold":true,"tasks":[step("t1","slow.txt",&[])]}),
    ))
    .await;
    let m = f
        .start(
            json!({"approvePlan":false,"approveMerges":false}),
            false,
            false,
        )
        .await;
    f.wait_for_marker("t1.started").await;
    drop(f.host);
    f.host = engine(&f.root, &f.data);
    f.host
        .dispatch("workspace.open", json!({"path":f.root}))
        .await
        .unwrap();
    let interrupted = f.get(&m.id).await;
    assert_eq!(interrupted.tasks[0].status, MissionTaskStatus::Interrupted);
    assert!(Path::new(interrupted.tasks[0].worktree_path.as_ref().unwrap()).exists());
    // A session handed off out of the task works in its worktree for the user: retry, which
    // force-removes the worktree, is refused until that session is deleted.
    let handed = f
        .host
        .dispatch(
            "agents.handoff",
            json!({"sessionId": interrupted.tasks[0].session_id, "toAdapterId": "codex"}),
        )
        .await
        .unwrap();
    assert!(handed["missionId"].is_null());
    assert_eq!(
        handed["cwd"].as_str(),
        interrupted.tasks[0].worktree_path.as_deref()
    );
    let refused = f
        .host
        .dispatch("missions.retryTask", json!({"missionId":m.id,"key":"t1"}))
        .await
        .unwrap_err();
    assert_eq!(refused.code, ErrorCode::Conflict);
    assert_eq!(refused.details.unwrap()["kind"], "handed_off_worktree");
    assert!(Path::new(interrupted.tasks[0].worktree_path.as_ref().unwrap()).exists());
    f.host
        .dispatch("agents.deleteSession", json!({"sessionId": handed["id"]}))
        .await
        .unwrap();
    fs::File::create(f.marker("release")).unwrap();
    f.host
        .dispatch("missions.retryTask", json!({"missionId":m.id,"key":"t1"}))
        .await
        .unwrap();
    assert_eq!(
        f.wait(&m.id, terminal).await.mission.status,
        MissionStatus::Completed
    );
    fs::remove_file(f.marker("t1.started")).unwrap();
    fs::remove_file(f.marker("release")).unwrap();
    let cancel = f
        .start(
            json!({"approvePlan":false,"approveMerges":false}),
            false,
            false,
        )
        .await;
    f.wait_for_marker("t1.started").await;
    f.host
        .dispatch("missions.cancel", json!({"missionId":cancel.id}))
        .await
        .unwrap();
    let state = f.get(&cancel.id).await;
    assert_eq!(state.mission.status, MissionStatus::Cancelled);
    assert!(Path::new(state.tasks[0].worktree_path.as_ref().unwrap()).exists());
}

/// Waits for `agents.sessionChanged` of `session` with the given lifecycle.
async fn published(
    events: &mut tokio::sync::broadcast::Receiver<EventEnvelope>,
    session: &str,
    lifecycle: &str,
) {
    crate::share_tests::wait_event(
        events,
        "agents.sessionChanged",
        Duration::from_secs(10),
        |payload| {
            payload["session"]["id"] == session && payload["session"]["lifecycle"] == lifecycle
        },
    )
    .await;
}

/// Pausing and resuming a mission changes the lifecycle of its task sessions without any
/// event of their own: open clients must be told both times.
#[tokio::test]
async fn pausing_and_resuming_a_mission_publishes_its_task_sessions() {
    let f = Fixture::new(Some(
        json!({"hold":true,"tasks":[step("t1","slow.txt",&[])]}),
    ))
    .await;
    let m = f
        .start(
            json!({"approvePlan":false,"approveMerges":false}),
            false,
            false,
        )
        .await;
    f.wait_for_marker("t1.started").await;
    let session = f.get(&m.id).await.tasks[0].session_id.clone().unwrap();
    let mut events = f.host.subscribe();
    f.host
        .dispatch("missions.pause", json!({"missionId":m.id}))
        .await
        .unwrap();
    // Its turn is still running: published at the pause, as running.
    published(&mut events, &session, "running").await;
    // The turn ends during the pause: the session is paused with its mission.
    fs::File::create(f.marker("release")).unwrap();
    published(&mut events, &session, "paused").await;
    f.host
        .dispatch("missions.resume", json!({"missionId":m.id}))
        .await
        .unwrap();
    // Without a new event of its own, the session is published again as no longer paused.
    published(&mut events, &session, "completed").await;
    assert_eq!(
        f.wait(&m.id, terminal).await.mission.status,
        MissionStatus::Completed
    );
}

#[tokio::test]
async fn sessions_report_where_they_run_and_what_is_checked_out() {
    let fixture = Fixture::new(None).await;
    let host = &fixture.host;
    let created = host
        .dispatch(
            "agents.createSession",
            json!({"workspaceId":fixture.workspace,"adapterId":"claude-code"}),
        )
        .await
        .unwrap();
    assert_eq!(created["branch"], "main");
    assert_eq!(created["worktree"], Value::Null);
    assert_eq!(created["lifecycle"], "created");
    assert_eq!(
        created["environment"],
        hostname::get().unwrap().to_str().unwrap()
    );
    // A session whose working directory is a linked worktree names it and its branch.
    let side = fixture._temp.path().join("side");
    git(
        &fixture.root,
        &["worktree", "add", "-b", "side", side.to_str().unwrap()],
    );
    let side = vc_platform::canonicalize(&side).unwrap();
    let in_side = serde_json::from_value::<AgentCreateParams>(
        json!({"workspaceId":fixture.workspace,"adapterId":"claude-code","title":"Unregistered"}),
    )
    .unwrap();
    let unregistered = host
        .agents
        .create(in_side, side.to_str().unwrap().to_owned())
        .unwrap();
    // A checkout outside the registered roots is not reported (PathPolicy).
    let read = host
        .dispatch("agents.getSession", json!({"sessionId":unregistered.id}))
        .await
        .unwrap();
    assert_eq!(read["session"]["branch"], Value::Null);
    assert_eq!(read["session"]["worktree"], Value::Null);
    lock(&host.paths).unwrap().add_root(&side).unwrap();
    let params = serde_json::from_value(
        json!({"workspaceId":fixture.workspace,"adapterId":"claude-code","title":"In a worktree"}),
    )
    .unwrap();
    let session = host
        .agents
        .create(params, side.to_str().unwrap().to_owned())
        .unwrap();
    let listed = host
        .dispatch(
            "agents.listSessions",
            json!({"workspaceId":fixture.workspace}),
        )
        .await
        .unwrap();
    let listed = listed["sessions"].as_array().unwrap();
    let in_worktree = listed
        .iter()
        .find(|item| item["id"] == session.id.as_str())
        .unwrap();
    assert_eq!(in_worktree["branch"], "side");
    assert_eq!(in_worktree["worktree"], side.to_str().unwrap());
    let main = listed
        .iter()
        .find(|item| item["id"] == created["id"])
        .unwrap();
    assert_eq!(main["branch"], "main");
    assert_eq!(main["worktree"], Value::Null);
}

#[tokio::test]
async fn a_mission_refuses_a_reviewer_that_could_write_without_asking() {
    let fixture = Fixture::new(Some(json!({}))).await;
    let host = &fixture.host;
    // Any executable makes the Codex CLI adapter count as installed; no turn is started.
    host.dispatch(
        "settings.set",
        json!({"scope":"user","key":"agents.codex.executable","value":"/bin/sh"}),
    )
    .await
    .unwrap();
    let claude = |mode: &str| json!({"adapterId":"claude-code","permissionMode":mode});
    let create = |reviewer: Value| {
        host.dispatch(
            "missions.create",
            json!({"workspaceId":fixture.workspace,"goal":"Implement the fixture tasks.","options":{},
                   "crew":{"planner":claude("plan"),"implementers":[claude("acceptEdits")],"reviewer":reviewer}}),
        )
    };
    let refused = create(json!({"adapterId":"codex","permissionMode":"workspace-write"}))
        .await
        .unwrap_err();
    assert_eq!(refused.code, ErrorCode::InvalidParams);
    assert_eq!(
        refused.message,
        "Codex (CLI) cannot be a reviewer in permission mode workspace-write: it could change files without asking and cannot run read-only that way. Choose a read-only mode or another adapter."
    );
    assert!(
        host.dispatch("missions.list", json!({"workspaceId":fixture.workspace}))
            .await
            .unwrap()["missions"]
            .as_array()
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn a_handed_off_planner_stays_read_only_and_keeps_the_integration_worktree() {
    let fixture = Fixture::new(Some(
        json!({"noChanges":true,"tasks":[step("t1","result.txt",&[])]}),
    ))
    .await;
    let m = fixture
        .start(
            json!({"approvePlan":false,"approveMerges":false}),
            false,
            false,
        )
        .await;
    let ended = fixture.wait(&m.id, terminal).await;
    assert_eq!(ended.mission.status, MissionStatus::NeedsAttention);
    let handed = fixture
        .host
        .dispatch(
            "agents.handoff",
            json!({"sessionId": ended.mission.planner_session_id, "toAdapterId": "codex"}),
        )
        .await
        .unwrap();
    assert_eq!(
        handed["cwd"].as_str(),
        Some(m.integration_worktree.as_str())
    );
    assert_eq!(handed["permissionMode"], "read-only");
    let discard = json!({"missionId":m.id,"action":"discard","confirm":true});
    let refused = fixture
        .host
        .dispatch("missions.finish", discard.clone())
        .await
        .unwrap_err();
    assert_eq!(refused.code, ErrorCode::Conflict);
    assert_eq!(refused.details.unwrap()["kind"], "handed_off_worktree");
    assert!(Path::new(&m.integration_worktree).exists());
    fixture
        .host
        .dispatch("agents.deleteSession", json!({"sessionId": handed["id"]}))
        .await
        .unwrap();
    fixture
        .host
        .dispatch("missions.finish", discard)
        .await
        .unwrap();
    assert!(!Path::new(&m.integration_worktree).exists());
}

fn claude(mode: &str) -> Value {
    json!({"adapterId":"claude-code","permissionMode":mode,"model":"haiku"})
}
pub(crate) fn crew() -> Value {
    json!({"planner":claude("plan"),"implementers":[claude("acceptEdits")],"reviewer":null})
}
pub(crate) fn quick(extra: Value) -> Value {
    let mut options = json!({"approvePlan":false,"approveMerges":false});
    options
        .as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    options
}
fn count(data: &MissionDetails, kind: &str) -> usize {
    data.log.iter().filter(|entry| entry.kind == kind).count()
}

#[tokio::test]
async fn a_cancelled_turn_is_not_committed_and_retry_continues_in_place() {
    let f = Fixture::new(Some(json!({"hold":["t1"],"writeBeforeHold":true,
        "tasks":[step("t1","one.txt",&[])]})))
    .await;
    let m = f.create(crew(), quick(json!({})), None).await.unwrap();
    f.wait_for_marker("t1.started").await;
    let running = f.get(&m.id).await;
    let tree = PathBuf::from(running.tasks[0].worktree_path.clone().unwrap());
    let session = running.tasks[0].session_id.clone().unwrap();
    tokio::time::timeout(Duration::from_secs(10), async {
        while !tree.join("one.txt").exists() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    // The user stops the implementer's turn from its conversation.
    f.call("agents.cancel", json!({"sessionId":session}))
        .await
        .unwrap();
    let stopped = f.wait(&m.id, terminal).await;
    assert_eq!(stopped.mission.status, MissionStatus::NeedsAttention);
    let task = &stopped.tasks[0];
    assert_eq!(task.status, MissionTaskStatus::Cancelled);
    assert!(task.commit_sha.is_none());
    for kind in ["commit", "validating", "reviewing", "merging"] {
        assert_eq!(count(&stopped, kind), 0, "{kind}");
    }
    assert_eq!(git(&tree, &["status", "--porcelain"]), "?? one.txt\n");

    fs::File::create(f.marker("release")).unwrap();
    f.call("missions.retryTask", json!({"missionId":m.id,"key":"t1"}))
        .await
        .unwrap();
    let done = f.wait(&m.id, terminal).await;
    assert_eq!(done.mission.status, MissionStatus::Completed);
    // Same worktree and session: the agent resumed its own conversation.
    assert_eq!(done.tasks[0].worktree_path.as_deref(), tree.to_str());
    assert_eq!(done.tasks[0].session_id.as_deref(), Some(session.as_str()));
    assert_eq!(count(&done, "retried"), 1);
    assert_eq!(
        fs::read_to_string(Path::new(&m.integration_worktree).join("one.txt")).unwrap(),
        "revised content t1\n"
    );
}

#[tokio::test]
async fn retry_in_place_keeps_the_worktree_and_its_commits() {
    let f = Fixture::new(Some(json!({"tasks":[step("t1","result.txt",&[])]}))).await;
    let options = quick(json!({"maxReviewRounds":0,
        "validation":{"argv":["grep","-q","revised","result.txt"]}}));
    let m = f.create(crew(), options, None).await.unwrap();
    let failed = f.wait(&m.id, terminal).await;
    let task = &failed.tasks[0];
    assert_eq!(task.status, MissionTaskStatus::Failed);
    let first = task.commit_sha.clone().unwrap();
    let tree = task.worktree_path.clone().unwrap();
    f.call("missions.retryTask", json!({"missionId":m.id,"key":"t1"}))
        .await
        .unwrap();
    let done = f.wait(&m.id, terminal).await;
    assert_eq!(done.mission.status, MissionStatus::Completed);
    let task = &done.tasks[0];
    assert_eq!(task.worktree_path.as_deref(), Some(tree.as_str()));
    assert_ne!(task.commit_sha.as_deref(), Some(first.as_str()));
    // The first commit is kept: the retried work is committed on top of it.
    git(
        &f.root,
        &[
            "merge-base",
            "--is-ancestor",
            &first,
            task.commit_sha.as_deref().unwrap(),
        ],
    );
}

#[tokio::test]
async fn retry_after_the_task_conversation_was_deleted_starts_a_new_one() {
    let f = Fixture::new(Some(json!({"tasks":[step("t1","result.txt",&[])]}))).await;
    let options = quick(json!({"maxReviewRounds":0,
        "validation":{"argv":["grep","-q","revised","result.txt"]}}));
    let m = f.create(crew(), options, None).await.unwrap();
    let failed = f.wait(&m.id, terminal).await;
    let task = &failed.tasks[0];
    assert_eq!(task.status, MissionTaskStatus::Failed);
    let old = task.session_id.clone().unwrap();
    f.call("agents.deleteSession", json!({"sessionId":old}))
        .await
        .unwrap();
    f.call("missions.retryTask", json!({"missionId":m.id,"key":"t1"}))
        .await
        .unwrap();
    let done = f.wait(&m.id, terminal).await;
    let task = &done.tasks[0];
    // The retried turn ran in a new conversation: it got to validation again instead of
    // failing on the deleted session. A new conversation does not resume, so the stand-in
    // writes its first content and validation fails as in the first round.
    let new = task.session_id.clone().unwrap();
    assert_ne!(new, old);
    assert_eq!(task.validation.as_ref().unwrap().exit_code, Some(1));
    assert_eq!(count(&done, "session"), 1);
    let history = f
        .call("agents.getSession", json!({"sessionId":new}))
        .await
        .unwrap();
    assert!(
        history["events"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["event"]["type"] == "userMessage")
    );
}

#[tokio::test]
async fn a_timed_out_turn_fails_its_step_and_releases_its_slot() {
    let f = Fixture::new(Some(json!({"hold":["t1"],
        "tasks":[step("t1","one.txt",&[]),step("t2","two.txt",&[])]})))
    .await;
    let options = quick(json!({"maxParallel":1,"implementerTimeoutSecs":1}));
    let m = f.create(crew(), options, None).await.unwrap();
    let end = f.wait(&m.id, terminal).await;
    assert_eq!(end.mission.status, MissionStatus::NeedsAttention);
    let (t1, t2) = (&end.tasks[0], &end.tasks[1]);
    assert_eq!(t1.status, MissionTaskStatus::Failed);
    assert_eq!(t1.error.as_deref(), Some("Agent turn timed out after 1 s"));
    // The single mission slot went to t2 once t1's hung agent was stopped.
    assert_eq!(t2.status, MissionTaskStatus::Merged);
    let session = f
        .call("agents.getSession", json!({"sessionId":t1.session_id}))
        .await
        .unwrap();
    assert_ne!(session["session"]["status"], "running");
    // No host slot is left held.
    let slots = f.host.missions.slots();
    let held: Vec<_> = (0..vc_orchestrator::DEFAULT_MAX_PROCESSES)
        .map(|_| slots.try_acquire().unwrap())
        .collect();
    assert_eq!(held.len(), vc_orchestrator::DEFAULT_MAX_PROCESSES);
}

#[tokio::test]
async fn automatic_retries_are_bounded_and_never_follow_a_failed_validation() {
    let f = Fixture::new(Some(
        json!({"hold":["t1"],"tasks":[step("t1","one.txt",&[])]}),
    ))
    .await;
    let options = quick(json!({"implementerTimeoutSecs":1,"maxAutoRetries":1}));
    let m = f.create(crew(), options, None).await.unwrap();
    let end = f.wait(&m.id, terminal).await;
    let task = &end.tasks[0];
    assert_eq!(task.status, MissionTaskStatus::Failed);
    assert_eq!(task.auto_retries, 1);
    assert_eq!(count(&end, "auto_retry"), 1);
    assert!(end.log.iter().any(|e| {
        e.message
            .starts_with("Automatic retry 1 of 1 in the same worktree")
    }));
    // Two turns ran in the same worktree.
    assert_eq!(f.agents_trace("t1").len(), 2);

    let f = Fixture::new(Some(
        json!({"alwaysInvalid":true,"tasks":[step("t1","result.txt",&[])]}),
    ))
    .await;
    let options = quick(json!({"maxAutoRetries":2,"maxReviewRounds":0,
        "validation":{"argv":["grep","-q","revised","result.txt"]}}));
    let m = f.create(crew(), options, None).await.unwrap();
    let end = f.wait(&m.id, terminal).await;
    assert_eq!(end.tasks[0].status, MissionTaskStatus::Failed);
    assert_eq!(count(&end, "auto_retry"), 0);
    assert_eq!(end.tasks[0].auto_retries, 0);
}

pub(crate) fn direct(key: &str, file: &str, spec: Value) -> Value {
    let mut task = step(key, file, &[]);
    task["spec"] = spec;
    task
}

#[tokio::test]
async fn direct_assignment_runs_without_a_planner_in_priority_order() {
    let f = Fixture::new(Some(json!({"serialTrace":true,"tasks":[
        step("t1","one.txt",&[]),step("t2","two.txt",&[]),step("t3","three.txt",&[])]})))
    .await;
    f.install_codex().await;
    let codex = json!({"adapterId":"codex","permissionMode":"workspace-write","model":"gpt-6.1"});
    let tasks = json!([
        direct(
            "t1",
            "one.txt",
            json!({"assignee":codex,"scope":["one.txt"],
            "interfaces":["exports.one()"],"acceptance":["one.txt names its task"],
            "docs":["README.md"],
            "completion":{"kind":"validation","argv":["grep","-q","t1","one.txt"],"timeoutSecs":10}})
        ),
        direct("t2", "two.txt", json!({"priority":1})),
        direct("t3", "three.txt", json!({"priority":2})),
    ]);
    // An implementer that cannot write is refused for a task as for the crew.
    let mut read_only = tasks.clone();
    read_only[0]["spec"]["assignee"]["permissionMode"] = json!("read-only");
    let refused = f
        .create(crew(), quick(json!({"maxParallel":1})), Some(read_only))
        .await
        .unwrap_err();
    assert_eq!(refused.code, ErrorCode::InvalidParams);

    let m = f
        .create(
            crew(),
            json!({"maxParallel":1,"approveMerges":false}),
            Some(tasks),
        )
        .await
        .unwrap();
    assert_eq!(m.status, MissionStatus::AwaitingPlanApproval);
    assert!(m.planner_session_id.is_none());
    let plan = f.get(&m.id).await;
    assert_eq!(plan.tasks[0].spec.scope, ["one.txt"]);
    assert_eq!(count(&plan, "planning"), 0);
    // The user edits a task before approving: the stored fields follow.
    let mut edited: Vec<MissionPlanStep> = plan
        .tasks
        .iter()
        .map(|t| {
            serde_json::from_value(
                json!({"key":t.key,"title":t.title,"description":t.description,
            "dependsOn":t.depends_on,"files":t.files,"spec":t.spec}),
            )
            .unwrap()
        })
        .collect();
    edited[1].spec.acceptance = vec!["two.txt exists".into()];
    f.call(
        "missions.updatePlan",
        json!({"missionId":m.id,"tasks":edited}),
    )
    .await
    .unwrap();
    f.call("missions.approvePlan", json!({"missionId":m.id}))
        .await
        .unwrap();
    let done = f.wait(&m.id, terminal).await;
    assert_eq!(done.mission.status, MissionStatus::Completed);
    assert_eq!(done.tasks[1].spec.acceptance, ["two.txt exists"]);
    // Highest priority first, then plan order.
    assert_eq!(
        fs::read_to_string(f.marker("order")).unwrap(),
        "t3 started\nt3 finished\nt2 started\nt2 finished\nt1 started\nt1 finished\n"
    );
    assert!(f.agents_trace("t1")[0].starts_with("codex "));
    assert!(f.agents_trace("t2")[0].starts_with("claude "));
    // The task's own completion command ran; the others have none.
    assert_eq!(
        done.tasks[0].validation.as_ref().unwrap().command,
        ["grep", "-q", "t1", "one.txt"]
    );
    assert!(done.tasks[1].validation.is_none());
    let passport = f
        .call("missions.passport", json!({"missionId":m.id,"key":"t1"}))
        .await
        .unwrap();
    let markdown = passport["markdown"].as_str().unwrap();
    for text in [
        "Scope (the only paths this task may change):\n- one.txt",
        "Required interfaces:\n- exports.one()",
        "Relevant documentation:\n- README.md",
        "one.txt names its task",
        "`grep -q t1 one.txt` exits with code 0",
    ] {
        assert!(markdown.contains(text), "{text}\n{markdown}");
    }
    assert_eq!(
        passport["passport"]["relevantFiles"],
        json!(["one.txt", "README.md"])
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_failed_task_is_reassigned_to_another_agent_in_the_same_worktree_and_merges() {
    let f = Fixture::new(Some(json!({"failAs":{"t1":"claude"},
        "tasks":[step("t1","one.txt",&[])]})))
    .await;
    f.install_codex().await;
    let m = f.create(crew(), quick(json!({})), None).await.unwrap();
    let failed = f.wait(&m.id, terminal).await;
    let task = &failed.tasks[0];
    assert_eq!(task.status, MissionTaskStatus::Failed);
    let first = task.session_id.clone().unwrap();
    let tree = task.worktree_path.clone().unwrap();
    let codex = json!({"adapterId":"codex","permissionMode":"workspace-write","model":"gpt-6.1"});
    let reassign = |role: Value, reason: &str| json!({"missionId":m.id,"key":"t1","role":role,"reason":reason});
    assert_eq!(
        f.call("missions.reassignTask", reassign(codex.clone(), " "))
            .await
            .unwrap_err()
            .code,
        ErrorCode::InvalidParams
    );
    // An adapter whose manifest has no file operations cannot implement.
    let base = crate::share_agents_tests::provider().await;
    let account = f
        .call(
            "accounts.create",
            json!({"provider":"openai-compatible","alias":"Team API",
            "authMethod":"none","baseUrl":base,"metered":true,"allowPlainHttp":true}),
        )
        .await
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let api =
        json!({"adapterId":format!("api:{account}"),"permissionMode":"chat-only","model":null});
    let refused = f
        .call("missions.reassignTask", reassign(api, "Use the API"))
        .await
        .unwrap_err();
    assert_eq!(refused.code, ErrorCode::InvalidParams);
    assert_eq!(
        refused.message,
        "Team API cannot be an implementer: it has no filesystem operations."
    );
    assert_eq!(refused.details.unwrap()["kind"], "role_unsupported");

    f.call(
        "missions.reassignTask",
        reassign(codex, "Claude Code failed on this task"),
    )
    .await
    .unwrap();
    let done = f.wait(&m.id, terminal).await;
    assert_eq!(
        done.mission.status,
        MissionStatus::Completed,
        "{:?}",
        done.log
    );
    let task = &done.tasks[0];
    assert_eq!(task.previous_sessions, std::slice::from_ref(&first));
    assert_ne!(task.session_id.as_deref(), Some(first.as_str()));
    assert_eq!(task.worktree_path.as_deref(), Some(tree.as_str()));
    let session = f
        .call("agents.getSession", json!({"sessionId":task.session_id}))
        .await
        .unwrap();
    assert_eq!(session["session"]["adapterId"], "codex");
    assert_eq!(session["session"]["cwd"], tree.as_str());
    // In the overview the replaced agent has no role, pipeline or diff the mission records.
    let page: AgentOverview = serde_json::from_value(
        f.call(
            "agents.overview",
            json!({"ids":[first, task.session_id.clone().unwrap()]}),
        )
        .await
        .unwrap(),
    )
    .unwrap();
    let row = |id: &str| page.rows.iter().find(|row| row.id == id).unwrap();
    let replaced = row(&first);
    assert_eq!(replaced.source, AgentSource::Mission);
    assert!(replaced.role.is_none() && replaced.milestones.is_none() && replaced.files.is_none());
    let current = row(task.session_id.as_deref().unwrap());
    assert_eq!(current.role.as_deref(), Some("implementer"));
    assert!(current.milestones.is_some());
    // Both agents worked in the one worktree, Claude first.
    let trace = f.agents_trace("t1");
    assert_eq!(trace, [format!("claude {tree}"), format!("codex {tree}")]);
    assert!(done.log.iter().any(|e| e.kind == "reassigned"
        && e.message == "Reassigned from Claude Code (CLI) (haiku) to Codex (CLI) (gpt-6.1): Claude Code failed on this task"));
    // The package the new agent got: Claude's uncommitted work and its failure.
    let package = f
        .call("missions.passport", json!({"missionId":m.id,"key":"t1"}))
        .await
        .unwrap();
    // The file Claude wrote is listed as uncommitted (untracked files carry no patch).
    assert_eq!(
        package["passport"]["changes"]["stat"], "? one.txt",
        "{package}"
    );
    assert_eq!(
        package["passport"]["knownFailures"],
        json!(["claude stand-in failed on t1"])
    );
    assert_eq!(
        fs::read_to_string(Path::new(&m.integration_worktree).join("one.txt")).unwrap(),
        "revised content t1\n"
    );
}

#[tokio::test]
async fn the_host_wide_ceiling_holds_across_missions() {
    let f = Fixture::new(Some(json!({"hold":true,"serialTrace":true,
        "tasks":[step("t1","one.txt",&[]),step("t2","two.txt",&[]),step("t3","three.txt",&[])]})))
    .await;
    f.call(
        "settings.set",
        json!({"scope":"user","key":vc_orchestrator::MAX_PROCESSES_SETTING,"value":1}),
    )
    .await
    .unwrap();
    let tasks = json!([step("t1", "one.txt", &[])]);
    let first = f
        .create(crew(), quick(json!({})), Some(tasks.clone()))
        .await
        .unwrap();
    f.wait_for_marker("t1.started").await;
    // The second mission could run three tasks at once; the host allows one turn in all.
    let three = json!([
        step("t1", "one.txt", &[]),
        step("t2", "two.txt", &[]),
        step("t3", "three.txt", &[])
    ]);
    let second = f
        .create(crew(), quick(json!({"maxParallel":3})), Some(three))
        .await
        .unwrap();
    let waiting = f.wait(&second.id, |d| count(d, "host_limit") > 0).await;
    assert_eq!(waiting.tasks[0].status, MissionTaskStatus::Ready);
    assert_eq!(waiting.mission.status, MissionStatus::Running);
    assert!(waiting.tasks[0].session_id.is_none());
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(
        fs::read_to_string(f.marker("order")).unwrap(),
        "t1 started\n"
    );
    fs::File::create(f.marker("release")).unwrap();
    for id in [&first.id, &second.id] {
        let end = f.wait(id, terminal).await;
        assert_eq!(
            end.mission.status,
            MissionStatus::Completed,
            "{:?}",
            (&end.tasks, &end.log)
        );
    }
    // Never two at once: every start is followed by its finish.
    let order = fs::read_to_string(f.marker("order")).unwrap();
    let lines: Vec<_> = order.lines().collect();
    assert_eq!(lines.len(), 8, "{order}");
    for pair in lines.chunks(2) {
        assert_eq!(
            pair[0].replace(" started", ""),
            pair[1].replace(" finished", ""),
            "{order}"
        );
    }
    // One log entry for the whole wait, not one per slot the mission was handed.
    assert_eq!(count(&f.get(&second.id).await, "host_limit"), 1);
}

#[tokio::test]
async fn a_restarted_turn_keeps_its_slot_while_a_mission_waits_for_one() {
    let f = Fixture::new(Some(json!({"hold":["t1"],
        "tasks":[step("t1","one.txt",&[]),step("m1","m1.txt",&[])]})))
    .await;
    f.call(
        "settings.set",
        json!({"scope":"user","key":vc_orchestrator::MAX_PROCESSES_SETTING,"value":1}),
    )
    .await
    .unwrap();
    let session = f
        .call(
            "agents.createSession",
            json!({"workspaceId":f.workspace,"adapterId":"claude-code","permissionMode":"acceptEdits"}),
        )
        .await
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    f.call(
        "agents.send",
        json!({"sessionId":session,"text":"Task t1: hold the only slot"}),
    )
    .await
    .unwrap();
    f.wait_for_marker("t1.started").await;
    let m = f
        .create(
            crew(),
            quick(json!({})),
            Some(json!([step("m1", "m1.txt", &[])])),
        )
        .await
        .unwrap();
    f.wait(&m.id, |d| count(d, "host_limit") > 0).await;
    let pid = f.call("host.processes", json!({})).await.unwrap()[0]["pid"].clone();
    fs::remove_file(f.marker("t1.started")).unwrap();
    // The waiting mission does not take the slot between the stop and the new send.
    f.call("host.processRestart", json!({ "pid": pid }))
        .await
        .unwrap();
    f.wait_for_marker("t1.started").await;
    assert!(!f.marker("m1.started").exists());
    fs::File::create(f.marker("release")).unwrap();
    assert_eq!(
        f.wait(&m.id, terminal).await.mission.status,
        MissionStatus::Completed
    );
}

#[tokio::test]
async fn out_of_scope_changes_block_the_merge_until_accepted_and_the_queue_lists_them() {
    let f = Fixture::new(Some(json!({"extraFiles":{"t1":["notes/extra.md"]},
        "tasks":[step("t1","one.txt",&[])]})))
    .await;
    let tasks = json!([direct("t1", "one.txt", json!({"scope":["one.txt"]}))]);
    let m = f
        .create(crew(), quick(json!({})), Some(tasks.clone()))
        .await
        .unwrap();
    // Another mission waits for plan approval.
    let plan = f
        .create(crew(), json!({"approvePlan":true}), Some(tasks))
        .await
        .unwrap();
    let gate = f
        .wait(&m.id, |d| {
            d.tasks[0].status == MissionTaskStatus::AwaitingMergeApproval
        })
        .await;
    assert_eq!(gate.tasks[0].out_of_scope, ["notes/extra.md"]);
    assert_eq!(count(&gate, "out_of_scope"), 1);
    let queue: MissionQueue =
        serde_json::from_value(f.call("missions.queue", json!({})).await.unwrap()).unwrap();
    let kinds: Vec<_> = queue
        .items
        .iter()
        .map(|item| (item.kind, item.mission_id.as_str()))
        .collect();
    assert!(
        kinds.contains(&(MissionQueueKind::OutOfScope, m.id.as_str())),
        "{kinds:?}"
    );
    assert!(
        kinds.contains(&(MissionQueueKind::PlanApproval, plan.id.as_str())),
        "{kinds:?}"
    );
    let key = json!({"missionId":m.id,"key":"t1"});
    let refused = f
        .call("missions.approveMerge", key.clone())
        .await
        .unwrap_err();
    assert_eq!(refused.code, ErrorCode::Conflict);
    assert_eq!(refused.details.unwrap()["kind"], "out_of_scope");
    f.call("missions.acceptScope", key.clone()).await.unwrap();
    let queue: MissionQueue =
        serde_json::from_value(f.call("missions.queue", json!({})).await.unwrap()).unwrap();
    assert!(
        queue
            .items
            .iter()
            .any(|item| item.kind == MissionQueueKind::MergeApproval
                && item.task_key.as_deref() == Some("t1"))
    );
    f.call("missions.approveMerge", key).await.unwrap();
    let done = f.wait(&m.id, terminal).await;
    assert_eq!(done.mission.status, MissionStatus::Completed);
    // Both decisions are recorded.
    assert_eq!(count(&done, "scope_accepted"), 1);
    assert_eq!(count(&done, "merge_approved"), 1);
    assert!(
        Path::new(&m.integration_worktree)
            .join("notes/extra.md")
            .is_file()
    );
}

#[tokio::test]
async fn a_mission_interrupted_while_planning_plans_again() {
    let mut f = Fixture::new(Some(
        json!({"holdPlan":true,"tasks":[step("t1","one.txt",&[])]}),
    ))
    .await;
    let m = f.create(crew(), json!({}), None).await.unwrap();
    f.wait_for_marker("plan.started").await;
    drop(f.host);
    f.host = engine(&f.root, &f.data);
    f.host
        .dispatch("workspace.open", json!({"path":f.root}))
        .await
        .unwrap();
    let stopped = f.get(&m.id).await;
    assert_eq!(stopped.mission.status, MissionStatus::NeedsAttention);
    assert_eq!(
        stopped.mission.error.as_deref(),
        Some("The host restarted while the mission was planning")
    );
    fs::File::create(f.marker("release")).unwrap();
    let id = json!({"missionId":m.id});
    f.call("missions.replan", id.clone()).await.unwrap();
    let planned = f
        .wait(&m.id, |d| {
            d.mission.status == MissionStatus::AwaitingPlanApproval
        })
        .await;
    assert_eq!(planned.tasks.len(), 1);
    assert_eq!(count(&planned, "replanning"), 1);
    // A mission that has tasks is not planned again.
    assert_eq!(
        f.call("missions.replan", id).await.unwrap_err().code,
        ErrorCode::Conflict
    );
}

#[tokio::test]
async fn a_freed_host_slot_goes_to_the_mission_that_waited_first() {
    let f = Fixture::new(Some(json!({"hold":["a1"],"serialTrace":true,"tasks":[
        step("a1","a1.txt",&[]),step("a2","a2.txt",&["a1"]),step("b1","b1.txt",&[])]})))
    .await;
    f.call(
        "settings.set",
        json!({"scope":"user","key":vc_orchestrator::MAX_PROCESSES_SETTING,"value":1}),
    )
    .await
    .unwrap();
    let a = f
        .create(
            crew(),
            quick(json!({})),
            Some(json!([
                step("a1", "a1.txt", &[]),
                step("a2", "a2.txt", &["a1"])
            ])),
        )
        .await
        .unwrap();
    f.wait_for_marker("a1.started").await;
    let b = f
        .create(
            crew(),
            quick(json!({})),
            Some(json!([step("b1", "b1.txt", &[])])),
        )
        .await
        .unwrap();
    f.wait(&b.id, |d| count(d, "host_limit") > 0).await;
    fs::File::create(f.marker("release")).unwrap();
    for id in [&a.id, &b.id] {
        assert_eq!(
            f.wait(id, terminal).await.mission.status,
            MissionStatus::Completed
        );
    }
    // The slot a1 freed went to b1, which waited, not to a2, which became ready after it.
    assert_eq!(
        fs::read_to_string(f.marker("order")).unwrap(),
        "a1 started\na1 finished\nb1 started\nb1 finished\na2 started\na2 finished\n"
    );
}

#[tokio::test]
async fn renames_and_type_changes_outside_the_scope_block_the_merge() {
    let f = Fixture::new(Some(json!({
        "renames":{"t1":[["outside/config.txt","src/config.txt"]]},
        "symlinks":{"t1":{"outside/b.txt":"config.txt"}},
        "tasks":[step("t1","src/one.txt",&[])]})))
    .await;
    fs::create_dir(f.root.join("outside")).unwrap();
    fs::write(f.root.join("outside/config.txt"), "setting\n").unwrap();
    fs::write(f.root.join("outside/b.txt"), "b\n").unwrap();
    git(&f.root, &["add", "-A", "--"]);
    git(&f.root, &["commit", "-m", "Outside files"]);
    let tasks = json!([direct("t1", "src/one.txt", json!({"scope":["src"]}))]);
    let m = f
        .create(crew(), quick(json!({})), Some(tasks))
        .await
        .unwrap();
    let gate = f
        .wait(&m.id, |d| {
            d.tasks[0].status == MissionTaskStatus::AwaitingMergeApproval || terminal(d)
        })
        .await;
    assert_eq!(
        gate.tasks[0].status,
        MissionTaskStatus::AwaitingMergeApproval,
        "{:?}",
        gate.log
    );
    // The rename's source and the file that became a symlink are both outside `src`.
    assert_eq!(
        gate.tasks[0].out_of_scope,
        ["outside/b.txt", "outside/config.txt"]
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_reassigned_task_continues_after_its_earlier_conversation_is_deleted() {
    let f = Fixture::new(Some(json!({"failAs":{"t1":"claude"},
        "tasks":[step("t1","one.txt",&[])]})))
    .await;
    f.install_codex().await;
    let m = f
        .create(crew(), quick(json!({"approveMerges":true})), None)
        .await
        .unwrap();
    let failed = f.wait(&m.id, terminal).await;
    let first = failed.tasks[0].session_id.clone().unwrap();
    f.call("agents.deleteSession", json!({"sessionId":first}))
        .await
        .unwrap();
    let codex = json!({"adapterId":"codex","permissionMode":"workspace-write","model":"gpt-6.1"});
    f.call(
        "missions.reassignTask",
        json!({"missionId":m.id,"key":"t1","role":codex,"reason":"Claude failed"}),
    )
    .await
    .unwrap();
    let gate = |d: &MissionDetails| {
        d.tasks[0].status == MissionTaskStatus::AwaitingMergeApproval || terminal(d)
    };
    let waiting = f.wait(&m.id, gate).await;
    assert_eq!(
        waiting.tasks[0].status,
        MissionTaskStatus::AwaitingMergeApproval,
        "{:?}",
        waiting.log
    );
    let note = format!(
        "The earlier agent's conversation {first} was deleted; its history is unavailable. Its changes are in the worktree."
    );
    let package = f
        .call("missions.passport", json!({"missionId":m.id,"key":"t1"}))
        .await
        .unwrap();
    assert!(
        package["passport"]["knownFailures"]
            .as_array()
            .unwrap()
            .contains(&json!(note)),
        "{package}"
    );
    // The next round's package no longer carries the earlier agent's history.
    f.call(
        "missions.rejectTask",
        json!({"missionId":m.id,"key":"t1","feedback":"Keep going"}),
    )
    .await
    .unwrap();
    f.wait(&m.id, |d| d.tasks[0].round == 1).await;
    let waiting = f.wait(&m.id, gate).await;
    assert_eq!(
        waiting.tasks[0].status,
        MissionTaskStatus::AwaitingMergeApproval,
        "{:?}",
        waiting.log
    );
    let package = f
        .call("missions.passport", json!({"missionId":m.id,"key":"t1"}))
        .await
        .unwrap();
    assert_eq!(
        package["passport"]["knownFailures"],
        json!(["User requested changes: Keep going"])
    );
    f.call(
        "missions.approveMerge",
        json!({"missionId":m.id,"key":"t1"}),
    )
    .await
    .unwrap();
    assert_eq!(
        f.wait(&m.id, terminal).await.mission.status,
        MissionStatus::Completed
    );
}

#[tokio::test]
async fn a_process_exit_is_retried_automatically_within_the_bound() {
    let f = Fixture::new(Some(json!({"failAs":{"t1":"claude"},
        "tasks":[step("t1","one.txt",&[])]})))
    .await;
    let m = f
        .create(crew(), quick(json!({"maxAutoRetries":1})), None)
        .await
        .unwrap();
    let end = f.wait(&m.id, terminal).await;
    let task = &end.tasks[0];
    assert_eq!(task.status, MissionTaskStatus::Failed);
    assert_eq!(task.auto_retries, 1);
    assert_eq!(count(&end, "auto_retry"), 1);
    assert_eq!(f.agents_trace("t1").len(), 2);
}

#[tokio::test]
async fn a_reviewer_turn_that_times_out_or_is_cancelled_stops_the_task() {
    let reviewed = json!({"planner":claude("plan"),"implementers":[claude("acceptEdits")],"reviewer":claude("plan")});
    let f = Fixture::new(Some(
        json!({"holdReview":true,"tasks":[step("t1","one.txt",&[])]}),
    ))
    .await;
    let m = f
        .create(
            reviewed.clone(),
            quick(json!({"reviewerTimeoutSecs":1})),
            None,
        )
        .await
        .unwrap();
    let end = f.wait(&m.id, terminal).await;
    assert_eq!(end.tasks[0].status, MissionTaskStatus::Failed);
    assert_eq!(
        end.tasks[0].error.as_deref(),
        Some("Agent turn timed out after 1 s")
    );
    for kind in ["review_unavailable", "awaiting_merge_approval", "merged"] {
        assert_eq!(count(&end, kind), 0, "{kind}");
    }

    let f = Fixture::new(Some(
        json!({"holdReview":true,"tasks":[step("t1","one.txt",&[])]}),
    ))
    .await;
    let m = f.create(reviewed, quick(json!({})), None).await.unwrap();
    let reviewing = f
        .wait(&m.id, |d| {
            d.tasks
                .first()
                .is_some_and(|t| t.status == MissionTaskStatus::Reviewing)
        })
        .await;
    let session = reviewing.tasks[0].review_session_id.clone().unwrap();
    tokio::time::timeout(Duration::from_secs(10), async {
        while f
            .call("agents.getSession", json!({"sessionId":session}))
            .await
            .unwrap()["session"]["status"]
            != "running"
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    f.call("agents.cancel", json!({"sessionId":session}))
        .await
        .unwrap();
    let end = f.wait(&m.id, terminal).await;
    assert_eq!(end.tasks[0].status, MissionTaskStatus::Cancelled);
    for kind in ["review_unavailable", "awaiting_merge_approval", "merged"] {
        assert_eq!(count(&end, kind), 0, "{kind}");
    }
}

#[tokio::test]
async fn missions_and_arenas_share_the_host_wide_ceiling() {
    let f = Fixture::new(Some(json!({"hold":["m1"],"serialTrace":true,
        "tasks":[step("m1","m1.txt",&[]),step("x1","x1.txt",&[])]})))
    .await;
    f.call(
        "settings.set",
        json!({"scope":"user","key":vc_orchestrator::MAX_PROCESSES_SETTING,"value":1}),
    )
    .await
    .unwrap();
    let m = f
        .create(
            crew(),
            quick(json!({})),
            Some(json!([step("m1", "m1.txt", &[])])),
        )
        .await
        .unwrap();
    f.wait_for_marker("m1.started").await;
    // The stand-in answers an arena prompt as task x1.
    let contestant = claude("acceptEdits");
    let arena: ArenaDetails = serde_json::from_value(
        f.call(
            "arena.create",
            json!({"workspaceId":f.workspace,"prompt":"Task x1: arena run",
                "contestants":[contestant.clone(),contestant],"validation":null}),
        )
        .await
        .unwrap(),
    )
    .unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(
        fs::read_to_string(f.marker("order")).unwrap(),
        "m1 started\n"
    );
    fs::File::create(f.marker("release")).unwrap();
    assert_eq!(
        f.wait(&m.id, terminal).await.mission.status,
        MissionStatus::Completed
    );
    tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            let details: ArenaDetails = serde_json::from_value(
                f.call("arena.get", json!({"arenaId":arena.arena.id}))
                    .await
                    .unwrap(),
            )
            .unwrap();
            if details.arena.status != "running" {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .unwrap();
    // One process at a time across the mission and the arena.
    assert_eq!(
        fs::read_to_string(f.marker("order")).unwrap(),
        "m1 started\nm1 finished\nx1 started\nx1 finished\nx1 started\nx1 finished\n"
    );
}
