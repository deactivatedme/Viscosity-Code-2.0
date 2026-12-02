use super::*;
use std::fs;

struct Fixture {
    _runtime: tokio::runtime::Runtime,
    home: tempfile::TempDir,
    git: Git,
    root: PathBuf,
    policy: PathPolicy,
}

impl Fixture {
    fn new() -> Self {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().join("workspace");
        fs::create_dir(&root).unwrap();
        let mut policy = PathPolicy::default();
        let root = policy.add_root(root).unwrap();
        Self {
            _runtime: tokio::runtime::Runtime::new().unwrap(),
            home,
            git: Git {
                isolated: true,
                network_timeout: None,
            },
            root,
            policy,
        }
    }

    fn init(&self) {
        self.cli(["init", "-b", "main"]);
        self.cli(["config", "--local", "user.name", "Git Fixture"]);
        self.cli(["config", "--local", "user.email", "fixture@example.test"]);
    }

    fn run(
        &self,
        args: impl IntoIterator<Item = impl AsRef<std::ffi::OsStr>>,
    ) -> std::process::Output {
        self.git.run(&self.root, args).unwrap()
    }

    fn cli(&self, args: impl IntoIterator<Item = impl AsRef<std::ffi::OsStr>>) -> String {
        let result = self.run(args);
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        String::from_utf8(result.stdout).unwrap()
    }

    fn repo(&self) -> Repo<'_> {
        self.git
            .discover(&self.root, &self.policy)
            .unwrap()
            .unwrap()
    }

    fn write(&self, path: &str, payload: impl AsRef<[u8]>) {
        fs::write(self.root.join(path), payload).unwrap();
    }

    fn seed(&self, names: &[&str]) -> String {
        self.init();
        for name in names {
            self.write(name, "original\n");
        }
        self.cli(["add", "-A", "--"]);
        self.cli(["commit", "-m", "Initial"]);
        self.cli(["rev-parse", "HEAD"]).trim().into()
    }
}

#[test]
fn discovery_info_empty_detached_and_local_upstream() {
    let fixture = Fixture::new();
    let _runtime = fixture._runtime.enter();
    assert!(
        fixture
            .git
            .discover(&fixture.root, &fixture.policy)
            .unwrap()
            .is_none()
    );
    fixture.init();
    let version = fixture.git.version(&fixture.root).unwrap();
    let empty = fixture.repo().info(version.clone()).unwrap();
    assert_eq!(empty.branch.as_deref(), Some("main"));
    assert!(!empty.has_commits);
    assert!(empty.identity_configured);
    fixture.write("note", "first\n");
    fixture.cli(["add", "--", "note"]);
    fixture.cli(["commit", "-m", "Initial"]);
    let bare = fixture.home.path().join("local-upstream.git");
    let bare_name = bare.to_str().unwrap();
    fixture.cli(["init", "--bare", bare_name]);
    // The test alone uses a local bare remote to create a remote-tracking ref.
    let pushed = fixture.run([
        "-c",
        "protocol.file.allow=always",
        "push",
        bare_name,
        "main",
    ]);
    assert!(pushed.status.success());
    fixture.cli(["remote", "add", "local-fixture", bare_name]);
    let fetched = fixture.run([
        "-c",
        "protocol.file.allow=always",
        "fetch",
        "local-fixture",
        "main",
    ]);
    assert!(fetched.status.success());
    fixture.cli(["branch", "--set-upstream-to=local-fixture/main", "main"]);
    fixture.write("note", "second\n");
    fixture.cli(["commit", "-am", "Ahead"]);
    let info = fixture.repo().info(version.clone()).unwrap();
    assert_eq!(info.upstream.as_deref(), Some("local-fixture/main"));
    assert_eq!((info.ahead, info.behind), (Some(1), Some(0)));
    fixture.cli(["switch", "--detach"]);
    let info = fixture.repo().info(version).unwrap();
    assert!(info.branch.is_none() && info.detached_head.is_some());
}

