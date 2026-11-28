use crate::command::{Result, utf8};
use vc_protocol::{GitStatus, GitStatusFile, RpcError};

#[derive(Default)]
pub(crate) struct Status {
    pub branch: Option<String>,
    pub upstream: Option<String>,
    pub ahead: Option<u32>,
    pub behind: Option<u32>,
    pub has_commits: bool,
    pub files: Vec<GitStatusFile>,
}

impl Status {
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        let mut status = Self::default();
        let mut records = utf8(bytes)?.split_terminator('\0');
        while let Some(record) = records.next() {
            if let Some(header) = record.strip_prefix("# ") {
                status.header(header);
                continue;
            }
            if let Some(path) = record.strip_prefix("? ") {
                status.files.push(GitStatusFile {
                    path: path.into(),
                    orig_path: None,
                    index: ".".into(),
                    worktree: "?".into(),
                    conflicted: false,
                    untracked: true,
                });
                continue;
            }
            let (fields, conflicted, orig_path) = match record.as_bytes().first() {
                Some(b'1') => (9, false, None),
                Some(b'2') => (10, false, Some(records.next().ok_or_else(invalid)?.into())),
                Some(b'u') => (11, true, None),
                _ => return Err(invalid()),
            };
            let parts: Vec<_> = record.splitn(fields, ' ').collect();
            let xy = parts.get(1).ok_or_else(invalid)?.as_bytes();
            let [index, worktree] = xy else {
                return Err(invalid());
            };
            status.files.push(GitStatusFile {
                path: parts.get(fields - 1).ok_or_else(invalid)?.to_string(),
                orig_path,
                index: (if conflicted {
                    'U'
                } else if *index == b'T' {
                    'M'
                } else {
                    char::from(*index)
                })
                .to_string(),
                worktree: (if conflicted {
                    'U'
                } else {
                    match *worktree {
                        b'.' => '.',
                        b'D' => 'D',
                        _ => 'M',
                    }
                })
                .to_string(),
                conflicted,
                untracked: false,
            });
        }
        Ok(status)
    }

    fn header(&mut self, header: &str) {
        if let Some(head) = header.strip_prefix("branch.head ") {
            if head != "(detached)" {
                self.branch = Some(head.into());
            }
        } else if let Some(upstream) = header.strip_prefix("branch.upstream ") {
            self.upstream = Some(upstream.into());
        } else if let Some(oid) = header.strip_prefix("branch.oid ") {
            self.has_commits = oid != "(initial)";
        } else if let Some(counts) = header.strip_prefix("branch.ab ")
            && let Some((ahead, behind)) = counts.split_once(' ')
        {
            self.ahead = ahead.strip_prefix('+').and_then(|count| count.parse().ok());
            self.behind = behind
                .strip_prefix('-')
                .and_then(|count| count.parse().ok());
        }
    }
}

impl From<Status> for GitStatus {
    fn from(status: Status) -> Self {
        Self {
            branch: status.branch,
            files: status.files,
        }
    }
}

fn invalid() -> RpcError {
    RpcError::io("Invalid Git porcelain status record")
}
