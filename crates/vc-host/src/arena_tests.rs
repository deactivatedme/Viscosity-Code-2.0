// This suite uses executable POSIX shell fixtures. Its process lifecycle remains
// unverified on Windows. The product and portable unit tests still build there.
#![cfg(unix)]
use super::*;
use serde_json::{Value, json};
use std::{fs, os::unix::fs::PermissionsExt, process::Command, time::Duration};

struct Fixture {
    dir: tempfile::TempDir,
    host: Arc<Host>,
    root: PathBuf,
    workspace: String,
}
impl Fixture {
    async fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("arena-workspace");
        fs::create_dir(&root).unwrap();
        let host = Host::new(HostConfig {
            data_dir: dir.path().join("data"),
            launch_path: None,
            allowed_roots: None,
            host_version: "test".into(),
            remote: Default::default(),
        })
        .unwrap();
        let workspace = host
            .dispatch("workspace.open", json!({"path":root}))
            .await
            .unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let this = Self {
            dir,
            host,
            root,
            workspace,
        };
        this.git(&["init", "-q", "-b", "main"]);
        this.git(&["config", "--local", "user.name", "Arena Fixture"]);
        this.git(&["config", "--local", "user.email", "fixture@localhost"]);
        this.git(&["config", "--local", "commit.gpgsign", "false"]);
        fs::write(
            this.root.join("math.js"),
            "function add(a,b){return a+b;} module.exports={add};\n",
        )
        .unwrap();
        fs::write(this.root.join("math.test.js"),"const test=require('node:test');const assert=require('node:assert/strict');const {add}=require('./math');test('add',()=>assert.equal(add(2,3),5));\n").unwrap();
        fs::write(this.root.join("README.md"), "# Arena fixture\n").unwrap();
        this.git(&["add", "-A", "--"]);
        this.git(&["commit", "-qm", "Fixture"]);
        this
    }
    fn git(&self, args: &[&str]) -> Vec<u8> {
        let output = Command::new("git")
            .args(["--no-optional-locks", "-C"])
            .arg(&self.root)
            .args(args)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        output.stdout
    }
    fn snapshot(&self) -> (Vec<u8>, Vec<u8>, Vec<u8>) {
        (
            self.git(&["rev-parse", "HEAD"]),
            self.git(&["status", "--porcelain"]),
            fs::read(self.root.join(".git/index")).unwrap(),
        )
    }
    async fn call(&self, method: &str, params: Value) -> Value {
        self.host.dispatch(method, params).await.unwrap()
    }
    async fn standins(&self) {
        let claude = self.dir.path().join("claude");
        let codex = self.dir.path().join("codex");
        let setup = r#"#!/bin/sh
case "$1" in
 --version) printf 'Fixture 1.0\n'; exit 0 ;;
 auth) printf '{"loggedIn":true}\n'; exit 0 ;;
 login) printf 'Logged in using ChatGPT\n'; exit 0 ;;
esac
prompt=$(cat)
case "$prompt" in
 *Cancel*) touch contestant-ready; exec python3 -c 'import signal; signal.alarm(30); signal.pause()' ;;
esac
"#;
        fs::write(&claude,setup.to_owned()+r#"
case "$PWD" in *-1) printf 'first\n' > first.txt;; esac
printf '%s\n' '{"type":"system","subtype":"init","session_id":"claude-arena","model":"arena-haiku"}'
printf '%s\n' '{"type":"assistant","message":{"id":"reply","content":[{"type":"text","text":"Claude finished"}]}}'
printf '%s\n' '{"type":"result","is_error":false,"usage":{"input_tokens":12,"output_tokens":4}}'
"#).unwrap();
        fs::write(&codex,setup.to_owned()+r#"
printf '%s\n' '{"type":"thread.started","thread_id":"codex-arena"}'
case "$PWD" in
 *-2) printf 'second\n' > second.txt ;;
 *-4) printf 'fixture backend failure\n' >&2; exit 9 ;;