#[test]
fn status_and_blob_diffs_handle_stages_renames_binary_and_special_names() {
    let fixture = Fixture::new();
    let _runtime = fixture._runtime.enter();
    fixture.seed(&["rename me", "삭제.txt", "-leading", "staged.txt"]);
    fixture.cli(["mv", "--", "rename me", "renamed has space"]);
    fs::remove_file(fixture.root.join("삭제.txt")).unwrap();
    fixture.write("-leading", "working\n");
    fixture.write("staged.txt", "staged\n");
    fixture.cli(["add", "--", "staged.txt"]);
    fixture.write("staged.txt", "working\n");
    fixture.write("new.txt", "new\n");
    fs::create_dir(fixture.root.join("nested")).unwrap();
    fixture.write("nested/change.txt", "nested\n");
    fixture.write("bin.dat", [0, 1, 2]);
    fixture.write("large", vec![b'x'; 5 * 1024 * 1024 + 1]);
    let repo = fixture.repo();
    let files = repo.status().unwrap().files;
    let status = |path: &str| files.iter().find(|file| file.path == path).unwrap();
    assert_eq!(
        status("renamed has space").orig_path.as_deref(),
        Some("rename me")
    );
    assert_eq!(status("삭제.txt").worktree, "D");
    assert_eq!(status("-leading").worktree, "M");
    assert_eq!(status("staged.txt").index, "M");
    assert!(status("new.txt").untracked);
    assert!(status("nested/change.txt").untracked);
    let diff = |path, staged| repo.diff_file(path, staged, &fixture.policy).unwrap();
    assert_eq!(
        diff("staged.txt", true).original.as_deref(),
        Some("original\n")
    );
    assert_eq!(
        diff("staged.txt", true).modified.as_deref(),
        Some("staged\n")
    );
    assert_eq!(
        diff("staged.txt", false).original.as_deref(),
        Some("staged\n")
    );
    assert_eq!(
        diff("staged.txt", false).modified.as_deref(),
        Some("working\n")
    );
    assert!(diff("new.txt", false).original.is_none());
    assert!(diff("삭제.txt", false).modified.is_none());
    assert!(diff("bin.dat", false).binary);
    assert!(diff("large", false).binary);
    assert_eq!(
        diff("renamed has space", true).original.as_deref(),
        Some("original\n")
    );
    assert_eq!(
        repo.path("../outside", &fixture.policy).unwrap_err().code,
        ErrorCode::InvalidParams
    );
}

#[test]
fn stage_unstage_discard_commit_and_identity() {
    let fixture = Fixture::new();
    let _runtime = fixture._runtime.enter();
    fixture.cli(["init", "-b", "main"]);
    fixture.write("-file", "first\n");
    let paths = vec!["-file".into()];
    let repo = fixture.repo();
    repo.stage(&paths, &fixture.policy).unwrap();
    assert_eq!(
        repo.commit("test", false).unwrap_err().message,
        "Git user.name and user.email are not configured"
    );
    repo.unstage(&paths, &fixture.policy).unwrap();
    assert!(repo.status().unwrap().files[0].untracked);
    fixture.init();
    assert_eq!(
        repo.commit("test", false).unwrap_err().message,
        "Nothing staged"
    );
    repo.stage(&paths, &fixture.policy).unwrap();
    let sha = repo.commit("first commit", false).unwrap().sha;
    assert_eq!(sha.len(), 40);
    fixture.write("-file", "on disk\n");
    repo.stage(&paths, &fixture.policy).unwrap();
    fixture.write("-file", "new working tree\n");
    repo.discard(&paths, &fixture.policy).unwrap();
    assert_eq!(
        fs::read_to_string(fixture.root.join("-file")).unwrap(),
        "on disk\n"
    );
    repo.unstage(&paths, &fixture.policy).unwrap();
    assert_eq!(repo.status().unwrap().files[0].index, ".");
}

#[test]
fn discards_untracked_through_isolated_trash_or_refuses() {
    if std::env::var_os("VC_GIT_ISOLATED_TRASH").is_none() {
        let data = tempfile::tempdir().unwrap();
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "tests::discards_untracked_through_isolated_trash_or_refuses",
            ])
            .env("VC_GIT_ISOLATED_TRASH", "1")
            .env("XDG_DATA_HOME", data.path())
            .env("HOME", data.path())
            .output()
            .unwrap();
        assert!(
            child.status.success(),
            "{} {}",
            String::from_utf8_lossy(&child.stdout),
            String::from_utf8_lossy(&child.stderr)
        );
        return;
    }

    let fixture = Fixture::new();
    let _runtime = fixture._runtime.enter();
    fixture.init();
    let repo = fixture.repo();
    fixture.write("untracked", "trash test");
    match repo.discard(&["untracked".into()], &fixture.policy) {
        Ok(()) => assert!(!fixture.root.join("untracked").exists()),
        Err(error) => {
            assert_eq!(error.code, ErrorCode::Unavailable);
            assert!(fixture.root.join("untracked").exists());
        }
    }
}

