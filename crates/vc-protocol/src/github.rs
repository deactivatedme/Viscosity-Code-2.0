use serde::{Deserialize, Serialize};
use ts_rs::TS;

// GitHub through the user's installed and signed-in GitHub CLI (`gh`). The host never reads,
// stores or relays its token. When gh is missing a call fails with `unavailable` and
// details.kind `gh_missing`; when it is signed out, `permission_denied` and `gh_signed_out`.

payload!(GithubStatus {
    installed: bool,
    /// The gh program that was run, when found.
    executable: Option<String>,
    version: Option<String>,
    /// True when gh reports an active account it could sign in with.
    authenticated: bool,
    accounts: Vec<GithubAccount>,
    /// What is wrong, when gh cannot be used, and how to fix it.
    problem: Option<String>,
    fix: Option<String>,
});
payload!(GithubAccount {
    host: String, login: Option<String>, active: bool,
    /// As gh reports it: `success`, `error` or `timeout`.
    state: String,
    error: Option<String>,
    /// Where gh keeps the credential (`keyring`, `GH_TOKEN`, ...); never the credential.
    token_source: Option<String>,
});
payload!(GithubPrCreateParams {
    root: String, head: String, base: String, title: String, body: String,
    #[serde(default)] #[ts(optional)] draft: Option<bool>,
    /// The remote `head` was pushed to; its GitHub owner qualifies the head (`owner:head`).
    #[serde(default)] #[ts(optional)] remote: Option<String>,
    /// Required: creating a pull request publishes it.
    #[serde(default)] #[ts(optional)] confirm: Option<bool>,
});
payload!(GithubPrCreated { url: String });
payload!(GithubPrListParams {
    root: String,
    /// Only pull requests from this branch.
    #[serde(default)] #[ts(optional)] head: Option<String>,
    /// The remote `head` was pushed to: only pull requests from its owner's branch.
    #[serde(default)] #[ts(optional)] remote: Option<String>,
    /// `open` (gh's default), `closed`, `merged` or `all`.
    #[serde(default)] #[ts(optional)] state: Option<String>,
});
payload!(GithubPullRequests { pull_requests: Vec<GithubPullRequest> });
payload!(GithubPullRequest {
    #[ts(type = "number")] number: u64, title: String, url: String,
    /// As GitHub reports it: `OPEN`, `CLOSED` or `MERGED`.
    state: String,
    is_draft: bool, head_ref_name: String, base_ref_name: String,
    author: Option<String>, updated_at: Option<String>, body: String,
});
payload!(GithubPrRef {
    root: String,
    #[ts(type = "number")]
    number: u64
});
payload!(GithubChecks { checks: Vec<GithubCheck> });
payload!(GithubCheck {
    name: String,
    /// As GitHub reports it (`SUCCESS`, `FAILURE`, `IN_PROGRESS`, ...).
    state: String,
    /// gh's grouping: `pass`, `fail`, `pending`, `skipping` or `cancel`.
    bucket: String,
    link: Option<String>, workflow: Option<String>,
});
payload!(GithubIssueParams {
    root: String,
    /// An issue number or an issue URL.
    reference: String
});
payload!(GithubIssue {
    #[ts(type = "number")]
    number: u64,
    title: String,
    body: String,
    url: String,
    state: String
});
