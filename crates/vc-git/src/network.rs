//! The deliberate network surface: list remotes, fetch, push one branch. Every other call in
//! this crate is offline.

use super::{Repo, Result, failure, utf8};
use serde_json::json;
use std::process::Output;
use vc_protocol::*;

impl Repo<'_> {
    pub fn remotes(&self) -> Result<GitRemotes> {
        let names = self.output(["remote"])?;
        let mut remotes = Vec::new();
        for name in utf8(&names)?.lines().filter(|name| !name.is_empty()) {
            let url = |push: bool| -> Result<Option<String>> {
                let mut args = vec!["remote", "get-url"];
                if push {
                    args.push("--push");
                }
                args.push(name);
                let output = self.run(args)?;
                Ok(output
                    .status
                    .success()
                    .then(|| redact_urls(String::from_utf8_lossy(&output.stdout).trim())))
            };
            remotes.push(GitRemote {
                name: name.into(),
                fetch_url: url(false)?,
                push_url: url(true)?,
                default_branch: self.recorded_default_branch(name)?,
            });
        }
        Ok(GitRemotes { remotes })
    }

    /// Only a configured remote's name is passed to git, never a URL or an option.
    fn require_remote(&self, remote: &str) -> Result<()> {
        if utf8(&self.output(["remote"])?)?
            .lines()
            .any(|known| known == remote)
        {
            Ok(())
        } else {
            Err(RpcError::not_found(format!("No remote named {remote:?}")))
        }
    }

    /// Whether `git push <remote>` writes somewhere other than where fetch and `ls-remote`
    /// read (`pushurl`, `pushInsteadOf`): the default branch read there says nothing about it.
    pub fn push_urls_differ(&self, remote: &str) -> Result<bool> {
        self.require_remote(remote)?;
        let urls = |push: bool| {
            let mut args = vec!["remote", "get-url", "--all"];
            if push {
                args.push("--push");
            }
            args.push(remote);
            self.output(args)
        };
        Ok(urls(false)? != urls(true)?)
    }

    /// The first URL `git push <remote>` writes to.
    pub fn push_url(&self, remote: &str) -> Result<String> {
        self.require_remote(remote)?;
        let output = self.output(["remote", "get-url", "--push", remote])?;
        Ok(utf8(&output)?.lines().next().unwrap_or_default().to_owned())
    }

    /// The default branch as last recorded locally (`refs/remotes/<remote>/HEAD`). `git fetch`
    /// does not update it, so it can name a branch the remote no longer uses as its default.
    pub fn recorded_default_branch(&self, remote: &str) -> Result<Option<String>> {
        let output = self.run([
            "symbolic-ref",
            "--quiet",
            &format!("refs/remotes/{remote}/HEAD"),
        ])?;
        if !output.status.success() {
            return Ok(None);
        }
        Ok(String::from_utf8_lossy(&output.stdout)
            .trim()
            .strip_prefix(&format!("refs/remotes/{remote}/"))
            .map(str::to_owned))
    }

    /// The remote's default branch as the remote reports it now. `None` when the remote has
    /// no HEAD (an empty repository).
    pub fn default_branch(&self, remote: &str) -> Result<Option<String>> {
        self.require_remote(remote)?;
        let output = self
            .git
            .network(&self.root, ["ls-remote", "--symref", remote, "HEAD"])?;
        if !output.status.success() {
            return Err(network_failure(&output));
        }
        Ok(utf8(&output.stdout)?.lines().find_map(|line| {
            line.strip_prefix("ref: refs/heads/")?
                .strip_suffix("\tHEAD")
                .map(str::to_owned)
        }))
    }

    pub fn fetch(&self, remote: &str) -> Result<()> {
        self.require_remote(remote)?;
        let output = self.git.network(&self.root, ["fetch", remote])?;
        if output.status.success() {
            Ok(())
        } else {
            Err(network_failure(&output))
        }
    }

    /// Pushes `branch` to the branch of the same name on `remote`. Never forced: the refspec
    /// has no `+`, no force option is passed, and a rejected push is reported as a conflict.
    pub fn push(&self, remote: &str, branch: &str) -> Result<GitPushed> {
        self.require_remote(remote)?;
        self.validate_branch(branch)?;
        let sha = self
            .resolve_ref(&format!("refs/heads/{branch}"))
            .map_err(|_| RpcError::not_found(format!("No local branch named {branch:?}")))?;
        // The resolved commit, not the branch name: a commit landing meanwhile is not pushed
        // under a report that names the older one.
        let refspec = format!("{sha}:refs/heads/{branch}");
        let output = self
            .git
            .network(&self.root, ["push", "--porcelain", remote, &refspec])?;
        if output.status.success() {
            Ok(GitPushed {
                remote: remote.into(),
                branch: branch.into(),
                sha,
            })
        } else {
            Err(network_failure(&output))
        }
    }
}

