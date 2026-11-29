//! Codeshare hardening: files hidden from guests, and result filtering for every
//! guest-allowed method.

use super::*;
use crate::guest_policy::{Access, Constraint, POLICY};
use crate::share::hidden::{self, Hidden, WITHHELD};
use crate::share_tests::guest;
use serde_json::json;
use std::{collections::BTreeMap, process::Command, time::Duration};

/// Text that appears only inside hidden files; no guest response may contain it.
const SECRETS: &[&str] = &[
    "s3cret-env",
    "s3cret-local",
    "s3cret-pem",
    "s3cret-aws",
    "s3cret-ts",
    "HiddenSecretFn",
    "tok3n",
];

struct Repo {
    _data: tempfile::TempDir,
    _dir: tempfile::TempDir,
    root: PathBuf,
    host: Arc<Host>,
    workspace_id: String,
}

fn git(root: &Path, args: &[&str]) {
    let status = Command::new("git")
        .args(args)
        .current_dir(root)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("HOME", root)
        .output()
        .unwrap();
    assert!(status.status.success(), "git {args:?}: {status:?}");
}

fn rev(root: &Path, name: &str) -> String {
    let output = Command::new("git")
        .args(["rev-parse", name])
        .current_dir(root)
        .output()
        .unwrap();
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

fn write(root: &Path, path: &str, text: &str) {
    let path = root.join(path);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

async fn repo() -> Repo {
    let data = tempfile::tempdir().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let root = vc_platform::canonicalize(dir.path()).unwrap();
    git(&root, &["init", "-q", "-b", "main"]);
    git(&root, &["config", "user.name", "Ada"]);
    git(&root, &["config", "user.email", "ada@example.invalid"]);
    git(&root, &["config", "commit.gpgsign", "false"]);
    write(&root, "README.md", "hello visible\n");
    write(&root, ".env", "TOKEN=s3cret-env-1\n");
    write(&root, "sub/.env.local", "LOCAL=s3cret-local\n");
    write(&root, "sub/visible.txt", "visible in sub\n");
    write(&root, "keys/server.pem", "s3cret-pem\n");
    write(&root, ".aws/credentials", "s3cret-aws\n");
    write(
        &root,
        "src/main.ts",
        "import { API_TOKEN } from \"./secrets\";\nexport function VisibleMain() { return API_TOKEN; }\n",
    );
    write(
        &root,
        "src/secrets.ts",
        "export const API_TOKEN = \"s3cret-ts\";\nexport function HiddenSecretFn() {}\n",
    );
    git(&root, &["add", "-A", "-f"]);
    git(&root, &["commit", "-q", "-m", "first"]);
    write(&root, ".env", "TOKEN=s3cret-env-2\n");
    write(&root, "README.md", "hello visible again\n");
    git(&root, &["commit", "-q", "-am", "second"]);
    write(&root, ".env", "TOKEN=s3cret-env-3\n");
    write(&root, "README.md", "hello visible, edited\n");
    git(
        &root,
        &[
            "remote",
            "add",
            "origin",
            "https://ada:tok3n-remote@example.com/x.git",
        ],
    );
    git(
        &root,
        &[
            "config",
            "branch.main.remote",
            "https://ada:tok3n-branch@example.com/y.git",
        ],
    );
    git(&root, &["config", "branch.main.merge", "refs/heads/main"]);
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(root.join(".env"), root.join("link-env")).unwrap();
        std::os::unix::fs::symlink(root.join(".aws"), root.join("link-aws")).unwrap();
    }
    let host = Host::new_with_memory_secrets(HostConfig {
        launch_path: None,
        data_dir: data.path().into(),
        allowed_roots: None,
        remote: Default::default(),
        host_version: "test".into(),
    })
    .unwrap();
    let workspace_id = host
        .dispatch("workspace.open", json!({ "path": root }))
        .await
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    host.begin_share(&workspace_id, "Ada".into(), SharePermissions::ALL, None)
        .unwrap();
    Repo {
        _data: data,
        _dir: dir,
        root,
        host,
        workspace_id,
    }
}

async fn wait_indexed(r: &Repo, symbol: &str) {
    tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            let found = r
                .host
                .dispatch(
                    "index.symbols",
                    json!({ "workspaceId": r.workspace_id, "query": symbol }),
                )
                .await
                .is_ok_and(|items| items.to_string().contains(symbol));
            if found {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{symbol} was not indexed"));
}

fn assert_clean(label: &str, value: &Value) {
    let text = value.to_string();
    for secret in SECRETS {
        assert!(!text.contains(secret), "{label} leaked {secret}: {text}");
    }
}

async fn call(host: &Host, who: &Principal, method: &str, params: Value) -> Result<Value> {
    tokio::time::timeout(
        Duration::from_secs(30),
        host.dispatch_as(who, method, params),
    )
    .await
    .unwrap_or_else(|_| panic!("{method} timed out"))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn hidden_files_do_not_exist_for_guests_on_any_surface() {
    let r = repo().await;
    let g = guest(&r.host, SharePermissions::ALL);
    let root = &r.root;
    let mut hidden_paths = vec![
        root.join(".env"),
        root.join("sub/.env.local"),
        root.join("keys/server.pem"),
        root.join(".aws"),
        root.join(".aws/credentials"),
        root.join(".git"),
        root.join(".git/config"),
        root.join(".git/HEAD"),
        root.join("src/secrets.ts"),
    ];
    if cfg!(unix) {
        hidden_paths.push(root.join("link-env"));
        hidden_paths.push(root.join("link-aws/credentials"));
    }
    if cfg!(windows) {
        hidden_paths.push(root.join(".ENV"));
    }
    for path in &hidden_paths {
        for (method, params) in [
            ("fs.readFile", json!({ "path": path })),
            ("fs.readBinary", json!({ "path": path })),
            ("fs.stat", json!({ "path": path })),
            ("fs.readDir", json!({ "path": path })),
            ("fs.watch", json!({ "path": path })),
            (
                "fs.writeFile",
                json!({ "path": path, "content": "x", "encoding": "utf-8" }),
            ),
            ("fs.createFile", json!({ "path": path })),
            ("fs.delete", json!({ "path": path })),
            (
                "fs.rename",
                json!({ "from": root.join("README.md"), "to": path }),
            ),
            (
                "fs.copy",
                json!({ "from": path, "to": root.join("copied.txt") }),
            ),
            (
                "lsp.hover",
                json!({ "workspaceId": r.workspace_id, "path": path, "position": { "line": 0, "character": 0 } }),
            ),
            ("share.openFile", json!({ "path": path })),
        ] {
            let error = call(&r.host, &g, method, params).await.unwrap_err();
            assert_eq!(
                error.code,
                ErrorCode::NotFound,
                "{method} {}",
                path.display()
            );
            assert_clean(method, &json!(error.message));
        }
    }
    assert_eq!(
        std::fs::read_to_string(root.join(".env")).unwrap(),
        "TOKEN=s3cret-env-3\n"
    );
    assert!(!root.join("copied.txt").exists());
    // Root-relative arguments (Git, index) are hidden the same way.
    for relative in [".env", "sub/.env.local", ".git/config", "src/secrets.ts"] {
        for (method, params) in [
            (
                "git.diffFile",
                json!({ "root": root, "path": relative, "staged": false }),
            ),
            (
                "git.fileAtRef",
                json!({ "root": root, "path": relative, "ref": "HEAD" }),
            ),
            ("git.log", json!({ "root": root, "path": relative })),
            ("git.stage", json!({ "root": root, "paths": [relative] })),
            (
                "index.fileSymbols",
                json!({ "workspaceId": r.workspace_id, "path": relative }),
            ),
            (
                "index.dependencies",
                json!({ "workspaceId": r.workspace_id, "path": relative }),
            ),
        ] {
            let error = call(&r.host, &g, method, params).await.unwrap_err();
            assert_eq!(error.code, ErrorCode::NotFound, "{method} {relative}");
        }
    }
    // Directory listings omit hidden entries, including symlinks to hidden files.
    let listing = call(&r.host, &g, "fs.readDir", json!({ "path": root }))
        .await
        .unwrap();
    let names = listing["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["name"].as_str().unwrap().to_owned())
        .collect::<Vec<_>>();
    for name in [".env", ".git", ".aws", "link-env", "link-aws"] {
        assert!(
            !names.contains(&name.to_owned()),
            "{name} listed: {names:?}"
        );
    }
    assert!(names.contains(&"README.md".to_owned()) && names.contains(&"sub".to_owned()));
    let sub = call(
        &r.host,
        &g,
        "fs.readDir",
        json!({ "path": root.join("sub") }),
    )
    .await
    .unwrap();
    assert_eq!(sub["entries"].as_array().unwrap().len(), 1, "{sub}");
    // The owner still sees everything.
    let owner = r
        .host
        .dispatch("fs.readDir", json!({ "path": root }))
        .await
        .unwrap();
    assert!(owner.to_string().contains(".env"));

    // File list and text search.
    let files = call(
        &r.host,
        &g,
        "search.listFiles",
        json!({ "root": root, "useIgnoreFiles": false }),
    )
    .await
    .unwrap();
    assert_clean("search.listFiles", &files);
    for name in [".env", "server.pem", "credentials", "secrets.ts", ".git/"] {
        assert!(!files.to_string().contains(name), "{name} in {files}");
    }
    assert!(files.to_string().contains("README.md"));
    let mut search_events = r.host.subscribe_search();
    let search = call(
        &r.host,
        &g,
        "search.start",
        json!({
            "root": root, "query": "s3cret|visible", "isRegex": true, "caseSensitive": false,
            "wholeWord": false, "include": [], "exclude": [], "useIgnoreFiles": false,
        }),
    )
    .await
    .unwrap();
    let identity = match &g {
        Principal::Guest(identity) => identity.clone(),
        Principal::Owner => unreachable!(),
    };
    let (scope, _) = r.host.guest_context(&identity).unwrap();
    let mut raw_hidden = 0;
    let mut seen_visible = 0;
    tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            let event = search_events.recv().await.unwrap();
            if event.payload["searchId"] != search["searchId"] {
                continue;
            }
            if event.event == "search.done" {
                break;
            }
            if event.payload.to_string().contains("s3cret") {
                raw_hidden += 1;
            }
            if let Some(visible) = guest_policy::guest_event(&scope, &identity, &event) {
                assert_clean("search.matches", &visible.payload);
                seen_visible += 1;
            }
        }
    })
    .await
    .unwrap();
    assert!(
        raw_hidden >= 4,
        "the search did not reach hidden files ({raw_hidden})"
    );
    assert!(seen_visible >= 2, "{seen_visible}");
    let replace = call(
        &r.host,
        &g,
        "search.replace",
        json!({
            "root": root, "query": "TOKEN", "isRegex": false, "caseSensitive": true,
            "wholeWord": false, "replacement": "X", "paths": [root.join(".env")],
        }),
    )
    .await
    .unwrap_err();
    assert_eq!(replace.code, ErrorCode::NotFound);

    // Index queries.
    wait_indexed(&r, "VisibleMain").await;
    wait_indexed(&r, "HiddenSecretFn").await;
    for (method, params) in [
        (
            "index.symbols",
            json!({ "workspaceId": r.workspace_id, "query": "" , "limit": 500 }),
        ),
        (
            "index.symbols",
            json!({ "workspaceId": r.workspace_id, "query": "HiddenSecretFn" }),
        ),
        (
            "index.context",
            json!({ "workspaceId": r.workspace_id, "query": "API_TOKEN HiddenSecretFn secrets" }),
        ),
        (
            "index.graph",
            json!({ "workspaceId": r.workspace_id, "scope": { "directory": "src" } }),
        ),
        (
            "index.dependencies",
            json!({ "workspaceId": r.workspace_id, "path": "src/main.ts" }),
        ),
    ] {
        let owner = r.host.dispatch(method, params.clone()).await.unwrap();
        assert!(
            owner.to_string().contains("secrets"),
            "{method}: owner {owner}"
        );
        let result = call(&r.host, &g, method, params).await.unwrap();
        assert_clean(method, &result);
        assert!(
            !result.to_string().contains("secrets.ts"),
            "{method}: {result}"
        );
    }
    let symbols = call(
        &r.host,
        &g,
        "index.symbols",
        json!({ "workspaceId": r.workspace_id, "query": "VisibleMain" }),
    )
    .await
    .unwrap();
    assert!(symbols.to_string().contains("VisibleMain"));

    // Git.
    let status = call(&r.host, &g, "git.status", json!({ "root": root }))
        .await
        .unwrap();
    assert!(status.to_string().contains("README.md"), "{status}");
    assert!(!status.to_string().contains(".env"), "{status}");
    let diff = call(
        &r.host,
        &g,
        "git.diffRefs",
        json!({ "root": root, "base": rev(root, "HEAD~1"), "head": rev(root, "HEAD") }),
    )
    .await
    .unwrap();
    assert_clean("git.diffRefs", &diff);
    assert!(diff["patch"].as_str().unwrap().contains(WITHHELD));
    assert!(
        diff["patch"]
            .as_str()
            .unwrap()
            .contains("hello visible again")
    );
    let owner_diff = r
        .host
        .dispatch(
            "git.diffRefs",
            json!({ "root": root, "base": rev(root, "HEAD~1"), "head": rev(root, "HEAD") }),
        )
        .await
        .unwrap();
    assert!(owner_diff.to_string().contains("s3cret-env-2"));
    for method in ["git.info", "git.branches", "git.log"] {
        let result = call(&r.host, &g, method, json!({ "root": root }))
            .await
            .unwrap();
        assert_clean(method, &result);
        assert!(
            !result.to_string().contains("example.com"),
            "{method}: {result}"
        );
    }
    let readme = call(
        &r.host,
        &g,
        "git.diffFile",
        json!({ "root": root, "path": "README.md", "staged": false }),
    )
    .await
    .unwrap();
    assert!(readme.to_string().contains("edited"));

    // fs.changed: a guest watch on the root never reports hidden paths.
    let mut events = r.host.subscribe();
    let watch = call(&r.host, &g, "fs.watch", json!({ "path": root }))
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    std::fs::write(root.join(".env"), "TOKEN=s3cret-env-4\n").unwrap();
    std::fs::write(root.join(".aws/credentials"), "s3cret-aws-2\n").unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    std::fs::write(root.join("sub/visible.txt"), "changed\n").unwrap();
    let mut saw_hidden_raw = false;
    tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            let event = events.recv().await.unwrap();
            if event.event != "fs.changed" || event.payload["watchId"] != watch["watchId"] {
                continue;
            }
            let text = event.payload.to_string();
            saw_hidden_raw |= text.contains(".env") || text.contains("credentials");
            if let Some(visible) = guest_policy::guest_event(&scope, &identity, &event) {
                let text = visible.payload.to_string();
                assert!(
                    !text.contains(".env") && !text.contains("credentials"),
                    "{text}"
                );
                if text.contains("visible.txt") {
                    break;
                }
            }
        }
    })
    .await
    .unwrap();
    assert!(
        saw_hidden_raw,
        "the watcher did not report the hidden change"
    );

    // Diagnostics and collaboration events about hidden files are dropped.
    for (name, payload) in [
        (
            "lsp.diagnostics",
            json!({ "workspaceId": r.workspace_id, "path": root.join(".env"), "diagnostics": [] }),
        ),
        (
            "collab.updated",
            json!({ "shareId": scope.share_id, "path": root.join(".env"), "origin": "owner", "updateB64": "" }),
        ),
    ] {
        let event = EventEnvelope {
            event: name.into(),
            payload,
        };
        assert!(
            guest_policy::guest_event(&scope, &identity, &event).is_none(),
            "{name}"
        );
    }
    // The owner's open file is not shown when it is hidden.
    r.host
        .dispatch("share.openFile", json!({ "path": root.join(".env") }))
        .await
        .unwrap();
    let participants = call(&r.host, &g, "share.participants", json!({}))
        .await
        .unwrap();
    assert!(!participants.to_string().contains(".env"), "{participants}");
}

