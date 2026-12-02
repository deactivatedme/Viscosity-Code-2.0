//! `agents.overview` and its compact change event.
use super::{Host, Result, agents, emit, lock, store_error};
use std::{
    collections::{BTreeSet, HashMap},
    path::Path,
    sync::Arc,
    time::Duration,
};
use tokio::sync::broadcast::error::RecvError;
use vc_protocol::*;

pub(super) const OVERVIEW_CHANGED: &str = "agents.overviewChanged";
/// Changes are gathered this long into one event.
const COALESCE: Duration = Duration::from_millis(250);
/// Changed files listed per row; the row says when there are more.
const FILES: usize = 100;
const PAGE: u32 = 50;
/// Rows one `ids` lookup may name; a client asks for more in several calls.
pub(super) const MAX_IDS: usize = 200;

impl Host {
    pub(super) fn agents_overview(&self, params: AgentOverviewParams) -> Result<AgentOverview> {
        if params.ids.as_ref().is_some_and(|ids| ids.len() > MAX_IDS) {
            return Err(RpcError::invalid_params(format!(
                "Ask for at most {MAX_IDS} overview rows at once"
            )));
        }
        let (items, has_more) = lock(&self.store)?
            .agent_overview(&vc_store::OverviewQuery {
                before: params.before,
                before_id: params.before_id,
                limit: params.limit.unwrap_or(PAGE),
                ids: params.ids,
                workspace_id: params.workspace_id,
            })
            .map_err(store_error)?;
        let environment = agents::environment();
        let paths = lock(&self.paths)?.clone();
        let git = vc_git::Git::default();
        let mut descriptors = HashMap::new();
        // One bounded `git diff` (and untracked listing) per directory and base on the page.
        let mut diffs: HashMap<(String, String), Option<AgentFiles>> = HashMap::new();
        let rows = items
            .into_iter()
            .map(|item| {
                let mut row = item.row;
                if row.source == AgentSource::Devin {
                    return row;
                }
                let descriptor = descriptors
                    .entry(row.adapter_id.clone())
                    .or_insert_with(|| self.agents.descriptor(&row.adapter_id).ok());
                if let Some(descriptor) = descriptor {
                    row.adapter_name = Some(descriptor.name.clone());
                    row.integration = Some(descriptor.kind.clone());
                }
                row.environment.clone_from(&environment);
                if let Some((dir, base)) = item.diff {
                    row.files = diffs
                        .entry((dir.clone(), base.clone()))
                        .or_insert_with(|| {
                            match git.diff_stat(Path::new(&dir), &base, &paths, FILES) {
                                Ok(found) => found.map(|(files, truncated)| AgentFiles {
                                    root: dir,
                                    base,
                                    files,
                                    truncated,
                                }),
                                Err(error) => {
                                    tracing::debug!(code = ?error.code, "Changed files not read");
                                    None
                                }
                            }
                        })
                        .clone();
                }
                row
            })
            .collect();
        Ok(AgentOverview { rows, has_more })
    }

    /// Turns the events that change an overview row into one compact `agents.overviewChanged`
    /// at most every `COALESCE`, so a dashboard reads only those rows again and never polls.
    pub(super) fn watch_overview(host: &Arc<Self>) {
        let weak = Arc::downgrade(host);
        let mut events = host.subscribe();
        tokio::spawn(async move {
            let mut ids = BTreeSet::new();
            let mut missions = BTreeSet::new();
            let mut arenas = BTreeSet::new();
            let mut reload = false;
            let mut deadline = None;
            loop {
                let received = match deadline {
                    // `None`: the gathering time is over.
                    Some(at) => tokio::time::timeout_at(at, events.recv()).await.ok(),
                    None => Some(events.recv().await),
                };
                match received {
                    Some(Ok(envelope)) => {
                        changed(&envelope, &mut ids, &mut missions, &mut arenas);
                        if deadline.is_none()
                            && !(ids.is_empty() && missions.is_empty() && arenas.is_empty())
                        {
                            deadline = Some(tokio::time::Instant::now() + COALESCE);
                        }
                    }
                    // This watcher missed changes: every dashboard reads the overview again.
                    Some(Err(RecvError::Lagged(_))) => {
                        reload = true;
                        deadline.get_or_insert_with(tokio::time::Instant::now);
                    }
                    Some(Err(RecvError::Closed)) => break,
                    None => {
                        deadline = None;
                        let Some(host) = weak.upgrade() else { break };
                        emit(
                            &host.events,
                            OVERVIEW_CHANGED,
                            AgentOverviewChanged {
                                ids: std::mem::take(&mut ids).into_iter().collect(),
                                mission_ids: std::mem::take(&mut missions).into_iter().collect(),
                                arena_ids: std::mem::take(&mut arenas).into_iter().collect(),
                                reload: std::mem::take(&mut reload),
                            },
                        );
                    }
                }
            }
        });
    }
}

/// The rows an event changes. Streamed text (no `seq`) changes nothing the overview shows.
fn changed(
    envelope: &EventEnvelope,
    ids: &mut BTreeSet<String>,
    missions: &mut BTreeSet<String>,
    arenas: &mut BTreeSet<String>,
) {
    let payload = &envelope.payload;
    let text = |value: &serde_json::Value| value.as_str().map(str::to_owned);
    match envelope.event.as_str() {
        "agents.event" if !payload["seq"].is_null() => ids.extend(text(&payload["sessionId"])),
        "agents.sessionChanged" => ids.extend(text(&payload["session"]["id"])),
        "missions.taskChanged" => {
            ids.extend(text(&payload["task"]["sessionId"]));
            ids.extend(text(&payload["task"]["reviewSessionId"]));
        }
        "missions.changed" => missions.extend(text(&payload["mission"]["id"])),
        // Contestant results, picks and merges are stored after the contestant's turn.
        "arena.changed" => arenas.extend(text(&payload["arenaId"])),
        "devin.sessionChanged" => {
            let session = &payload["session"];
            if let (Some(account), Some(id)) =
                (session["accountId"].as_str(), session["sessionId"].as_str())
            {
                ids.insert(format!("devin:{account}:{id}"));
            }
        }
        _ => {}
    }
}
