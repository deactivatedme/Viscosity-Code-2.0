use super::*;
use std::process::Command;

struct Fixture {
    scratch: tempfile::TempDir,
    root: PathBuf,
    id: String,
    store: Arc<Mutex<Store>>,
    engine: Engine,
}
impl Fixture {
    fn new(git: bool) -> Self {
        let scratch = tempfile::tempdir().unwrap();
        let root = scratch.path().join("workspace");
        fs::create_dir(&root).unwrap();
        let store = Arc::new(Mutex::new(
            Store::open(scratch.path().join("state.db")).unwrap(),
        ));
        let workspace = store.lock().unwrap().upsert_by_root(&root).unwrap();
        let mut policy = PathPolicy::default();
        let root = policy.add_root(&root).unwrap();
        let engine = Engine::new(
            scratch.path(),
            store.clone(),
            Arc::new(Mutex::new(policy)),
            |_| {},
        );
        let fixture = Self {
            scratch,
            root,
            id: workspace.id,
            store,
            engine,
        };
        if git {
            fixture.git(&["init", "-q"]);
            fixture.write("a.txt", "initial\n");
            fixture.git(&["add", "--", "a.txt"]);
            fixture.git(&[
                "-c",
                "commit.gpgsign=false",
                "-c",
                "user.name=Fixture",
                "-c",
                "user.email=fixture@localhost",
                "commit",
                "-qm",
                "Initial",
            ]);
        }
        fixture
    }
    fn git(&self, args: &[&str]) -> Vec<u8> {
        let output = Command::new("git")
            .args(["--no-optional-locks", "-C"])
            .arg(&self.root)
            .args(args)
            .env(
                "GIT_CONFIG_GLOBAL",
                if cfg!(windows) { "NUL" } else { "/dev/null" },
            )
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .env_remove("GIT_INDEX_FILE")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        output.stdout
    }
    fn write(&self, path: &str, contents: &str) {
        let path = self.root.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, contents).unwrap();
    }
    fn create(&self, reason: CheckpointReason, name: Option<&str>) -> Result<Checkpoint> {
        self.engine.create(CheckpointCreate {
            workspace_id: self.id.clone(),
            reason,
            name: name.map(str::to_owned),
            session_id: None,
            mission_id: None,
            note: None,
        })
    }
    fn collect_git_metadata(&self) -> Vec<Vec<u8>> {
        vec![
            self.git(&["rev-parse", "HEAD"]),
            fs::read(self.root.join(".git/index")).unwrap(),
            self.git(&["for-each-ref"]),
            self.git(&["stash", "list"]),
        ]
    }
    fn restore(
        &self,
        id: &str,
        paths: Option<Vec<String>>,
        dirty_paths: Option<Vec<String>>,
    ) -> Result<CheckpointRestored> {
        self.engine.restore(CheckpointRestore {
            id: id.into(),
            paths,
            dirty_paths,
            confirm: true,
            discard_unsaved_buffers: None,
        })
    }
    fn diff(&self, id: &str) -> Vec<CheckpointChange> {
        self.engine
            .diff(CheckpointDiff {
                id: id.into(),
                against: "working".into(),
            })
            .unwrap()
            .files
    }
    fn setting(&self, key: &str, value: serde_json::Value) {
        self.store.lock().unwrap().set("user", key, &value).unwrap();
    }
}