#[test]
fn checkout_is_reported_only_inside_the_registered_roots() {
    let fixture = Fixture::new();
    let _runtime = fixture._runtime.enter();
    assert!(
        fixture
            .git
            .checkout(&fixture.root, &fixture.policy)
            .is_none()
    );
    fixture.init();
    let nested = fixture.root.join("sub/ws");
    fs::create_dir_all(&nested).unwrap();
    let tree = fixture.git.checkout(&nested, &fixture.policy).unwrap();
    assert_eq!(tree.branch.as_deref(), Some("main"));
    assert!(tree.is_main);
    // A workspace below the repository's top level: `discover` reports no repository
    // there, and neither does this.
    let mut narrow = PathPolicy::default();
    let nested = narrow.add_root(&nested).unwrap();
    assert!(fixture.git.discover(&nested, &narrow).unwrap().is_none());
    assert!(fixture.git.checkout(&nested, &narrow).is_none());
    // A directory outside every root is not looked at.
    assert!(fixture.git.checkout(&fixture.root, &narrow).is_none());
}

#[test]
fn branches_checkout_log_and_ref_diff() {
    let fixture = Fixture::new();
    let _runtime = fixture._runtime.enter();
    let base = fixture.seed(&["note", "to rename"]);
    let repo = fixture.repo();
    for invalid in ["--upload-pack=x", "a..b", "-x", "@{-1}", "a b"] {
        assert_eq!(
            repo.checkout(invalid, true, None).unwrap_err().code,
            ErrorCode::InvalidParams
        );
    }
    repo.checkout("feature", true, Some(&base)).unwrap();
    fixture.write("note", "second\n");
    fixture.cli(["mv", "--", "to rename", "renamed"]);
    fixture.cli(["add", "-A", "--"]);
    let tip = repo.commit("Add changes", false).unwrap().sha;
    let branches = repo.branches().unwrap();
    assert_eq!(branches.current.as_deref(), Some("feature"));
    assert!(
        branches
            .branches
            .iter()
            .any(|branch| branch.is_current && branch.sha == tip)
    );
    let history = repo
        .log(
            &GitLogParams {
                root: String::new(),
                limit: None,
                r#ref: None,
                path: Some("note".into()),
            },
            &fixture.policy,
        )
        .unwrap();
    assert_eq!(history.commits.len(), 2);
    assert_eq!(history.commits[0].parents, vec![base.clone()]);
    assert_eq!(history.commits[0].subject, "Add changes");
    let diff = repo.diff_refs(&base, &tip).unwrap();
    assert_eq!(
        diff.files
            .iter()
            .find(|file| file.path == "renamed")
            .unwrap()
            .orig_path
            .as_deref(),
        Some("to rename")
    );
    assert!(diff.patch.contains("+second"));
    assert_eq!(
        repo.file_at_ref(&base, "note", &fixture.policy)
            .unwrap()
            .content
            .as_deref(),
        Some("original\n")
    );
    fixture.write("wide.txt", "x".repeat(520 * 1024));
    repo.stage(&["wide.txt".into()], &fixture.policy).unwrap();
    let wide = repo.commit("Large diff", false).unwrap().sha;
    let oversized = repo.diff_refs(&tip, &wide).unwrap();
    assert!(oversized.truncated);
    assert_eq!(oversized.patch.len(), 512 * 1024);
    fixture.write("note", "dirty\n");
    assert_eq!(
        repo.checkout("main", false, None).unwrap_err().code,
        ErrorCode::Conflict
    );
}

