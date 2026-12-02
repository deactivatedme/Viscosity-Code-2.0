//! Push through the host to a local bare remote (confirmation, the default branch, never
//! forced, audited) and GitHub through a STAND-IN gh (`tests/fixtures/gh`): absent, signed
//! out, signed in, pull request creation with and without confirmation. No request reaches
//! GitHub: the stand-in prints sample JSON.

use super::*;
use serde_json::json;
use std::fs;

const STAND_IN: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/gh");

async fn audit(host: &Host, action: &str) -> Vec<AuditEntry> {
    serde_json::from_value::<AuditResult>(
        host.dispatch("audit.query", json!({"actions":[action]}))
            .await
            .unwrap(),
    )
    .unwrap()
    .entries
}

fn git(dir: &Path, args: &[&str]) -> String {
    let output = vc_platform::raw_command("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_AUTHOR_NAME", "Fixture")
        .env("GIT_AUTHOR_EMAIL", "fixture@example.invalid")
        .env("GIT_COMMITTER_NAME", "Fixture")
        .env("GIT_COMMITTER_EMAIL", "fixture@example.invalid")
        .output()
        .unwrap();
    assert!(output.status.success(), "{args:?}: {output:?}");
    String::from_utf8(output.stdout).unwrap()
}

fn kind(error: &RpcError) -> &str {
    error
        .details
        .as_ref()
        .and_then(|details| details["kind"].as_str())
        .unwrap_or_default()
}

