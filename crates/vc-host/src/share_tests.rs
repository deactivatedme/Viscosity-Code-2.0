use super::*;
use crate::guest_policy::{Access, Constraint, POLICY};
use crate::share::{GuestLink, serve_guest};
use serde_json::json;
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};
use tokio::sync::mpsc;

/// Argument names that address a host resource. A guest-allowed method taking one
/// must constrain it.
const SCOPED_FIELDS: &[&str] = &[
    "path",
    "paths",
    "from",
    "to",
    "root",
    "cwd",
    "directory",
    "workspaceId",
    "sessionId",
    "ptyId",
    "terminalId",
    "connectionId",
    "id",
    "watchId",
    "searchId",
    "missionId",
    "arenaId",
    "taskRunId",
    "serverId",
    "tunnelId",
    "requestId",
    "guestId",
    "shareId",
    "inviteId",
];

/// Method → parameter field names, read from the TypeScript method map and generated types.
fn parameter_fields() -> BTreeMap<String, Vec<String>> {
    let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../src/protocol");
    let methods = std::fs::read_to_string(base.join("methods.ts")).unwrap();
    let mut result = BTreeMap::new();
    let mut pending: Option<String> = None;
    for line in methods.lines() {
        let line = line.trim();
        let mut rest = line;
        if let Some(text) = line.strip_prefix('"')
            && let Some((name, tail)) = text.split_once("\": {")
        {
            pending = Some(name.to_owned());
            rest = tail;
        }
        let Some(name) = pending.clone() else {
            continue;
        };
        let Some(params) = rest.split_once("params:").map(|(_, tail)| tail) else {
            continue;
        };
        pending = None;
        let ty = params.split(';').next().unwrap().trim();
        let file = base.join("generated").join(format!("{ty}.ts"));
        let fields = std::fs::read_to_string(&file)
            .map(|text| {
                let body = text.split_once('=').map_or("", |(_, body)| body);
                body.split([',', '{', '}', ';'])
                    .filter_map(|part| part.split_once(':'))
                    .map(|(field, _)| {
                        field
                            .trim()
                            .trim_end_matches('?')
                            .trim_matches('"')
                            .to_owned()
                    })
                    .filter(|field| !field.is_empty() && !field.contains(' '))
                    .collect()
            })
            .unwrap_or_default();
        result.insert(name.to_owned(), fields);
    }
    result
}

#[test]
fn guest_policy_classifies_every_method_and_constrains_scoped_arguments() {
    let inventory: Value = serde_json::from_str(METHODS_JSON).unwrap();
    let methods = inventory["methods"]
        .as_array()
        .unwrap()
        .iter()
        .map(|method| method.as_str().unwrap().to_owned())
        .collect::<BTreeSet<_>>();
    let classified = POLICY.methods.keys().cloned().collect::<BTreeSet<_>>();
    assert_eq!(
        classified, methods,
        "guest-policy.json must classify exactly methods.json"
    );
    assert_eq!(POLICY.permissions, crate::guest_policy::PERMISSIONS);
    let fields = parameter_fields();
    let mut checked = 0;
    for (method, rule) in &POLICY.methods {
        for name in rule.params.keys() {
            assert!(
                fields[method].contains(name),
                "{method}: constraint on unknown argument {name}"
            );
        }
        if rule.access == Access::Denied {
            continue;
        }
        let params = fields
            .get(method)
            .unwrap_or_else(|| panic!("{method} has no parameter type in methods.ts"));
        for field in params {
            if SCOPED_FIELDS.contains(&field.as_str()) {
                assert!(
                    rule.params.contains_key(field),
                    "{method}: guest-allowed method takes {field} without a constraint"
                );
                checked += 1;
            }
        }
    }
    assert!(checked > 40, "only {checked} scoped arguments were found");
    for constraint in POLICY.constraints.keys() {
        serde_json::from_value::<Constraint>(json!(constraint)).unwrap();
    }
    for event in POLICY.events.keys() {
        assert!(Host::event_names().contains(&event.as_str()), "{event}");
    }
}

