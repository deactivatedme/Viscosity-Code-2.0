//! Agent event retention and archival (ARCHITECTURE 12.2). A background pass moves stored
//! events that the policy names out of the store: each session's pruned events are appended
//! to its compressed archive under the data directory, written and synced before the delete
//! transaction, so a crash between the two leaves events in both places, never in neither.
use super::{Host, Result, lock, store_error};
use flate2::{Compression, read::MultiGzDecoder, write::GzEncoder};
use serde_json::{Value, json};
use std::{
    fs,
    io::{self, BufRead, BufReader, Write},
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use vc_protocol::*;
use vc_store::{RetentionPolicy, StoredEvent};

/// How often the pass runs after the first one at start.
const PASS_EVERY: Duration = Duration::from_secs(10 * 60);
/// The most events one pass moves, so a large backlog never holds the store for long.
pub(crate) const PASS_BUDGET: usize = if cfg!(test) { 4 } else { 5_000 };
/// The most archived events one `agents.archive` reply carries, and the most bytes.
const READ_LIMIT: usize = 50_000;
const READ_BYTES: usize = if cfg!(test) { 4096 } else { 32 << 20 };

/// What one pass did.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Pass {
    pub sessions: usize,
    pub events: usize,
}

pub(crate) fn archive_path(data_dir: &Path, session: &str) -> PathBuf {
    data_dir
        .join("archive")
        .join("agent-events")
        .join(format!("{session}.jsonl.gz"))
}

