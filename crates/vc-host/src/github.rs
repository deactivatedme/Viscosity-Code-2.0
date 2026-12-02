//! GitHub through the user's own installed and signed-in GitHub CLI. The host runs `gh` from
//! argument vectors in the repository's directory, never prompts, and never asks gh for its
//! token: sign-in state comes from `gh auth status --json hosts`, which does not include it.

use super::{Host, Result, git::confirmed, lock, store_error};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::json;
use std::{
    collections::BTreeMap,
    io::ErrorKind,
    path::{Path, PathBuf},
    process::{Output, Stdio},
    time::Duration,
};
use tokio::io::{AsyncRead, AsyncReadExt};
use vc_protocol::*;

pub(super) const EXECUTABLE_SETTING: &str = "github.executable";
const TIMEOUT: Duration = Duration::from_secs(60);
const OUTPUT_LIMIT: u64 = 8 * 1024 * 1024;
const INSTALL_FIX: &str = "Install the GitHub CLI from https://cli.github.com (or set \
     github.executable to its path), then run `gh auth login` in a terminal.";
const LOGIN_FIX: &str = "Run `gh auth login` in a terminal, then check again.";
const PR_FIELDS: &str = "number,title,url,state,isDraft,headRefName,baseRefName,\
     headRepositoryOwner,author,updatedAt,body";

/// An absolute path, or a bare name looked up on PATH. A relative path would name a different
/// file in each repository, which the repository could supply.
pub(super) fn valid_executable(path: &str) -> bool {
    let path = Path::new(path);
    path.is_absolute() || path.components().count() == 1
}

/// The owner in a hosted remote URL (`https://host/owner/repo.git`, `git@host:owner/repo`).
/// `None` for a local path, which is not on GitHub.
fn url_owner(url: &str) -> Option<String> {
    let path = match url.split_once("://") {
        Some(("file", _)) => return None,
        Some((_, rest)) => rest.split_once('/')?.1,
        None => {
            let (host, path) = url.split_once(':')?;
            // A local path, or a Windows drive letter.
            if host.contains(['/', '\\']) || host.len() < 2 {
                return None;
            }
            path
        }
    };
    let path = path.trim_matches('/');
    let mut segments = path.strip_suffix(".git").unwrap_or(path).rsplit('/');
    segments.next().filter(|repo| !repo.is_empty())?;
    segments
        .next()
        .filter(|owner| {
            !owner.is_empty()
                && owner
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
        })
        .map(str::to_owned)
}

#[cfg(test)]
#[test]
fn the_owner_comes_from_hosted_urls_only() {
    for url in [
        "https://github.com/octo-fork/repo.git",
        "https://user:x@github.com/octo-fork/repo",
        "git@github.com:octo-fork/repo.git",
        "ssh://git@ghe.example.com:2222/octo-fork/repo.git",
    ] {
        assert_eq!(url_owner(url).as_deref(), Some("octo-fork"), "{url}");
    }
    for url in [
        "/srv/repo.git",
        "file:///srv/repo.git",
        "C:\\repo",
        "../repo",
        "",
    ] {
        assert_eq!(url_owner(url), None, "{url}");
    }
}

fn missing() -> RpcError {
    RpcError::unavailable(format!("The GitHub CLI (gh) was not found. {INSTALL_FIX}"))
        .with_details(json!({"kind": "gh_missing"}))
}

fn is_missing(error: &RpcError) -> bool {
    error
        .details
        .as_ref()
        .is_some_and(|details| details["kind"] == "gh_missing")
}

fn signed_out() -> RpcError {
    RpcError::permission_denied(format!("The GitHub CLI is not signed in. {LOGIN_FIX}"))
        .with_details(json!({"kind": "gh_signed_out"}))
}

/// gh's stderr, redacted and shortened.
fn message(output: &Output) -> String {
    let text = vc_secrets::scrub(String::from_utf8_lossy(&output.stderr).trim());
    if text.is_empty() {
        format!("gh exited with {}", output.status)
    } else {
        text[..text.floor_char_boundary(2048)].to_owned()
    }
}

/// A failed gh command. Exit code 4 is gh's documented "requires authentication".
fn failure(output: &Output) -> RpcError {
    let text = message(output);
    if output.status.code() == Some(4) {
        return signed_out();
    }
    let error = if text.contains("already exists") {
        RpcError::already_exists(text)
    } else if text.contains("no pull requests found")
        || text.contains("Could not resolve to")
        || text.contains("not found")
    {
        RpcError::not_found(text)
    } else {
        RpcError::io(text)
    };
    error.with_details(json!({"kind": "gh_failed"}))
}