/// Docs: "Never available to guests, regardless of permissions".
fn never_available(method: &str) -> bool {
    let namespace = method.split('.').next().unwrap();
    matches!(
        namespace,
        "settings"
            | "accounts"
            | "usage"
            | "routing"
            | "servers"
            | "tunnels"
            | "extensions"
            | "backgrounds"
            | "missions"
            | "arena"
            | "tasks"
            | "health"
            | "crews"
            | "memory"
            | "recovery"
            | "timeline"
            | "review"
            | "checkpoints"
    ) || [
        "workspace.recent",
        "workspace.saveState",
        "workspace.forget",
        "workspace.forgetAll",
        "index.rebuild",
        "agents.createSession",
        "agents.deleteSession",
        "agents.deleteAllSessions",
        "agents.updateSession",
        "agents.cancel",
        "agents.respondPermission",
        "agents.handoff",
        "agents.adapters",
        "agents.searchSessions",
        "agents.resolveProposal",
        "pty.spawn",
        "pty.kill",
        "pty.close",
        "pty.shells",
        "git.discard",
        "git.checkout",
        "git.merge",
        "git.worktreeAdd",
        "git.worktreeRemove",
        "share.start",
        "share.stop",
        "share.status",
        "share.update",
        "share.createInvite",
        "share.revokeInvite",
        "share.acceptJoin",
        "share.rejectJoin",
        "share.setPermissions",
        "share.kick",
        "share.audit",
        "share.markSessionShared",
        "share.markTerminalShared",
        "share.join",
        "share.leave",
        "share.reconnect",
    ]
    .contains(&method)
}

#[test]
fn never_available_methods_are_denied() {
    let mut count = 0;
    for (method, rule) in &POLICY.methods {
        if never_available(method) {
            assert_eq!(rule.access, Access::Denied, "{method}");
            count += 1;
        }
    }
    assert!(count > 100, "{count}");
}

fn search_params(root: &Path) -> Value {
    json!({
        "root": root, "query": "shared", "isRegex": false, "caseSensitive": false,
        "wholeWord": false, "include": [], "exclude": [], "useIgnoreFiles": false,
    })
}

/// Feeds the host's events to `pick` until it returns a value; `None` once `limit` passes.
/// The bus carries every feature's events (indexing progress, file watching, …), so a test
/// never assumes which event comes next. Lag is skipped; a wanted event lost to it shows up
/// as a timeout.
pub(crate) async fn wait_for<T>(
    events: &mut tokio::sync::broadcast::Receiver<EventEnvelope>,
    limit: Duration,
    mut pick: impl FnMut(&EventEnvelope) -> Option<T>,
) -> Option<T> {
    use tokio::sync::broadcast::error::RecvError;
    tokio::time::timeout(limit, async {
        loop {
            match events.recv().await {
                Ok(event) => {
                    if let Some(value) = pick(&event) {
                        return value;
                    }
                }
                Err(RecvError::Lagged(_)) => {}
                Err(RecvError::Closed) => panic!("the host's event bus closed"),
            }
        }
    })
    .await
    .ok()
}

/// The payload of the first `name` event that `matches`, ignoring every other event.
pub(crate) async fn wait_event(
    events: &mut tokio::sync::broadcast::Receiver<EventEnvelope>,
    name: &str,
    limit: Duration,
    matches: impl Fn(&Value) -> bool,
) -> Value {
    wait_for(events, limit, |event| {
        (event.event == name && matches(&event.payload)).then(|| event.payload.clone())
    })
    .await
    .unwrap_or_else(|| panic!("no matching {name} event within {limit:?}"))
}

/// Everything already queued, without waiting. Panics on lag: callers need every event.
pub(crate) fn drain(
    events: &mut tokio::sync::broadcast::Receiver<EventEnvelope>,
) -> Vec<EventEnvelope> {
    use tokio::sync::broadcast::error::TryRecvError;
    let mut out = Vec::new();
    loop {
        match events.try_recv() {
            Ok(event) => out.push(event),
            Err(TryRecvError::Lagged(count)) => panic!("{count} events were lost to lag"),
            Err(TryRecvError::Empty | TryRecvError::Closed) => return out,
        }
    }
}

