use crate::{Limits, Result};
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    path::{Component, Path, PathBuf},
};
use vc_git::Git;
use vc_protocol::{CheckpointChange, RpcError};

const EXCLUDED: &[&str] = &[
    ".git",
    "node_modules",
    "target",
    "dist",
    ".venv",
    "__pycache__",
];
const MAX_LIST: usize = 64 * 1024 * 1024;
pub(crate) const BLOB_LIMIT: usize = 1024 * 1024 * 1024;

pub(crate) fn safe_relative(path: &str) -> bool {
    !path.is_empty()
        && !path.contains(['\0', '\\'])
        && Path::new(path).components().all(|part| {
            matches!(part, Component::Normal(name)
            if !EXCLUDED.iter().any(|entry| name.eq_ignore_ascii_case(entry)))
        })
}
fn text(bytes: Vec<u8>) -> Result<String> {
    String::from_utf8(bytes).map_err(|_| RpcError::unsupported("Checkpoint paths must be UTF-8"))
}
pub(crate) struct Shadow<'a> {
    pub root: &'a Path,
    pub git: &'a Git,
    pub path: PathBuf,
}

impl Shadow<'_> {
    pub fn run(&self, args: &[&str], limit: usize) -> Result<Vec<u8>> {
        let (bytes, truncated) = self.git.shadow(self.root, &self.path, args, limit)?;
        if truncated {
            Err(RpcError::too_large(
                "Checkpoint Git output exceeded its limit",
            ))
        } else {
            Ok(bytes)
        }
    }
    pub fn hash(&self, args: &[&str]) -> Result<String> {
        Ok(text(self.run(args, 1024)?)?.trim().into())
    }
    pub fn init(&self) -> Result<()> {
        fs::create_dir_all(self.path.join("objects/info"))?;
        fs::create_dir_all(self.path.join("objects/pack"))?;
        fs::create_dir_all(self.path.join("refs/heads"))?;
        fs::write(
            self.path.join("HEAD"),
            "ref: refs/heads/viscosity-checkpoints\n",
        )?;
        fs::write(
            self.path.join("config"),
            "[core]\nrepositoryformatversion = 0\nbare = true\n",
        )?;
        fs::create_dir_all(self.path.join("info"))?;
        fs::write(
            self.path.join("info/attributes"),
            "* -text -ident -filter -working-tree-encoding\n",
        )?;
        Ok(())
    }
    pub fn excludes(&self, limits: &Limits) -> Result<()> {
        let mut rules = limits.exclude.join("\n");
        for directory in EXCLUDED {
            rules.push('\n');
            rules.push_str(directory);
            rules.push('/');
        }
        if let Some(managed) = limits.managed.as_deref() {
            rules.push_str("\n/");
            for character in managed.chars() {
                if matches!(character, '*' | '?' | '[' | ']' | '\\' | ' ') {
                    rules.push('\\');
                }
                rules.push(character);
            }
            rules.push('/');
        }
        rules.push('\n');
        fs::write(self.path.join("info/exclude"), rules)?;
        Ok(())
    }
    pub fn scan(&self, limits: &Limits) -> Result<Vec<String>> {
        let output = text(self.run(
            &["ls-files", "--others", "--exclude-standard", "-z"],
            MAX_LIST,
        )?)?;
        let mut paths = Vec::new();
        let mut size = 0_u64;
        for path in output.split_terminator('\0') {
            if !limits.includes(path) {
                continue;
            }
            let metadata = fs::symlink_metadata(self.root.join(path))?;
            if !metadata.is_file() {
                continue;
            }
            size = size.saturating_add(metadata.len());
            paths.push(path.to_owned());
        }
        if paths.len() > limits.files as usize || size > limits.bytes {
            return Err(RpcError::too_large("Workspace exceeds checkpoint snapshot limits")
                .with_details(serde_json::json!({"files":paths.len(),"bytes":size,"maxFiles":limits.files,"maxBytes":limits.bytes})));
        }
        Ok(paths)
    }
    fn list_file(
        &self,
        paths: impl IntoIterator<Item = impl AsRef<str>>,
    ) -> Result<tempfile::NamedTempFile> {
        let mut file = tempfile::NamedTempFile::new_in(&self.path)?;
        for path in paths {
            file.write_all(path.as_ref().as_bytes())?;
            file.write_all(&[0])?;
        }
        file.flush()?;
        Ok(file)
    }
    pub fn tree(&self, paths: &[String]) -> Result<String> {
        self.run(&["read-tree", "--empty"], 1024)?;
        if !paths.is_empty() {
            let list = self.list_file(paths)?;
            let path = list
                .path()
                .to_str()
                .ok_or_else(|| RpcError::unsupported("Checkpoint path must be UTF-8"))?;
            self.run(
                &[
                    "add",
                    "-A",
                    "--pathspec-file-nul",
                    &format!("--pathspec-from-file={path}"),
                ],
                4096,
            )?;
        }
        self.hash(&["write-tree"])
    }
    pub fn ignored(&self, paths: &[CheckpointChange]) -> Result<Vec<String>> {
        if paths.is_empty() {
            return Ok(vec![]);
        }
        let file = self.list_file(paths.iter().map(|entry| format!("./{}", entry.path)))?;
        let (data, truncated) = self.git.shadow_process(
            self.root,
            &self.path,
            &["check-ignore", "--no-index", "-z", "--stdin"],
            MAX_LIST,
            Some(file.path()),
            true,
        )?;
        if truncated {
            return Err(RpcError::too_large("Ignored path output is too large"));
        }
        Ok(text(data)?
            .split_terminator('\0')
            .map(|path| path.strip_prefix("./").unwrap_or(path).to_owned())
            .collect())
    }
    pub fn diff(&self, base: &str, head: &str) -> Result<Vec<CheckpointChange>> {
        let status = text(self.run(
            &[
                "diff",
                "--no-ext-diff",
                "--no-textconv",
                "--name-status",
                "--no-renames",
                "-z",
                base,
                head,
                "--",
            ],
            MAX_LIST,
        )?)?;
        let stats = text(self.run(
            &[
                "diff",
                "--no-ext-diff",
                "--no-textconv",
                "--numstat",
                "--no-renames",
                "-z",
                base,
                head,
                "--",
            ],
            MAX_LIST,
        )?)?;
        let by_file: BTreeMap<_, _> = stats
            .split_terminator('\0')
            .filter_map(|item| {
                let mut columns = item.splitn(3, '\t');
                Some((
                    columns.nth(2)?,
                    item.splitn(3, '\t')
                        .take(2)
                        .map(|n| n.parse::<u32>().ok())
                        .collect::<Vec<_>>(),
                ))
            })
            .collect();
        let mut files = Vec::new();
        let mut entries = status.split_terminator('\0');
        while let (Some(status), Some(path)) = (entries.next(), entries.next()) {
            let columns = by_file.get(path).map(Vec::as_slice).unwrap_or(&[]);
            files.push(CheckpointChange {
                path: path.into(),
                status: status.into(),
                additions: columns.first().copied().flatten(),
                deletions: columns.get(1).copied().flatten(),
                binary: columns == [None, None],
            });
        }
        Ok(files)
    }
    pub fn blob(&self, tree: &str, path: &str) -> Result<Option<(Vec<u8>, bool)>> {
        let data = text(self.run(&["ls-tree", "-z", tree, "--", path], 4096)?)?;
        let Some((meta, found)) = data
            .strip_suffix('\0')
            .and_then(|line| line.split_once('\t'))
        else {
            return Ok(None);
        };
        if found != path {
            return Ok(None);
        }
        let mut columns = meta.split_whitespace();
        let mode = columns.next().unwrap_or("");
        let kind = columns.next().unwrap_or("");
        let id = columns.next().unwrap_or("");
        if kind != "blob" || !matches!(mode, "100644" | "100755") {
            return Err(RpcError::conflict("Checkpoint path is not a regular file"));
        }
        Ok(Some((
            self.run(&["cat-file", "blob", id], BLOB_LIMIT)?,
            mode == "100755",
        )))
    }
}
