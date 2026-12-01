//! Honest usage: Codex limit reads through a scripted `codex app-server` stand-in (no Codex
//! binary was available; the stand-in reproduces the researched wire format), availability
//! and routing from limit reports, and host-enforced spending limits.
use super::*;
use crate::share_tests::unshared_fixture;
use serde_json::json;
use std::time::Duration;

async fn call(host: &Host, method: &str, params: Value) -> Result<Value> {
    tokio::time::timeout(Duration::from_secs(30), host.dispatch(method, params))
        .await
        .unwrap_or_else(|_| panic!("{method} timed out"))
}

/// Points the Codex executable setting at the stand-in in `mode`.
#[cfg(unix)]
async fn codex_standin(host: &Host, dir: &std::path::Path, mode: &str) {
    let path = dir.join("codex");
    std::os::unix::fs::symlink(
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../vc-agents/tests/fixtures/codex_app_server.py"
        ),
        &path,
    )
    .unwrap();
    std::fs::write(dir.join("mode"), mode).unwrap();
    call(
        host,
        "settings.set",
        json!({"scope":"user","key":"agents.codex.executable","value":path}),
    )
    .await
    .unwrap();
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_exhausted_codex_report_is_stored_shown_and_keeps_codex_out_of_routing() {
    let f = unshared_fixture().await;
    let dir = tempfile::tempdir().unwrap();
    codex_standin(&f.host, dir.path(), "exhausted").await;
    let read: CodexAccount = serde_json::from_value(
        call(&f.host, "usage.codexAccount", json!({}))
            .await
            .unwrap(),
    )
    .unwrap();
    assert!(read.installed);
    assert_eq!(read.problem, None);
    assert_eq!(
        (read.signed_in, read.method.as_deref(), read.plan.as_deref()),
        (Some(true), Some("ChatGPT"), Some("pro"))
    );
    // The account's e-mail address is never read into the result.
    assert!(
        !serde_json::to_string(&read)
            .unwrap()
            .contains("owner@example.com")
    );
    let primary = &read.limits[0];
    assert_eq!(primary.status.as_deref(), Some("rate_limit_reached"));
    assert_eq!(read.limits[1].status, None);

    let limits: UsageLimits =
        serde_json::from_value(call(&f.host, "usage.limits", json!({})).await.unwrap()).unwrap();
    let stored = limits
        .limits
        .iter()
        .find(|limit| limit.adapter_id == "codex" && limit.window == "primary (5h)")
        .unwrap();
    assert!(stored.current);
    assert_eq!(stored.provenance, Some(Provenance::Reported));
    assert_eq!(stored.utilization, Some(1.0));
    assert_eq!(stored.observed_at, read.read_at);

    let availability: ProviderAvailabilities = serde_json::from_value(
        call(&f.host, "usage.availability", json!({}))
            .await
            .unwrap(),
    )
    .unwrap();
    let state = |id: &str| {
        availability
            .providers
            .iter()
            .find(|p| p.adapter_id == id)
            .unwrap()
            .clone()
    };
    let codex = state("codex");
    assert_eq!(codex.state, AvailabilityState::RateLimited);
    assert_eq!(codex.limited_until, primary.resets_at);
    assert_eq!(
        codex.last_rate_limit_at.as_deref(),
        Some(read.read_at.as_str())
    );
    // The ACP variant uses the same ChatGPT account.
    assert_eq!(state("codex-acp").limited_until, primary.resets_at);
    assert_ne!(state("claude-code").state, AvailabilityState::RateLimited);

    let routed: RoutingResult = serde_json::from_value(
        call(
            &f.host,
            "routing.recommend",
            json!({"workspaceId": f.workspace_id, "task": {"kind":"edit","needsFileAccess":true}}),
        )
        .await
        .unwrap(),
    )
    .unwrap();
    assert!(!routed.ranked.iter().any(|r| r.adapter_id == "codex"));
    let excluded = routed
        .excluded
        .iter()
        .find(|r| r.adapter_id == "codex")
        .unwrap();
    assert!(
        excluded.reason.starts_with("rate limited until "),
        "{}",
        excluded.reason
    );

    // Codex is then signed in with an API key: its earlier ChatGPT windows are not its last
    // report any more, so none is kept and Codex is routable again.
    std::fs::write(dir.path().join("mode"), "apikey").unwrap();
    call(&f.host, "usage.codexAccount", json!({}))
        .await
        .unwrap();
    let limits: UsageLimits =
        serde_json::from_value(call(&f.host, "usage.limits", json!({})).await.unwrap()).unwrap();
    assert!(
        !limits
            .limits
            .iter()
            .any(|limit| limit.adapter_id == "codex")
    );
    let availability: ProviderAvailabilities = serde_json::from_value(
        call(&f.host, "usage.availability", json!({}))
            .await
            .unwrap(),
    )
    .unwrap();
    for id in ["codex", "codex-acp"] {
        let provider = availability
            .providers
            .iter()
            .find(|p| p.adapter_id == id)
            .unwrap();
        assert_ne!(provider.state, AvailabilityState::RateLimited, "{id}");
        assert_eq!(provider.limited_until, None, "{id}");
    }
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn codex_reads_report_api_key_sign_in_malformed_answers_and_a_missing_binary() {
    let f = unshared_fixture().await;
    let read = |host: Arc<Host>| async move {
        serde_json::from_value::<CodexAccount>(
            call(&host, "usage.codexAccount", json!({})).await.unwrap(),
        )
        .unwrap()
    };
    let dir = tempfile::tempdir().unwrap();
    codex_standin(&f.host, dir.path(), "apikey").await;
    let api = read(f.host.clone()).await;
    assert_eq!(api.method.as_deref(), Some("API key"));
    assert!(api.problem.unwrap().contains("ChatGPT sign-in"));
    assert!(api.limits.is_empty());

    std::fs::write(dir.path().join("mode"), "malformed").unwrap();
    let bad = read(f.host.clone()).await;
    assert_eq!(
        bad.problem.as_deref(),
        Some("Codex did not return limits in the expected form")
    );
    assert!(bad.limits.is_empty());
    let limits: UsageLimits =
        serde_json::from_value(call(&f.host, "usage.limits", json!({})).await.unwrap()).unwrap();
    assert!(
        limits.limits.is_empty(),
        "nothing is stored from a malformed answer"
    );

    call(
        &f.host,
        "settings.set",
        json!({"scope":"user","key":"agents.codex.executable","value":dir.path().join("missing")}),
    )
    .await
    .unwrap();
    let missing = read(f.host.clone()).await;
    assert!(!missing.installed);
    assert_eq!(missing.signed_in, None);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_metered_send_over_its_limit_is_refused_unless_overridden_and_the_override_is_kept() {
    let f = unshared_fixture().await;
    let base = crate::share_agents_tests::provider().await;
    let account = call(
        &f.host,
        "accounts.create",
        json!({ "provider": "openai-compatible", "alias": "Team API", "authMethod": "api_key",
                "secret": "sk-test-fixture", "baseUrl": base, "metered": true, "allowPlainHttp": true }),
    )
    .await
    .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    call(&f.host, "accounts.check", json!({ "id": account }))
        .await
        .unwrap();
    call(&f.host, "accounts.models", json!({ "id": account }))
        .await
        .unwrap();
    let adapter = format!("api:{account}");
    let session = call(
        &f.host,
        "agents.createSession",
        json!({ "workspaceId": f.workspace_id, "adapterId": adapter,
                "model": "priced-model", "confirmMetered": true }),
    )
    .await
    .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let mut policy = RoutingPolicy::default();
    policy.spending.daily_usd = Some(0.5);
    policy.fallback.allow_metered = false;
    call(
        &f.host,
        "routing.setPolicy",
        json!({"scope":"user","policy":policy}),
    )
    .await
    .unwrap();
    let idle = || async {
        tokio::time::timeout(Duration::from_secs(20), async {
            loop {
                let value = call(
                    &f.host,
                    "agents.getSession",
                    json!({ "sessionId": session }),
                )
                .await
                .unwrap();
                if value["session"]["status"] != "running" {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(30)).await;
            }
        })
        .await
        .expect("turn finished")
    };
    call(
        &f.host,
        "agents.send",
        json!({"sessionId": session, "text": "first"}),
    )
    .await
    .unwrap();
    idle().await;
    // $1.00 is now spent against a $0.50 daily limit.
    let refused = call(
        &f.host,
        "agents.send",
        json!({"sessionId": session, "text": "second"}),
    )
    .await
    .unwrap_err();
    assert_eq!(refused.code, ErrorCode::Conflict);
    assert_eq!(
        refused.details.unwrap(),
        json!({"kind":"spending_limit","limit":"daily","limitUsd":0.5,"spentUsd":1.0})
    );
    assert!(
        lock(&f.host.store)
            .unwrap()
            .spending_overrides(&session)
            .unwrap()
            .is_empty()
    );
    call(
        &f.host,
        "agents.send",
        json!({"sessionId": session, "text": "second", "overrideSpendingLimit": true}),
    )
    .await
    .unwrap();
    idle().await;
    assert_eq!(
        lock(&f.host.store)
            .unwrap()
            .spending_overrides(&session)
            .unwrap(),
        [("daily".to_owned(), 0.5, 1.0)]
    );

    // A handoff taken from the fallback offer follows the policy's fallback settings; one
    // chosen by hand does not.
    let source = call(
        &f.host,
        "agents.createSession",
        json!({ "workspaceId": f.workspace_id, "adapterId": "claude-code" }),
    )
    .await
    .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let handoff = |fallback: bool| {
        call(
            &f.host,
            "agents.handoff",
            json!({"sessionId": source, "toAdapterId": adapter, "fallback": fallback}),
        )
    };
    let refused = handoff(true).await.unwrap_err();
    assert_eq!(refused.code, ErrorCode::PermissionDenied);
    assert_eq!(refused.details.unwrap()["kind"], "fallback_metered");
    policy.fallback.offer = false;
    call(
        &f.host,
        "routing.setPolicy",
        json!({"scope":"user","policy":policy}),
    )
    .await
    .unwrap();
    assert_eq!(
        handoff(true).await.unwrap_err().details.unwrap()["kind"],
        "fallback_off"
    );
    handoff(false).await.unwrap();
}
