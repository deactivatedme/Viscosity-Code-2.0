//! Codeshare over real transports: two in-process hosts, direct TCP and an in-process relay.

use super::*;
use crate::guest_policy::{Access, POLICY};
use crate::share_tests::{Fixture, unshared_fixture as fixture};
use futures_util::{SinkExt, StreamExt};
use serde_json::json;
use std::time::Duration;
use tokio_tungstenite::tungstenite::Message as Ws;

type Socket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

struct Guest {
    _data: tempfile::TempDir,
    host: Arc<Host>,
}

fn guest_host() -> Guest {
    let data = tempfile::tempdir().unwrap();
    let host = Host::new_with_memory_secrets(HostConfig {
        launch_path: None,
        data_dir: data.path().into(),
        allowed_roots: None,
        remote: Default::default(),
        host_version: "test".into(),
    })
    .unwrap();
    Guest { _data: data, host }
}

/// A UI-like client of the guest's loopback proxy.
struct Client {
    socket: Socket,
    next: u64,
    events: Vec<Value>,
}

impl Client {
    async fn open(joined: &Value) -> Self {
        let (mut socket, _) = tokio_tungstenite::connect_async(joined["url"].as_str().unwrap())
            .await
            .unwrap();
        socket
            .send(Ws::Text(
                json!({ "type": "auth", "token": joined["token"] })
                    .to_string()
                    .into(),
            ))
            .await
            .unwrap();
        let ready = socket.next().await.unwrap().unwrap();
        assert_eq!(ready.to_text().unwrap(), r#"{"type":"ready"}"#);
        Self {
            socket,
            next: 1,
            events: Vec::new(),
        }
    }

    async fn call(&mut self, method: &str, params: Value) -> std::result::Result<Value, Value> {
        let id = self.next;
        self.next += 1;
        self.socket
            .send(Ws::Text(
                json!({ "id": id, "method": method, "params": params })
                    .to_string()
                    .into(),
            ))
            .await
            .map_err(|error| json!({ "code": "closed", "message": error.to_string() }))?;
        loop {
            let frame = tokio::time::timeout(Duration::from_secs(30), self.socket.next())
                .await
                .unwrap_or_else(|_| panic!("{method} timed out"));
            let Some(Ok(Ws::Text(text))) = frame else {
                return Err(json!({ "code": "closed" }));
            };
            let value: Value = serde_json::from_str(&text).unwrap();
            if value["id"] == id {
                return if value["ok"] == true {
                    Ok(value["result"].clone())
                } else {
                    Err(value["error"].clone())
                };
            }
            self.events.push(value);
        }
    }

    async fn closed_within(&mut self, limit: Duration) -> Option<u16> {
        let deadline = tokio::time::Instant::now() + limit;
        loop {
            match tokio::time::timeout_at(deadline, self.socket.next()).await {
                Err(_) => return None,
                Ok(Some(Ok(Ws::Close(frame)))) => return Some(frame.map_or(0, |f| f.code.into())),
                Ok(None | Some(Err(_))) => return Some(0),
                Ok(Some(Ok(_))) => {}
            }
        }
    }
}

fn denied(outcome: std::result::Result<Value, Value>) -> String {
    let error = outcome.expect_err("expected permission_denied");
    assert_eq!(error["code"], "permission_denied", "{error}");
    error["message"].as_str().unwrap_or_default().to_owned()
}

async fn next_event(
    events: &mut tokio::sync::broadcast::Receiver<EventEnvelope>,
    name: &str,
    matches: impl Fn(&Value) -> bool,
) -> Value {
    tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            let event = events.recv().await.unwrap();
            if event.event == name && matches(&event.payload) {
                return event.payload;
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("no {name} event"))
}

async fn start(f: &Fixture, mode: Value) -> Value {
    let mut params = json!({
        "workspaceId": f.workspace_id,
        "displayName": "Ada",
        "permissions": { "edit": true, "propose": true, "terminal": false, "git": false, "meteredDirect": false },
    });
    for (key, value) in mode.as_object().unwrap() {
        params[key] = value.clone();
    }
    f.host.dispatch("share.start", params).await.unwrap()
}

/// Invite → join → accept. Returns the guest's `share.join` result.
async fn join(f: &Fixture, guest: &Guest, name: &str) -> Value {
    let mut owner_events = f.host.subscribe();
    let invite = f
        .host
        .dispatch("share.createInvite", json!({}))
        .await
        .unwrap();
    let code = invite["code"].as_str().unwrap().to_owned();
    assert!(code.starts_with("vcs1:"));
    let mut guest_events = guest.host.subscribe();
    let joining = {
        let host = guest.host.clone();
        let name = name.to_owned();
        tokio::spawn(async move {
            host.dispatch("share.join", json!({ "invite": code, "name": name }))
                .await
        })
    };
    let request = next_event(&mut owner_events, "share.joinRequested", |payload| {
        payload["status"] == "pending" && payload["name"] == name
    })
    .await;
    let waiting = next_event(&mut guest_events, "share.guestState", |payload| {
        payload["state"] == "waiting"
    })
    .await;
    assert_eq!(waiting["fingerprint"], request["fingerprint"]);
    f.host
        .dispatch(
            "share.acceptJoin",
            json!({ "requestId": request["requestId"] }),
        )
        .await
        .unwrap();
    let joined = joining.await.unwrap().unwrap();
    assert_eq!(joined["hostName"], "Ada");
    assert_eq!(joined["hello"]["dataDir"], Value::Null);
    joined
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn direct_share_reads_edits_and_refuses_what_the_guest_may_not_do() {
    let f = fixture().await;
    std::fs::write(f.shared.join("big.txt"), "z".repeat(3 * 1024 * 1024)).unwrap();
    let state = start(&f, json!({ "mode": "direct" })).await;
    assert_eq!(state["endpoints"][0]["host"], "127.0.0.1");
    let guest = guest_host();
    let joined = join(&f, &guest, "Grace").await;
    let mut ui = Client::open(&joined).await;
    let hello = ui.call("host.hello", json!({})).await.unwrap();
    assert_eq!(hello["hostname"], "Ada");
    assert_eq!(hello["dataDir"], Value::Null);
    let file = f.shared.join("a.txt");
    let read = ui
        .call("fs.readFile", json!({ "path": file }))
        .await
        .unwrap();
    assert_eq!(read["content"], "shared\n");
    // Large payloads are chunked inside the channel.
    let big = ui
        .call("fs.readFile", json!({ "path": f.shared.join("big.txt") }))
        .await
        .unwrap();
    assert_eq!(big["content"].as_str().unwrap().len(), 3 * 1024 * 1024);
    ui.call(
        "fs.writeFile",
        json!({ "path": file, "content": "edited by guest\n", "expectedHash": read["hash"] }),
    )
    .await
    .unwrap();
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "edited by guest\n");
    // Terminal input needs `terminal`, even for a shared terminal.
    f.host.mark_shared(None, Some("pty-shared"), true).unwrap();
    let message = denied(
        ui.call(
            "pty.write",
            json!({ "ptyId": "pty-shared", "data": "ls\n" }),
        )
        .await,
    );
    assert!(message.contains("terminal"), "{message}");
    // Everything the design lists as never available, plus every other denied method.
    for (method, rule) in &POLICY.methods {
        if rule.access == Access::Denied {
            denied(ui.call(method, json!({})).await);
        }
    }
    denied(
        ui.call("fs.readFile", json!({ "path": f.other.join("b.txt") }))
            .await,
    );
    // Permission changes apply mid-session.
    let guest_id = joined["guestId"].as_str().unwrap();
    f.host
        .dispatch(
            "share.setPermissions",
            json!({ "guestId": guest_id, "permissions": SharePermissions::default() }),
        )
        .await
        .unwrap();
    let message = denied(
        ui.call(
            "fs.writeFile",
            json!({ "path": file, "content": "again\n", "force": true }),
        )
        .await,
    );
    assert!(message.contains("edit"), "{message}");
    let audit = f
        .host
        .dispatch("share.audit", json!({ "shareId": state["shareId"] }))
        .await
        .unwrap();
    let entries = audit["entries"].as_array().unwrap();
    assert!(
        entries
            .iter()
            .any(|entry| entry["method"] == "fs.writeFile" && entry["outcome"] == "ok")
    );
    assert!(
        entries
            .iter()
            .any(|entry| entry["method"] == "pty.write" && entry["outcome"] == "denied")
    );
    // The invite was consumed by the first join.
    let reuse = guest_host();
    let mut owner_events = f.host.subscribe();
    let first = f
        .host
        .dispatch("share.createInvite", json!({}))
        .await
        .unwrap();
    let code = first["code"].clone();
    let late = {
        let host = reuse.host.clone();
        let code = code.clone();
        tokio::spawn(async move {
            host.dispatch("share.join", json!({ "invite": code, "name": "Eve" }))
                .await
        })
    };
    let request = next_event(&mut owner_events, "share.joinRequested", |p| {
        p["status"] == "pending"
    })
    .await;
    f.host
        .dispatch(
            "share.rejectJoin",
            json!({ "requestId": request["requestId"] }),
        )
        .await
        .unwrap();
    let error = late.await.unwrap().unwrap_err();
    assert_eq!(error.code, ErrorCode::PermissionDenied);
    let error = reuse
        .host
        .dispatch("share.join", json!({ "invite": code, "name": "Eve" }))
        .await
        .unwrap_err();
    assert_eq!(error.code, ErrorCode::PermissionDenied, "{}", error.message);
    // Revoked invites do not admit.
    let revoked = f
        .host
        .dispatch("share.createInvite", json!({}))
        .await
        .unwrap();
    f.host
        .dispatch(
            "share.revokeInvite",
            json!({ "inviteId": revoked["inviteId"] }),
        )
        .await
        .unwrap();
    let error = reuse
        .host
        .dispatch(
            "share.join",
            json!({ "invite": revoked["code"], "name": "Eve" }),
        )
        .await
        .unwrap_err();
    assert_eq!(error.code, ErrorCode::PermissionDenied);
    // Removing a guest closes its connection at once.
    let started = std::time::Instant::now();
    f.host
        .dispatch("share.kick", json!({ "guestId": guest_id }))
        .await
        .unwrap();
    let code = ui.closed_within(Duration::from_secs(3)).await;
    assert_eq!(code, Some(4411));
    assert!(started.elapsed() < Duration::from_secs(2));
    f.host.dispatch("share.stop", json!({})).await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_guests_are_isolated_from_each_other() {
    let f = fixture().await;
    start(&f, json!({ "mode": "direct" })).await;
    let (first, second) = (guest_host(), guest_host());
    let joined_first = join(&f, &first, "Grace").await;
    let joined_second = join(&f, &second, "Linus").await;
    let mut a = Client::open(&joined_first).await;
    let mut b = Client::open(&joined_second).await;
    let watch = a
        .call("fs.watch", json!({ "path": f.shared }))
        .await
        .unwrap();
    denied(
        b.call("fs.unwatch", json!({ "watchId": watch["watchId"] }))
            .await,
    );
    let search = a
        .call(
            "search.start",
            json!({ "root": f.shared, "query": "shared", "isRegex": false, "caseSensitive": false,
                    "wholeWord": false, "include": [], "exclude": [], "useIgnoreFiles": false }),
        )
        .await
        .unwrap();
    denied(
        b.call("search.cancel", json!({ "searchId": search["searchId"] }))
            .await,
    );
    // b sees no search results and no file events of a's watch.
    std::fs::write(f.shared.join("a.txt"), "changed\n").unwrap();
    tokio::time::sleep(Duration::from_millis(800)).await;
    b.call("host.hello", json!({})).await.unwrap();
    for event in &b.events {
        let name = event["event"].as_str().unwrap_or_default();
        assert!(
            !matches!(name, "search.matches" | "search.done" | "fs.changed"),
            "{event}"
        );
    }
    let participants = b.call("share.participants", json!({})).await.unwrap();
    for participant in participants["participants"].as_array().unwrap() {
        if participant["id"] != joined_second["guestId"] {
            assert!(participant.get("permissions").is_none());
            assert!(participant.get("fingerprint").is_none());
        }
    }
    f.host.dispatch("share.stop", json!({})).await.unwrap();
    assert!(a.closed_within(Duration::from_secs(5)).await.is_some());
}

async fn relay_on(
    port: u16,
    tap: Option<tokio::sync::mpsc::UnboundedSender<Vec<u8>>>,
) -> (
    tokio::sync::oneshot::Sender<()>,
    tokio::task::JoinHandle<Arc<viscosity_relay::Stats>>,
) {
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port))
        .await
        .unwrap();
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let done = tokio::spawn(viscosity_relay::serve(
        listener,
        viscosity_relay::Config {
            tap,
            ..Default::default()
        },
        async move {
            let _ = stopped.await;
        },
    ));
    (stop, done)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn relay_share_hides_plaintext_and_resumes_within_the_window_only() {
    crate::share::network::TEST_RESUME_WINDOW.store(9, std::sync::atomic::Ordering::Relaxed);
    let port = {
        let probe = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        probe.local_addr().unwrap().port()
    };
    let (tap, mut tapped) = tokio::sync::mpsc::unbounded_channel();
    let (stop, done) = relay_on(port, Some(tap)).await;
    let f = fixture().await;
    let marker = "PLAINTEXT-MARKER-6b0e2d";
    std::fs::write(f.shared.join("secret.txt"), marker).unwrap();
    start(
        &f,
        json!({ "mode": "relay", "relayUrl": format!("ws://127.0.0.1:{port}") }),
    )
    .await;
    let guest = guest_host();
    let joined = join(&f, &guest, "Grace").await;
    let mut ui = Client::open(&joined).await;
    let read = ui
        .call(
            "fs.readFile",
            json!({ "path": f.shared.join("secret.txt") }),
        )
        .await
        .unwrap();
    assert_eq!(read["content"], marker);
    let mut seen = Vec::new();
    while let Ok(frame) = tapped.try_recv() {
        seen.extend_from_slice(&frame);
    }
    assert!(!seen.is_empty());
    assert!(
        !seen
            .windows(marker.len())
            .any(|window| window == marker.as_bytes())
    );
    assert!(!seen.windows(5).any(|window| window == b"Grace"));

    // The relay restarts: both sides drop; the guest resumes without a new invite.
    let mut guest_events = guest.host.subscribe();
    stop.send(()).unwrap();
    done.await.unwrap();
    next_event(&mut guest_events, "share.guestState", |p| {
        p["state"] == "disconnected"
    })
    .await;
    let (stop, done) = relay_on(port, None).await;
    let resumed = tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            match guest.host.dispatch("share.reconnect", json!({})).await {
                Ok(joined) => return joined,
                Err(error)
                    if error.code == ErrorCode::Unavailable
                        || error.code == ErrorCode::PermissionDenied =>
                {
                    tokio::time::sleep(Duration::from_millis(500)).await;
                }
                Err(error) => panic!("{error:?}"),
            }
        }
    })
    .await
    .unwrap();
    assert_eq!(resumed["guestId"], joined["guestId"]);
    let mut ui = Client::open(&resumed).await;
    assert!(
        ui.call("fs.readFile", json!({ "path": f.shared.join("a.txt") }))
            .await
            .is_ok()
    );

    // Outside the window a new invite is needed.
    stop.send(()).unwrap();
    done.await.unwrap();
    next_event(&mut guest_events, "share.guestState", |p| {
        p["state"] == "disconnected"
    })
    .await;
    tokio::time::sleep(Duration::from_secs(10)).await;
    let (stop, done) = relay_on(port, None).await;
    let error = guest
        .host
        .dispatch("share.reconnect", json!({}))
        .await
        .unwrap_err();
    assert_eq!(error.code, ErrorCode::PermissionDenied);
    assert!(error.message.contains("new invite"), "{}", error.message);
    crate::share::network::TEST_RESUME_WINDOW.store(0, std::sync::atomic::Ordering::Relaxed);
    f.host.dispatch("share.stop", json!({})).await.unwrap();
    stop.send(()).unwrap();
    done.await.unwrap();
}