#[tokio::test]
async fn push_needs_confirm_names_the_default_branch_never_forces_and_is_audited() {
    let fixture = crate::share_tests::unshared_fixture().await;
    let host = &fixture.host;
    let root = &fixture.other;
    let remote = tempfile::tempdir().unwrap();
    git(root, &["init", "-q", "-b", "main"]);
    git(root, &["add", "."]);
    git(root, &["commit", "-qm", "base"]);
    git(remote.path(), &["init", "-q", "--bare", "-b", "main"]);
    git(
        root,
        &["remote", "add", "origin", remote.path().to_str().unwrap()],
    );
    let push = |branch: &str, extra: Value| {
        let mut params = json!({"root": root, "remote": "origin", "branch": branch});
        params
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        host.dispatch("git.push", params)
    };

    let refused = push("main", json!({})).await.unwrap_err();
    assert_eq!(kind(&refused), "confirm_required");
    // The remote is empty: its default branch is unknown, so main counts as the default.
    let refused = push("main", json!({"confirm": true})).await.unwrap_err();
    assert_eq!(kind(&refused), "default_branch_confirm_required");
    let refused = push(
        "main",
        json!({"confirm": true, "confirmDefaultBranch": "feature"}),
    )
    .await
    .unwrap_err();
    assert_eq!(kind(&refused), "default_branch_confirm_required");
    assert!(
        git(remote.path(), &["for-each-ref"]).is_empty(),
        "nothing was pushed"
    );
    push(
        "main",
        json!({"confirm": true, "confirmDefaultBranch": "main"}),
    )
    .await
    .unwrap();
    let refused = push("main", json!({"confirm": true})).await.unwrap_err();
    assert_eq!(refused.details.unwrap()["defaultBranch"], "main");

    git(root, &["switch", "-qc", "feature"]);
    fs::write(root.join("b.txt"), "feature\n").unwrap();
    git(root, &["commit", "-qam", "feature"]);
    let pushed: GitPushed =
        serde_json::from_value(push("feature", json!({"confirm": true})).await.unwrap()).unwrap();
    assert_eq!(
        pushed.sha,
        git(remote.path(), &["rev-parse", "feature"]).trim()
    );
    // A rewritten branch is rejected, not forced, whatever the caller asks for.
    git(root, &["commit", "-q", "--amend", "-m", "rewritten"]);
    let rejected = push("feature", json!({"confirm": true, "force": true}))
        .await
        .unwrap_err();
    assert_eq!(rejected.code, ErrorCode::Conflict);
    assert_eq!(kind(&rejected), "rejected");
    assert_eq!(
        pushed.sha,
        git(remote.path(), &["rev-parse", "feature"]).trim()
    );

    // Someone else pushes a branch; fetch brings its tracking ref.
    let elsewhere = tempfile::tempdir().unwrap();
    let clone = elsewhere.path().join("clone");
    git(
        elsewhere.path(),
        &["clone", "-q", remote.path().to_str().unwrap(), "clone"],
    );
    git(&clone, &["switch", "-qc", "other-work"]);
    git(&clone, &["commit", "-q", "--allow-empty", "-m", "other"]);
    git(&clone, &["push", "-q", "origin", "other-work"]);
    let theirs = git(&clone, &["rev-parse", "HEAD"]);
    host.dispatch("git.fetch", json!({"root": root, "remote": "origin"}))
        .await
        .unwrap();
    assert_eq!(
        git(root, &["rev-parse", "refs/remotes/origin/other-work"]),
        theirs
    );

    // The remote's default branch is renamed after the clone recorded it: fetch leaves the
    // recorded origin/HEAD on main. Both the live default (feature) and the recorded one
    // (main) still need the named confirmation.
    git(root, &["remote", "set-head", "origin", "main"]);
    git(
        remote.path(),
        &["symbolic-ref", "HEAD", "refs/heads/feature"],
    );
    host.dispatch("git.fetch", json!({"root": root, "remote": "origin"}))
        .await
        .unwrap();
    assert_eq!(
        git(root, &["symbolic-ref", "refs/remotes/origin/HEAD"]).trim(),
        "refs/remotes/origin/main"
    );
    let refused = push("feature", json!({"confirm": true})).await.unwrap_err();
    assert_eq!(kind(&refused), "default_branch_confirm_required");
    assert_eq!(refused.details.unwrap()["defaultBranch"], "feature");
    let refused = push("main", json!({"confirm": true})).await.unwrap_err();
    assert_eq!(kind(&refused), "default_branch_confirm_required");
    assert!(
        refused.message.contains("last recorded locally"),
        "{}",
        refused.message
    );
    assert_eq!(refused.details.unwrap()["recordedDefaultBranch"], "main");
    let remotes: GitRemotes = serde_json::from_value(
        host.dispatch("git.remotes", json!({"root": root}))
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(remotes.remotes.len(), 1);
    assert_eq!(remotes.remotes[0].name, "origin");

    let entries = audit(host, "git.push").await;
    let decisions: Vec<_> = entries.iter().map(|e| e.decision.as_str()).collect();
    // Newest first: the rejected push, the feature push, the confirmed main push. Refusals
    // before the operation are not rows: nothing was attempted.
    assert_eq!(entries.len(), 3, "{decisions:?}");
    assert_eq!(entries[0].detail["branch"], "feature");
    assert_ne!(entries[0].decision, "executed");
    assert_eq!(entries[1].decision, "executed");
    assert_eq!(entries[2].detail["branch"], "main");

    // Pushes go to another repository than the one the default branch is read from: its
    // default cannot be checked, so every branch needs the named confirmation.
    let elsewhere = tempfile::tempdir().unwrap();
    git(elsewhere.path(), &["init", "-q", "--bare", "-b", "feature"]);
    git(
        root,
        &[
            "remote",
            "set-url",
            "--push",
            "origin",
            elsewhere.path().to_str().unwrap(),
        ],
    );
    // topic is neither the live (feature) nor the recorded (main) default.
    git(root, &["branch", "topic"]);
    let refused = push("topic", json!({"confirm": true})).await.unwrap_err();
    assert_eq!(kind(&refused), "default_branch_confirm_required");
    assert_eq!(refused.details.unwrap()["pushUrlDiffers"], true);
    assert!(git(elsewhere.path(), &["branch", "--list"]).is_empty());
}

#[tokio::test]
async fn github_cli_absent_signed_out_and_signed_in() {
    let fixture = crate::share_tests::unshared_fixture().await;
    let host = &fixture.host;
    let root = &fixture.other;
    git(root, &["init", "-q", "-b", "main"]);
    let bin = tempfile::tempdir().unwrap();
    for entry in fs::read_dir(STAND_IN).unwrap() {
        let entry = entry.unwrap();
        fs::copy(entry.path(), bin.path().join(entry.file_name())).unwrap();
    }
    let gh = bin.path().join("gh");
    let calls = || fs::read_to_string(bin.path().join("calls.log")).unwrap_or_default();
    let set_gh = |path: &Path| {
        host.dispatch(
            "settings.set",
            json!({"scope":"user","key":"github.executable","value":path}),
        )
    };
    let status = || async {
        serde_json::from_value::<GithubStatus>(
            host.dispatch("github.status", json!({"root": root}))
                .await
                .unwrap(),
        )
        .unwrap()
    };
    let create = |confirm: Option<bool>| {
        host.dispatch(
            "github.prCreate",
            json!({"root": root, "head": "feature", "base": "main", "title": "-Add the feature",
                   "body": "From the mission summary", "draft": true, "confirm": confirm}),
        )
    };
    assert_eq!(
        host.dispatch(
            "settings.set",
            json!({"scope":format!("workspace:{}", fixture.other_id),"key":"github.executable","value":gh}),
        )
        .await
        .unwrap_err()
        .code,
        ErrorCode::InvalidParams
    );
    // A relative path would name a file in each repository; a bare name is looked up on PATH.
    for relative in ["tools/gh", "./gh"] {
        assert_eq!(
            set_gh(Path::new(relative)).await.unwrap_err().code,
            ErrorCode::InvalidParams
        );
    }

    // Absent: said so with the fix; nothing is simulated.
    set_gh(&bin.path().join("missing-gh")).await.unwrap();
    let absent = status().await;
    assert!(!absent.installed && !absent.authenticated);
    assert!(absent.fix.unwrap().contains("cli.github.com"));
    let error = host
        .dispatch("github.prList", json!({"root": root}))
        .await
        .unwrap_err();
    assert_eq!(
        (error.code, kind(&error)),
        (ErrorCode::Unavailable, "gh_missing")
    );

    // Signed out.
    set_gh(&gh).await.unwrap();
    fs::write(bin.path().join("mode"), "signed-out").unwrap();
    let out = status().await;
    assert!(out.installed && !out.authenticated);
    assert_eq!(out.version.as_deref(), Some("2.89.0"));
    assert!(out.accounts.is_empty());
    assert!(out.fix.unwrap().contains("gh auth login"));
    let error = create(Some(true)).await.unwrap_err();
    assert_eq!(
        (error.code, kind(&error)),
        (ErrorCode::PermissionDenied, "gh_signed_out")
    );
    fs::write(bin.path().join("mode"), "invalid").unwrap();
    let invalid = status().await;
    assert!(!invalid.authenticated);
    assert_eq!(invalid.accounts[0].state, "error");
    assert!(invalid.problem.unwrap().contains("Bad credentials"));

    // Signed in.
    fs::write(bin.path().join("mode"), "").unwrap();
    let signed_in = status().await;
    assert!(signed_in.authenticated && signed_in.problem.is_none());
    assert_eq!(signed_in.accounts[0].login.as_deref(), Some("octocat"));
    assert_eq!(
        signed_in.accounts[0].token_source.as_deref(),
        Some("keyring")
    );
    assert!(
        !calls().contains("--show-token") && !calls().contains("token\n"),
        "the token is never asked for"
    );

    let before = calls();
    let refused = create(None).await.unwrap_err();
    assert_eq!(kind(&refused), "confirm_required");
    assert_eq!(calls(), before, "gh was not run without confirmation");
    // Only the signed-out attempt is recorded so far; a refusal before gh runs is not.
    assert_eq!(audit(host, "github.prCreate").await.len(), 1);
    let created: GithubPrCreated =
        serde_json::from_value(create(Some(true)).await.unwrap()).unwrap();
    assert_eq!(created.url, "https://github.com/octo-org/octo-repo/pull/42");
    assert!(calls().contains("pr\ncreate\n--head=feature\n--base=main\n--title=-Add the feature\n--body=From the mission summary\n--draft\n--\n"));
    let rows = audit(host, "github.prCreate").await;
    assert_eq!(rows.len(), 2);
    assert_ne!(rows[1].decision, "executed");
    assert_eq!(rows[0].decision, "executed");
    assert_eq!(rows[0].detail["head"], "feature");

    let list: GithubPullRequests = serde_json::from_value(
        host.dispatch(
            "github.prList",
            json!({"root": root, "head": "feature", "state": "all"}),
        )
        .await
        .unwrap(),
    )
    .unwrap();
    let pr = &list.pull_requests[0];
    assert_eq!((pr.number, pr.is_draft), (42, true));
    assert_eq!(pr.author.as_deref(), Some("octocat"));
    assert!(calls().contains("--head\nfeature\n--state\nall\n"));

    // With the pushed remote named, the head is qualified by its owner and other forks'
    // branches of the same name are not listed.
    git(
        root,
        &[
            "remote",
            "add",
            "fork",
            "https://github.com/octo-fork/octo-repo.git",
        ],
    );
    git(
        root,
        &[
            "remote",
            "add",
            "upstream",
            "git@github.com:octo-org/octo-repo.git",
        ],
    );
    let listed = |remote: &str| {
        host.dispatch(
            "github.prList",
            json!({"root": root, "head": "feature", "remote": remote}),
        )
    };
    let theirs: GithubPullRequests = serde_json::from_value(listed("fork").await.unwrap()).unwrap();
    assert!(theirs.pull_requests.is_empty());
    let ours: GithubPullRequests =
        serde_json::from_value(listed("upstream").await.unwrap()).unwrap();
    assert_eq!(ours.pull_requests.len(), 1);
    host.dispatch(
        "github.prCreate",
        json!({"root": root, "head": "feature", "base": "main", "title": "T", "body": "",
               "remote": "fork", "confirm": true}),
    )
    .await
    .unwrap();
    assert!(calls().contains("pr\ncreate\n--head=octo-fork:feature\n--base=main\n"));
    let bad_state = host
        .dispatch("github.prList", json!({"root": root, "state": "--web"}))
        .await
        .unwrap_err();
    assert_eq!(bad_state.code, ErrorCode::InvalidParams);
    let view: GithubPullRequest = serde_json::from_value(
        host.dispatch("github.prView", json!({"root": root, "number": 42}))
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(view.body, "Adds the feature.");
    // gh exits 8 while checks are pending; the result is still the reported checks.
    let checks: GithubChecks = serde_json::from_value(
        host.dispatch("github.prChecks", json!({"root": root, "number": 42}))
            .await
            .unwrap(),
    )
    .unwrap();
    let buckets: Vec<_> = checks.checks.iter().map(|c| c.bucket.as_str()).collect();
    assert_eq!(buckets, ["pass", "pending", "fail"]);
    assert_eq!(checks.checks[2].link, None);
    let issue: GithubIssue = serde_json::from_value(
        host.dispatch("github.issue", json!({"root": root, "reference": "7"}))
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(issue.title, "Crash on save");
    for reference in ["--web", "https://x/issues/1 --web", "7; rm"] {
        let error = host
            .dispatch(
                "github.issue",
                json!({"root": root, "reference": reference}),
            )
            .await
            .unwrap_err();
        assert_eq!(error.code, ErrorCode::InvalidParams, "{reference}");
    }
}
