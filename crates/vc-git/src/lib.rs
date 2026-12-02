#![forbid(unsafe_code)]

mod command;
mod diff;
mod history;
mod network;
mod status;
mod worktrees;

pub use command::{Git, REPOSITORY_ENV, TRACE_ENV};
use command::{Result, failure, utf8};
use status::Status;
use std::path::{Component, Path, PathBuf};
use vc_fs::PathPolicy;
use vc_protocol::*;

pub struct Repo<'a> {
    git: &'a Git,
    root: PathBuf,
}

impl Git {
    pub fn version(&self, dir: &Path) -> Result<String> {
        let output = self.output(dir, ["--version"])?;
        Ok(utf8(&output)?
            .trim()
            .strip_prefix("git version ")
            .unwrap_or(utf8(&output)?.trim())
            .into())
    }

    pub fn discover(&self, directory: &Path, policy: &PathPolicy) -> Result<Option<Repo<'_>>> {
        let dir = policy.resolve(directory)?;
        if !dir.is_dir() {
            return Err(RpcError::invalid_params("Git root is not a directory"));
        }
        let output = self.run(&dir, ["rev-parse", "--show-toplevel"])?;
        if !output.status.success() {
            if String::from_utf8_lossy(&output.stderr).contains("not a git repository") {
                return Ok(None);
            }
            return Err(failure(&output));
        }
        let path = utf8(&output.stdout)?;
        match policy.resolve(path.strip_suffix('\n').unwrap_or(path)) {
            Ok(root) => Ok(Some(Repo { git: self, root })),
            Err(error) if error.code == ErrorCode::PathOutsideWorkspace => Ok(None),
            Err(error) => Err(error),
        }
    }
}

