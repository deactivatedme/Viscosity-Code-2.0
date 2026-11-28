use super::{Repo, Result, failure, utf8};
use vc_fs::PathPolicy;
use vc_protocol::*;

impl Repo<'_> {
    pub fn branches(&self) -> Result<GitBranches> {
        let current = self.porcelain()?.branch;
        let data = self.output([
            "for-each-ref",
            "--format=%(refname:lstrip=2)%00%(objectname)%00%(upstream:short)",
            "refs/heads/",
        ])?;
        let branches = utf8(&data)?
            .lines()
            .map(|line| {
                let mut fields = line.split('\0');
                let name = fields.next().ok_or_else(invalid)?;
                let sha = fields.next().ok_or_else(invalid)?;
                let upstream = fields
                    .next()
                    .filter(|value| !value.is_empty())
                    .map(str::to_owned);
                Ok(GitBranch {
                    name: name.into(),
                    sha: sha.into(),
                    upstream,
                    is_current: current.as_deref() == Some(name),
                })
            })
            .collect::<Result<_>>()?;
        Ok(GitBranches { current, branches })
    }

    pub fn checkout(&self, branch: &str, create: bool, start: Option<&str>) -> Result<()> {
        self.validate_branch(branch)?;
        let mut args = vec!["switch", "--no-guess"];
        if create {
            args.push("-c");
        }
        args.push(branch);
        let start = start
            .map(|reference| self.resolve_ref(reference))
            .transpose()?;
        if let Some(start) = &start {
            if !create {
                return Err(RpcError::invalid_params("startPoint requires create"));
            }
            args.push(start);
        }
        let output = self.run(args)?;
        if output.status.success() {
            Ok(())
        } else if String::from_utf8_lossy(&output.stderr).contains("already exists") {
            Err(RpcError::already_exists(crate::command::message(&output)))
        } else {
            Err(failure(&output))
        }
    }

    pub fn log(&self, params: &GitLogParams, policy: &PathPolicy) -> Result<GitLog> {
        if let Some(path) = &params.path {
            self.path(path, policy)?;
        }
        let commit = if let Some(reference) = &params.r#ref {
            self.resolve_ref(reference)?
        } else {
            if !self.porcelain()?.has_commits {
                return Ok(GitLog {
                    commits: Vec::new(),
                });
            }
            self.head(false)?
        };
        let count = format!("--max-count={}", params.limit.unwrap_or(50));
        let mut args = vec![
            "log",
            "-z",
            "--format=%H%x00%h%x00%an%x00%aI%x00%s%x00%P",
            &count,
            &commit,
            "--",
        ];
        if let Some(path) = &params.path {
            args.push(path);
        }
        let data = self.output(args)?;
        let mut parts = utf8(&data)?.split_terminator('\0');
        let mut commits = Vec::new();
        while let Some(sha) = parts.next() {
            let mut next = || parts.next().ok_or_else(invalid);
            commits.push(GitCommit {
                sha: sha.into(),
                short_sha: next()?.into(),
                author: next()?.into(),
                date: next()?.into(),
                subject: next()?.into(),
                parents: next()?.split_whitespace().map(str::to_owned).collect(),
            });
        }
        Ok(GitLog { commits })
    }
}

fn invalid() -> RpcError {
    RpcError::io("Invalid Git history record")
}

impl Repo<'_> {
    pub fn tracked(&self, limit: usize) -> Result<Vec<String>> {
        let data = self.output(["ls-files", "-z", "--"])?;
        Ok(utf8(&data)?
            .split_terminator('\0')
            .take(limit)
            .map(str::to_owned)
            .collect())
    }

    pub fn delete_branch(&self, branch: &str) -> Result<()> {
        self.validate_branch(branch)?;
        let output = self.run([
            "show-ref",
            "--verify",
            "--quiet",
            &format!("refs/heads/{branch}"),
        ])?;
        match output.status.code() {
            Some(0) => self.output(["branch", "-D", "--", branch]).map(|_| ()),
            Some(1) => Ok(()),
            _ => Err(failure(&output)),
        }
    }
}