pub(crate) struct Fixture {
    pub _data: tempfile::TempDir,
    pub shared: PathBuf,
    pub other: PathBuf,
    pub _dirs: (tempfile::TempDir, tempfile::TempDir),
    pub host: Arc<Host>,
    pub workspace_id: String,
    pub other_id: String,
}

pub(crate) async fn fixture() -> Fixture {
    let f = unshared_fixture().await;
    f.host
        .begin_share(
            &f.workspace_id,
            "Ada's laptop".into(),
            SharePermissions::ALL,
            None,
        )
        .unwrap();
    f
}

pub(crate) async fn unshared_fixture() -> Fixture {
    let data = tempfile::tempdir().unwrap();
    let shared_dir = tempfile::tempdir().unwrap();
    let other_dir = tempfile::tempdir().unwrap();
    let shared = vc_platform::canonicalize(shared_dir.path()).unwrap();
    let other = vc_platform::canonicalize(other_dir.path()).unwrap();
    std::fs::create_dir(shared.join(".git")).unwrap();
    std::fs::write(shared.join("a.txt"), "shared\n").unwrap();
    std::fs::write(other.join("b.txt"), "private\n").unwrap();
    let host = Host::new_with_memory_secrets(HostConfig {
        launch_path: Some(shared.clone()),
        data_dir: data.path().into(),
        allowed_roots: None,
        remote: Default::default(),
        host_version: "test".into(),
    })
    .unwrap();
    let open = |path: &Path| host.dispatch("workspace.open", json!({ "path": path }));
    let workspace_id = open(&shared).await.unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let other_id = open(&other).await.unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    Fixture {
        _data: data,
        shared,
        other,
        _dirs: (shared_dir, other_dir),
        host,
        workspace_id,
        other_id,
    }
}

pub(crate) fn guest(host: &Host, permissions: SharePermissions) -> Principal {
    let (identity, _) = host
        .admit_guest("Grace".into(), "fp".into(), Some(permissions))
        .unwrap();
    Principal::Guest(identity)
}

