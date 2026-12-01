//! Devin cloud sessions against a local conformance server. The server implements the
//! endpoints as the research read them in the vendor's beta SDK (docs/INTEGRATIONS.md); it is
//! a stand-in, not Devin. The live Devin API was never contacted.
use crate::{Host, HostConfig};
use serde_json::{Value, json};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
};
use vc_protocol::{ErrorCode, EventEnvelope};

const KEY: &str = "cog_conformance-key-never-visible";
const ORG: &str = "org-conformance";

#[derive(Default)]
struct Vendor {
    sessions: Vec<Value>,
    messages: Vec<(String, Value)>,
    /// `METHOD path?query` of every authorised request, in order.
    requests: Vec<String>,
    bodies: Vec<Value>,
    /// Session reads still to be answered 429 with `Retry-After: 1`.
    throttle: u32,
    /// What `/v3/self` reports as `org_id`.
    self_org: Option<String>,
    /// A message to a suspended session is answered still `suspended`: the vendor only says
    /// such a session "will be automatically resumed".
    resume_later: bool,
    /// How long a session read waits before its answer, which is taken when it arrives.
    slow_reads: Duration,
}
type Shared = Arc<Mutex<Vendor>>;

fn problem(status: u16, title: &str, detail: &str) -> (u16, &'static str, Value) {
    (
        status,
        "",
        json!({"type":"about:blank","title":title,"status":status,"detail":detail}),
    )
}
fn answer(
    vendor: &mut Vendor,
    method: &str,
    target: &str,
    body: Value,
) -> (u16, &'static str, Value) {
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let query = |name: &str| {
        query
            .split('&')
            .filter_map(|pair| pair.split_once('='))
            .find(|(key, _)| *key == name)
            .map(|(_, value)| value.to_owned())
    };
    vendor.requests.push(format!("{method} {target}"));
    if method != "GET" {
        vendor.bodies.push(body.clone());
    }
    if path == "/v3/self" && method == "GET" {
        return (
            200,
            "",
            json!({"principal_type":"service_user","service_user_id":"su-1",
                   "service_user_name":"Conformance","org_id":vendor.self_org}),
        );
    }
    let Some(rest) = path.strip_prefix(&format!("/v3/organizations/{ORG}/sessions")) else {
        return problem(404, "Not Found", "No such organisation");
    };
    let parts = rest
        .split('/')
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>();
    let page = |items: Vec<Value>, after: Option<String>, first: Option<String>| {
        let start = after
            .and_then(|cursor| cursor.parse::<usize>().ok())
            .unwrap_or(0);
        let first = first.and_then(|n| n.parse::<usize>().ok()).unwrap_or(100);
        let end = (start + first).min(items.len());
        json!({
            "items": items[start.min(end)..end],
            "end_cursor": (end < items.len()).then(|| end.to_string()),
            "has_next_page": end < items.len(),
            "total": items.len(),
        })
    };
    match (method, &parts[..]) {
        ("POST", []) => {
            let Some(prompt) = body["prompt"].as_str() else {
                return problem(422, "Unprocessable Entity", "prompt is required");
            };
            let id = format!("devin-{}", vendor.sessions.len() + 1);
            // `status_detail` and `structured_output` are only populated on get and list.
            let session = json!({
                "session_id": id, "url": format!("https://app.devin.ai/sessions/{id}"),
                "org_id": ORG, "status": "new", "title": body["title"], "tags": [],
                "acus_consumed": 0, "created_at": 1_780_000_000, "updated_at": 1_780_000_000,
                "pull_requests": [], "origin": "api",
            });
            vendor.sessions.push(session.clone());
            vendor
                .messages
                .push((id, json!({"event_id":"event-1","source":"user","message":prompt,"created_at":1_780_000_000})));
            (200, "", session)
        }
        ("GET", []) => {
            // The organisation's list takes its filters under `qs[...]`; the flat form is
            // what the enterprise list uses and is refused here.
            if query("first").is_some() || query("after").is_some() {
                return problem(422, "Unprocessable Entity", "unexpected query parameter");
            }
            (
                200,
                "",
                page(
                    vendor.sessions.clone(),
                    query("qs%5Bafter%5D"),
                    query("qs%5Bfirst%5D"),
                ),
            )
        }
        (_, [id, tail @ ..]) => {
            let Some(index) = vendor.sessions.iter().position(|s| s["session_id"] == *id) else {
                return problem(404, "Not Found", "Session not found");
            };
            match (method, tail) {
                ("GET", []) if vendor.throttle > 0 => {
                    vendor.throttle -= 1;
                    (
                        429,
                        "Retry-After: 1\r\n",
                        json!({"title":"Too Many Requests","status":429,"detail":"Slow down"}),
                    )
                }
                ("GET", []) => (200, "", vendor.sessions[index].clone()),
                ("DELETE", []) => {
                    vendor.sessions[index]["status"] = json!("exit");
                    vendor.sessions[index]["status_detail"] = Value::Null;
                    (200, "", vendor.sessions[index].clone())
                }
                ("GET", ["messages"]) => {
                    let items = vendor
                        .messages
                        .iter()
                        .filter(|(session, _)| session == id)
                        .map(|(_, message)| message.clone())
                        .collect();
                    (200, "", page(items, query("after"), query("first")))
                }
                ("POST", ["messages"]) => {
                    let Some(message) = body["message"].as_str() else {
                        return problem(422, "Unprocessable Entity", "message is required");
                    };
                    let event = format!("event-{}", vendor.messages.len() + 1);
                    vendor.messages.push((
                        (*id).to_owned(),
                        json!({"event_id":event,"source":"user","message":message,"created_at":1_780_000_100}),
                    ));
                    // A suspended session is resumed by a message.
                    if vendor.sessions[index]["status"] == "suspended" && !vendor.resume_later {
                        vendor.sessions[index]["status"] = json!("resuming");
                    }
                    (200, "", vendor.sessions[index].clone())
                }
                _ => problem(404, "Not Found", "No such route"),
            }
        }
        _ => problem(404, "Not Found", "No such route"),
    }
}
async fn serve(mut socket: TcpStream, vendor: Shared) -> std::io::Result<()> {
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        head.push(socket.read_u8().await?);
    }
    let head = String::from_utf8_lossy(&head).into_owned();
    let header = |name: &str| {
        head.lines().find_map(|line| {
            let (key, value) = line.split_once(':')?;
            key.eq_ignore_ascii_case(name)
                .then(|| value.trim().to_owned())
        })
    };
    let mut body = vec![
        0;
        header("content-length")
            .and_then(|n| n.parse().ok())
            .unwrap_or(0)
    ];
    socket.read_exact(&mut body).await?;
    let mut line = head.lines().next().unwrap_or_default().split(' ');
    let (method, target) = (
        line.next().unwrap_or_default(),
        line.next().unwrap_or_default(),
    );
    let slow = vendor.lock().unwrap().slow_reads;
    let (status, headers, payload) =
        if header("authorization").as_deref() != Some(&format!("Bearer {KEY}")) {
            // The vendor's 401 is an RFC 9457 problem body; this one echoes the credential to
            // prove the client redacts it.
            problem(
                401,
                "Unauthorized",
                &format!(
                    "Invalid credential {}",
                    header("authorization").unwrap_or_default()
                ),
            )
        } else {
            let body = serde_json::from_slice(&body).unwrap_or(Value::Null);
            let answered = answer(&mut vendor.lock().unwrap(), method, target, body);
            if method == "GET" && !target.contains("/messages") {
                tokio::time::sleep(slow).await;
            }
            answered
        };
    let payload = payload.to_string();
    socket
        .write_all(
            format!(
                "HTTP/1.1 {status} Conformance\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n{headers}\r\n{payload}",
                payload.len()
            )
            .as_bytes(),
        )
        .await
}
async fn vendor() -> (String, Shared) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let state = Shared::default();
    let shared = state.clone();
    tokio::spawn(async move {
        while let Ok((socket, _)) = listener.accept().await {
            tokio::spawn(serve(socket, shared.clone()));
        }
    });
    (base, state)
}

