use super::{Repo, Result, failure, path_text, require_message, utf8};
use std::path::Path;
use vc_protocol::*;

const LIST: [&str; 4] = ["worktree", "list", "--porcelain", "-z"];

impl super::Git {
    /// The checkout that holds `dir`: its branch, and whether it is the main one or a
    /// linked worktree. `None` when `dir` is not inside a repository, Git cannot say, or
    /// the checkout lies outside the registered roots (as `discover` answers).
    pub fn checkout(&self, dir: &Path, policy: &vc_fs::PathPolicy) -> Option<GitWorktree> {
        let dir = policy.resolve(dir).ok()?;
        let output = self.run(&dir, LIST).ok()?;
        let listing = output.status.success().then_some(output.stdout)?;
        parse(&listing)
            .ok()?
            .into_iter()
            .filter(|tree| dir.starts_with(&tree.path))
            .max_by_key(|tree| tree.path.len())
            .filter(|tree| policy.resolve(&tree.path).is_ok())
    }
}

fn parse(data: &[u8]) -> Result<Vec<GitWorktree>> {
    let mut worktrees = Vec::new();
    for record in utf8(data)?
        .split("\0\0")
        .filter(|record| !record.is_empty())
    {
        let mut tree = GitWorktree {
            path: String::new(),
            branch: None,
            head: String::new(),
            is_main: worktrees.is_empty(),
            locked: false,
            prunable: false,
        };
        for field in record.split_terminator('\0') {
            let (key, value) = field.split_once(' ').unwrap_or((field, ""));
            match key {
                "worktree" => tree.path = worktree_path(Path::new(value))?,
                "HEAD" => tree.head = value.into(),
                "branch" => tree.branch = value.strip_prefix("refs/heads/").map(str::to_owned),
                "locked" => tree.locked = true,
                "prunable" => tree.prunable = true,
                _ => {}
            }
        }
        if tree.path.is_empty() {
            return Err(RpcError::io("Invalid Git worktree listing"));
        }
        worktrees.push(tree);
    }
    Ok(worktrees)
}