/// A wss:// relay with a certificate from a self-signed test CA. The CA is trusted only
/// through the test-only `test-roots` hook; before that the connection is refused.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn wss_relay_with_a_test_ca_carries_a_share() {
    let ca_key = rcgen::KeyPair::generate().unwrap();
    let mut ca_params = rcgen::CertificateParams::new(Vec::<String>::new()).unwrap();
    ca_params.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
    ca_params
        .distinguished_name
        .push(rcgen::DnType::CommonName, "Viscosity Code test CA");
    let ca = ca_params.self_signed(&ca_key).unwrap();
    let issuer = rcgen::Issuer::new(ca_params, ca_key);
    let leaf_key = rcgen::KeyPair::generate().unwrap();
    let leaf = rcgen::CertificateParams::new(vec!["localhost".into(), "127.0.0.1".into()])
        .unwrap()
        .signed_by(&leaf_key, &issuer)
        .unwrap();
    let pem = tempfile::tempdir().unwrap();
    let (cert_path, key_path) = (pem.path().join("cert.pem"), pem.path().join("key.pem"));
    std::fs::write(&cert_path, leaf.pem()).unwrap();
    std::fs::write(&key_path, leaf_key.serialize_pem()).unwrap();
    let acceptor = viscosity_relay::tls_acceptor(&cert_path, &key_path).unwrap();
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .unwrap();
    let port = listener.local_addr().unwrap().port();
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let (tap, mut tapped) = tokio::sync::mpsc::unbounded_channel();
    let relay = tokio::spawn(viscosity_relay::serve(
        listener,
        viscosity_relay::Config {
            tls: Some(Arc::new(acceptor)),
            tap: Some(tap),
            ..Default::default()
        },
        async move {
            let _ = stopped.await;
        },
    ));
    let f = fixture().await;
    let url = format!("wss://127.0.0.1:{port}");
    let params = json!({
        "workspaceId": f.workspace_id, "mode": "relay", "relayUrl": url, "displayName": "Ada",
        "permissions": SharePermissions::default(),
    });
    let untrusted = f
        .host
        .dispatch("share.start", params.clone())
        .await
        .unwrap_err();
    assert_ne!(untrusted.code, ErrorCode::PermissionDenied);
    assert!(
        untrusted.message.to_lowercase().contains("certificate")
            || untrusted.message.contains("relay"),
        "{}",
        untrusted.message
    );
    vc_share::wire::test_roots::trust(ca.der().clone());
    let state = f.host.dispatch("share.start", params).await.unwrap();
    assert_eq!(state["endpoints"][0]["url"], json!(format!("{url}/")));
    let guest = guest_host();
    let joined = join(&f, &guest, "Grace").await;
    let mut ui = Client::open(&joined).await;
    let read = ui
        .call("fs.readFile", json!({ "path": f.shared.join("a.txt") }))
        .await
        .unwrap();
    assert_eq!(read["content"], "shared\n");
    let mut seen = Vec::new();
    while let Ok(frame) = tapped.try_recv() {
        seen.extend_from_slice(&frame);
    }
    assert!(!seen.is_empty());
    assert!(!seen.windows(7).any(|window| window == b"shared\n"));
    f.host.dispatch("share.stop", json!({})).await.unwrap();
    stop.send(()).unwrap();
    relay.await.unwrap();
}