fn host(
    data: &std::path::Path,
    secrets: Arc<vc_secrets::MemoryStore>,
    base: &str,
    interval: u64,
) -> Arc<Host> {
    let host = Host::new_with_secrets(
        HostConfig {
            launch_path: None,
            data_dir: data.into(),
            allowed_roots: None,
            remote: Default::default(),
            host_version: "test".into(),
        },
        secrets,
    )
    .unwrap();
    host.devin_endpoint(base, Duration::from_millis(interval))
        .unwrap();
    host
}
async fn account(host: &Host, key: &str, org: Option<&str>) -> String {
    let account = host
        .dispatch(
            "accounts.create",
            json!({"provider":"devin","alias":"Team Devin","authMethod":"api_key","secret":key,"orgId":org}),
        )
        .await
        .unwrap();
    assert_eq!(account["baseUrl"], "https://api.devin.ai");
    assert_eq!(account["orgId"], json!(org));
    assert!(!account.to_string().contains(key));
    account["id"].as_str().unwrap().to_owned()
}
/// Waits for a `devin.sessionChanged` whose session satisfies `wanted`.
async fn changed(
    events: &mut tokio::sync::broadcast::Receiver<EventEnvelope>,
    wanted: impl Fn(&Value) -> bool,
) -> Value {
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let event = events.recv().await.unwrap();
            assert!(!event.payload.to_string().contains(KEY));
            if event.event == "devin.sessionChanged" && wanted(&event.payload["session"]) {
                return event.payload["session"].clone();
            }
        }
    })
    .await
    .expect("the expected devin.sessionChanged")
}
fn reads(vendor: &Shared, id: &str) -> usize {
    let wanted = format!("GET /v3/organizations/{ORG}/sessions/{id}");
    vendor
        .lock()
        .unwrap()
        .requests
        .iter()
        .filter(|line| **line == wanted)
        .count()
}