#[tokio::test]
async fn saves_and_restores_git_worktree_without_touching_user_git_metadata() {
    tokio::task::spawn_blocking(|| {
        let fixture = Fixture::new(true);
        fixture.write(".gitignore", "ignored.txt\n");
        fixture.write(".gitattributes", "*.txt text eol=lf\n");
        fixture.write("ignored.txt", "hidden");
        fixture.write("node_modules/package", "excluded");
        fixture.write("untracked.txt", "first\r\n");
        let metadata = fixture.collect_git_metadata();
        let initial_status = fixture.git(&["status", "--porcelain"]);
        let saved = fixture
            .create(CheckpointReason::Manual, Some("Working snapshot"))
            .unwrap();
        assert_eq!(saved.files, 4);
        assert_eq!(saved.git_dirty, Some(true));
        assert_eq!(fixture.collect_git_metadata(), metadata);
        assert_eq!(fixture.git(&["status", "--porcelain"]), initial_status);
        assert!(fixture.diff(&saved.id).is_empty());
        fixture.write("a.txt", "changed\n");
        fixture.write("addition.txt", "new file");
        fixture.write("ignored.txt", "never restore");
        fs::remove_file(fixture.root.join("untracked.txt")).unwrap();
        let changes = fixture.diff(&saved.id);
        assert_eq!(
            changes
                .iter()
                .map(|change| (change.path.as_str(), change.status.as_str()))
                .collect::<BTreeSet<_>>(),
            [
                ("a.txt", "M"),
                ("addition.txt", "A"),
                ("untracked.txt", "D")
            ]
            .into()
        );
        assert_eq!(fixture.collect_git_metadata(), metadata);
        assert_eq!(
            fixture
                .restore(&saved.id, None, Some(vec!["a.txt".into()]))
                .unwrap_err()
                .code,
            ErrorCode::Conflict
        );
        let selected = fixture
            .restore(&saved.id, Some(vec!["a.txt".into()]), None)
            .unwrap();
        assert_eq!(selected.restored, 1);
        assert_eq!(
            fs::read_to_string(fixture.root.join("a.txt")).unwrap(),
            "initial\n"
        );
        assert!(fixture.root.join("addition.txt").exists());
        assert_eq!(fixture.collect_git_metadata(), metadata);
        let complete = fixture.restore(&saved.id, None, None).unwrap();
        assert_eq!(complete.restored, 1);
        if complete.removed == 1 {
            assert!(!fixture.root.join("addition.txt").exists());
            eprintln!("checkpoint restore removal: system trash");
        } else {
            assert_eq!(complete.not_removed, ["addition.txt"]);
            assert!(fixture.root.join("addition.txt").exists());
            eprintln!("checkpoint restore removal: notRemoved");
        }
        assert_eq!(
            fs::read(fixture.root.join("untracked.txt")).unwrap(),
            b"first\r\n"
        );
        assert_eq!(
            fs::read_to_string(fixture.root.join("ignored.txt")).unwrap(),
            "never restore"
        );
        assert_eq!(fixture.collect_git_metadata(), metadata);
        fixture
            .restore(&selected.safety_checkpoint_id, None, None)
            .unwrap();
        assert_eq!(
            fs::read_to_string(fixture.root.join("a.txt")).unwrap(),
            "changed\n"
        );
        assert!(fixture.root.join("addition.txt").exists());
        assert_eq!(fixture.collect_git_metadata(), metadata);
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn non_git_limits_dedup_and_retention() {
    tokio::task::spawn_blocking(|| {
        let fixture = Fixture::new(false);
        fixture.write("first", "first");
        fixture.write("second", "second");
        fixture.setting("checkpoints.maxFiles", serde_json::json!(1));
        let guard = fixture.create(CheckpointReason::Manual, None).unwrap_err();
        assert_eq!(guard.code, ErrorCode::TooLarge);
        assert_eq!(guard.details.unwrap()["files"], 2);
        assert!(!fixture.scratch.path().join("checkpoints").exists());
        fixture.setting("checkpoints.maxFiles", serde_json::json!(50));
        fixture.setting("checkpoints.maxBytes", serde_json::json!(1));
        assert_eq!(
            fixture
                .create(CheckpointReason::Manual, None)
                .unwrap_err()
                .code,
            ErrorCode::TooLarge
        );
        fixture.setting("checkpoints.maxBytes", serde_json::json!(100));
        let initial = fixture
            .create(CheckpointReason::BeforeAgentTurn, None)
            .unwrap();
        assert!(initial.git_head.is_none());
        assert_eq!(
            fixture
                .create(CheckpointReason::BeforeAgentTurn, None)
                .unwrap()
                .id,
            initial.id
        );
        fixture
            .engine
            .pin(CheckpointPin {
                id: initial.id.clone(),
                pinned: true,
            })
            .unwrap();
        fixture.setting("checkpoints.keepAutomatic", serde_json::json!(1));
        fixture.write("first", "one");
        let stale = fixture
            .create(CheckpointReason::BeforeAgentTurn, None)
            .unwrap();
        fixture.write("first", "two");
        let retained = fixture
            .create(CheckpointReason::BeforeAgentTurn, None)
            .unwrap();
        assert!(fixture.engine.get(&stale.id).is_err());
        let names = fixture
            .engine
            .list(&fixture.id)
            .unwrap()
            .into_iter()
            .map(|c| c.id)
            .collect::<BTreeSet<_>>();
        assert_eq!(names, [retained.id, initial.id].into());
        assert!(!fixture.root.join(".git").exists());
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn snapshots_exclude_host_data_nested_in_the_workspace() {
    tokio::task::spawn_blocking(|| {
        let fixture = Fixture::new(false);
        let data = fixture.root.join("private-profile");
        fs::create_dir(&data).unwrap();
        fs::write(data.join("private.txt"), "excluded").unwrap();
        fixture.write("file.txt", "included");
        fixture.write(".gitignore", "!private-profile/\n!private-profile/**\n");
        let mut policy = PathPolicy::default();
        policy.add_root(&fixture.root).unwrap();
        let engine = Engine::new(
            &data,
            fixture.store.clone(),
            Arc::new(Mutex::new(policy)),
            |_| {},
        );
        let created = engine
            .create(CheckpointCreate {
                workspace_id: fixture.id,
                reason: CheckpointReason::Manual,
                name: None,
                session_id: None,
                mission_id: None,
                note: None,
            })
            .unwrap();
        assert_eq!(created.files, 2);
        assert!(
            engine
                .diff(CheckpointDiff {
                    id: created.id,
                    against: "working".into()
                })
                .unwrap()
                .files
                .is_empty()
        );
    })
    .await
    .unwrap();
}
