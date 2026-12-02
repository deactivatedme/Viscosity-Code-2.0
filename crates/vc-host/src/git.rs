use super::{Host, Result, lock, store_error};
use serde_json::json;
use std::{
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
};
use vc_fs::PathPolicy;
use vc_git::{Repo, path_text};
use vc_platform::paths_equal;
use vc_protocol::*;

impl Host {
    pub(super) fn git_repo<T>(
        &self,
        root: &str,
        call: impl FnOnce(&Repo<'_>, &PathPolicy) -> Result<T>,
    ) -> Result<T> {
        let git = lock(&self.git)?;
        let paths = lock(&self.paths)?.clone();
        let repo = git
            .discover(Path::new(root), &paths)?
            .ok_or_else(|| RpcError::not_found("This folder is not a Git repository."))?;
        call(&repo, &paths)
    }

    pub(super) fn git_info(&self, params: GitRoot) -> Result<GitInfo> {
        let git = lock(&self.git)?;
        let paths = lock(&self.paths)?.clone();
        let root = paths.resolve(&params.root)?;
        let version = git.version(&root)?;
        match git.discover(&root, &paths)? {
            Some(repo) => repo.info(version),
            None => Ok(GitInfo {
                is_repo: false,
                git_version: version,
                top_level: None,
                branch: None,
                detached_head: None,
                upstream: None,
                ahead: None,
                behind: None,
                has_commits: false,
                identity_configured: false,
            }),
        }
    }

    pub(super) fn git_status(&self, p: GitRoot) -> Result<GitStatus> {
        self.git_repo(&p.root, |repo, _| repo.status())
    }
    pub(super) fn git_diff_file(&self, p: GitDiffFileParams) -> Result<GitDiffFile> {
        self.git_repo(&p.root, |repo, policy| {
            repo.diff_file(&p.path, p.staged, policy)
        })
    }
    pub(super) fn git_stage(&self, p: GitPaths) -> Result<Empty> {
        self.git_repo(&p.root, |repo, policy| repo.stage(&p.paths, policy))?;
        Ok(Empty {})
    }
    pub(super) fn git_unstage(&self, p: GitPaths) -> Result<Empty> {
        self.git_repo(&p.root, |repo, policy| repo.unstage(&p.paths, policy))?;
        Ok(Empty {})
    }
    pub(super) fn git_discard(&self, p: GitDiscardParams) -> Result<Empty> {
        confirmed(p.confirm, "Discarding changes deletes uncommitted work")?;
        let detail = json!({"paths": p.paths});
        self.audited("git.discard", &p.root, detail, || {
            self.git_repo(&p.root, |repo, policy| repo.discard(&p.paths, policy))
        })?;
        Ok(Empty {})
    }
    pub(super) fn git_commit(&self, p: GitCommitParams) -> Result<GitSha> {
        let amend = p.amend.unwrap_or(false);
        if !amend {
            return self.git_repo(&p.root, |repo, _| repo.commit(&p.message, false));
        }
        confirmed(p.confirm, "Amending rewrites the last commit")?;
        let detail = json!({"message": p.message});
        self.audited("git.commitAmend", &p.root, detail, || {
            self.git_repo(&p.root, |repo, _| repo.commit(&p.message, true))
        })
    }
    pub(super) fn git_branches(&self, p: GitRoot) -> Result<GitBranches> {
        self.git_repo(&p.root, |repo, _| repo.branches())
    }
    pub(super) fn git_checkout(&self, p: GitCheckoutParams) -> Result<Empty> {
        self.git_repo(&p.root, |repo, _| {
            repo.checkout(
                &p.branch,
                p.create.unwrap_or(false),
                p.start_point.as_deref(),
            )
        })?;
        Ok(Empty {})
    }
    pub(super) fn git_log(&self, p: GitLogParams) -> Result<GitLog> {
        self.git_repo(&p.root, |repo, policy| repo.log(&p, policy))
    }
    pub(super) fn git_diff_refs(&self, p: GitDiffRefsParams) -> Result<GitDiffRefs> {
        self.git_repo(&p.root, |repo, _| repo.diff_refs(&p.base, &p.head))
    }
    pub(super) fn git_file_at_ref(&self, p: GitFileAtRefParams) -> Result<GitFileAtRef> {
        self.git_repo(&p.root, |repo, policy| {
            repo.file_at_ref(&p.r#ref, &p.path, policy)
        })
    }
    pub(super) fn git_worktrees(&self, p: GitRoot) -> Result<GitWorktrees> {
        self.git_repo(&p.root, |repo, _| repo.worktrees())
    }

    fn git_workspace_id(&self, root: &Path) -> Result<String> {
        let store = lock(&self.store)?;
        store
            .workspace_id_at_root(&path_text(root)?)
            .map_err(store_error)?
            .ok_or_else(|| {
                RpcError::permission_denied(
                    "Open the repository workspace before managing worktrees",
                )
            })
    }

    fn git_worktree_dir(&self, id: &str, create: bool) -> Result<PathBuf> {
        if uuid::Uuid::parse_str(id).is_err() {
            return Err(RpcError::permission_denied("Invalid worktree workspace"));
        }
        let mut dir = vc_platform::canonicalize(&self.data_dir)?;
        for part in ["worktrees", id] {
            dir.push(part);
            match dir.symlink_metadata() {
                Ok(metadata) if metadata.is_dir() && !metadata.is_symlink() => {}
                Ok(_) => {
                    return Err(RpcError::permission_denied(
                        "Managed worktree parent must be a directory",
                    ));
                }
                Err(error) if create && error.kind() == ErrorKind::NotFound => {
                    fs::create_dir(&dir)?
                }
                Err(error) => return Err(error.into()),
            }
        }
        Ok(dir)
    }

    pub(super) fn register_git_worktrees(&self, workspace: &Workspace) -> Result<()> {
        let dir = match self.git_worktree_dir(&workspace.id, false) {
            Ok(dir) => dir,
            Err(error) if error.code == ErrorCode::NotFound => return Ok(()),
            Err(error) => return Err(error),
        };
        self.git_repo(&workspace.root_path, |repo, _| {
            for worktree in repo.worktrees()?.worktrees {
                let path = Path::new(&worktree.path);
                if managed(&dir, &worktree)
                    && path
                        .symlink_metadata()
                        .is_ok_and(|meta| meta.is_dir() && !meta.is_symlink())
                {
                    lock(&self.paths)?.add_root(path)?;
                }
            }
            Ok(())
        })
    }

    pub(super) fn git_worktree_add(&self, p: GitWorktreeAddParams) -> Result<GitWorktreeAdded> {
        self.git_repo(&p.root, |repo, _| {
            repo.validate_worktree_name(&p.name)?;
            let id = self.git_workspace_id(repo.root())?;
            let path = self.git_worktree_dir(&id, true)?.join(&p.name);
            let added = repo.worktree_add(&path, &p.name, p.base_ref.as_deref())?;
            lock(&self.paths)?.add_root(&path)?;
            Ok(added)
        })
    }

    pub(super) fn git_worktree_remove(&self, p: GitWorktreeRemoveParams) -> Result<Empty> {
        confirmed(
            p.confirm,
            "Removing a worktree deletes its directory and, if asked, its branch",
        )?;
        let detail = json!({"path": p.path, "deleteBranch": p.delete_branch, "force": p.force});
        self.audited("git.worktreeRemove", &p.root, detail, || {
            self.worktree_remove(&p)
        })
    }
    pub(super) fn worktree_remove(&self, p: &GitWorktreeRemoveParams) -> Result<Empty> {
        self.git_repo(&p.root, |repo, policy| {
            let path = Path::new(&p.path);
            let id = self.git_workspace_id(repo.root())?;
            let parent = self.git_worktree_dir(&id, false).map_err(managed_only)?;
            let resolved = policy.resolve(path).map_err(managed_only)?;
            if !path
                .parent()
                .is_some_and(|actual| paths_equal(actual, &parent))
                || path
                    .symlink_metadata()
                    .is_ok_and(|metadata| metadata.is_symlink())
            {
                return Err(managed_only(()));
            }
            let path = resolved.as_path();
            let mut worktree = repo
                .worktrees()?
                .worktrees
                .into_iter()
                .find(|tree| paths_equal(Path::new(&tree.path), path) && managed(&parent, tree))
                .ok_or_else(|| managed_only(()))?;
            if let Some(name) = path.file_name().and_then(|name| name.to_str()) {
                let owned = format!("viscosity/{name}");
                if worktree.branch.as_deref() != Some(&owned) {
                    worktree.branch = None;
                }
            }
            let result = repo.worktree_remove(
                &worktree,
                p.delete_branch.unwrap_or(false),
                p.force.unwrap_or(false),
            );
            if !path.exists() {
                lock(&self.paths)?.remove_root(path);
            }
            result?;
            Ok(Empty {})
        })
    }

    pub(super) fn git_merge_check(&self, p: GitMergeCheckParams) -> Result<GitMergeCheck> {
        self.git_repo(&p.root, |repo, _| repo.merge_check(&p.ours, &p.theirs))
    }
    pub(super) fn git_merge(&self, p: GitMergeParams) -> Result<GitSha> {
        confirmed(p.confirm, "Merging changes the current branch")?;
        let detail = json!({"branch": p.branch, "noFf": p.no_ff.unwrap_or(true)});
        self.audited("git.merge", &p.root, detail, || {
            self.git_repo(&p.root, |repo, _| {
                repo.merge(&p.branch, p.no_ff.unwrap_or(true), p.message.as_deref())
            })
        })
    }

    /// Fetch and push run with their own `Git` handle, outside the host's Git lock, so a slow
    /// remote does not hold up status and diffs.
    fn git_network<T>(&self, root: &str, call: impl FnOnce(&Repo<'_>) -> Result<T>) -> Result<T> {
        let git = vc_git::Git::default();
        let paths = lock(&self.paths)?.clone();
        let repo = git
            .discover(Path::new(root), &paths)?
            .ok_or_else(|| RpcError::not_found("This folder is not a Git repository."))?;
        call(&repo)
    }

    pub(super) fn git_remotes(&self, p: GitRoot) -> Result<GitRemotes> {
        self.git_repo(&p.root, |repo, _| repo.remotes())
    }

    pub(super) fn git_fetch(&self, p: GitFetchParams) -> Result<Empty> {
        self.git_network(&p.root, |repo| repo.fetch(&p.remote))?;
        Ok(Empty {})
    }

    /// Pushes one branch, never forced. The remote's default branch needs a second
    /// confirmation that names it, because others build on it.
    pub(super) fn git_push(&self, p: GitPushParams) -> Result<GitPushed> {
        confirmed(p.confirm, "Pushing publishes this branch to the remote")?;
        let (default, recorded, elsewhere) = self.git_network(&p.root, |repo| {
            Ok((
                repo.default_branch(&p.remote)?,
                repo.recorded_default_branch(&p.remote)?,
                repo.push_urls_differ(&p.remote)?,
            ))
        })?;
        // An unknown default (an empty remote, or a push URL the default was not read from) is
        // treated as the default branch, and so is the locally recorded one, which a rename on
        // the remote leaves behind.
        if (elsewhere
            || default.as_ref().is_none_or(|default| *default == p.branch)
            || recorded.as_ref() == Some(&p.branch))
            && p.confirm_default_branch.as_deref() != Some(p.branch.as_str())
        {
            return Err(RpcError::invalid_params(format!(
                "{} is {} of {}. Ask the user to confirm pushing to it by name, then call again \
                 with confirmDefaultBranch.",
                p.branch,
                if default.as_ref() == Some(&p.branch) {
                    "the default branch"
                } else if recorded.as_ref() == Some(&p.branch) {
                    "the branch last recorded locally as the default branch"
                } else if elsewhere {
                    "possibly the default branch where it pushes (its push URL differs from \
                     the URL its default branch is read from)"
                } else {
                    "possibly the default branch (the remote has none yet)"
                },
                p.remote
            ))
            .with_details(json!({
                "kind": "default_branch_confirm_required",
                "branch": p.branch,
                "defaultBranch": default,
                "recordedDefaultBranch": recorded,
                "pushUrlDiffers": elsewhere,
            })));
        }
        let detail = json!({"remote": p.remote, "branch": p.branch, "defaultBranch": default});
        self.audited("git.push", &p.root, detail, || {
            self.git_network(&p.root, |repo| repo.push(&p.remote, &p.branch))
        })
    }

    pub(super) fn git_commit_all(&self, p: GitCommitAllParams) -> Result<GitOptionalSha> {
        let root = lock(&self.paths)?.resolve(&p.root).map_err(managed_only)?;
        let id = root
            .parent()
            .and_then(Path::file_name)
            .and_then(|name| name.to_str())
            .ok_or_else(|| managed_only(()))?;
        let parent = self.git_worktree_dir(id, false).map_err(managed_only)?;
        if !root
            .parent()
            .is_some_and(|actual| paths_equal(actual, &parent))
        {
            return Err(managed_only(()));
        }
        let owner = lock(&self.store)?
            .workspace_root(id)
            .map_err(store_error)?
            .ok_or_else(|| managed_only(()))?;
        self.git_repo(&p.root, |repo, _| {
            let trees = repo.worktrees()?.worktrees;
            if !paths_equal(&root, repo.root())
                || !trees
                    .iter()
                    .any(|tree| paths_equal(Path::new(&tree.path), Path::new(&owner)))
                || !trees
                    .iter()
                    .any(|tree| paths_equal(Path::new(&tree.path), &root) && managed(&parent, tree))
            {
                return Err(managed_only(()));
            }
            repo.commit_all(&p.message)
        })
    }
}

fn managed(parent: &Path, tree: &GitWorktree) -> bool {
    let path = Path::new(&tree.path);
    !tree.is_main
        && path
            .parent()
            .is_some_and(|actual| paths_equal(actual, parent))
}

fn managed_only<T>(_: T) -> RpcError {
    RpcError::permission_denied("Only managed Git worktrees may be used for this operation")
}

/// Refuses a destructive operation the UI did not confirm.
pub(super) fn confirmed(confirm: Option<bool>, what: &str) -> Result<()> {
    if confirm == Some(true) {
        Ok(())
    } else {
        Err(RpcError::invalid_params(format!(
            "{what}. Show the user what will happen, then call again with confirm."
        ))
        .with_details(json!({"kind": "confirm_required"})))
    }
}