#[test]
fn independent_worktree_merge_check_merge_and_abort() {
    let fixture = Fixture::new();
    let _runtime = fixture._runtime.enter();
    fixture.seed(&["note"]);
    let repo = fixture.repo();
    let index = fixture.root.join(".git/index");
    let original_index = fs::read(&index).unwrap();
    let extra = fixture.home.path().join("third");
    let added = repo.worktree_add(&extra, "third", None).unwrap();
    let mut policy = fixture.policy.clone();
    policy.add_root(&extra).unwrap();
    let worktree = fixture.git.discover(&extra, &policy).unwrap().unwrap();
    fs::write(extra.join("from-worktree"), "added").unwrap();
    let listing = repo.worktrees().unwrap();
    let item = listing
        .worktrees
        .iter()
        .find(|tree| vc_platform::paths_equal(tree.path.as_ref(), added.path.as_ref()))
        .unwrap();
    let canonical = vc_platform::canonicalize(&extra).unwrap();
    assert_eq!(Path::new(&item.path), canonical.as_path());
    assert_eq!(Path::new(&added.path), canonical.as_path());
    #[cfg(windows)]
    assert!(vc_platform::paths_equal(
        &canonical,
        Path::new(&item.path.replace('\\', "/").to_uppercase())
    ));
    assert_eq!(
        repo.worktree_remove(item, false, false).unwrap_err().code,
        ErrorCode::Conflict
    );
    assert!(
        worktree
            .commit_all("Worktree change")
            .unwrap()
            .sha
            .is_some()
    );
    assert!(worktree.commit_all("Nothing to do").unwrap().sha.is_none());
    assert_eq!(fs::read(&index).unwrap(), original_index);
    assert!(!fixture.root.join("from-worktree").exists());
    assert!(repo.merge_check("HEAD", &added.branch).unwrap().clean);
    repo.merge(&added.branch, true, None).unwrap();
    assert!(fixture.root.join("from-worktree").exists());
    repo.worktree_remove(item, true, false).unwrap();
    assert!(!extra.exists());
    assert!(
        !repo
            .branches()
            .unwrap()
            .branches
            .iter()
            .any(|branch| branch.name == added.branch)
    );

    repo.checkout("conflict", true, None).unwrap();
    fixture.write("note", "their side\n");
    fixture.cli(["commit", "-am", "Their side"]);
    repo.checkout("main", false, None).unwrap();
    fixture.write("note", "our side\n");
    fixture.cli(["commit", "-am", "Our side"]);
    let dry = repo.merge_check("HEAD", "conflict").unwrap();
    assert!(!dry.clean);
    assert_eq!(dry.conflicts, vec!["note"]);
    let before = repo
        .output(["status", "--porcelain=v2", "-z", "--branch"])
        .unwrap();
    let note = fs::read(fixture.root.join("note")).unwrap();
    let error = repo.merge("conflict", true, None).unwrap_err();
    assert_eq!(error.code, ErrorCode::Conflict);
    assert_eq!(
        error.details.unwrap()["conflicts"],
        serde_json::json!(["note"])
    );
    assert_eq!(
        repo.output(["status", "--porcelain=v2", "-z", "--branch"])
            .unwrap(),
        before
    );
    assert_eq!(fs::read(fixture.root.join("note")).unwrap(), note);
    assert!(!fixture.root.join(".git/MERGE_HEAD").exists());

    let manual = fixture.run(["merge", "--no-edit", "conflict"]);
    assert!(!manual.status.success());
    assert!(
        repo.status()
            .unwrap()
            .files
            .iter()
            .any(|file| file.path == "note" && file.conflicted)
    );
    fixture.cli(["merge", "--abort"]);
}

#[test]
fn diff_stat_lists_commits_working_changes_and_untracked_files_against_a_base() {
    let fixture = Fixture::new();
    let _runtime = fixture._runtime.enter();
    let base = fixture.seed(&["kept.txt", "gone.txt", "edited.txt"]);
    fixture.write("committed.txt", "one\ntwo\n");
    fixture.cli(["add", "--", "committed.txt"]);
    fixture.cli(["commit", "-m", "Second"]);
    fixture.write("edited.txt", "original\nmore\n");
    fs::remove_file(fixture.root.join("gone.txt")).unwrap();
    fixture.write("new file.txt", "new\n");
    let (files, truncated) = fixture
        .git
        .diff_stat(&fixture.root, &base, &fixture.policy, 10)
        .unwrap()
        .unwrap();
    assert!(!truncated);
    let summary: Vec<_> = files
        .iter()
        .map(|f| (f.path.as_str(), f.status.as_str(), f.additions, f.deletions))
        .collect();
    assert_eq!(
        summary,
        [
            ("committed.txt", "A", Some(2), Some(0)),
            ("edited.txt", "M", Some(1), Some(0)),
            ("gone.txt", "D", Some(0), Some(1)),
            ("new file.txt", "?", None, None),
        ]
    );
    let (files, truncated) = fixture
        .git
        .diff_stat(&fixture.root, "HEAD", &fixture.policy, 1)
        .unwrap()
        .unwrap();
    assert!(truncated);
    assert_eq!(files[0].path, "edited.txt");
    // A subdirectory is not the top of a checkout: its paths would not match the base's.
    fs::create_dir(fixture.root.join("sub")).unwrap();
    assert!(
        fixture
            .git
            .diff_stat(&fixture.root.join("sub"), "HEAD", &fixture.policy, 10)
            .unwrap()
            .is_none()
    );
    let outside = fixture.home.path();
    assert!(
        fixture
            .git
            .diff_stat(outside, "HEAD", &fixture.policy, 10)
            .unwrap()
            .is_none()
    );
    assert!(
        fixture
            .git
            .diff_stat(&fixture.root, "--output=x", &fixture.policy, 10)
            .is_err()
    );
}