impl Repo<'_> {
    pub fn root(&self) -> &Path {
        &self.root
    }

    fn run(
        &self,
        args: impl IntoIterator<Item = impl AsRef<std::ffi::OsStr>>,
    ) -> Result<std::process::Output> {
        self.git.run(&self.root, args)
    }

    fn output(
        &self,
        args: impl IntoIterator<Item = impl AsRef<std::ffi::OsStr>>,
    ) -> Result<Vec<u8>> {
        self.git.output(&self.root, args)
    }

    fn porcelain(&self) -> Result<Status> {
        Status::parse(&self.output([
            "status",
            "--porcelain=v2",
            "-z",
            "--branch",
            "--untracked-files=all",
        ])?)
    }

    pub fn status(&self) -> Result<GitStatus> {
        Ok(self.porcelain()?.into())
    }

    pub fn info(&self, version: String) -> Result<GitInfo> {
        let status = self.porcelain()?;
        let detached = if status.branch.is_none() && status.has_commits {
            Some(self.head(true)?)
        } else {
            None
        };
        Ok(GitInfo {
            is_repo: true,
            git_version: version,
            top_level: Some(path_text(&self.root)?),
            branch: status.branch,
            detached_head: detached,
            upstream: status.upstream,
            ahead: status.ahead,
            behind: status.behind,
            has_commits: status.has_commits,
            identity_configured: self.identity()?,
        })
    }

    pub fn path(&self, path: &str, policy: &PathPolicy) -> Result<PathBuf> {
        let relative = Path::new(path);
        if path.is_empty() || path.contains('\0') || relative.components().any(|component|
            !matches!(component, Component::Normal(name) if !name.eq_ignore_ascii_case(".git"))
        ) {
            return Err(RpcError::invalid_params("Expected a repository-relative file path"));
        }
        let absolute = self.root.join(relative);
        let resolved = policy.resolve(&absolute)?;
        if !resolved.starts_with(&self.root) {
            return Err(RpcError::path_outside_workspace(
                "File is outside this Git worktree",
            ));
        }
        Ok(absolute)
    }

    pub fn validate_ref(&self, name: &str) -> Result<()> {
        if name == "HEAD" {
            Ok(())
        } else {
            self.validate_branch(name)
        }
    }

    fn validate_branch(&self, name: &str) -> Result<()> {
        if name.is_empty()
            || name.starts_with('-')
            || name.contains("@{")
            || name.contains("..")
            || name.contains([' ', '~', '^', ':', '?', '*', '[', '\\'])
            || name.chars().any(char::is_control)
        {
            return Err(RpcError::invalid_params(format!(
                "Invalid Git ref: {name:?}"
            )));
        }
        let output = self.run(["check-ref-format", "--branch", name])?;
        if output.status.success() {
            Ok(())
        } else {
            Err(RpcError::invalid_params(command::message(&output)))
        }
    }

    pub fn resolve_ref(&self, name: &str) -> Result<String> {
        self.validate_ref(name)?;
        let output = self.run([
            "rev-parse",
            "--verify",
            "--end-of-options",
            &format!("{name}^{{commit}}"),
        ])?;
        if !output.status.success() {
            return Err(RpcError::not_found(command::message(&output)));
        }
        Ok(utf8(&output.stdout)?.trim().into())
    }

    fn head(&self, short: bool) -> Result<String> {
        let args = if short {
            vec!["rev-parse", "--short", "HEAD"]
        } else {
            vec!["rev-parse", "HEAD"]
        };
        Ok(utf8(&self.output(args)?)?.trim().into())
    }

    fn identity(&self) -> Result<bool> {
        for setting in ["user.name", "user.email"] {
            let result = self.run(["config", "--get", setting])?;
            if result.status.code() == Some(1) {
                return Ok(false);
            }
            if !result.status.success() {
                return Err(failure(&result));
            }
            if utf8(&result.stdout)?.trim().is_empty() {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn require_identity(&self) -> Result<()> {
        if self.identity()? {
            Ok(())
        } else {
            Err(RpcError::invalid_params(
                "Git user.name and user.email are not configured",
            ))
        }
    }

    fn paths_action(&self, args: &[&str], paths: &[String], policy: &PathPolicy) -> Result<()> {
        for path in paths {
            self.path(path, policy)?;
        }
        if !paths.is_empty() {
            self.output(
                args.iter()
                    .copied()
                    .chain(["--"])
                    .chain(paths.iter().map(String::as_str)),
            )?;
        }
        Ok(())
    }

    pub fn stage(&self, paths: &[String], policy: &PathPolicy) -> Result<()> {
        self.paths_action(&["add", "-A"], paths, policy)
    }

    pub fn unstage(&self, paths: &[String], policy: &PathPolicy) -> Result<()> {
        let args: &[&str] = if self.porcelain()?.has_commits {
            &["restore", "--source=HEAD", "--staged"]
        } else {
            &["rm", "--cached", "-f", "--ignore-unmatch"]
        };
        self.paths_action(args, paths, policy)
    }

    pub fn discard(&self, paths: &[String], policy: &PathPolicy) -> Result<()> {
        let status = self.porcelain()?;
        let mut tracked = Vec::new();
        let mut untracked = Vec::new();
        for path in paths {
            let full = self.path(path, policy)?;
            let item = status
                .files
                .iter()
                .find(|item| item.path == *path)
                .ok_or_else(|| RpcError::not_found(format!("No changes for {path}")))?;
            if item.conflicted {
                return Err(RpcError::conflict(
                    "Resolve the merge conflict before discarding this file",
                ));
            }
            if item.untracked {
                untracked.push(full);
            } else if item.worktree != "." {
                tracked.push(path.clone());
            }
        }
        for path in untracked {
            policy.delete(&path, false)?;
        }
        self.paths_action(&["restore", "--worktree"], &tracked, policy)
    }

    pub fn commit(&self, message: &str, amend: bool) -> Result<GitSha> {
        require_message(message)?;
        let staged = self.run(["diff", "--cached", "--quiet", "--no-ext-diff", "--"])?;
        match staged.status.code() {
            Some(0) => return Err(RpcError::conflict("Nothing staged")),
            Some(1) => {}
            _ => return Err(failure(&staged)),
        }
        self.require_identity()?;
        let mut args = vec!["commit", "-m", message];
        if amend {
            args.push("--amend");
        }
        self.output(args)?;
        Ok(GitSha {
            sha: self.head(false)?,
        })
    }
}

fn require_message(message: &str) -> Result<()> {
    if message.trim().is_empty() || message.contains('\0') {
        Err(RpcError::invalid_params("Enter a Git commit message"))
    } else {
        Ok(())
    }
}

pub fn path_text(path: &Path) -> Result<String> {
    vc_platform::native_path(path)
        .to_str()
        .map(str::to_owned)
        .ok_or_else(|| RpcError::unsupported("Git path is not valid UTF-8"))
}

#[cfg(test)]
mod tests;
