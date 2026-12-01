use super::{Repo, Result, utf8};
use std::{
    collections::HashMap,
    fs::File,
    io::{ErrorKind, Read},
    path::Path,
};
use vc_fs::PathPolicy;
use vc_protocol::*;

const FILE_LIMIT: u64 = 5 * 1024 * 1024;
const PATCH_LIMIT: usize = 512 * 1024;

enum Content {
    Missing,
    Text(String),
    Binary,
}

impl Content {
    fn read(bytes: &[u8]) -> Result<Self> {
        if bytes.len() as u64 > FILE_LIMIT {
            return Ok(Self::Binary);
        }
        match vc_fs::decode(bytes, None) {
            Ok((text, _, _)) => Ok(Self::Text(text)),
            Err(error) if error.code == ErrorCode::BinaryFile => Ok(Self::Binary),
            Err(error) => Err(error),
        }
    }

    fn text(self) -> Option<String> {
        if let Self::Text(text) = self {
            Some(text)
        } else {
            None
        }
    }
}

impl Repo<'_> {
    fn blob(&self, object: Option<&str>) -> Result<Content> {
        let Some(object) = object else {
            return Ok(Content::Missing);
        };
        let size = self.output(["cat-file", "-s", object])?;
        let size: u64 = utf8(&size)?
            .trim()
            .parse()
            .map_err(|_| RpcError::io("Invalid Git blob size"))?;
        if size > FILE_LIMIT {
            return Ok(Content::Binary);
        }
        Content::read(&self.output(["cat-file", "blob", object])?)
    }

    fn tree_object(&self, commit: &str, path: &str) -> Result<Option<String>> {
        let result = self.output(["ls-tree", "-z", commit, "--", path])?;
        for entry in utf8(&result)?.split_terminator('\0') {
            if let Some((header, name)) = entry.split_once('\t')
                && name == path
            {
                let mut fields = header.split_whitespace();
                fields.next();
                if fields.next() == Some("blob") {
                    return Ok(fields.next().map(str::to_owned));
                }
            }
        }
        Ok(None)
    }

    fn index_object(&self, path: &str) -> Result<Option<String>> {
        let result = self.output(["ls-files", "--stage", "-z", "--", path])?;
        for entry in utf8(&result)?.split_terminator('\0') {
            if let Some((header, name)) = entry.split_once('\t')
                && name == path
            {
                let mut fields = header.split_whitespace();
                if fields.next() == Some("160000") {
                    continue;
                }
                let oid = fields.next();
                if fields.next() == Some("0") {
                    return Ok(oid.map(str::to_owned));
                }
            }
        }
        Ok(None)
    }

    pub fn diff_file(&self, path: &str, staged: bool, policy: &PathPolicy) -> Result<GitDiffFile> {
        let full = self.path(path, policy)?;
        let status = self.porcelain()?;
        let item = status.files.iter().find(|file| file.path == path);
        let head_path = item
            .and_then(|file| file.orig_path.as_deref())
            .unwrap_or(path);
        let head = if status.has_commits {
            self.tree_object("HEAD", head_path)?
        } else {
            None
        };
        let index = self.index_object(path)?;
        let (original, modified) = if staged {
            (self.blob(head.as_deref())?, self.blob(index.as_deref())?)
        } else {
            (
                self.blob(index.as_deref().or(head.as_deref()))?,
                worktree(&full)?,
            )
        };
        let binary = matches!(original, Content::Binary) || matches!(modified, Content::Binary);
        Ok(GitDiffFile {
            original: if binary { None } else { original.text() },
            modified: if binary { None } else { modified.text() },
            binary,
        })
    }

    pub fn file_at_ref(
        &self,
        reference: &str,
        path: &str,
        policy: &PathPolicy,
    ) -> Result<GitFileAtRef> {
        self.path(path, policy)?;
        let commit = self.resolve_ref(reference)?;
        let content = self.blob(self.tree_object(&commit, path)?.as_deref())?;
        Ok(GitFileAtRef {
            binary: matches!(content, Content::Binary),
            content: content.text(),
        })
    }

    pub fn diff_refs(&self, base: &str, head: &str) -> Result<GitDiffRefs> {
        let base = self.resolve_ref(base)?;
        let head = self.resolve_ref(head)?;
        self.diff(&[base.as_str(), head.as_str()], PATCH_LIMIT)
    }

    /// Every path a change between two refs touches, whatever the kind of change: both
    /// sides of a rename, type changes (a file replaced by a symlink) and mode changes.
    pub fn changed_paths(&self, base: &str, head: &str) -> Result<Vec<String>> {
        let base = self.resolve_ref(base)?;
        let head = self.resolve_ref(head)?;
        let output = self.output([
            "diff",
            "--no-ext-diff",
            "--no-renames",
            "--name-only",
            "-z",
            base.as_str(),
            head.as_str(),
            "--",
        ])?;
        Ok(utf8(&output)?
            .split_terminator('\0')
            .map(str::to_owned)
            .collect())
    }

    /// The working tree (staged and unstaged) against HEAD, with untracked files listed
    /// under status `?` and left out of the patch. A repository without commits lists its
    /// files only.
    pub fn diff_worktree(&self, limit: usize) -> Result<GitDiffRefs> {
        let status = self.porcelain()?;
        let mut diff = if status.has_commits {
            self.diff(&["HEAD"], limit)?
        } else {
            GitDiffRefs {
                files: Vec::new(),
                patch: String::new(),
                truncated: false,
            }
        };
        for file in status
            .files
            .into_iter()
            .filter(|file| file.untracked || !status.has_commits)
        {
            diff.files.push(GitChangedFile {
                path: file.path,
                orig_path: None,
                status: if file.untracked { "?" } else { "A" }.into(),
                additions: None,
                deletions: None,
            });
        }
        Ok(diff)
    }

    fn diff(&self, revs: &[&str], limit: usize) -> Result<GitDiffRefs> {
        let args = [
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "--find-renames",
            "--diff-filter=AMDR",
        ];
        let run = |flags: &[&str]| {
            self.output(
                args.into_iter()
                    .chain(flags.iter().copied())
                    .chain(revs.iter().copied())
                    .chain(["--"]),
            )
        };
        let statuses = run(&["--name-status", "-z"])?;
        let counts = run(&["--numstat", "-z"])?;
        let stats = parse_numstat(utf8(&counts)?)?;
        let mut files = Vec::new();
        let mut rows = utf8(&statuses)?.split_terminator('\0');
        while let Some(status) = rows.next() {
            let name = rows.next().ok_or_else(invalid)?;
            let (path, original, status) = if status.starts_with('R') {
                (rows.next().ok_or_else(invalid)?, Some(name.into()), "R")
            } else {
                (name, None, status)
            };
            let (additions, deletions) = stats.get(path).copied().unwrap_or_default();
            files.push(GitChangedFile {
                path: path.into(),
                orig_path: original,
                status: status.into(),
                additions,
                deletions,
            });
        }
        let (patch, truncated) = self.git.limited_output(
            self.root(),
            args.into_iter().chain(revs.iter().copied()).chain(["--"]),
            limit,
        )?;
        let patch = String::from_utf8_lossy(&patch);
        let cap = patch.floor_char_boundary(limit);
        Ok(GitDiffRefs {
            patch: patch[..cap].into(),
            files,
            truncated: truncated || cap < patch.len(),
        })
    }
}