#[tokio::test(flavor = "multi_thread")]
async fn account_check_uses_the_self_endpoint_and_reports_the_vendors_refusal() {
    let (base, vendor) = vendor().await;
    let data = tempfile::tempdir().unwrap();
    let host = host(data.path(), Arc::default(), &base, 60_000);
    // The base URL is fixed: nothing but the documented host is accepted for an account.
    let refused = host
        .dispatch(
            "accounts.create",
            json!({"provider":"devin","alias":"Elsewhere","authMethod":"api_key","secret":KEY,"baseUrl":base}),
        )
        .await
        .unwrap_err();
    assert_eq!(refused.code, ErrorCode::InvalidParams);
    // The key goes to the credential store only: no environment variable, no keyless account.
    for method in ["env_var", "none"] {
        let error = host
            .dispatch(
                "accounts.create",
                json!({"provider":"devin","alias":"Env","authMethod":method,"envVar":"DEVIN_API_KEY"}),
            )
            .await
            .unwrap_err();
        assert_eq!(error.code, ErrorCode::InvalidParams);
    }

    let wrong = "cog_rejected-key-never-visible";
    let rejected = account(&host, wrong, Some(ORG)).await;
    let status = host
        .dispatch("accounts.check", json!({"id":rejected}))
        .await
        .unwrap();
    assert_eq!(status["state"], "auth_failed");
    // The vendor's own explanation, with the credential it echoed redacted.
    assert_eq!(status["message"], "Invalid credential Bearer [redacted]");
    let error = host
        .dispatch("devin.listSessions", json!({"accountId":rejected}))
        .await
        .unwrap_err();
    assert_eq!(error.code, ErrorCode::PermissionDenied);
    assert_eq!(error.message, "Invalid credential Bearer [redacted]");
    let details = error.details.unwrap();
    assert_eq!(
        (&details["kind"], &details["status"]),
        (&json!("auth"), &json!(401))
    );
    host.dispatch("accounts.delete", json!({"id":rejected}))
        .await
        .unwrap();

    // No organisation id from the user: session calls say so, and the check fills it in
    // when the self endpoint reports one.
    let id = account(&host, KEY, None).await;
    let error = host
        .dispatch("devin.listSessions", json!({"accountId":id}))
        .await
        .unwrap_err();
    assert_eq!(error.code, ErrorCode::InvalidParams);
    assert!(error.message.contains("organisation ID"));
    let status = host
        .dispatch("accounts.check", json!({"id":id}))
        .await
        .unwrap();
    assert_eq!(status["state"], "ok");
    assert_eq!(status["message"], "Principal type: service_user");
    assert_eq!(status["modelCount"], Value::Null);
    let listed = host.dispatch("accounts.list", json!({})).await.unwrap();
    assert_eq!(listed["accounts"][0]["orgId"], Value::Null);
    vendor.lock().unwrap().self_org = Some(ORG.into());
    host.dispatch("accounts.check", json!({"id":id}))
        .await
        .unwrap();
    let listed = host.dispatch("accounts.list", json!({})).await.unwrap();
    assert_eq!(listed["accounts"][0]["orgId"], ORG);
    assert!(!listed.to_string().contains(KEY));
    // The user's value is never replaced by the vendor's.
    host.dispatch("accounts.update", json!({"id":id,"orgId":"org-mine"}))
        .await
        .unwrap();
    host.dispatch("accounts.check", json!({"id":id}))
        .await
        .unwrap();
    let listed = host.dispatch("accounts.list", json!({})).await.unwrap();
    assert_eq!(listed["accounts"][0]["orgId"], "org-mine");

    // A Devin account is not a chat agent, nor a route for one, even once it checks out;
    // other providers have no organisation id.
    let adapters = host.dispatch("agents.adapters", json!({})).await.unwrap();
    assert!(!adapters.to_string().contains(&id));
    let root = tempfile::tempdir().unwrap();
    let workspace = host
        .dispatch("workspace.open", json!({"path":root.path()}))
        .await
        .unwrap();
    for kind in ["chat", "plan", "review"] {
        let routes = host
            .dispatch(
                "routing.recommend",
                json!({"workspaceId":workspace["id"],"task":{"kind":kind,"needsFileAccess":false}}),
            )
            .await
            .unwrap();
        assert!(!routes.to_string().contains(&id), "{kind}: {routes}");
    }
    // The organisation id cannot be '.' or '..', which a URL would drop as a path segment.
    for bad in [".", ".."] {
        let error = host
            .dispatch("accounts.update", json!({"id":id,"orgId":bad}))
            .await
            .unwrap_err();
        assert_eq!(error.code, ErrorCode::InvalidParams, "{bad}");
    }
    let error = host
        .dispatch(
            "accounts.create",
            json!({"provider":"ollama","alias":"Local","authMethod":"none","orgId":"org-x"}),
        )
        .await
        .unwrap_err();
    assert_eq!(error.code, ErrorCode::InvalidParams);
    assert_eq!(
        vendor.lock().unwrap().requests,
        ["GET /v3/self", "GET /v3/self", "GET /v3/self"],
        "only the three successful checks reached past authentication"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn session_methods_send_the_researched_requests() {
    let (base, vendor) = vendor().await;
    let data = tempfile::tempdir().unwrap();
    let host = host(data.path(), Arc::default(), &base, 60_000);
    let id = account(&host, KEY, Some(ORG)).await;
    let issue = "https://github.com/acme/widgets/issues/42";
    let prompt = format!("Resolve this GitHub issue and open a pull request: {issue}");
    let create = |extra: Value| {
        let mut params = json!({"accountId":id,"prompt":prompt,"issueUrl":issue,"title":"Fix #42","maxAcuLimit":5});
        params
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        host.dispatch("devin.createSession", params)
    };

    // Spending the account's allowance needs a confirmation that names the account.
    let unconfirmed = create(json!({})).await.unwrap_err();
    assert_eq!(unconfirmed.code, ErrorCode::PermissionDenied);
    assert!(unconfirmed.message.contains("\"Team Devin\""));
    assert_eq!(
        unconfirmed.details.unwrap()["devinSpend"]["alias"],
        "Team Devin"
    );
    for (extra, text) in [
        (
            json!({"issueUrl":"https://github.com/acme/widgets/pull/42"}),
            "GitHub issue URL",
        ),
        (
            json!({"issueUrl":"https://github.com.evil.example/acme/widgets/issues/42"}),
            "GitHub issue URL",
        ),
        (
            json!({"issueUrl":"http://github.com/acme/widgets/issues/42"}),
            "GitHub issue URL",
        ),
        (
            json!({"issueUrl":"https://github.com/acme/../issues/42"}),
            "GitHub issue URL",
        ),
        (
            json!({"issueUrl":"https://github.com/acme/widgets/issues/7"}),
            "must contain the issue URL",
        ),
        (json!({"prompt":"  "}), "prompt"),
        (json!({"maxAcuLimit":0}), "ACU limit"),
    ] {
        let mut confirmed = extra.clone();
        confirmed["confirm"] = json!(true);
        let error = create(confirmed).await.unwrap_err();
        assert_eq!(error.code, ErrorCode::InvalidParams, "{extra}");
        assert!(error.message.contains(text), "{}", error.message);
    }
    assert!(
        vendor.lock().unwrap().requests.is_empty(),
        "nothing is sent before confirmation"
    );

    let mut events = host.subscribe();
    let created = create(json!({"confirm":true})).await.unwrap();
    assert_eq!(
        vendor.lock().unwrap().bodies,
        [json!({"prompt":prompt,"title":"Fix #42","max_acu_limit":5.0})],
        "only fields read in the vendor's SDK are sent"
    );
    assert_eq!(created["sessionId"], "devin-1");
    assert_eq!(created["prompt"], json!(prompt));
    assert_eq!(
        (&created["status"], &created["lifecycle"]),
        (&json!("new"), &json!("created"))
    );
    assert_eq!(created["environment"], "Devin cloud");
    assert_eq!(created["url"], "https://app.devin.ai/sessions/devin-1");
    assert_eq!(created["createdAt"], "2026-05-28T20:26:40+00:00");
    assert_eq!(
        (&created["acusConsumed"], &created["acusProvenance"]),
        (&json!(0.0), &json!("reported"))
    );
    assert!(created["id"].is_string());
    assert_eq!(changed(&mut events, |_| true).await["sessionId"], "devin-1");

    // A second session exists on the vendor's side only: it is listed, not tracked.
    vendor.lock().unwrap().sessions.push(json!({
        "session_id":"devin-2","url":"https://app.devin.ai/sessions/devin-2","org_id":ORG,
        "status":"hibernating","status_detail":"napping","title":null,"tags":[],
        "created_at":1_780_000_000_000_u64,"updated_at":1_780_000_000_000_u64,"pull_requests":[],
    }));
    let page = host
        .dispatch("devin.listSessions", json!({"accountId":id,"first":1}))
        .await
        .unwrap();
    assert_eq!(page["items"].as_array().unwrap().len(), 1);
    assert_eq!(
        (&page["hasNextPage"], &page["endCursor"], &page["total"]),
        (&json!(true), &json!("1"), &json!(2))
    );
    assert_eq!(page["items"][0]["id"], created["id"]);
    let page = host
        .dispatch(
            "devin.listSessions",
            json!({"accountId":id,"first":1,"after":"1"}),
        )
        .await
        .unwrap();
    let other = &page["items"][0];
    assert_eq!(page["hasNextPage"], false);
    // An unknown status is passed through marked, never mapped; so is an unknown detail.
    assert_eq!(other["status"], "unknown (hibernating)");
    assert_eq!(other["statusDetail"], "unknown (napping)");
    assert_eq!(other["lifecycle"], Value::Null);
    assert_eq!(other["id"], Value::Null);
    // No ACU figure reported: none shown, and no provenance for a missing number.
    assert_eq!(
        (&other["acusConsumed"], &other["acusProvenance"]),
        (&Value::Null, &Value::Null)
    );
    // Milliseconds and seconds are told apart by magnitude.
    assert_eq!(other["createdAt"], "2026-05-28T20:26:40+00:00");

    {
        let mut vendor = vendor.lock().unwrap();
        vendor.sessions[0]["status"] = json!("running");
        vendor.sessions[0]["status_detail"] = json!("waiting_for_user");
        vendor.sessions[0]["acus_consumed"] = json!(1.25);
        vendor.sessions[0]["structured_output"] = json!({"answer": 42});
        vendor.messages.push(("devin-1".into(), json!({"event_id":"event-2","source":"devin","message":"Which branch?","created_at":1_780_000_050})));
    }
    let session = json!({"accountId":id,"sessionId":"devin-1"});
    let seen = host
        .dispatch("devin.getSession", session.clone())
        .await
        .unwrap();
    // Waiting for the user is not an approval request: the vendor's text is what is shown.
    assert_eq!(
        (&seen["status"], &seen["statusDetail"], &seen["lifecycle"]),
        (&json!("running"), &json!("waiting_for_user"), &Value::Null)
    );
    assert_eq!(seen["structuredOutput"], json!({"answer": 42}));
    assert_eq!(
        (&seen["acusConsumed"], &seen["acusProvenance"]),
        (&json!(1.25), &json!("reported"))
    );
    assert_eq!(seen["prompt"], json!(prompt));
    assert_eq!(
        changed(&mut events, |s| s["status"] == "running").await["acusConsumed"],
        1.25
    );

    let messages = host
        .dispatch(
            "devin.messages",
            json!({"accountId":id,"sessionId":"devin-1","first":1}),
        )
        .await
        .unwrap();
    assert_eq!(
        messages["items"],
        json!([{"eventId":"event-1","source":"user","message":prompt,"createdAt":"2026-05-28T20:26:40+00:00"}])
    );
    assert_eq!(messages["endCursor"], "1");
    let messages = host
        .dispatch(
            "devin.messages",
            json!({"accountId":id,"sessionId":"devin-1","after":"1"}),
        )
        .await
        .unwrap();
    assert_eq!(messages["items"][0]["source"], "devin");
    assert_eq!(messages["hasNextPage"], false);

    host.dispatch(
        "devin.sendMessage",
        json!({"accountId":id,"sessionId":"devin-1","message":"Use main."}),
    )
    .await
    .unwrap();
    assert_eq!(
        vendor.lock().unwrap().bodies[1],
        json!({"message":"Use main."})
    );

    let error = host
        .dispatch("devin.terminate", session.clone())
        .await
        .unwrap_err();
    assert_eq!(error.code, ErrorCode::InvalidParams);
    let ended = host
        .dispatch(
            "devin.terminate",
            json!({"accountId":id,"sessionId":"devin-1","confirm":true}),
        )
        .await
        .unwrap();
    assert_eq!(
        (&ended["status"], &ended["lifecycle"]),
        (&json!("exit"), &Value::Null)
    );
    let missing = host
        .dispatch(
            "devin.getSession",
            json!({"accountId":id,"sessionId":"devin-9"}),
        )
        .await
        .unwrap_err();
    assert_eq!(
        (missing.code, missing.message.as_str()),
        (ErrorCode::NotFound, "Session not found")
    );

    // Pinning tracks a session this app did not create; unpinning stops tracking it.
    let other = json!({"accountId":id,"sessionId":"devin-2"});
    let pinned = host.dispatch("devin.track", other.clone()).await.unwrap();
    assert!(pinned["id"].is_string());
    assert_eq!(pinned["prompt"], Value::Null);
    let tracked = host.dispatch("devin.tracked", json!({})).await.unwrap();
    assert_eq!(tracked["sessions"].as_array().unwrap().len(), 2);
    host.dispatch("devin.untrack", other).await.unwrap();
    assert_eq!(
        changed(&mut events, |s| s["sessionId"] == "devin-2"
            && s["id"].is_null())
        .await["status"],
        "unknown (hibernating)"
    );
    let tracked = host.dispatch("devin.tracked", json!({})).await.unwrap();
    assert_eq!(tracked["sessions"].as_array().unwrap().len(), 1);
    assert!(!tracked.to_string().contains(KEY));

    // A session id that a URL would drop as a path segment never reaches the vendor.
    for (method, params) in [
        (
            "devin.terminate",
            json!({"accountId":id,"sessionId":"..","confirm":true}),
        ),
        (
            "devin.sendMessage",
            json!({"accountId":id,"sessionId":".","message":"Hi"}),
        ),
        ("devin.getSession", json!({"accountId":id,"sessionId":""})),
        ("devin.track", json!({"accountId":id,"sessionId":".."})),
        ("devin.messages", json!({"accountId":id,"sessionId":"."})),
    ] {
        let error = host.dispatch(method, params).await.unwrap_err();
        assert_eq!(error.code, ErrorCode::InvalidParams, "{method}");
    }

    let root = format!("/v3/organizations/{ORG}/sessions");
    assert_eq!(
        vendor.lock().unwrap().requests,
        [
            format!("POST {root}"),
            format!("GET {root}?qs%5Bfirst%5D=1"),
            format!("GET {root}?qs%5Bafter%5D=1&qs%5Bfirst%5D=1"),
            format!("GET {root}/devin-1"),
            format!("GET {root}/devin-1/messages?first=1"),
            format!("GET {root}/devin-1/messages?after=1&first=50"),
            format!("POST {root}/devin-1/messages"),
            format!("DELETE {root}/devin-1"),
            format!("GET {root}/devin-9"),
            format!("GET {root}/devin-2"),
        ]
    );
    let info = host.dispatch("devin.info", json!({})).await.unwrap();
    assert_eq!(info["kind"], "cloud-api");
    assert_eq!(info["manifest"]["streamingResponses"], "unsupported");
    assert_eq!(info["manifest"]["cancellation"], "supported");

    // The organisation id does not change under followed sessions; without them it can be
    // changed or cleared.
    for org in ["org-other", ""] {
        let error = host
            .dispatch("accounts.update", json!({"id":id,"orgId":org}))
            .await
            .unwrap_err();
        assert_eq!(error.code, ErrorCode::Conflict, "{org:?}");
    }
    host.dispatch("accounts.update", json!({"id":id,"orgId":ORG}))
        .await
        .unwrap();
    host.dispatch(
        "devin.untrack",
        json!({"accountId":id,"sessionId":"devin-1"}),
    )
    .await
    .unwrap();
    let cleared = host
        .dispatch("accounts.update", json!({"id":id,"orgId":""}))
        .await
        .unwrap();
    assert_eq!(cleared["orgId"], Value::Null);
}

#[tokio::test(flavor = "multi_thread")]
async fn polling_reports_changes_backs_off_and_stops_at_a_settled_session() {
    let (base, vendor) = vendor().await;
    let data = tempfile::tempdir().unwrap();
    let host = host(data.path(), Arc::default(), &base, 40);
    let mut events = host.subscribe();
    // Without a Devin account nothing is tracked and nothing is asked.
    host.dispatch("devin.tracked", json!({})).await.unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(vendor.lock().unwrap().requests.is_empty());

    let id = account(&host, KEY, Some(ORG)).await;
    host.dispatch(
        "devin.createSession",
        json!({"accountId":id,"prompt":"Do the task","confirm":true}),
    )
    .await
    .unwrap();
    let set = |status: &str, detail: Value| {
        let mut vendor = vendor.lock().unwrap();
        vendor.sessions[0]["status"] = json!(status);
        vendor.sessions[0]["status_detail"] = detail;
    };
    set("running", json!("working"));
    let running = changed(&mut events, |s| s["status"] == "running").await;
    assert_eq!(
        (&running["statusDetail"], &running["lifecycle"]),
        (&json!("working"), &json!("running"))
    );
    assert!(running["polledAt"].is_string());

    // The session gains a pull request and the vendor reports ACUs.
    {
        let mut vendor = vendor.lock().unwrap();
        vendor.sessions[0]["pull_requests"] =
            json!([{"pr_url":"https://github.com/acme/widgets/pull/43","pr_state":"open"}]);
        vendor.sessions[0]["acus_consumed"] = json!(2.5);
    }
    let with_pr = changed(&mut events, |s| {
        !s["pullRequests"].as_array().unwrap().is_empty()
    })
    .await;
    assert_eq!(
        with_pr["pullRequests"],
        json!([{"url":"https://github.com/acme/widgets/pull/43","state":"open"}])
    );
    assert_eq!(
        (&with_pr["acusConsumed"], &with_pr["acusProvenance"]),
        (&json!(2.5), &json!("reported"))
    );

    // A rate limit: the reason is shown, the vendor's Retry-After is honoured, and the next
    // successful poll clears the error.
    vendor.lock().unwrap().throttle = 1;
    let limited = changed(&mut events, |s| s["pollError"].is_string()).await;
    assert_eq!(limited["pollError"], "Slow down");
    assert_eq!(
        limited["status"], "running",
        "a failed poll changes nothing the vendor said"
    );
    let before = reads(&vendor, "devin-1");
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert_eq!(
        reads(&vendor, "devin-1"),
        before,
        "no request during Retry-After: 1"
    );
    set("running", json!("finished"));
    let finished = changed(&mut events, |s| s["statusDetail"] == "finished").await;
    assert_eq!(
        (&finished["lifecycle"], &finished["pollError"]),
        (&json!("completed"), &Value::Null)
    );
    // A finished session waits for the user: it is not asked again.
    tokio::time::sleep(Duration::from_millis(150)).await;
    let settled = reads(&vendor, "devin-1");
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(reads(&vendor, "devin-1"), settled, "finished");

    // Devin suspends it; a refresh shows that. A message is answered still `suspended`, as the
    // vendor resumes it later by itself: polling picks up again and sees it resume.
    set("suspended", json!("inactivity"));
    let session = json!({"accountId":id,"sessionId":"devin-1"});
    host.dispatch("devin.getSession", session.clone())
        .await
        .unwrap();
    vendor.lock().unwrap().resume_later = true;
    let mut message = session.clone();
    message["message"] = json!("Carry on.");
    let reply = host.dispatch("devin.sendMessage", message).await.unwrap();
    assert_eq!(reply["status"], "suspended");
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(
        reads(&vendor, "devin-1") > settled + 1,
        "a messaged session is polled while it still says suspended"
    );
    set("running", json!("working"));
    changed(&mut events, |s| {
        s["status"] == "running" && s["statusDetail"] == "working"
    })
    .await;

    // A poll whose answer arrives after a newer one does not overwrite it.
    vendor.lock().unwrap().slow_reads = Duration::from_millis(500);
    let before = reads(&vendor, "devin-1");
    tokio::time::timeout(Duration::from_secs(5), async {
        while reads(&vendor, "devin-1") == before {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("a poll in flight");
    let mut terminate = session.clone();
    terminate["confirm"] = json!(true);
    let ended = host.dispatch("devin.terminate", terminate).await.unwrap();
    assert_eq!(ended["status"], "exit");
    changed(&mut events, |s| s["status"] == "exit").await;
    tokio::time::sleep(Duration::from_millis(700)).await;
    vendor.lock().unwrap().slow_reads = Duration::ZERO;
    while let Ok(event) = events.try_recv() {
        assert_ne!(
            event.payload["session"]["status"], "running",
            "the late poll answer was kept"
        );
    }
    let tracked = host.dispatch("devin.tracked", json!({})).await.unwrap();
    assert_eq!(tracked["sessions"][0]["status"], "exit");

    // An ended session is not asked again.
    tokio::time::sleep(Duration::from_millis(150)).await;
    let settled = reads(&vendor, "devin-1");
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(reads(&vendor, "devin-1"), settled);

    // An error that is not a rate limit backs off that session and leaves others polled.
    host.dispatch(
        "devin.createSession",
        json!({"accountId":id,"prompt":"Another task","confirm":true}),
    )
    .await
    .unwrap();
    host.dispatch(
        "devin.createSession",
        json!({"accountId":id,"prompt":"A third task","confirm":true}),
    )
    .await
    .unwrap();
    vendor.lock().unwrap().sessions[1]["session_id"] = json!("devin-gone");
    let gone = changed(&mut events, |s| {
        s["sessionId"] == "devin-2" && s["pollError"].is_string()
    })
    .await;
    assert_eq!(gone["pollError"], "Session not found");
    vendor.lock().unwrap().sessions[2]["status"] = json!("claimed");
    assert_eq!(
        changed(&mut events, |s| s["sessionId"] == "devin-3"
            && s["status"] == "claimed")
        .await["lifecycle"],
        "connecting"
    );
    tokio::time::sleep(Duration::from_millis(700)).await;
    let (failing, healthy) = (reads(&vendor, "devin-2"), reads(&vendor, "devin-3"));
    assert!(
        healthy >= failing * 2,
        "{healthy} reads of the healthy session, {failing} of the one backing off"
    );

    // Removing the account removes its tracked sessions: polling ends.
    host.dispatch("accounts.delete", json!({"id":id}))
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(150)).await;
    let after = vendor.lock().unwrap().requests.len();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(vendor.lock().unwrap().requests.len(), after);
    assert_eq!(
        host.dispatch("devin.tracked", json!({})).await.unwrap(),
        json!({"sessions":[]})
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn tracked_sessions_are_polled_again_after_a_restart() {
    let (base, vendor) = vendor().await;
    let data = tempfile::tempdir().unwrap();
    // The OS credential store outlives the process; the in-memory stand-in is shared instead.
    let secrets = Arc::<vc_secrets::MemoryStore>::default();
    let first = host(data.path(), secrets.clone(), &base, 60_000);
    let id = account(&first, KEY, Some(ORG)).await;
    let created = first
        .dispatch(
            "devin.createSession",
            json!({"accountId":id,"prompt":"Survive a restart","confirm":true}),
        )
        .await
        .unwrap();
    drop(first);
    {
        let mut vendor = vendor.lock().unwrap();
        vendor.sessions[0]["status"] = json!("running");
        vendor.sessions[0]["status_detail"] = json!("working");
    }

    let second = host(data.path(), secrets, &base, 40);
    let mut events = second.subscribe();
    let tracked = second.dispatch("devin.tracked", json!({})).await.unwrap();
    let session = &tracked["sessions"][0];
    assert_eq!(session["id"], created["id"]);
    assert_eq!(session["prompt"], "Survive a restart");
    assert_eq!(session["url"], created["url"]);
    let running = changed(&mut events, |s| s["status"] == "running").await;
    assert_eq!(
        (&running["id"], &running["lifecycle"]),
        (&created["id"], &json!("running"))
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_rate_limit_pauses_only_the_account_it_was_sent_to() {
    let (base, vendor) = vendor().await;
    let data = tempfile::tempdir().unwrap();
    let host = host(data.path(), Arc::default(), &base, 40);
    let mut events = host.subscribe();
    for alias in ["First", "Second"] {
        let id = host
            .dispatch(
                "accounts.create",
                json!({"provider":"devin","alias":alias,"authMethod":"api_key","secret":KEY,"orgId":ORG}),
            )
            .await
            .unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned();
        host.dispatch(
            "devin.createSession",
            json!({"accountId":id,"prompt":alias,"confirm":true}),
        )
        .await
        .unwrap();
    }
    vendor.lock().unwrap().throttle = 1;
    let limited = changed(&mut events, |s| s["pollError"] == "Slow down").await;
    let limited = limited["sessionId"].as_str().unwrap().to_owned();
    let other = if limited == "devin-1" {
        "devin-2"
    } else {
        "devin-1"
    };
    let before = (reads(&vendor, &limited), reads(&vendor, other));
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert_eq!(reads(&vendor, &limited), before.0, "Retry-After: 1");
    assert!(
        reads(&vendor, other) >= before.1 + 3,
        "the other account's session is still polled"
    );
}
