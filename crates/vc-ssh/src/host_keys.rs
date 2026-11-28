use crate::diagnostic::{Result, failure};
use russh::keys::{
    PublicKey, PublicKeyOrCertificate, ssh_key::HashAlg, ssh_key::known_hosts::KnownHosts,
};
use std::{
    io::{self, Write},
    path::{Path, PathBuf},
    sync::Arc,
};
use vc_protocol::AcceptHostKey;

#[derive(Clone)]
pub struct KnownKeys {
    managed: PathBuf,
    user: Option<PathBuf>,
    mutation: Arc<tokio::sync::Mutex<()>>,
}

impl KnownKeys {
    pub fn new(data: &Path, home: Option<&Path>) -> Self {
        Self {
            managed: data.join("known_hosts"),
            user: home.map(|home| home.join(".ssh/known_hosts")),
            mutation: Arc::default(),
        }
    }

    pub async fn check(
        &self,
        host: &str,
        port: u16,
        presented: &PublicKeyOrCertificate,
        accept: Option<&AcceptHostKey>,
    ) -> Result<()> {
        let _guard = self.mutation.lock().await;
        if presented.certificate().is_some() {
            return Err(failure(
                "protocol",
                "OpenSSH host certificates are not supported",
            ));
        }
        let key = presented.public_key();
        let sha = fingerprint(&key);
        for path in [Some(&self.managed), self.user.as_ref()]
            .into_iter()
            .flatten()
        {
            let contents = read(path).await?;
            let entries = entries(&contents, host, port)?;
            if entries
                .iter()
                .any(|entry| entry.revoked && entry.key.key_data() == key.key_data())
            {
                return Err(mismatch(path, path == &self.managed, &sha, &entries));
            }
            if entries
                .iter()
                .any(|entry| !entry.revoked && entry.key.key_data() == key.key_data())
            {
                return Ok(());
            }
            if !entries.is_empty() {
                return Err(mismatch(path, path == &self.managed, &sha, &entries));
            }
        }
        if let Some(accept) = accept.filter(|choice| choice.fingerprint_sha256 == sha) {
            if accept.remember {
                let mut contents = read(&self.managed).await?;
                if !contents.is_empty() && !contents.ends_with('\n') {
                    contents.push('\n');
                }
                contents.push_str(&format!(
                    "{} {}\n",
                    host_field(host, port),
                    key.to_openssh()
                        .map_err(|error| failure("protocol", error.to_string()))?
                ));
                replace(&self.managed, contents).await?;
            }
            return Ok(());
        }
        let mut error = failure("host_key_unknown", format!("{host}:{port} presented {sha}"));
        error.0.extra.key_type = Some(key.algorithm().to_string());
        error.0.extra.fingerprint_sha256 = Some(sha);
        Err(error)
    }

    pub async fn forget(&self, host: &str, port: u16) -> Result<()> {
        let _guard = self.mutation.lock().await;
        let contents = read(&self.managed).await?;
        let field = host_field(host, port);
        let mut output = String::new();
        for line in contents.lines() {
            if let Some((hosts, key)) = line.split_once(char::is_whitespace) {
                let next = hosts
                    .split(',')
                    .filter(|entry| !entry.eq_ignore_ascii_case(&field))
                    .collect::<Vec<_>>()
                    .join(",");
                if next.is_empty() {
                    continue;
                }
                output.push_str(&next);
                output.push(' ');
                output.push_str(key);
            } else {
                output.push_str(line);
            }
            output.push('\n');
        }
        if contents != output {
            replace(&self.managed, output).await?;
        }
        Ok(())
    }
}

fn fingerprint(key: &PublicKey) -> String {
    key.fingerprint(HashAlg::Sha256).to_string()
}

fn host_field(host: &str, port: u16) -> String {
    if port == 22 {
        host.to_lowercase()
    } else {
        format!("[{}]:{port}", host.to_lowercase())
    }
}

struct Entry {
    line: u32,
    key: PublicKey,
    revoked: bool,
}