#[test]
fn lsp_results_that_point_into_hidden_files_are_removed() {
    let dir = tempfile::tempdir().unwrap();
    let root = vc_platform::canonicalize(dir.path()).unwrap();
    std::fs::write(root.join(".env"), "x").unwrap();
    std::fs::write(root.join("main.rs"), "x").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(root.join(".env"), root.join("alias")).unwrap();
    let list = hidden::DEFAULT_HIDDEN
        .iter()
        .map(|s| (*s).to_owned())
        .collect::<Vec<_>>();
    let set = Hidden::new(&list, false).unwrap();
    let uri = |name: &str| {
        url::Url::from_file_path(root.join(name))
            .unwrap()
            .to_string()
    };
    let range =
        json!({ "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 1 } });
    let mut locations = json!([
        { "uri": uri("main.rs"), "range": range },
        { "uri": uri(".env"), "range": range },
        { "targetUri": uri(".git/config"), "targetRange": range },
        { "uri": uri("alias"), "range": range },
    ]);
    hidden::filter_result(&root, &set, "lsp.references", &mut locations);
    assert_eq!(
        locations.as_array().unwrap().len(),
        if cfg!(unix) { 1 } else { 2 }
    );
    assert_eq!(locations[0]["uri"], json!(uri("main.rs")));
    let mut single = json!({ "uri": uri(".env"), "range": range });
    hidden::filter_result(&root, &set, "lsp.definition", &mut single);
    assert_eq!(single, Value::Null);
    let mut edit = json!({
        "changes": { uri("main.rs"): [], uri(".env"): [] },
        "documentChanges": [
            { "textDocument": { "uri": uri(".env") }, "edits": [] },
            { "textDocument": { "uri": uri("main.rs") }, "edits": [] },
        ],
    });
    hidden::filter_result(&root, &set, "lsp.rename", &mut edit);
    assert_eq!(edit["changes"].as_object().unwrap().len(), 1);
    assert_eq!(edit["documentChanges"].as_array().unwrap().len(), 1);
    assert!(!edit.to_string().contains(".env"));
}

/// Every guest-allowed method, called in scope by a full-permission guest while the owner
/// has private sessions, terminals, another guest, and hidden files: no result mentions
/// anything outside the guest's scope.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn every_guest_allowed_result_is_limited_to_the_guest_scope() {
    let r = repo().await;
    let other = tempfile::tempdir().unwrap();
    let other_root = vc_platform::canonicalize(other.path()).unwrap();
    std::fs::write(other_root.join("private.txt"), "private-other-workspace\n").unwrap();
    let other_id = r
        .host
        .dispatch("workspace.open", json!({ "path": other_root }))
        .await
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let adapters = r.host.dispatch("agents.adapters", json!({})).await.unwrap();
    let adapter = adapters["adapters"][0]["descriptor"]["id"].clone();
    let session = |workspace: &str| {
        r.host.dispatch(
            "agents.createSession",
            json!({ "workspaceId": workspace, "adapterId": adapter }),
        )
    };
    let shared_session = session(&r.workspace_id).await.unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let private_session = session(&r.workspace_id).await.unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let other_session = session(&other_id).await.unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let spawn = |cwd: &Path| {
        r.host
            .dispatch("pty.spawn", json!({ "cwd": cwd, "cols": 80, "rows": 24 }))
    };
    let shared_pty = spawn(&r.root).await.unwrap()["ptyId"]
        .as_str()
        .unwrap()
        .to_owned();
    let private_pty = spawn(&other_root).await.unwrap()["ptyId"]
        .as_str()
        .unwrap()
        .to_owned();
    r.host
        .mark_shared(Some(&shared_session), Some(&shared_pty), true)
        .unwrap();
    let (_, _) = r
        .host
        .admit_guest(
            "Linus".into(),
            "other-guest-fingerprint".into(),
            Some(SharePermissions::default()),
        )
        .unwrap();
    let g = guest(&r.host, SharePermissions::ALL);
    let data_dir = r._data.path().to_string_lossy().into_owned();
    let forbidden = [
        other_root.to_string_lossy().into_owned(),
        data_dir,
        private_session.clone(),
        other_session.clone(),
        private_pty.clone(),
        "other-guest-fingerprint".into(),
        "private-other-workspace".into(),
    ];
    let watch = call(&r.host, &g, "fs.watch", json!({ "path": r.root }))
        .await
        .unwrap()["watchId"]
        .clone();
    let search = call(
        &r.host,
        &g,
        "search.start",
        json!({
            "root": r.root, "query": "visible", "isRegex": false, "caseSensitive": false,
            "wholeWord": false, "include": [], "exclude": [], "useIgnoreFiles": false,
        }),
    )
    .await
    .unwrap()["searchId"]
        .clone();
    let file = r.root.join("README.md");
    let position = json!({ "line": 0, "character": 0 });
    // Arguments beyond the constrained ones, so that the calls reach their handlers.
    let extra: BTreeMap<&str, Value> = BTreeMap::from([
        (
            "fs.writeFile",
            json!({ "content": "hello\n", "encoding": "utf-8" }),
        ),
        (
            "fs.writeBinary",
            json!({ "dataBase64": "aGk=", "overwrite": true }),
        ),
        ("pty.write", json!({ "data": "" })),
        ("pty.resize", json!({ "cols": 80, "rows": 24 })),
        ("search.listFiles", json!({ "useIgnoreFiles": false })),
        (
            "search.start",
            json!({ "query": "visible", "isRegex": false, "caseSensitive": false, "wholeWord": false, "include": [], "exclude": [], "useIgnoreFiles": false }),
        ),
        (
            "search.replace",
            json!({ "query": "zzz-none", "isRegex": false, "caseSensitive": false, "wholeWord": false, "replacement": "y" }),
        ),
        ("agents.send", json!({ "text": "hi" })),
        ("git.diffFile", json!({ "staged": false })),
        ("git.commit", json!({ "message": "m" })),
        ("git.commitAll", json!({ "message": "m" })),
        (
            "git.diffRefs",
            json!({ "base": rev(&r.root, "HEAD~1"), "head": rev(&r.root, "HEAD") }),
        ),
        ("git.fileAtRef", json!({ "ref": "HEAD" })),
        ("index.symbols", json!({ "query": "", "limit": 500 })),
        ("index.graph", json!({ "scope": "directories" })),
        ("index.context", json!({ "query": "API_TOKEN visible" })),
        ("share.chatSend", json!({ "text": "hello" })),
    ]);
    let mut visited = 0;
    let mut succeeded = Vec::new();
    for (method, rule) in &POLICY.methods {
        if rule.access == Access::Denied {
            continue;
        }
        visited += 1;
        let mut params = json!({});
        for (field, constraint) in &rule.params {
            params[field] = match constraint {
                Constraint::PathInSharedRoot if field == "paths" => json!([file]),
                Constraint::PathInSharedRoot if field == "to" => json!(r.root.join("copy.md")),
                Constraint::PathInSharedRoot
                    if method.starts_with("fs.")
                        && field == "path"
                        && matches!(method.as_str(), "fs.readDir" | "fs.watch") =>
                {
                    json!(r.root)
                }
                Constraint::PathInSharedRoot
                    if method == "search.listFiles"
                        || method == "search.start"
                        || method == "search.replace" =>
                {
                    json!(r.root)
                }
                Constraint::PathInSharedRoot if method == "fs.createFile" => {
                    json!(r.root.join("new.txt"))
                }
                Constraint::PathInSharedRoot if method == "fs.createDir" => {
                    json!(r.root.join("newdir"))
                }
                Constraint::PathInSharedRoot if method == "fs.delete" => {
                    json!(r.root.join("copy.md"))
                }
                Constraint::PathInSharedRoot if method == "fs.writeBinary" => {
                    json!(r.root.join("bin.dat"))
                }
                Constraint::PathInSharedRoot => json!(file),
                Constraint::PathRelativeToSharedRoot if field == "paths" => json!(["README.md"]),
                Constraint::PathRelativeToSharedRoot if method.starts_with("index.") => {
                    json!("src/main.ts")
                }
                Constraint::PathRelativeToSharedRoot => json!("README.md"),
                Constraint::PathIsSharedRoot | Constraint::GitRootIsSharedRoot => json!(r.root),
                Constraint::WorkspaceIsShared => json!(r.workspace_id),
                Constraint::SessionIsShared => json!(shared_session),
                Constraint::TerminalIsShared => json!(shared_pty),
                Constraint::WatchOwnedByGuest => watch.clone(),
                Constraint::SearchOwnedByGuest => search.clone(),
                Constraint::AbsentOrFalse => json!(false),
            };
        }
        if method.starts_with("lsp.") && method != "lsp.status" {
            params["position"] = position.clone();
        }
        if let Some(Value::Object(more)) = extra.get(method.as_str()) {
            for (key, value) in more {
                params[key] = value.clone();
            }
        }
        if method == "fs.copy" || method == "fs.rename" {
            params["to"] = json!(r.root.join(format!("{method}.md")));
            if method == "fs.rename" {
                std::fs::write(r.root.join("rename-me.md"), "x").unwrap();
                params["from"] = json!(r.root.join("rename-me.md"));
            }
        }
        let outcome = call(&r.host, &g, method, params).await;
        let value = match outcome {
            Ok(value) => {
                succeeded.push(method.clone());
                value
            }
            Err(error) => {
                // The hard rule refuses guest sends on subscription-backed agents.
                // Handler rules: no guest send on subscription agents; commitAll only in managed worktrees.
                if method != "agents.send" && method != "git.commitAll" {
                    assert_ne!(
                        error.code,
                        ErrorCode::PermissionDenied,
                        "{method}: {}",
                        error.message
                    );
                }
                json!({ "error": error.message, "details": error.details })
            }
        };
        let text = value.to_string();
        for item in &forbidden {
            assert!(
                !text.contains(item.as_str()),
                "{method} result mentions {item}: {text}"
            );
        }
        assert_clean(method, &value);
        match method.as_str() {
            "pty.list" => {
                let ids = value["sessions"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|item| item["ptyId"].as_str().unwrap())
                    .collect::<Vec<_>>();
                assert_eq!(ids, vec![shared_pty.as_str()]);
                assert_eq!(value["sessions"][0]["pid"], Value::Null);
            }
            "agents.listSessions" => {
                let ids = value["sessions"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|item| item["id"].as_str().unwrap())
                    .collect::<Vec<_>>();
                assert_eq!(ids, vec![shared_session.as_str()]);
                assert_eq!(value["sessions"][0]["vendorSessionId"], Value::Null);
            }
            "share.participants" => {
                let list = value["participants"].as_array().unwrap();
                assert_eq!(list.len(), 3);
                for item in list {
                    let keys = item
                        .as_object()
                        .unwrap()
                        .keys()
                        .cloned()
                        .collect::<Vec<_>>();
                    for key in &keys {
                        assert!(
                            [
                                "id",
                                "role",
                                "name",
                                "colour",
                                "permissions",
                                "fingerprint",
                                "openFile",
                                "connected",
                                "joinedAt"
                            ]
                            .contains(&key.as_str()),
                            "participant field {key}"
                        );
                    }
                    if item["name"] == "Linus" {
                        assert!(
                            item.get("permissions").is_none() && item.get("fingerprint").is_none()
                        );
                    }
                }
                assert!(
                    !text.contains("127.0.0.1") && !text.contains("::1"),
                    "{text}"
                );
            }
            "workspace.open" => assert_eq!(value["state"], json!({})),
            "lsp.status" => {
                for server in value["servers"].as_array().unwrap() {
                    assert!(!server["command"].as_str().unwrap().contains('/'));
                }
            }
            _ => {}
        }
    }
    let allowed = POLICY
        .methods
        .values()
        .filter(|rule| rule.access != Access::Denied)
        .count();
    assert_eq!(visited, allowed);
    for method in [
        "host.hello",
        "workspace.open",
        "fs.readDir",
        "fs.readFile",
        "pty.list",
        "agents.listSessions",
        "agents.getSession",
        "share.participants",
        "git.info",
        "git.status",
        "git.branches",
        "git.log",
        "git.diffRefs",
        "search.listFiles",
        "index.symbols",
        "index.graph",
        "index.context",
        "lsp.status",
    ] {
        assert!(
            succeeded.contains(&method.to_owned()),
            "{method} did not succeed: {succeeded:?}"
        );
    }
}