async fn call(host: &Host, principal: &Principal, method: &str, params: Value) -> Result<Value> {
    tokio::time::timeout(
        Duration::from_secs(30),
        host.dispatch_as(principal, method, params),
    )
    .await
    .unwrap_or_else(|_| panic!("{method} timed out"))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn every_method_as_a_full_guest_is_scoped_or_denied_exactly_as_classified() {
    let f = fixture().await;
    f.host
        .mark_shared(Some("session-shared"), Some("pty-shared"), true)
        .unwrap();
    let full = guest(&f.host, SharePermissions::ALL);
    let none = guest(&f.host, SharePermissions::default());
    let watch = call(&f.host, &full, "fs.watch", json!({ "path": f.shared }))
        .await
        .unwrap()["watchId"]
        .clone();
    let search = call(&f.host, &full, "search.start", search_params(&f.shared))
        .await
        .unwrap()["searchId"]
        .clone();
    let mut denied = 0;
    let mut allowed = 0;
    for (method, rule) in &POLICY.methods {
        let file = f.shared.join(format!("{method}.txt"));
        std::fs::write(&file, "x\n").unwrap();
        let inside = |constraint: &Constraint, field: &str| match constraint {
            Constraint::PathInSharedRoot if field == "paths" => json!([file]),
            Constraint::PathInSharedRoot if field == "to" => {
                json!(f.shared.join(format!("{method}-to.txt")))
            }
            Constraint::PathInSharedRoot => json!(file),
            Constraint::PathRelativeToSharedRoot if field == "paths" => {
                json!([format!("{method}.txt")])
            }
            Constraint::PathRelativeToSharedRoot => json!(format!("{method}.txt")),
            Constraint::PathIsSharedRoot | Constraint::GitRootIsSharedRoot => json!(f.shared),
            Constraint::WorkspaceIsShared => json!(f.workspace_id),
            Constraint::SessionIsShared => json!("session-shared"),
            Constraint::TerminalIsShared => json!("pty-shared"),
            Constraint::WatchOwnedByGuest => watch.clone(),
            Constraint::SearchOwnedByGuest => search.clone(),
            Constraint::AbsentOrFalse => json!(false),
        };
        let outside = |constraint: &Constraint, field: &str| match constraint {
            Constraint::PathInSharedRoot if field == "paths" => json!([f.other.join("b.txt")]),
            Constraint::PathInSharedRoot => json!(f.other.join("b.txt")),
            Constraint::PathRelativeToSharedRoot => json!("../escape.txt"),
            Constraint::PathIsSharedRoot | Constraint::GitRootIsSharedRoot => json!(f.other),
            Constraint::WorkspaceIsShared => json!(f.other_id),
            Constraint::SessionIsShared => json!("session-private"),
            Constraint::TerminalIsShared => json!("pty-private"),
            Constraint::WatchOwnedByGuest => json!(987_654),
            Constraint::SearchOwnedByGuest => json!("not-mine"),
            Constraint::AbsentOrFalse => json!(true),
        };
        let params = Value::Object(
            rule.params
                .iter()
                .map(|(field, constraint)| (field.clone(), inside(constraint, field)))
                .collect(),
        );
        let outcome = call(&f.host, &full, method, params.clone()).await;
        match rule.access {
            Access::Denied => {
                assert_eq!(
                    outcome.unwrap_err().code,
                    ErrorCode::PermissionDenied,
                    "{method} must be denied"
                );
                denied += 1;
                continue;
            }
            Access::Allowed | Access::AllowedWith(_) => {
                if let Err(error) = &outcome {
                    assert_ne!(
                        error.code,
                        ErrorCode::PermissionDenied,
                        "{method} in scope: {}",
                        error.message
                    );
                }
                allowed += 1;
            }
        }
        if let Access::AllowedWith(permission) = rule.access {
            let error = call(&f.host, &none, method, params.clone())
                .await
                .unwrap_err();
            assert_eq!(error.code, ErrorCode::PermissionDenied, "{method}");
            assert_eq!(error.details.unwrap()["permission"], json!(permission));
        }
        for (field, constraint) in &rule.params {
            let mut escaped = params.clone();
            escaped[field] = outside(constraint, field);
            let error = call(&f.host, &full, method, escaped).await.unwrap_err();
            assert_eq!(
                error.code,
                ErrorCode::PermissionDenied,
                "{method}: {field} out of scope was not refused"
            );
        }
    }
    assert_eq!(denied + allowed, POLICY.methods.len());
    assert!(std::fs::read_to_string(f.other.join("b.txt")).unwrap() == "private\n");
    // Mutations by the guest are in the owner's audit log.
    let state = f.host.share_state().unwrap();
    let audit = &state.as_ref().unwrap().audit;
    assert!(
        audit
            .iter()
            .any(|entry| entry.method == "fs.writeFile" && entry.outcome != "denied")
    );
    assert!(
        audit
            .iter()
            .any(|entry| entry.method == "settings.set" && entry.outcome == "denied")
    );
}

#[tokio::test]
async fn guest_paths_cannot_escape_the_shared_root() {
    let f = fixture().await;
    let full = guest(&f.host, SharePermissions::ALL);
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(f.other.join("b.txt"), f.shared.join("link.txt")).unwrap();
        std::os::unix::fs::symlink(&f.other, f.shared.join("linkdir")).unwrap();
    }
    let read = |path: Value| call(&f.host, &full, "fs.readFile", json!({ "path": path }));
    assert_eq!(
        read(json!(f.shared.join("a.txt"))).await.unwrap()["content"],
        "shared\n"
    );
    let mut attempts = vec![
        json!(
            f.shared
                .join("..")
                .join(f.other.file_name().unwrap())
                .join("b.txt")
        ),
        json!(f.other.join("b.txt")),
        json!("a.txt"),
        json!(if cfg!(windows) {
            "C:\\Windows\\win.ini"
        } else {
            "/etc/passwd"
        }),
    ];
    if cfg!(unix) {
        attempts.push(json!(f.shared.join("link.txt")));
        attempts.push(json!(f.shared.join("linkdir").join("b.txt")));
    }
    for path in attempts {
        let error = read(path.clone()).await.unwrap_err();
        assert_eq!(error.code, ErrorCode::PermissionDenied, "{path}");
    }
    for path in [
        json!("../b.txt"),
        json!("/etc/passwd"),
        json!("linkdir/b.txt"),
    ] {
        let error = call(
            &f.host,
            &full,
            "index.fileSymbols",
            json!({ "workspaceId": f.workspace_id, "path": path }),
        )
        .await
        .unwrap_err();
        if path == json!("linkdir/b.txt") && cfg!(windows) {
            continue;
        }
        assert_eq!(error.code, ErrorCode::PermissionDenied, "{path}");
    }
    let error = call(
        &f.host,
        &full,
        "workspace.open",
        json!({ "path": f.shared.join("sub") }),
    )
    .await
    .unwrap_err();
    assert_eq!(error.code, ErrorCode::PermissionDenied);
    let error = call(
        &f.host,
        &full,
        "fs.rename",
        json!({ "from": f.shared.join("a.txt"), "to": f.other.join("stolen.txt") }),
    )
    .await
    .unwrap_err();
    assert_eq!(error.code, ErrorCode::PermissionDenied);
    assert!(!f.other.join("stolen.txt").exists());
}