async fn read_all(pipe: Option<impl AsyncRead + Unpin>) -> std::io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    if let Some(pipe) = pipe {
        pipe.take(OUTPUT_LIMIT).read_to_end(&mut bytes).await?;
    }
    Ok(bytes)
}

fn parse<T: DeserializeOwned>(output: &Output) -> Result<T> {
    serde_json::from_slice(&output.stdout)
        .map_err(|error| RpcError::io(format!("gh printed output this app cannot read: {error}")))
}

#[derive(Deserialize)]
struct Login {
    login: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PullRequest {
    number: u64,
    title: String,
    url: String,
    state: String,
    #[serde(default)]
    is_draft: bool,
    head_ref_name: String,
    base_ref_name: String,
    author: Option<Login>,
    head_repository_owner: Option<Login>,
    updated_at: Option<String>,
    #[serde(default)]
    body: String,
}

impl From<PullRequest> for GithubPullRequest {
    fn from(pr: PullRequest) -> Self {
        Self {
            number: pr.number,
            title: pr.title,
            url: pr.url,
            state: pr.state,
            is_draft: pr.is_draft,
            head_ref_name: pr.head_ref_name,
            base_ref_name: pr.base_ref_name,
            author: pr.author.map(|author| author.login),
            updated_at: pr.updated_at,
            body: pr.body,
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Account {
    host: String,
    #[serde(default)]
    login: String,
    #[serde(default)]
    active: bool,
    state: String,
    error: Option<String>,
    token_source: Option<String>,
}

#[derive(Deserialize)]
struct Hosts {
    hosts: BTreeMap<String, Vec<Account>>,
}

#[derive(Deserialize)]
struct Check {
    name: String,
    state: String,
    bucket: String,
    link: Option<String>,
    workflow: Option<String>,
}

impl Host {
    /// The gh to run: `github.executable` (user setting) or `gh` on PATH.
    fn gh_program(&self) -> Result<PathBuf> {
        let settings = lock(&self.store)?.get_all("user").map_err(store_error)?;
        let program = settings
            .get(EXECUTABLE_SETTING)
            .and_then(|value| value.as_str())
            .filter(|path| !path.trim().is_empty())
            .unwrap_or("gh");
        if valid_executable(program) {
            Ok(program.into())
        } else {
            Err(RpcError::invalid_params(
                "github.executable must be an absolute path or a program name",
            ))
        }
    }

    /// The GitHub owner of the remote `head` was pushed to, which qualifies it (`owner:head`):
    /// gh reads a bare head as a branch of the repository it picks as the base.
    fn head_owner(&self, root: &str, remote: Option<&str>) -> Result<Option<String>> {
        let Some(remote) = remote else {
            return Ok(None);
        };
        let url = self.git_repo(root, |repo, _| repo.push_url(remote))?;
        Ok(url_owner(&url))
    }

    fn gh_dir(&self, root: &str) -> Result<PathBuf> {
        let dir = lock(&self.paths)?.resolve(Path::new(root))?;
        if dir.is_dir() {
            Ok(dir)
        } else {
            Err(RpcError::invalid_params(
                "Repository root is not a directory",
            ))
        }
    }

    /// Runs gh non-interactively in `dir`. Fails with `gh_missing` when gh cannot be found.
    fn gh(&self, dir: &Path, args: &[&str]) -> Result<(PathBuf, Output)> {
        let program = self.gh_program()?;
        let search = std::env::var_os("PATH");
        // Relative PATH entries resolve against the host's directory, as for agents, never
        // the repository's: a repository must not supply the gh that runs with the user's
        // tokens in its environment.
        let base = std::env::current_dir()?;
        let resolved =
            vc_platform::find_program(&program, &base, search.as_deref()).ok_or_else(missing)?;
        let mut command = tokio::process::Command::from(
            vc_platform::command_in(&resolved, &base, search.as_deref()).map_err(|error| {
                if error.kind() == ErrorKind::NotFound {
                    missing()
                } else {
                    error.into()
                }
            })?,
        );
        command
            .args(args)
            .current_dir(dir)
            .envs([
                ("GH_PROMPT_DISABLED", "1"),
                ("GH_NO_UPDATE_NOTIFIER", "1"),
                ("GH_NO_EXTENSION_UPDATE_NOTIFIER", "1"),
                ("GH_SPINNER_DISABLED", "1"),
                ("NO_COLOR", "1"),
                ("GIT_TERMINAL_PROMPT", "0"),
            ])
            .env_remove("GH_PAGER")
            .env_remove("PAGER")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        // gh runs git in `dir`; nothing inherited points it at another repository.
        for name in vc_git::REPOSITORY_ENV.iter().chain(vc_git::TRACE_ENV) {
            command.env_remove(name);
        }
        let output = tokio::runtime::Handle::current().block_on(async {
            tokio::time::timeout(TIMEOUT, async {
                let mut child = vc_platform::spawn_tree(&mut command)?;
                let stdout = child.stdout.take();
                let stderr = child.stderr.take();
                let (status, stdout, stderr) =
                    tokio::try_join!(child.wait(), read_all(stdout), read_all(stderr))?;
                std::io::Result::Ok(Output {
                    status,
                    stdout,
                    stderr,
                })
            })
            .await
            .map_err(|_| RpcError::timeout(format!("gh did not finish in {TIMEOUT:?}")))?
            .map_err(RpcError::from)
        })?;
        Ok((resolved, output))
    }

    /// Runs gh and returns its output when it succeeded.
    fn gh_ok(&self, root: &str, args: &[&str]) -> Result<Output> {
        let (_, output) = self.gh(&self.gh_dir(root)?, args)?;
        if output.status.success() {
            Ok(output)
        } else {
            Err(failure(&output))
        }
    }

    pub(super) fn github_status(&self, p: GitRoot) -> Result<GithubStatus> {
        let dir = self.gh_dir(&p.root)?;
        let mut status = GithubStatus {
            installed: false,
            executable: None,
            version: None,
            authenticated: false,
            accounts: Vec::new(),
            problem: None,
            fix: None,
        };
        let (program, output) = match self.gh(&dir, &["--version"]) {
            Ok(found) => found,
            Err(error) if is_missing(&error) => {
                status.problem = Some("The GitHub CLI (gh) was not found.".into());
                status.fix = Some(INSTALL_FIX.into());
                return Ok(status);
            }
            Err(error) => return Err(error),
        };
        status.installed = true;
        status.executable = Some(vc_git::path_text(&program)?);
        status.version = String::from_utf8_lossy(&output.stdout)
            .lines()
            .next()
            .and_then(|line| line.strip_prefix("gh version "))
            .map(|rest| rest.split(' ').next().unwrap_or(rest).to_owned());
        // With --json gh exits 0 whatever the accounts' state; each account carries its own.
        let (_, output) = self.gh(&dir, &["auth", "status", "--json", "hosts"])?;
        let hosts = if output.status.success() {
            parse::<Hosts>(&output).ok()
        } else {
            None
        };
        let Some(hosts) = hosts else {
            status.problem = Some(format!(
                "This gh cannot report its sign-in state as JSON: {}",
                message(&output)
            ));
            status.fix = Some("Update the GitHub CLI to a current version.".into());
            return Ok(status);
        };
        status.accounts = hosts
            .hosts
            .into_values()
            .flatten()
            .map(|account| GithubAccount {
                host: account.host,
                login: Some(account.login).filter(|login| !login.is_empty()),
                active: account.active,
                state: account.state,
                error: account
                    .error
                    .map(|error| vc_secrets::scrub(&error))
                    .map(|error| error[..error.floor_char_boundary(512)].to_owned()),
                token_source: account.token_source,
            })
            .collect();
        status.authenticated = status
            .accounts
            .iter()
            .any(|account| account.active && account.state == "success");
        if !status.authenticated {
            status.problem = Some(
                match status.accounts.iter().find_map(|a| a.error.as_ref()) {
                    Some(error) => format!("The GitHub CLI could not sign in: {error}"),
                    None => "The GitHub CLI is not signed in.".into(),
                },
            );
            status.fix = Some(LOGIN_FIX.into());
        }
        Ok(status)
    }

    pub(super) fn github_pr_create(&self, p: GithubPrCreateParams) -> Result<GithubPrCreated> {
        confirmed(p.confirm, "Creating a pull request publishes it on GitHub")?;
        if p.title.trim().is_empty() || [&p.title, &p.body].iter().any(|t| t.contains('\0')) {
            return Err(RpcError::invalid_params("Enter a pull request title"));
        }
        self.git_repo(&p.root, |repo, _| {
            repo.validate_ref(&p.head)?;
            repo.validate_ref(&p.base)
        })?;
        // shortcut: a remote with a local path is not on GitHub, so its head stays bare;
        // gh then reads it as a branch of the base repository, as before.
        let owner = self.head_owner(&p.root, p.remote.as_deref())?;
        let head = owner
            .as_ref()
            .map_or_else(|| p.head.clone(), |owner| format!("{owner}:{}", p.head));
        // `--flag=value` keeps a value that starts with `-` from being read as a flag.
        let args = [
            "pr".to_owned(),
            "create".to_owned(),
            format!("--head={head}"),
            format!("--base={}", p.base),
            format!("--title={}", p.title),
            format!("--body={}", p.body),
        ];
        let mut args: Vec<&str> = args.iter().map(String::as_str).collect();
        let draft = p.draft.unwrap_or(false);
        if draft {
            args.push("--draft");
        }
        let detail = json!({"head": head, "base": p.base, "title": p.title, "draft": draft});
        self.audited("github.prCreate", &p.root, detail, || {
            let output = self.gh_ok(&p.root, &args)?;
            String::from_utf8_lossy(&output.stdout)
                .lines()
                .rev()
                .map(str::trim)
                .find(|line| line.starts_with("https://"))
                .map(|url| GithubPrCreated { url: url.into() })
                .ok_or_else(|| RpcError::io("gh did not print the new pull request's URL"))
        })
    }

    pub(super) fn github_pr_list(&self, p: GithubPrListParams) -> Result<GithubPullRequests> {
        let mut args = vec!["pr", "list", "--json", PR_FIELDS, "--limit", "50"];
        if let Some(head) = &p.head {
            self.git_repo(&p.root, |repo, _| repo.validate_ref(head))?;
            args.extend(["--head", head]);
        }
        if let Some(state) = &p.state {
            if !["open", "closed", "merged", "all"].contains(&state.as_str()) {
                return Err(RpcError::invalid_params(
                    "state is open, closed, merged or all",
                ));
            }
            args.extend(["--state", state]);
        }
        let mut list: Vec<PullRequest> = parse(&self.gh_ok(&p.root, &args)?)?;
        // `--head` matches the branch name in every fork; keep the pushed remote's owner's.
        if p.head.is_some()
            && let Some(owner) = self.head_owner(&p.root, p.remote.as_deref())?
        {
            list.retain(|pr| {
                pr.head_repository_owner
                    .as_ref()
                    .is_some_and(|head| head.login.eq_ignore_ascii_case(&owner))
            });
        }
        Ok(GithubPullRequests {
            pull_requests: list.into_iter().map(Into::into).collect(),
        })
    }

    pub(super) fn github_pr_view(&self, p: GithubPrRef) -> Result<GithubPullRequest> {
        let number = p.number.to_string();
        let pr: PullRequest =
            parse(&self.gh_ok(&p.root, &["pr", "view", &number, "--json", PR_FIELDS])?)?;
        Ok(pr.into())
    }

    /// Check runs as GitHub reports them. gh exits 1 when a check failed and 8 while checks
    /// are pending; the JSON is the same.
    pub(super) fn github_pr_checks(&self, p: GithubPrRef) -> Result<GithubChecks> {
        let number = p.number.to_string();
        let (_, output) = self.gh(
            &self.gh_dir(&p.root)?,
            &[
                "pr",
                "checks",
                &number,
                "--json",
                "name,state,bucket,link,workflow",
            ],
        )?;
        if output.status.code() == Some(4) {
            return Err(signed_out());
        }
        let checks = match parse::<Vec<Check>>(&output) {
            Ok(checks) if matches!(output.status.code(), Some(0 | 1 | 8)) => checks,
            _ if message(&output).contains("no checks reported") => Vec::new(),
            _ => return Err(failure(&output)),
        };
        Ok(GithubChecks {
            checks: checks
                .into_iter()
                .map(|check| GithubCheck {
                    name: check.name,
                    state: check.state,
                    bucket: check.bucket,
                    link: check.link.filter(|link| !link.is_empty()),
                    workflow: check.workflow.filter(|name| !name.is_empty()),
                })
                .collect(),
        })
    }

    /// Resolves an issue number or URL to its title and body, for a prefilled prompt.
    pub(super) fn github_issue(&self, p: GithubIssueParams) -> Result<GithubIssue> {
        let reference = p.reference.trim();
        let number = reference.parse::<u64>().is_ok();
        let url = reference.starts_with("https://")
            && !reference.contains(char::is_whitespace)
            && reference
                .rsplit_once("/issues/")
                .is_some_and(|(_, n)| n.parse::<u64>().is_ok());
        if !number && !url {
            return Err(RpcError::invalid_params(
                "Enter an issue number or an https://…/issues/<number> URL",
            ));
        }
        let output = self.gh_ok(
            &p.root,
            &[
                "issue",
                "view",
                reference,
                "--json",
                "number,title,body,url,state",
            ],
        )?;
        parse(&output)
    }
}
