use super::*;
use serde_json::json;
use std::{fs, os::unix::fs::PermissionsExt, process::Command, time::Duration};

struct Fixture {
    _temp: tempfile::TempDir,
    root: PathBuf,
    data: PathBuf,
    host: Arc<Host>,
    workspace: String,
}

impl Fixture {
    async fn new(scenario: Option<Value>) -> Self {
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

    fn marker(&self, name: &str) -> PathBuf {
        self._temp.path().join("markers").join(name)
    }

    async fn wait_for_marker(&self, name: &str) {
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

    async fn get(&self, id: &str) -> MissionDetails {
        serde_json::from_value(
            self.host
                .dispatch("missions.get", json!({"missionId":id}))
                .await
                .unwrap(),
        )
        .unwrap()
    }

    async fn wait(&self, id: &str, criteria: impl Fn(&MissionDetails) -> bool) -> MissionDetails {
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

fn step(key: &str, file: &str, deps: &[&str]) -> Value {
    json!({"key":key,"title":format!("Implement {key}"),"description":format!("Write the {file} file"),"dependsOn":deps,"files":[file]})
}
fn terminal(data: &MissionDetails) -> bool {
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
        passport["passport"]["completedWork"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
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
    assert_eq!(
        fixture
            .host
            .dispatch(
                "missions.finish",
                json!({"missionId":id,"action":"merge_into_base"})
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
            json!({"missionId":id,"action":"merge_into_base"}),
        )
        .await
        .unwrap();
    assert!(fixture.root.join("three.txt").exists());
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
    fixture
        .host
        .dispatch(
            "missions.retryTask",
            json!({"missionId":m.id,"key":conflict.key}),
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