#[tokio::test]
async fn guest_hello_is_redacted() {
    let f = fixture().await;
    let full = guest(&f.host, SharePermissions::ALL);
    let hello = call(&f.host, &full, "host.hello", json!({})).await.unwrap();
    assert_eq!(hello["dataDir"], Value::Null);
    assert_eq!(hello["launchPath"], Value::Null);
    assert_eq!(hello["hostVersion"], Value::Null);
    assert_eq!(hello["hostname"], "Ada's laptop");
    assert_eq!(hello["protocolVersion"], PROTOCOL_VERSION);
    let text = hello.to_string();
    assert!(!text.contains(&f._data.path().to_string_lossy().into_owned()));
    let capabilities = hello["capabilities"].as_array().unwrap();
    for hidden in [
        "settings", "accounts", "remote", "servers", "missions", "usage",
    ] {
        assert!(!capabilities.contains(&json!(hidden)), "{hidden}");
    }
    let owner = f.host.dispatch("host.hello", json!({})).await.unwrap();
    assert!(owner["dataDir"].is_string());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn guest_connection_receives_only_events_for_shared_resources() {
    let f = fixture().await;
    let (identity, removed) = f
        .host
        .admit_guest("Grace".into(), "fp".into(), Some(SharePermissions::ALL))
        .unwrap();
    let (to_guest, mut from_host) = mpsc::channel(256);
    let (to_host, incoming) = mpsc::channel(256);
    let server = tokio::spawn(serve_guest(
        f.host.clone(),
        identity.clone(),
        GuestLink {
            incoming,
            outgoing: to_guest,
        },
        removed,
    ));
    let request = |id: u64, method: &str, params: Value| {
        json!({ "id": id, "method": method, "params": params }).to_string()
    };
    to_host
        .send(request(1, "fs.watch", json!({ "path": f.shared })))
        .await
        .unwrap();
    let mut frames = Vec::new();
    let reply = loop {
        let frame: Value = serde_json::from_str(&from_host.recv().await.unwrap()).unwrap();
        if frame["id"] == 1 {
            break frame;
        }
        frames.push(frame);
    };
    let guest_watch = reply["result"]["watchId"].as_u64().unwrap();
    // The owner works elsewhere and on host-private state.
    let owner_watch = f
        .host
        .dispatch("fs.watch", json!({ "path": f.other }))
        .await
        .unwrap();
    f.host
        .dispatch("fs.watch", json!({ "path": f.shared }))
        .await
        .unwrap();
    f.host
        .dispatch(
            "settings.set",
            json!({ "scope": "user", "key": "editor.fontSize", "value": 15 }),
        )
        .await
        .unwrap();
    f.host
        .dispatch("search.start", search_params(&f.shared))
        .await
        .unwrap();
    for (event, payload) in [
        ("accounts.changed", json!({ "accounts": [] })),
        ("servers.state", json!({ "serverId": "s" })),
        (
            "pty.data",
            json!({ "ptyId": "pty-private", "offset": 0, "dataBase64": "" }),
        ),
        (
            "agents.sessionChanged",
            json!({ "session": { "id": "private" } }),
        ),
        ("agents.event", json!({ "sessionId": "private" })),
        (
            "lsp.diagnostics",
            json!({ "workspaceId": f.other_id, "path": f.other.join("b.txt"), "diagnostics": [] }),
        ),
        (
            "lsp.diagnostics",
            json!({ "workspaceId": f.workspace_id, "path": f.other.join("b.txt"), "diagnostics": [] }),
        ),
        (
            "share.audit",
            json!({ "shareId": identity.share_id, "entry": {} }),
        ),
        (
            "share.joinRequested",
            json!({ "shareId": identity.share_id }),
        ),
        (
            "collab.updated",
            json!({ "shareId": "another-share", "origin": "x" }),
        ),
        ("tasks.output", json!({ "taskRunId": "t" })),
    ] {
        emit(&f.host.events, event, payload);
    }
    std::fs::write(f.other.join("b.txt"), "owner edit\n").unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    std::fs::write(f.shared.join("a.txt"), "guest-visible edit\n").unwrap();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        let frame = tokio::time::timeout_at(deadline, from_host.recv())
            .await
            .expect("guest watch event")
            .unwrap();
        let frame: Value = serde_json::from_str(&frame).unwrap();
        let done = frame["event"] == "fs.changed"
            && frame["payload"]["changes"]
                .as_array()
                .unwrap()
                .iter()
                .any(|change| change["path"].as_str().unwrap().ends_with("a.txt"));
        frames.push(frame);
        if done {
            break;
        }
    }
    tokio::time::sleep(Duration::from_millis(300)).await;
    while let Ok(frame) = from_host.try_recv() {
        frames.push(serde_json::from_str(&frame).unwrap());
    }
    assert_ne!(owner_watch["watchId"].as_u64(), Some(guest_watch));
    for frame in &frames {
        let name = frame["event"].as_str().unwrap_or("response");
        assert!(
            name == "fs.changed" || name == "share.participantsChanged",
            "guest received {frame}"
        );
        if name == "fs.changed" {
            assert_eq!(frame["payload"]["watchId"].as_u64(), Some(guest_watch));
            for change in frame["payload"]["changes"].as_array().unwrap() {
                assert!(Path::new(change["path"].as_str().unwrap()).starts_with(&f.shared));
            }
        }
    }
    drop(to_host);
    tokio::time::timeout(Duration::from_secs(5), server)
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn no_guest_request_reaches_a_subscription_backed_agent() {
    let f = fixture().await;
    let descriptors = f.host.dispatch("agents.adapters", json!({})).await.unwrap();
    let subscription = descriptors["adapters"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["descriptor"].clone())
        .filter(|descriptor| descriptor["kind"] != "http-api")
        .collect::<Vec<_>>();
    assert!(!subscription.is_empty());
    let full = guest(&f.host, SharePermissions::ALL);
    for descriptor in subscription {
        let session = f
            .host
            .dispatch(
                "agents.createSession",
                json!({ "workspaceId": f.workspace_id, "adapterId": descriptor["id"] }),
            )
            .await
            .unwrap();
        let id = session["id"].as_str().unwrap();
        f.host.mark_shared(Some(id), None, true).unwrap();
        let error = call(
            &f.host,
            &full,
            "agents.send",
            json!({ "sessionId": id, "text": "run rm -rf" }),
        )
        .await
        .unwrap_err();
        assert_eq!(error.code, ErrorCode::PermissionDenied, "{descriptor}");
        assert_eq!(error.details.unwrap()["proposeInstead"], true);
        let entries = f
            .host
            .dispatch("agents.getSession", json!({ "sessionId": id }))
            .await
            .unwrap();
        assert!(!entries.to_string().contains("run rm -rf"));
    }
}
