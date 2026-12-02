use serde::{Deserialize, Serialize};
use ts_rs::TS;

payload!(GitRoot { root: String });
payload!(GitPaths { root: String, paths: Vec<String> });
// Destructive operations carry `confirm`, set by the UI after it showed the user what will
// happen; without it the host refuses with `invalid_params` and details.kind `confirm_required`.
payload!(GitDiscardParams { root: String, paths: Vec<String>, #[serde(default)] #[ts(optional)] confirm: Option<bool> });
payload!(GitDiffFileParams {
    root: String,
    path: String,
    staged: bool
});
payload!(GitDiffFile { original: Option<String>, modified: Option<String>, binary: bool });
payload!(GitInfo {
    is_repo: bool, git_version: String, top_level: Option<String>, branch: Option<String>,
    detached_head: Option<String>, upstream: Option<String>, ahead: Option<u32>, behind: Option<u32>,
    has_commits: bool, identity_configured: bool,
});
payload!(GitStatus { branch: Option<String>, files: Vec<GitStatusFile> });
payload!(GitStatusFile {
    path: String, orig_path: Option<String>, index: String, worktree: String, conflicted: bool, untracked: bool,
});
payload!(GitCommitParams {
    root: String, message: String, #[ts(optional)] amend: Option<bool>,
    /// Required with `amend`: it rewrites the last commit.
    #[serde(default)] #[ts(optional)] confirm: Option<bool>,
});
payload!(GitCommitAllParams {
    root: String,
    message: String
});
payload!(GitSha { sha: String });
payload!(GitOptionalSha { sha: Option<String> });
payload!(GitBranches { current: Option<String>, branches: Vec<GitBranch> });
payload!(GitBranch { name: String, sha: String, upstream: Option<String>, is_current: bool });
payload!(GitCheckoutParams {
    root: String, branch: String, #[ts(optional)] create: Option<bool>, #[ts(optional)] start_point: Option<String>,
});
payload!(GitLogParams {
    root: String, #[ts(optional)] limit: Option<u32>, #[ts(optional)] r#ref: Option<String>, #[ts(optional)] path: Option<String>
});
payload!(GitLog { commits: Vec<GitCommit> });
payload!(GitCommit {
    sha: String, short_sha: String, author: String, date: String, subject: String, parents: Vec<String>,
});
payload!(GitDiffRefsParams {
    root: String,
    base: String,
    head: String
});
payload!(GitDiffRefs { files: Vec<GitChangedFile>, patch: String, truncated: bool });
payload!(GitChangedFile {
    path: String, orig_path: Option<String>, status: String, additions: Option<u32>, deletions: Option<u32>,
});
payload!(GitFileAtRefParams {
    root: String,
    r#ref: String,
    path: String
});
payload!(GitFileAtRef { content: Option<String>, binary: bool });
payload!(GitWorktrees { worktrees: Vec<GitWorktree> });
payload!(GitWorktree {
    path: String, branch: Option<String>, head: String, is_main: bool, locked: bool, prunable: bool,
});
payload!(GitWorktreeAddParams { root: String, name: String, #[ts(optional)] base_ref: Option<String> });
payload!(GitWorktreeAdded {
    path: String,
    branch: String
});
payload!(GitWorktreeRemoveParams {
    root: String, path: String, #[ts(optional)] delete_branch: Option<bool>, #[ts(optional)] force: Option<bool>,
    #[serde(default)] #[ts(optional)] confirm: Option<bool>,
});
payload!(GitMergeCheckParams {
    root: String,
    ours: String,
    theirs: String
});
payload!(GitMergeCheck { clean: bool, conflicts: Vec<String> });
payload!(GitMergeParams {
    root: String, branch: String, #[ts(optional)] no_ff: Option<bool>, #[ts(optional)] message: Option<String>,
    #[serde(default)] #[ts(optional)] confirm: Option<bool>,
});
// Network operations: the only Git calls that reach a remote. They run the user's own git with
// its configured credentials, never prompt, and end with `timeout` when a remote does not answer.
payload!(GitRemotes { remotes: Vec<GitRemote> });
payload!(GitRemote {
    name: String,
    /// User information in the URL (`user:token@`) is replaced by `***`.
    fetch_url: Option<String>,
    push_url: Option<String>,
    /// The remote's default branch as last recorded locally (`refs/remotes/<name>/HEAD`).
    default_branch: Option<String>,
});
payload!(GitFetchParams {
    root: String,
    remote: String
});
payload!(GitPushParams {
    root: String, remote: String, branch: String,
    /// Required: pushing publishes the branch.
    #[serde(default)] #[ts(optional)] confirm: Option<bool>,
    /// Required, equal to `branch`, when `branch` is (or may be) the remote's default branch.
    /// Without it the host refuses with details.kind `default_branch_confirm_required`.
    #[serde(default)] #[ts(optional)] confirm_default_branch: Option<String>,
});
payload!(GitPushed {
    remote: String,
    branch: String,
    sha: String
});