#[test]
fn push_and_fetch_through_a_local_bare_remote_never_force() {
    let fixture = Fixture::new();
    let _runtime = fixture._runtime.enter();
    let head = fixture.seed(&["a.txt"]);
    let bare = fixture.home.path().join("remote.git");
    let bare_name = bare.to_str().unwrap();
    fixture.cli(["init", "--bare", "-b", "main", bare_name]);
    fixture.cli(["remote", "add", "origin", bare_name]);
    fixture.cli([
        "remote",
        "add",
        "secret",
        "https://user:hunter2@example.invalid/x.git",
    ]);
    let repo = fixture.repo();
    let remotes = repo.remotes().unwrap().remotes;
    let secret = remotes.iter().find(|r| r.name == "secret").unwrap();
    assert_eq!(
        secret.fetch_url.as_deref(),
        Some("https://***@example.invalid/x.git")
    );
    assert_eq!(
        secret.push_url.as_deref(),
        Some("https://***@example.invalid/x.git")
    );
    // An empty remote has no default branch yet.
    assert_eq!(repo.default_branch("origin").unwrap(), None);
    let pushed = repo.push("origin", "main").unwrap();
    assert_eq!(pushed.sha, head);
    let remote_head = fixture.git.output(&bare, ["rev-parse", "main"]).unwrap();
    assert_eq!(String::from_utf8(remote_head).unwrap().trim(), head);
    // Pushing the resolved commit still moves the remote-tracking ref.
    let tracked = fixture
        .git
        .output(&fixture.root, ["rev-parse", "refs/remotes/origin/main"])
        .unwrap();
    assert_eq!(String::from_utf8(tracked).unwrap().trim(), head);
    assert_eq!(
        repo.default_branch("origin").unwrap().as_deref(),
        Some("main")
    );

    // Only configured remotes by name; never a URL or an option.
    for remote in ["--force", bare_name, "missing"] {
        assert_eq!(
            repo.push(remote, "main").unwrap_err().code,
            ErrorCode::NotFound
        );
    }
    // The refspec always starts with refs/heads/, so a `+` cannot force anything.
    for branch in ["nope", "+main"] {
        assert_eq!(
            repo.push("origin", branch).unwrap_err().code,
            ErrorCode::NotFound
        );
    }
    assert_eq!(
        repo.push("origin", "a..b").unwrap_err().code,
        ErrorCode::InvalidParams
    );

    // Someone else pushes to feature; the local feature is rewritten. The push is rejected,
    // not forced, and the remote keeps the other commit.
    fixture.cli(["switch", "-c", "feature"]);
    fixture.write("a.txt", "feature\n");
    fixture.cli(["commit", "-am", "Feature"]);
    repo.push("origin", "feature").unwrap();
    let other = fixture.home.path().join("other");
    fixture.cli(["clone", "-b", "feature", bare_name, other.to_str().unwrap()]);
    let at_other = |args: &[&str]| {
        let output = fixture.git.run(&other, args).unwrap();
        assert!(output.status.success(), "{output:?}");
        String::from_utf8(output.stdout).unwrap()
    };
    at_other(&["config", "user.name", "Other"]);
    at_other(&["config", "user.email", "other@example.test"]);
    fs::write(other.join("b.txt"), "other\n").unwrap();
    at_other(&["add", "b.txt"]);
    at_other(&["commit", "-m", "Other"]);
    at_other(&[
        "-c",
        "protocol.file.allow=always",
        "push",
        "origin",
        "feature",
    ]);
    let theirs = at_other(&["rev-parse", "HEAD"]);
    fixture.cli(["commit", "--amend", "-m", "Rewritten"]);
    let error = repo.push("origin", "feature").unwrap_err();
    assert_eq!(error.code, ErrorCode::Conflict, "{error:?}");
    assert_eq!(error.details.unwrap()["kind"], "rejected");
    let remote_feature = fixture.git.output(&bare, ["rev-parse", "feature"]).unwrap();
    assert_eq!(String::from_utf8(remote_feature).unwrap(), theirs);

    // Fetch moves the tracking ref to the other clone's commit (push left it on ours).
    let tracking = || {
        String::from_utf8(
            fixture
                .git
                .output(&fixture.root, ["rev-parse", "refs/remotes/origin/feature"])
                .unwrap(),
        )
        .unwrap()
    };
    assert_ne!(tracking(), theirs);
    repo.fetch("origin").unwrap();
    assert_eq!(tracking(), theirs);

    // The remote's default branch is renamed after the clone recorded it. Fetch keeps the
    // recorded name; the live answer is the new one.
    fixture.cli(["remote", "set-head", "origin", "main"]);
    fixture
        .git
        .output(&bare, ["symbolic-ref", "HEAD", "refs/heads/feature"])
        .unwrap();
    repo.fetch("origin").unwrap();
    assert_eq!(
        repo.recorded_default_branch("origin").unwrap().as_deref(),
        Some("main")
    );
    assert_eq!(
        repo.default_branch("origin").unwrap().as_deref(),
        Some("feature")
    );

    // A hook that declines the push (as a protected branch does) is a rejection.
    let hook = bare.join("hooks/pre-receive");
    fs::write(&hook, "#!/bin/sh\necho protected >&2\nexit 1\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
    }
    fixture.cli(["switch", "-c", "declined"]);
    let error = repo.push("origin", "declined").unwrap_err();
    assert_eq!(error.code, ErrorCode::Conflict, "{error:?}");
    assert_eq!(error.details.unwrap()["kind"], "rejected");
    assert!(
        error.message.contains("[remote rejected]"),
        "{}",
        error.message
    );
}