esac
printf '%s\n' '{"type":"item.completed","item":{"id":"reply","type":"agent_message","text":"Codex finished"}}'
printf '%s\n' '{"type":"turn.completed","usage":{"input_tokens":22,"output_tokens":9}}'
"#).unwrap();
        for (key, file) in [
            ("agents.claude.executable", claude),
            ("agents.codex.executable", codex),
        ] {
            fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
            self.call(
                "settings.set",
                json!({"scope":"user","key":key,"value":file}),
            )
            .await;
        }
    }
    async fn launch(&self, prompt: &str, contestants: Value, validation: Value) -> ArenaDetails {
        serde_json::from_value(self.call("arena.create",json!({
            "workspaceId":self.workspace,"prompt":prompt,"contestants":contestants,"validation":validation
        })).await).unwrap()
    }
    async fn get(&self, id: &str) -> ArenaDetails {
        serde_json::from_value(self.call("arena.get", json!({"arenaId":id})).await).unwrap()
    }
    async fn finished(&self, id: &str, timeout: Duration) -> ArenaDetails {
        tokio::time::timeout(timeout, async {
            loop {
                let next = self.get(id).await;
                if next.arena.status != "running" {
                    return next;
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        })
        .await
        .unwrap()
    }
}
fn candidates(two: bool) -> Value {
    let mut list = vec![
        json!({"adapterId":"claude-code","model":"haiku","permissionMode":"acceptEdits"}),
        json!({"adapterId":"codex","permissionMode":"danger-full-access"}),
    ];
    if !two {
        list.extend([list[0].clone(), list[1].clone()]);
    }
    json!(list)
}

#[tokio::test]
async fn arena_isolates_worktrees_and_records_outcomes_pick_merge_cleanup() {
    let fixture = Fixture::new().await;
    fixture.standins().await;
    fs::write(fixture.root.join("uncommitted.txt"), "keep me").unwrap();
    let before = fixture.snapshot();
    let mut events = fixture.host.subscribe();
    let created = fixture
        .launch(
            "Make a fixture change",
            candidates(false),
            json!({"argv":["sh","-c","test ! -f second.txt"],"timeoutSecs":10}),
        )
        .await;
    for item in &created.contestants {
        let worktree = Path::new(item.worktree_path.as_deref().unwrap());
        assert!(!worktree.join("uncommitted.txt").exists());
    }
    let id = created.arena.id;
    let final_state = fixture.finished(&id, Duration::from_secs(18)).await;
    assert_eq!(fixture.snapshot(), before);
    assert!(!fixture.root.join("first.txt").exists());
    // Results are stored after the contestants' turns: the overview names the arena.
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let envelope = events.recv().await.unwrap();
            if envelope.event == "agents.overviewChanged"
                && envelope.payload["arenaIds"]
                    .as_array()
                    .unwrap()
                    .contains(&json!(id))
            {
                break;
            }
        }
    })
    .await
    .expect("agents.overviewChanged naming the arena");
    let winner = &final_state.contestants[0].session_id;
    let fixture = &fixture;
    let contestant = |reached: bool| async move {
        let page: AgentOverview = serde_json::from_value(
            fixture
                .call("agents.overview", json!({"ids":[winner]}))
                .await,
        )
        .unwrap();
        let row = page.rows.into_iter().next().unwrap();
        assert_eq!(row.source, AgentSource::Arena);
        let steps: Vec<_> = row
            .milestones
            .unwrap()
            .into_iter()
            .map(|step| (step.step, step.reached, step.exit_code))
            .collect();
        assert_eq!(
            steps,
            [
                (MilestoneStep::TurnStarted, true, None),
                (MilestoneStep::FirstOutput, true, None),
                (MilestoneStep::Committed, true, None),
                (MilestoneStep::Validated, true, Some(0)),
                (MilestoneStep::Merged, reached, None),
            ]
        );
        assert_eq!(row.validation.unwrap().exit_code, Some(0));
    };
    contestant(false).await;
    let results = &final_state.contestants;
    assert_eq!(
        results
            .iter()
            .map(|item| item.status.as_str())
            .collect::<Vec<_>>(),
        ["completed", "failed", "no_changes", "failed"]
    );
    assert_eq!(results[0].validation.as_ref().unwrap().exit_code, Some(0));
    assert_eq!(results[1].validation.as_ref().unwrap().exit_code, Some(1));
    assert_eq!(results[0].files_changed, Some(1));
    assert!(results[0].duration_ms.is_some() && results[0].usage.is_some());
    assert!(
        Path::new(results[1].worktree_path.as_deref().unwrap())
            .join("second.txt")
            .is_file()
    );
    assert_eq!(
        fixture
            .host
            .dispatch("arena.cleanup", json!({"arenaId":id}))
            .await
            .unwrap_err()
            .code,
        ErrorCode::PermissionDenied
    );
    fixture
        .call(
            "arena.pick",
            json!({"arenaId":id,"contestant":0,"note":"Selected for testing"}),
        )
        .await;
    // The merge changes the user's branch: refused without confirm, before anything is checked.
    let unconfirmed = fixture
        .host
        .dispatch("arena.merge", json!({"arenaId":id,"contestant":0}))
        .await
        .unwrap_err();
    assert_eq!(unconfirmed.code, ErrorCode::InvalidParams);
    assert_eq!(unconfirmed.details.unwrap()["kind"], "confirm_required");
    assert_eq!(
        fixture
            .host
            .dispatch(
                "arena.merge",
                json!({"arenaId":id,"contestant":0,"confirm":true})
            )
            .await
            .unwrap_err()
            .code,
        ErrorCode::Conflict
    );
    assert_eq!(fixture.snapshot(), before);
    fs::remove_file(fixture.root.join("uncommitted.txt")).unwrap();
    let merged = fixture
        .call(
            "arena.merge",
            json!({"arenaId":id,"contestant":0,"confirm":true}),
        )
        .await;
    // Both attempts are recorded: the refused one (dirty tree) and the merge.
    let audit = fixture
        .call("audit.query", json!({"actions":["git.merge"]}))
        .await;
    let decisions = audit["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| {
            (
                entry["decision"].as_str().unwrap(),
                entry["detail"]["arena"] == id,
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(decisions, [("executed", true), ("failed", true)], "{audit}");
    assert!(merged["sha"].is_string());
    assert_eq!(
        fs::read_to_string(fixture.root.join("first.txt")).unwrap(),
        "first\n"
    );
    contestant(true).await;
    assert!(!fixture.root.join("second.txt").exists());
    let results = fixture
        .call("arena.cleanup", json!({"arenaId":id,"confirm":true}))
        .await;
    assert!(
        results["contestants"]
            .as_array()
            .unwrap()
            .iter()
            .all(|entry| entry["worktreePath"].is_null())
    );
    let scores = fixture
        .call("arena.scoreboard", json!({"workspaceId":fixture.workspace}))
        .await;
    assert_eq!(
        scores
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["picked"].as_u64().unwrap())
            .sum::<u64>(),
        1
    );
}