impl Repo<'_> {
    pub fn worktrees(&self) -> Result<GitWorktrees> {
        Ok(GitWorktrees {
            worktrees: parse(&self.output(LIST)?)?,
        })
    }

    pub fn worktree_add(
        &self,
        path: &Path,
        name: &str,
        base: Option<&str>,
    ) -> Result<GitWorktreeAdded> {
        self.validate_worktree_name(name)?;
        let branch = format!("viscosity/{name}");
        let exists = self.run([
            "show-ref",
            "--verify",
            "--quiet",
            &format!("refs/heads/{branch}"),
        ])?;
        if exists.status.success() || path.symlink_metadata().is_ok() {
            return Err(RpcError::already_exists(
                "Git worktree directory or branch already exists",
            ));
        }
        if exists.status.code() != Some(1) {
            return Err(failure(&exists));
        }
        let base = self.resolve_ref(base.unwrap_or("HEAD"))?;
        let path = path_text(path)?;
        self.output(["worktree", "add", "-b", &branch, "--", &path, &base])?;
        Ok(GitWorktreeAdded {
            path: worktree_path(Path::new(&path))?,
            branch,
        })
    }

    pub fn validate_worktree_name(&self, name: &str) -> Result<()> {
        if name.contains(['/', '\\']) {
            return Err(RpcError::invalid_params(
                "Worktree name must be one Git ref component",
            ));
        }
        self.validate_branch(name)
    }

    pub fn worktree_remove(
        &self,
        worktree: &GitWorktree,
        delete_branch: bool,
        force: bool,
    ) -> Result<()> {
        if !force {
            let status = self.git.output(
                Path::new(&worktree.path),
                ["status", "--porcelain=v2", "-z", "--untracked-files=all"],
            )?;
            if !status.is_empty() {
                return Err(RpcError::conflict(
                    "The Git worktree has uncommitted changes",
                ));
            }
        }
        let mut args = vec!["worktree", "remove"];
        if force {
            args.push("--force");
        }
        args.extend(["--", &worktree.path]);
        self.output(args)?;
        if delete_branch && let Some(branch) = &worktree.branch {
            self.output(["branch", "-D", "--", branch])?;
        }
        Ok(())
    }

    pub fn merge_check(&self, ours: &str, theirs: &str) -> Result<GitMergeCheck> {
        self.validate_ref(ours)?;
        self.validate_ref(theirs)?;
        let version = self.git.version(self.root())?;
        let mut numbers = version
            .split('.')
            .filter_map(|number| number.parse::<u32>().ok());
        let major = numbers.next().unwrap_or_default();
        let minor = numbers.next().unwrap_or_default();
        if (major, minor) < (2, 38) {
            return Err(RpcError::unsupported(format!(
                "Git {version} does not support merge-tree --write-tree (requires Git 2.38)"
            )));
        }
        let ours = self.resolve_ref(ours)?;
        let theirs = self.resolve_ref(theirs)?;
        let result = self.run([
            "merge-tree",
            "--write-tree",
            "--name-only",
            "-z",
            &ours,
            &theirs,
        ])?;
        match result.status.code() {
            Some(0) => Ok(GitMergeCheck {
                clean: true,
                conflicts: Vec::new(),
            }),
            Some(1) => Ok(GitMergeCheck {
                clean: false,
                conflicts: utf8(&result.stdout)?
                    .split('\0')
                    .skip(1)
                    .take_while(|path| !path.is_empty())
                    .map(str::to_owned)
                    .collect(),
            }),
            _ => Err(failure(&result)),
        }
    }

    pub fn merge(&self, branch: &str, no_ff: bool, message: Option<&str>) -> Result<GitSha> {
        let branch = self.resolve_ref(branch)?;
        if !self.porcelain()?.files.is_empty()
            || self
                .run(["rev-parse", "--verify", "--quiet", "MERGE_HEAD"])?
                .status
                .success()
        {
            return Err(RpcError::conflict(
                "The Git worktree has uncommitted changes or a merge in progress",
            ));
        }
        let mut args = vec![
            "merge",
            "--no-edit",
            "--no-autostash",
            if no_ff { "--no-ff" } else { "--ff" },
        ];
        if let Some(message) = message {
            require_message(message)?;
            args.extend(["-m", message]);
        }
        args.extend(["--", &branch]);
        let result = self.run(args)?;
        if !result.status.success() {
            if self
                .run(["rev-parse", "--verify", "--quiet", "MERGE_HEAD"])?
                .status
                .success()
            {
                let staged = self.output(["diff", "--name-only", "--diff-filter=U", "-z", "--"]);
                self.output(["merge", "--abort"])?;
                let paths = staged?;
                let conflicts: Vec<_> = utf8(&paths)?.split_terminator('\0').collect();
                return Err(RpcError::conflict(crate::command::message(&result))
                    .with_details(serde_json::json!({"conflicts":conflicts})));
            }
            return Err(failure(&result));
        }
        Ok(GitSha {
            sha: self.head(false)?,
        })
    }

    pub fn commit_all(&self, message: &str) -> Result<GitOptionalSha> {
        require_message(message)?;
        if self.porcelain()?.files.is_empty() {
            return Ok(GitOptionalSha { sha: None });
        }
        self.require_identity()?;
        self.output(["add", "-A", "--"])?;
        Ok(GitOptionalSha {
            sha: Some(self.commit(message, false)?.sha),
        })
    }
}

fn worktree_path(path: &Path) -> Result<String> {
    #[cfg(windows)]
    if path
        .symlink_metadata()
        .is_ok_and(|metadata| !metadata.is_symlink())
        && let Ok(canonical) = vc_platform::canonicalize(path)
    {
        return path_text(&canonical);
    }
    // Prunable entries can refer to directories that no longer exist.
    path_text(path)
}