fn entries(contents: &str, host: &str, port: u16) -> Result<Vec<Entry>> {
    use russh::keys::ssh_key::known_hosts::{HostPatterns, Marker};
    let needle = host_field(host, port);
    let mut output = Vec::new();
    for (line, raw) in contents.lines().enumerate() {
        let mut parsed = KnownHosts::new(raw);
        let Some(Ok(entry)) = parsed.next() else {
            continue;
        };
        let matched = match entry.host_patterns() {
            HostPatterns::Patterns(patterns) => {
                let mut hit = false;
                for pattern in patterns {
                    if let Some(negated) = pattern.strip_prefix('!') {
                        if pattern_matches(negated, &needle) {
                            hit = false;
                            break;
                        }
                    } else if pattern_matches(pattern, &needle) {
                        hit = true;
                    }
                }
                hit
            }
            HostPatterns::HashedName { salt, hash } => {
                use hmac::{Hmac, Mac};
                Hmac::<sha1::Sha1>::new_from_slice(salt).is_ok_and(|mut mac| {
                    mac.update(needle.as_bytes());
                    mac.verify_slice(hash).is_ok()
                })
            }
        };
        if matched && entry.marker() != Some(&Marker::CertAuthority) {
            output.push(Entry {
                line: (line + 1) as u32,
                key: entry.public_key().clone(),
                revoked: entry.marker() == Some(&Marker::Revoked),
            });
        }
    }
    Ok(output)
}

fn pattern_matches(pattern: &str, needle: &str) -> bool {
    let mut source = needle.as_bytes();
    let mut pattern = pattern.as_bytes();
    let mut retry = None;
    while let Some(&next) = source.first() {
        match pattern.first() {
            Some(b'*') => {
                pattern = &pattern[1..];
                retry = Some((source, pattern));
            }
            Some(c) if *c == b'?' || c.eq_ignore_ascii_case(&next) => {
                source = &source[1..];
                pattern = &pattern[1..];
            }
            _ => match retry {
                Some((start, after)) if !start.is_empty() => {
                    source = &start[1..];
                    pattern = after;
                    retry = Some((source, after));
                }
                _ => return false,
            },
        }
    }
    pattern.iter().all(|c| *c == b'*')
}

fn mismatch(
    path: &Path,
    managed: bool,
    presented: &str,
    entries: &[Entry],
) -> crate::diagnostic::Failure {
    let mut error = failure(
        "host_key_mismatch",
        format!(
            "Presented {presented}. Known entry in {}:{}",
            path.display(),
            entries[0].line
        ),
    );
    error.0.extra.fingerprint_presented = Some(presented.to_owned());
    error.0.extra.fingerprints_known = Some(
        entries
            .iter()
            .map(|entry| fingerprint(&entry.key))
            .collect(),
    );
    error.0.extra.source_file = Some(path.to_string_lossy().into_owned());
    error.0.extra.line = Some(entries[0].line);
    error.0.extra.managed = Some(managed);
    if !managed {
        error.0.suggestion =
            "Verify the new key and correct your OpenSSH known_hosts file yourself.".into();
    }
    error
}

async fn read(path: &Path) -> Result<String> {
    match tokio::fs::read_to_string(path).await {
        Ok(contents) => Ok(contents),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(String::new()),
        Err(error) => Err(error.into()),
    }
}

async fn replace(path: &Path, contents: String) -> Result<()> {
    let path = path.to_path_buf();
    tokio::task::spawn_blocking(move || {
        let parent = path
            .parent()
            .ok_or_else(|| failure("protocol", "Invalid known_hosts path"))?;
        let mut temp = tempfile::NamedTempFile::new_in(parent)?;
        temp.write_all(contents.as_bytes())?;
        temp.as_file().sync_all()?;
        temp.persist(path).map_err(|error| error.error)?;
        Ok(())
    })
    .await
    .map_err(|error| failure("protocol", error.to_string()))?
}