#[tokio::test]
async fn arena_cancel_interrupts_contestants_and_preserves_workspace() {
    let fixture = Fixture::new().await;
    fixture.standins().await;
    let before = fixture.snapshot();
    let created = fixture
        .launch("Cancel fixture", candidates(true), Value::Null)
        .await;
    tokio::time::timeout(Duration::from_secs(8), async {
        for contestant in &created.contestants {
            let marker =
                Path::new(contestant.worktree_path.as_ref().unwrap()).join("contestant-ready");
            while !marker.is_file() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        }
    })
    .await
    .expect("Both contestants should reach their cancellation gate");
    // A contestant's turn is listed like any owned process, but the arena waits for its
    // result: it is not restarted behind the arena's back, and the refusal leaves it running.
    let turns = fixture.call("host.processes", json!({})).await;
    let turns = turns.as_array().unwrap();
    assert_eq!(turns.len(), 2, "{turns:?}");
    assert!(turns.iter().all(|turn| turn["kind"] == "agent"));
    let refused = fixture
        .host
        .dispatch("host.processRestart", json!({"pid":turns[0]["pid"]}))
        .await
        .unwrap_err();
    assert_eq!(refused.code, vc_protocol::ErrorCode::Unsupported);
    assert!(
        refused.message.contains("an arena run"),
        "{}",
        refused.message
    );
    let pids = |list: &[Value]| {
        list.iter()
            .map(|turn| turn["pid"].clone())
            .collect::<Vec<_>>()
    };
    let still = fixture.call("host.processes", json!({})).await;
    assert_eq!(pids(still.as_array().unwrap()), pids(turns));
    fixture
        .call("arena.cancel", json!({"arenaId":created.arena.id}))
        .await;
    let cancelled = fixture
        .finished(&created.arena.id, Duration::from_secs(8))
        .await;
    assert_eq!(cancelled.arena.status, "cancelled");
    assert!(
        cancelled
            .contestants
            .iter()
            .all(|contestant| contestant.status == "cancelled")
    );
    assert_eq!(fixture.snapshot(), before);
    fixture
        .call(
            "arena.cleanup",
            json!({"arenaId":created.arena.id,"confirm":true}),
        )
        .await;
}