fn worktree(path: &Path) -> Result<Content> {
    let metadata = match path.symlink_metadata() {
        Ok(metadata) => metadata,
        Err(error) if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
            return Ok(Content::Missing);
        }
        Err(error) => return Err(error.into()),
    };
    if metadata.is_symlink() {
        return Content::read(path.read_link()?.as_os_str().as_encoded_bytes());
    }
    if !metadata.is_file() {
        return Ok(Content::Missing);
    }
    if metadata.len() > FILE_LIMIT {
        return Ok(Content::Binary);
    }
    let mut bytes = Vec::new();
    File::open(path)?
        .take(FILE_LIMIT + 1)
        .read_to_end(&mut bytes)?;
    Content::read(&bytes)
}

type Counts = (Option<u32>, Option<u32>);
/// Output read from each command of `Git::diff_stat`; a cut listing is marked truncated.
const STAT_BYTES: usize = 256 * 1024;

impl super::Git {
    /// The files changed in `dir`'s working tree against `base` (commits since it, staged and
    /// unstaged changes) with their line counts, then untracked files under status `?`; at
    /// most `limit`, and whether more were left out. `None` when `dir` is not the top of a
    /// checkout inside the registered roots: paths are relative to `dir`.
    pub fn diff_stat(
        &self,
        dir: &Path,
        base: &str,
        policy: &PathPolicy,
        limit: usize,
    ) -> Result<Option<(Vec<GitChangedFile>, bool)>> {
        let Ok(dir) = policy.resolve(dir) else {
            return Ok(None);
        };
        if !dir.join(".git").exists() {
            return Ok(None);
        }
        if base.starts_with('-') {
            return Err(RpcError::invalid_params("Invalid Git base"));
        }
        let (output, mut truncated) = self.limited_output(
            &dir,
            [
                "diff",
                "--no-ext-diff",
                "--no-textconv",
                "--no-renames",
                "--raw",
                "--numstat",
                "-z",
                base,
                "--",
            ],
            STAT_BYTES,
        )?;
        let text = String::from_utf8_lossy(&output);
        let mut tokens: Vec<&str> = text.split_terminator('\0').collect();
        if truncated {
            tokens.pop();
        }
        let mut files: Vec<GitChangedFile> = Vec::new();
        let mut counts = HashMap::new();
        let mut tokens = tokens.into_iter();
        while let Some(token) = tokens.next() {
            if token.starts_with(':') {
                let Some(path) = tokens.next() else { break };
                let status = token.rsplit(' ').next().unwrap_or("M");
                files.push(GitChangedFile {
                    path: path.into(),
                    orig_path: None,
                    status: status.chars().take(1).collect(),
                    additions: None,
                    deletions: None,
                });
            } else {
                let mut columns = token.splitn(3, '\t');
                if let (Some(added), Some(deleted), Some(path)) =
                    (columns.next(), columns.next(), columns.next())
                {
                    counts.insert(path, (added.parse().ok(), deleted.parse().ok()));
                }
            }
        }
        for file in &mut files {
            if let Some((additions, deletions)) = counts.get(file.path.as_str()) {
                (file.additions, file.deletions) = (*additions, *deletions);
            }
        }
        let (others, cut) = self.limited_output(
            &dir,
            ["ls-files", "--others", "--exclude-standard", "-z"],
            STAT_BYTES,
        )?;
        let others = String::from_utf8_lossy(&others);
        let mut untracked: Vec<&str> = others.split_terminator('\0').collect();
        if cut {
            untracked.pop();
        }
        truncated |= cut;
        files.extend(untracked.into_iter().map(|path| GitChangedFile {
            path: path.into(),
            orig_path: None,
            status: "?".into(),
            additions: None,
            deletions: None,
        }));
        truncated |= files.len() > limit;
        files.truncate(limit);
        Ok(Some((files, truncated)))
    }
}

fn parse_numstat(output: &str) -> Result<HashMap<&str, Counts>> {
    let mut stats = HashMap::new();
    let mut rows = output.split_terminator('\0');
    while let Some(record) = rows.next() {
        let mut columns = record.splitn(3, '\t');
        let added = columns.next().ok_or_else(invalid)?.parse().ok();
        let deleted = columns.next().ok_or_else(invalid)?.parse().ok();
        let mut path = columns.next().ok_or_else(invalid)?;
        if path.is_empty() {
            rows.next().ok_or_else(invalid)?;
            path = rows.next().ok_or_else(invalid)?;
        }
        stats.insert(path, (added, deleted));
    }
    Ok(stats)
}

fn invalid() -> RpcError {
    RpcError::io("Invalid Git diff record")
}
