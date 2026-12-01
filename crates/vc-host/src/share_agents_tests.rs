//! Codeshare and agents: proposals, funded `metered_direct` sends, and the hard rule that
//! no guest request reaches a subscription-backed agent.

use super::*;
use crate::guest_policy::POLICY;
use crate::share_tests::{fixture, guest, wait_event};
use serde_json::json;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// A loopback OpenAI-compatible provider. `priced-model` costs $500 per million input
/// and output tokens, and every reply reports 1000 + 1000 tokens: $1.00 per send.
pub(crate) async fn provider() -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                return;
            };
            tokio::spawn(async move {
                let mut request = Vec::new();
                let mut buffer = [0u8; 8192];
                loop {
                    let Ok(read) = socket.read(&mut buffer).await else {
                        return;
                    };
                    if read == 0 {
                        return;
                    }
                    request.extend_from_slice(&buffer[..read]);
                    let text = String::from_utf8_lossy(&request);
                    if let Some((head, body)) = text.split_once("\r\n\r\n") {
                        let length = head
                            .lines()
                            .find_map(|line| {
                                line.to_ascii_lowercase()
                                    .strip_prefix("content-length:")
                                    .map(|value| value.trim().parse::<usize>().unwrap_or(0))
                            })
                            .unwrap_or(0);
                        if body.len() >= length {
                            break;
                        }
                    }
                }
                let text = String::from_utf8_lossy(&request).into_owned();
                // A prompt that asks for it gets no answer, so a turn can be cancelled.
                if text.contains("contract-hang") {
                    tokio::time::sleep(Duration::from_secs(30)).await;
                }
                let (status, kind, body) = if text.starts_with("GET /v1/models") {
                    (
                        "200 OK",
                        "application/json",
                        json!({ "object": "list", "data": [
                            { "id": "priced-model", "object": "model",
                              "pricing": { "prompt": "0.0005", "completion": "0.0005" } },
                            { "id": "unpriced-model", "object": "model" },
                        ]})
                        .to_string(),
                    )
                } else if text.starts_with("POST /v1/chat/completions") {
                    (
                        "200 OK",
                        "text/event-stream",
                        concat!(
                            "data: {\"choices\":[{\"delta\":{\"content\":\"Fixture reply.\"},\"finish_reason\":\"stop\"}]}\n\n",
                            "data: {\"choices\":[],\"usage\":{\"prompt_tokens\":1000,\"completion_tokens\":1000}}\n\n",
                            "data: [DONE]\n\n"
                        )
                        .to_owned(),
                    )
                } else {
                    ("404 Not Found", "text/plain", "unexpected".to_owned())
                };
                let response = format!(
                    "HTTP/1.1 {status}\r\ncontent-type: {kind}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = socket.write_all(response.as_bytes()).await;
                let _ = socket.shutdown().await;
            });
        }
    });
    format!("http://{address}/v1")
}

async fn call(host: &Host, who: &Principal, method: &str, params: Value) -> Result<Value> {
    tokio::time::timeout(
        Duration::from_secs(30),
        host.dispatch_as(who, method, params),
    )
    .await
    .unwrap_or_else(|_| panic!("{method} timed out"))
}

struct Api {
    account: String,
    priced: String,
    unpriced: String,
}

/// A metered API account on the fixture with a priced and an unpriced session, both shared.
async fn api(f: &crate::share_tests::Fixture) -> Api {
    let base = provider().await;
    let account = f
        .host
        .dispatch(
            "accounts.create",
            json!({ "provider": "openai-compatible", "alias": "Team API", "authMethod": "api_key",
                    "secret": "sk-test-fixture", "baseUrl": base, "metered": true, "allowPlainHttp": true }),
        )
        .await
        .unwrap();
    let account = account["id"].as_str().unwrap().to_owned();
    f.host
        .dispatch("accounts.check", json!({ "id": account }))
        .await
        .unwrap();
    let models = f
        .host
        .dispatch("accounts.models", json!({ "id": account }))
        .await
        .unwrap();
    assert!(models.to_string().contains("priced-model"), "{models}");
    let session = |model: &str| {
        f.host.dispatch(
            "agents.createSession",
            json!({ "workspaceId": f.workspace_id, "adapterId": format!("api:{account}"),
                    "model": model, "confirmMetered": true }),
        )
    };
    let priced = session("priced-model").await.unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let unpriced = session("unpriced-model").await.unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    f.host.mark_shared(Some(&priced), None, true).unwrap();
    f.host.mark_shared(Some(&unpriced), None, true).unwrap();
    Api {
        account,
        priced,
        unpriced,
    }
}