/// Appends `events` as one more gzip member: the existing file is streamed into a temporary
/// file, the new member is written after it, and the temporary file is synced and renamed
/// over the archive, then the directory is synced. Memory stays bounded by one member's
/// buffers; the copy still reads the whole archive once per pass.
fn append(path: &Path, events: &[StoredEvent]) -> io::Result<()> {
    let directory = path
        .parent()
        .ok_or_else(|| io::Error::other("Archive path has no directory"))?;
    fs::create_dir_all(directory)?;
    let mut file = tempfile::NamedTempFile::new_in(directory)?;
    match fs::File::open(path) {
        Ok(mut existing) => {
            io::copy(&mut existing, file.as_file_mut())?;
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    let mut member = GzEncoder::new(
        io::BufWriter::new(file.as_file_mut()),
        Compression::default(),
    );
    for event in events {
        writeln!(
            member,
            "{{\"seq\":{},\"ts\":{},\"event\":{}}}",
            event.seq,
            serde_json::to_string(&event.ts)?,
            event.payload
        )?;
    }
    member.finish()?.flush()?;
    file.as_file().sync_all()?;
    file.persist(path).map_err(|error| error.error)?;
    #[cfg(unix)]
    fs::File::open(directory)?.sync_all()?;
    Ok(())
}

#[cfg(test)]
pub(crate) fn append_for_test(path: &Path, events: &[StoredEvent]) {
    append(path, events).unwrap();
}

impl Host {
    fn retention_policy(&self) -> Result<(Option<String>, Option<u64>)> {
        let user = lock(&self.store)?.get_all("user").map_err(store_error)?;
        let read = |key: &str| {
            user.get(key)
                .and_then(Value::as_u64)
                .filter(|&value| value > 0)
        };
        let before = read(AGENT_EVENT_RETENTION_DAYS)
            .map(|days| days.min(AGENT_EVENT_RETENTION_DAYS_RANGE.1))
            .map(|days| {
                (chrono::Utc::now() - chrono::Duration::days(days as i64))
                    .to_rfc3339_opts(chrono::SecondsFormat::Nanos, true)
            });
        let max = read(AGENT_EVENTS_PER_SESSION).map(|max| {
            max.clamp(
                AGENT_EVENTS_PER_SESSION_RANGE.0,
                AGENT_EVENTS_PER_SESSION_RANGE.1,
            )
        });
        Ok((before, max))
    }

    /// One bounded pass: archives and deletes what the policy names, then removes the
    /// archives of sessions that were deleted.
    pub(crate) fn event_retention_pass(&self) -> Result<Pass> {
        let (before, max_events) = self.retention_policy()?;
        let found = lock(&self.store)?
            .retention_candidates(RetentionPolicy {
                before: before.as_deref(),
                max_events,
                budget: PASS_BUDGET,
            })
            .map_err(store_error)?;
        let mut pass = Pass::default();
        for (session, events) in found {
            // Written and synced before anything is deleted.
            append(&archive_path(&self.data_dir, &session), &events)?;
            let seqs: Vec<u64> = events.iter().map(|event| event.seq).collect();
            let deleted = lock(&self.store)?
                .retention_delete(&session, &seqs)
                .map_err(store_error)?;
            if deleted > 0 {
                pass.sessions += 1;
                pass.events += deleted;
            }
        }
        let directory = self.data_dir.join("archive").join("agent-events");
        if let Ok(entries) = fs::read_dir(&directory) {
            let sessions = lock(&self.store)?
                .agent_session_ids()
                .map_err(store_error)?;
            for entry in entries.flatten() {
                let name = entry.file_name();
                let Some(session) = name
                    .to_str()
                    .and_then(|name| name.strip_suffix(".jsonl.gz"))
                else {
                    continue;
                };
                if !sessions.contains(session)
                    && let Err(error) = fs::remove_file(entry.path())
                {
                    tracing::warn!(%error, session, "Could not remove the archive of a deleted session");
                }
            }
        }
        Ok(pass)
    }

    pub(super) fn watch_event_retention(host: &Arc<Self>) {
        let weak = Arc::downgrade(host);
        tokio::spawn(async move {
            loop {
                let Some(host) = weak.upgrade() else { break };
                match tokio::task::spawn_blocking(move || host.event_retention_pass()).await {
                    Ok(Ok(Pass { events: 0, .. })) => {}
                    Ok(Ok(pass)) => tracing::info!(
                        sessions = pass.sessions,
                        events = pass.events,
                        "Agent event retention archived events"
                    ),
                    Ok(Err(error)) => tracing::warn!(%error, "Agent event retention failed"),
                    Err(_) => break,
                }
                tokio::time::sleep(PASS_EVERY).await;
            }
        });
    }

    pub(super) fn agents_archive(&self, params: AgentArchiveParams) -> Result<AgentArchive> {
        let session = lock(&self.store)?
            .agent_session(&params.session_id)
            .map_err(store_error)?
            .ok_or_else(|| RpcError::not_found("Unknown agent session"))?;
        let file = match fs::File::open(archive_path(&self.data_dir, &session.id)) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Ok(AgentArchive {
                    content: String::new(),
                    count: 0,
                    truncated: false,
                });
            }
            Err(error) => return Err(error.into()),
        };
        // A pass that stopped between its archive and its delete wrote some events twice.
        let mut seen = std::collections::HashSet::new();
        let mut content = String::new();
        let mut truncated = false;
        for line in BufReader::new(MultiGzDecoder::new(file)).lines() {
            let line = line?;
            let seq = serde_json::from_str::<Value>(&line)
                .ok()
                .and_then(|entry| entry["seq"].as_u64())
                .ok_or_else(|| RpcError::io("The session's archive holds an unreadable entry"))?;
            if seen.contains(&seq) {
                continue;
            }
            // One reply stays bounded in events and in bytes: the oldest are sent.
            if seen.len() == READ_LIMIT || content.len() + line.len() + 1 > READ_BYTES {
                truncated = true;
                break;
            }
            seen.insert(seq);
            content.push_str(&line);
            content.push('\n');
        }
        Ok(AgentArchive {
            content,
            count: seen.len() as u64,
            truncated,
        })
    }
}

/// Settings validation: 0 keeps everything; otherwise the stated range.
pub(crate) fn validate_setting(scope: &str, key: &str, value: &Value) -> Result<()> {
    let (min, max) = match key {
        AGENT_EVENT_RETENTION_DAYS => (1, AGENT_EVENT_RETENTION_DAYS_RANGE.1),
        AGENT_EVENTS_PER_SESSION => AGENT_EVENTS_PER_SESSION_RANGE,
        _ => return Ok(()),
    };
    if scope == "user"
        && value
            .as_u64()
            .is_some_and(|value| value == 0 || (min..=max).contains(&value))
    {
        Ok(())
    } else {
        Err(RpcError::invalid_params(format!(
            "{key} is a user setting: 0 keeps every event, otherwise a whole number from {min} to {max}"
        ))
        .with_details(json!({"min": min, "max": max})))
    }
}