/// Every `https://user:token@host/x` in `text` becomes `https://***@host/x`.
pub(crate) fn redact_urls(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("://") {
        let (head, tail) = rest.split_at(at + 3);
        out.push_str(head);
        let end = tail
            .find(|c: char| c == '/' || c.is_whitespace() || "'\"<>".contains(c))
            .unwrap_or(tail.len());
        match tail[..end].rfind('@') {
            Some(user) => {
                out.push_str("***");
                out.push_str(&tail[user..end]);
            }
            None => out.push_str(&tail[..end]),
        }
        rest = &tail[end..];
    }
    out.push_str(rest);
    out
}

/// Names the cause of a failed fetch or push so the UI can say what to do.
fn network_failure(output: &Output) -> RpcError {
    // git hides credentials in its own messages, not in everything a helper or hook prints.
    let clean = |bytes: &[u8]| {
        vc_secrets::scrub(&redact_urls(&String::from_utf8_lossy(bytes))).into_bytes()
    };
    let output = &Output {
        status: output.status,
        stdout: clean(&output.stdout),
        stderr: clean(&output.stderr),
    };
    let text = format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let has = |needles: &[&str]| needles.iter().any(|needle| text.contains(needle));
    let message = crate::command::message(output);
    // `--porcelain` prints `!<tab>refs:refs<tab>[remote rejected] (reason)` for a push the
    // server refused: a hook, or a protected branch.
    if let Some(line) = text.lines().find(|line| line.contains("[remote rejected]")) {
        return RpcError::conflict(format!(
            "The remote refused the push. This app never force-pushes. ({})",
            line.trim()
        ))
        .with_details(json!({"kind": "rejected"}));
    }
    if has(&[
        "terminal prompts disabled",
        "could not read Username",
        "could not read Password",
        "Authentication failed",
        "Permission denied (",
        "Host key verification failed",
        "Invalid username or password",
        "requested URL returned error: 401",
        "requested URL returned error: 403",
    ]) {
        RpcError::permission_denied(format!(
            "The remote requires authentication that git could not provide without asking. \
             Set up a credential helper or SSH key for this remote, then try again. ({message})"
        ))
        .with_details(json!({"kind": "auth_required"}))
    } else if has(&[
        "[rejected]",
        "non-fast-forward",
        "fetch first",
        "stale info",
    ]) {
        RpcError::conflict(format!(
            "The remote has commits this branch does not have. Fetch and integrate them, then \
             push again; this app never force-pushes. ({message})"
        ))
        .with_details(json!({"kind": "rejected"}))
    } else if has(&[
        "Could not resolve host",
        "Connection refused",
        "Could not read from remote repository",
        "unable to access",
        "does not appear to be a git repository",
        "Connection timed out",
    ]) {
        RpcError::unavailable(message).with_details(json!({"kind": "unreachable"}))
    } else {
        failure(output)
    }
}

#[cfg(all(test, unix))]
#[test]
fn network_errors_carry_no_credentials() {
    use std::os::unix::process::ExitStatusExt;
    let output = Output {
        status: std::process::ExitStatus::from_raw(128 << 8),
        stdout: Vec::new(),
        stderr: b"trace: run_command: git remote-https origin 'https://ci:s3cr3tpass@git.example.com/r.git'\n\
                  fatal: unable to access 'https://git.example.com/r.git/': Could not resolve host"
            .to_vec(),
    };
    let error = network_failure(&output);
    assert_eq!(error.code, ErrorCode::Unavailable);
    assert!(!error.message.contains("s3cr3tpass"), "{}", error.message);
    assert!(error.message.contains("https://***@git.example.com/r.git"));
}