async fn idle(host: &Host, session: &str) -> Value {
    tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            let value = host
                .dispatch("agents.getSession", json!({ "sessionId": session }))
                .await
                .unwrap();
            if value["session"]["status"] != "running" {
                return value;
            }
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    })
    .await
    .expect("turn finished")
}

fn user_messages(session: &Value) -> Vec<Value> {
    session["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|entry| entry["event"]["type"] == "userMessage")
        .map(|entry| entry["event"].clone())
        .collect()
}

fn guest_id(principal: &Principal) -> String {
    match principal {
        Principal::Guest(identity) => identity.guest_id.clone(),
        Principal::Owner => unreachable!(),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn proposals_have_limits_scope_audit_and_only_the_owner_resolves_them() {
    let f = fixture().await;
    let api = api(&f).await;
    std::fs::write(f.shared.join(".env"), "TOKEN=x\n").unwrap();
    let grace = guest(&f.host, SharePermissions::ALL);
    let reader = guest(&f.host, SharePermissions::default());
    let host = f.host.clone();
    let propose = move |who: Principal, session: String, text: String, context: Value| {
        let host = host.clone();
        async move {
            call(
                &host,
                &who,
                "agents.proposePrompt",
                json!({ "sessionId": session, "text": text, "context": context }),
            )
            .await
        }
    };
    // Needs `propose`, a shared session, and context inside the visible folder.
    let error = propose(reader.clone(), api.priced.clone(), "hi".into(), json!([]))
        .await
        .unwrap_err();
    assert_eq!(error.details.unwrap()["permission"], "propose");
    let private = f
        .host
        .dispatch(
            "agents.createSession",
            json!({ "workspaceId": f.workspace_id, "adapterId": "claude-code" }),
        )
        .await
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let error = propose(grace.clone(), private.clone(), "hi".into(), json!([]))
        .await
        .unwrap_err();
    assert_eq!(error.code, ErrorCode::PermissionDenied);
    // `..` and symlinks are resolved before the check: lexically "inside" is not enough.
    let climbing = f
        .shared
        .join("..")
        .join(f.other.file_name().unwrap())
        .join("b.txt");
    assert!(climbing.is_file());
    let mut escapes = vec![json!([{ "kind": "file", "path": climbing }])];
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(f.other.join("b.txt"), f.shared.join("link.txt")).unwrap();
        escapes.push(json!([{ "kind": "file", "path": f.shared.join("link.txt") }]));
    }
    for context in [
        json!([{ "kind": "file", "path": f.shared.join(".env") }]),
        json!([{ "kind": "file", "path": f.other.join("b.txt") }]),
    ]
    .into_iter()
    .chain(escapes)
    {
        let error = propose(grace.clone(), api.priced.clone(), "look".into(), context)
            .await
            .unwrap_err();
        assert_eq!(error.code, ErrorCode::NotFound);
    }
    let error = propose(
        grace.clone(),
        api.priced.clone(),
        "x".repeat(16 * 1024 + 1),
        json!([]),
    )
    .await
    .unwrap_err();
    assert_eq!(error.code, ErrorCode::TooLarge);
    let mut events = f.host.subscribe();
    let mut ids = Vec::new();
    for index in 0..20 {
        let proposal = propose(
            grace.clone(),
            api.priced.clone(),
            format!("proposal {index}"),
            json!([{ "kind": "file", "path": f.shared.join("a.txt") }]),
        )
        .await
        .unwrap();
        assert_eq!(proposal["status"], "pending");
        ids.push(proposal["id"].as_str().unwrap().to_owned());
    }
    let error = propose(
        grace.clone(),
        api.priced.clone(),
        "one too many".into(),
        json!([]),
    )
    .await
    .unwrap_err();
    assert_eq!(error.code, ErrorCode::Conflict);
    let event = wait_event(
        &mut events,
        "share.proposal",
        Duration::from_secs(5),
        |payload| payload["id"] == json!(ids[0]),
    )
    .await;
    assert_eq!(event["guestName"], "Grace");
    // Proposals are in the audit log; the host sees all, a guest only its own.
    let audit = f
        .host
        .share_state()
        .unwrap()
        .as_ref()
        .unwrap()
        .audit
        .clone();
    assert!(
        audit
            .iter()
            .filter(|entry| entry.method == "agents.proposePrompt" && entry.outcome == "ok")
            .count()
            >= 20
    );
    let mine = call(&f.host, &reader, "agents.listProposals", json!({}))
        .await
        .unwrap();
    assert_eq!(mine["proposals"], json!([]));
    // Only the owner resolves.
    for who in [&grace, &reader] {
        let error = call(
            &f.host,
            who,
            "agents.resolveProposal",
            json!({ "id": ids[0], "action": "send" }),
        )
        .await
        .unwrap_err();
        assert_eq!(error.code, ErrorCode::PermissionDenied);
    }
    // A dismissed proposal never sends, and cannot be sent later.
    f.host
        .dispatch(
            "agents.resolveProposal",
            json!({ "id": ids[0], "action": "dismiss" }),
        )
        .await
        .unwrap();
    let error = f
        .host
        .dispatch(
            "agents.resolveProposal",
            json!({ "id": ids[0], "action": "send" }),
        )
        .await
        .unwrap_err();
    assert_eq!(error.code, ErrorCode::Conflict);
    let session = idle(&f.host, &api.priced).await;
    assert!(user_messages(&session).is_empty());
    // Sent: the owner's send, attributed "<guest> via <host>", optionally edited.
    f.host
        .dispatch(
            "agents.resolveProposal",
            json!({ "id": ids[1], "action": "send", "text": "proposal 1, edited by Ada" }),
        )
        .await
        .unwrap();
    let session = idle(&f.host, &api.priced).await;
    let messages = user_messages(&session);
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0]["text"], "proposal 1, edited by Ada");
    assert_eq!(messages[0]["proposedBy"]["guestName"], "Grace");
    assert_eq!(messages[0]["proposedBy"]["hostName"], "Ada's laptop");
    assert_eq!(messages[0]["proposedBy"]["direct"], false);
    assert!(session.to_string().contains("Fixture reply."));
    let listed = call(
        &f.host,
        &grace,
        "agents.listProposals",
        json!({ "sessionId": api.priced }),
    )
    .await
    .unwrap();
    let statuses = listed["proposals"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["status"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(statuses.iter().filter(|s| **s == "pending").count(), 18);
    assert!(statuses.contains(&"sent") && statuses.contains(&"dismissed"));
    // Proposing again is possible once fewer than 20 wait.
    propose(grace.clone(), api.priced.clone(), "after".into(), json!([]))
        .await
        .unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn funded_sends_respect_the_budget_price_and_revocation() {
    let f = fixture().await;
    let api = api(&f).await;
    let share_id = f
        .host
        .share_state()
        .unwrap()
        .as_ref()
        .unwrap()
        .scope
        .share_id
        .clone();
    crate::share::proposals::spawn_usage_listener(Arc::downgrade(&f.host), share_id.clone());
    let grace = guest(&f.host, SharePermissions::ALL);
    let send = |session: &str, text: &str| {
        call(
            &f.host,
            &grace,
            "agents.send",
            json!({ "sessionId": session, "text": text }),
        )
    };
    // Not funded yet.
    let error = send(&api.priced, "hello").await.unwrap_err();
    assert_eq!(error.code, ErrorCode::PermissionDenied);
    assert!(error.message.contains("not funded"), "{}", error.message);
    f.host
        .dispatch(
            "share.update",
            json!({ "fundedAccounts": [{ "accountId": api.account, "budgetUsd": 2.5 }] }),
        )
        .await
        .unwrap();
    // No price, no budget.
    let error = send(&api.unpriced, "hello").await.unwrap_err();
    assert_eq!(error.code, ErrorCode::Unsupported);
    assert_eq!(
        error.message,
        "cost cannot be measured for this account, so a budget cannot be enforced"
    );
    // The guest cannot override the host's spending limit.
    let error = call(
        &f.host,
        &grace,
        "agents.send",
        json!({ "sessionId": api.priced, "text": "x", "overrideSpendingLimit": true }),
    )
    .await
    .unwrap_err();
    assert_eq!(error.code, ErrorCode::PermissionDenied);
    // $1.00 per send against $2.50: three sends start, the fourth is refused with numbers.
    for index in 0..3 {
        send(&api.priced, &format!("direct {index}")).await.unwrap();
        idle(&f.host, &api.priced).await;
        if index == 0 {
            // The guest's prompt is in that conversation's decisions, attributed to the guest.
            let listed = f
                .host
                .dispatch(
                    "audit.query",
                    json!({"sessionId": api.priced, "actions": ["agents.send"]}),
                )
                .await
                .unwrap();
            let entry = &listed["entries"][0];
            let crate::share::Principal::Guest(identity) = &grace else {
                unreachable!()
            };
            assert_eq!(entry["actor"], format!("guest:{}", identity.guest_id));
            assert_eq!(entry["workspaceId"], f.workspace_id.as_str());
        }
        let expected = f64::from(index + 1);
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let spent = f.host.share_state().unwrap().as_ref().unwrap().funded[0].spent_usd;
                if (spent - expected).abs() < 1e-9 {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("spend recorded");
    }
    let error = send(&api.priced, "over budget").await.unwrap_err();
    assert_eq!(error.code, ErrorCode::Conflict);
    let details = error.details.unwrap();
    assert_eq!(details["budgetUsd"], 2.5);
    assert_eq!(details["spentUsd"], 3.0);
    assert!(
        error.message.contains("$3.00 of $2.50"),
        "{}",
        error.message
    );
    // Usage rows name the share and the guest; messages say who wrote them.
    let (rows, cost) = lock(&f.host.store)
        .unwrap()
        .share_usage(&share_id, &guest_id(&grace))
        .unwrap();
    assert_eq!(rows, 3);
    assert!((cost - 3.0).abs() < 1e-9);
    let session = idle(&f.host, &api.priced).await;
    for message in user_messages(&session) {
        assert_eq!(message["proposedBy"]["direct"], true);
        assert_eq!(message["proposedBy"]["guestName"], "Grace");
    }
    // The guest sees how its prompts reach the session and what is left.
    let info = call(
        &f.host,
        &grace,
        "agents.getSession",
        json!({ "sessionId": api.priced }),
    )
    .await
    .unwrap();
    assert_eq!(info["sharing"]["adapterKind"], "http-api");
    assert_eq!(info["sharing"]["funded"]["spentUsd"], 3.0);
    // Revocation mid-session: raise the budget, then take away `metered_direct`.
    f.host
        .dispatch(
            "share.update",
            json!({ "fundedAccounts": [{ "accountId": api.account, "budgetUsd": 10.0 }] }),
        )
        .await
        .unwrap();
    send(&api.priced, "after raise").await.unwrap();
    idle(&f.host, &api.priced).await;
    f.host
        .dispatch(
            "share.setPermissions",
            json!({ "guestId": guest_id(&grace),
                    "permissions": { "edit": true, "propose": true, "terminal": false, "git": false, "meteredDirect": false } }),
        )
        .await
        .unwrap();
    let error = send(&api.priced, "revoked").await.unwrap_err();
    assert_eq!(error.details.unwrap()["permission"], "metered_direct");
    let session = idle(&f.host, &api.priced).await;
    assert!(!session.to_string().contains("\"revoked\""));
}

/// What a guest reads about a shared session: not the owner's machine name and not the
/// absolute path of a linked worktree; the branch, which `git.info` shares anyway.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_guest_sees_no_host_name_or_worktree_path_on_a_shared_session() {
    let f = fixture().await;
    // A linked worktree inside the shared folder, of a repository outside it.
    let repo = tempfile::tempdir().unwrap();
    let tree = f.shared.join("tree");
    let git = |args: &[&str]| {
        let done = std::process::Command::new("git")
            .arg("-C")
            .arg(repo.path())
            .args([
                "-c",
                "user.name=Fixture",
                "-c",
                "user.email=fixture@example.test",
            ])
            .args(args)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_SYSTEM", "/dev/null")
            .output()
            .unwrap();
        assert!(
            done.status.success(),
            "{}",
            String::from_utf8_lossy(&done.stderr)
        );
    };
    git(&["init", "-b", "main"]);
    git(&["commit", "--allow-empty", "-m", "Initial"]);
    git(&["worktree", "add", "-b", "side", tree.to_str().unwrap()]);
    let params = serde_json::from_value(
        json!({ "workspaceId": f.workspace_id, "adapterId": "claude-code" }),
    )
    .unwrap();
    let session = f
        .host
        .agents
        .create(params, tree.to_str().unwrap().to_owned())
        .unwrap();
    f.host.mark_shared(Some(&session.id), None, true).unwrap();
    let get = json!({ "sessionId": session.id });
    let list = json!({ "workspaceId": f.workspace_id });
    // The owner reads all three.
    let owned = f
        .host
        .dispatch("agents.getSession", get.clone())
        .await
        .unwrap();
    assert_eq!(owned["session"]["branch"], "side");
    assert_eq!(owned["session"]["worktree"], tree.to_str().unwrap());
    assert!(owned["session"]["environment"].is_string());
    let grace = guest(&f.host, SharePermissions::ALL);
    let read = call(&f.host, &grace, "agents.getSession", get)
        .await
        .unwrap();
    let listed = call(&f.host, &grace, "agents.listSessions", list)
        .await
        .unwrap();
    let listed = listed["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["id"] == session.id.as_str())
        .unwrap();
    for seen in [&read["session"], listed] {
        let fields = seen.as_object().unwrap();
        assert!(!fields.contains_key("environment"), "{seen}");
        assert!(!fields.contains_key("worktree"), "{seen}");
        assert_eq!(seen["branch"], "side");
        assert_eq!(seen["vendorSessionId"], Value::Null);
    }
    let host_name = owned["session"]["environment"].as_str().unwrap();
    assert!(!format!("{read}{listed}").contains(host_name));
}

/// The hard rule, under every permission combination: guest requests never reach an
/// agent that is not an `http-api` adapter, and only a funded API account with
/// `metered_direct` accepts a guest's direct send.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn no_guest_request_reaches_a_subscription_agent_under_any_permissions() {
    let f = fixture().await;
    let api = api(&f).await;
    f.host
        .dispatch(
            "share.update",
            json!({ "fundedAccounts": [{ "accountId": api.account, "budgetUsd": 1000.0 }] }),
        )
        .await
        .unwrap();
    let adapters = f.host.dispatch("agents.adapters", json!({})).await.unwrap();
    let subscription = adapters["adapters"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["descriptor"].clone())
        .filter(|descriptor| descriptor["kind"] != "http-api")
        .collect::<Vec<_>>();
    assert!(subscription.len() >= 2);
    let mut sessions = Vec::new();
    for descriptor in &subscription {
        let session = f
            .host
            .dispatch(
                "agents.createSession",
                json!({ "workspaceId": f.workspace_id, "adapterId": descriptor["id"] }),
            )
            .await
            .unwrap();
        let id = session["id"].as_str().unwrap().to_owned();
        f.host.mark_shared(Some(&id), None, true).unwrap();
        sessions.push((descriptor["kind"].as_str().unwrap().to_owned(), id));
    }
    assert!(POLICY.methods.contains_key("agents.resolveProposal"));
    let mut direct_sends = 0;
    for bits in 0u8..32 {
        let permissions = SharePermissions {
            edit: bits & 1 != 0,
            propose: bits & 2 != 0,
            terminal: bits & 4 != 0,
            git: bits & 8 != 0,
            metered_direct: bits & 16 != 0,
        };
        let who = guest(&f.host, permissions);
        for (kind, session) in &sessions {
            let error = call(
                &f.host,
                &who,
                "agents.send",
                json!({ "sessionId": session, "text": format!("rule-{bits}") }),
            )
            .await
            .unwrap_err();
            assert_eq!(error.code, ErrorCode::PermissionDenied, "{kind} {bits}");
            // A proposal is held, never sent, until the owner acts.
            let _ = call(
                &f.host,
                &who,
                "agents.proposePrompt",
                json!({ "sessionId": session, "text": format!("proposal-{bits}") }),
            )
            .await;
            for method in [
                "agents.respondPermission",
                "agents.cancel",
                "agents.updateSession",
            ] {
                let error = call(&f.host, &who, method, json!({ "sessionId": session }))
                    .await
                    .unwrap_err();
                assert_eq!(error.code, ErrorCode::PermissionDenied, "{method}");
            }
        }
        let proposals = f
            .host
            .dispatch("agents.listProposals", json!({}))
            .await
            .unwrap();
        for proposal in proposals["proposals"].as_array().unwrap() {
            let error = call(
                &f.host,
                &who,
                "agents.resolveProposal",
                json!({ "id": proposal["id"], "action": "send" }),
            )
            .await
            .unwrap_err();
            assert_eq!(error.code, ErrorCode::PermissionDenied);
        }
        let funded = call(
            &f.host,
            &who,
            "agents.send",
            json!({ "sessionId": api.priced, "text": format!("api-{bits}") }),
        )
        .await;
        if permissions.metered_direct {
            funded.unwrap();
            idle(&f.host, &api.priced).await;
            direct_sends += 1;
        } else {
            assert_eq!(funded.unwrap_err().code, ErrorCode::PermissionDenied);
        }
        f.host.remove_guest(&guest_id(&who));
    }
    assert_eq!(direct_sends, 16);
    for (_, session) in &sessions {
        let value = f
            .host
            .dispatch("agents.getSession", json!({ "sessionId": session }))
            .await
            .unwrap();
        assert!(user_messages(&value).is_empty(), "{value}");
    }
}