/// A remote that asks for credentials: git must fail at once with `auth_required` instead of
/// waiting for a prompt. A remote that never answers ends with `timeout`.
#[test]
fn authentication_required_and_unresponsive_remotes_fail_without_prompting() {
    use std::io::{Read, Write};
    let mut fixture = Fixture::new();
    fixture.git.network_timeout = Some(std::time::Duration::from_secs(3));
    let _runtime = fixture._runtime.enter();
    fixture.seed(&["a.txt"]);

    let asks = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let asks_port = asks.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in asks.incoming() {
            let Ok(mut stream) = stream else { break };
            let mut request = [0; 4096];
            let _ = stream.read(&mut request);
            let _ = stream.write_all(
                b"HTTP/1.1 401 Unauthorized\r\nWWW-Authenticate: Basic realm=\"x\"\r\n\
                  Content-Length: 0\r\nConnection: close\r\n\r\n",
            );
        }
    });
    let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let silent_port = silent.local_addr().unwrap().port();
    std::thread::spawn(move || {
        let mut held = Vec::new();
        for stream in silent.incoming() {
            held.push(stream);
        }
    });
    fixture.cli([
        "remote",
        "add",
        "private",
        &format!("http://127.0.0.1:{asks_port}/x.git"),
    ]);
    fixture.cli([
        "remote",
        "add",
        "silent",
        &format!("http://127.0.0.1:{silent_port}/x.git"),
    ]);
    let repo = fixture.repo();
    for error in [
        repo.fetch("private").unwrap_err(),
        repo.push("private", "main").unwrap_err(),
    ] {
        assert_eq!(error.code, ErrorCode::PermissionDenied, "{error:?}");
        assert_eq!(error.details.unwrap()["kind"], "auth_required");
    }
    let started = std::time::Instant::now();
    let error = repo.push("silent", "main").unwrap_err();
    assert_eq!(error.code, ErrorCode::Timeout, "{error:?}");
    assert!(started.elapsed() < std::time::Duration::from_secs(20));
}
