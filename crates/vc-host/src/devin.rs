//! Devin cloud sessions: the host methods and the poller. The work runs in Devin's cloud;
//! this host only asks Devin's REST API and keeps what it answered.
use super::{DEVIN_CHANGED, Host, Result, emit, lock, store_error};
use serde_json::json;
use std::{
    collections::HashMap,
    future::Future,
    sync::{Arc, atomic::Ordering},
    time::{Duration, Instant},
};
use vc_protocol::*;
use vc_providers::ProviderError;

/// The vendor publishes no rate limit; its examples (unverified) sleep 10 to 15 seconds.
pub(super) const INTERVAL_MS: u64 = 15_000;
const MAX_BACKOFF: Duration = Duration::from_secs(300);
const MAX_TEXT: usize = 64 * 1024;

/// `https://github.com/{owner}/{repo}/issues/{number}` and nothing else.
fn github_issue(url: &str) -> bool {
    let name = |part: &str| {
        !part.is_empty()
            && part != "."
            && part != ".."
            && part
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    };
    let Some(path) = url.strip_prefix("https://github.com/") else {
        return false;
    };
    match path.split('/').collect::<Vec<_>>()[..] {
        [owner, repo, "issues", number] => {
            name(owner)
                && name(repo)
                && number.len() <= 10
                && !number.starts_with('0')
                && !number.is_empty()
                && number.bytes().all(|b| b.is_ascii_digit())
        }
        _ => false,
    }
}
fn text(value: &str, what: &str) -> Result<()> {
    if value.trim().is_empty() || value.len() > MAX_TEXT {
        return Err(RpcError::invalid_params(format!(
            "Enter {what} of up to {MAX_TEXT} bytes"
        )));
    }
    Ok(())
}
/// Whether a tracked session differs from what was stored, apart from when it was polled
/// and from the structured output, which is not stored and so cannot be compared.
fn changed(before: &DevinSession, after: &DevinSession) -> bool {
    let mut before = before.clone();
    before.polled_at.clone_from(&after.polled_at);
    before
        .structured_output
        .clone_from(&after.structured_output);
    serde_json::to_value(before).ok() != serde_json::to_value(after).ok()
}

/// When a session that failed to poll is asked again.
#[derive(Default)]
pub(super) struct Backoff {
    sessions: HashMap<String, (u32, Instant)>,
    /// A rate limit applies to the account's key, so every session of that account waits.
    accounts: HashMap<String, Instant>,
}

impl Host {
    fn devin_wait<T>(
        &self,
        call: impl Future<Output = std::result::Result<T, ProviderError>>,
    ) -> Result<T> {
        tokio::runtime::Handle::current()
            .block_on(call)
            .map_err(vc_providers::devin::rpc)
    }
    /// Conformance testing only (see `Accounts::devin_redirect`): a loopback endpoint in
    /// place of Devin's host, and the polling interval.
    pub fn devin_endpoint(&self, base: &str, interval: Duration) -> Result<()> {
        self.accounts.devin_redirect(base)?;
        let millis = u64::try_from(interval.as_millis()).unwrap_or(INTERVAL_MS);
        self.devin_interval.store(millis.max(10), Ordering::Relaxed);
        Ok(())
    }
    /// Keeps the vendor's answer for a tracked session and tells clients when it changed.
    /// `asked_at` is when the request was sent: an answer older than the stored one is dropped.
    fn devin_record(&self, seen: DevinSession, asked_at: &str) -> Result<DevinSession> {
        let (before, after) = {
            let store = lock(&self.store)?;
            let Some(before) = store
                .devin_session(&seen.account_id, &seen.session_id)
                .map_err(store_error)?
            else {
                return Ok(seen);
            };
            (
                before,
                store
                    .devin_track(&seen, false, asked_at)
                    .map_err(store_error)?,
            )
        };
        // The structured output is not kept here: it travels with the answer it came in.
        let after = DevinSession {
            structured_output: seen.structured_output,
            ..after
        };
        if changed(&before, &after) {
            emit(
                &self.events,
                DEVIN_CHANGED,
                DevinSessionChanged {
                    session: after.clone(),
                },
            );
        }
        Ok(after)
    }

    pub(super) fn devin_info(&self, _: Empty) -> Result<DevinInfo> {
        Ok(DevinInfo {
            kind: DEVIN_KIND.into(),
            environment: DEVIN_ENVIRONMENT.into(),
            manifest: devin_manifest(),
        })
    }
    pub(super) fn devin_create(&self, mut req: DevinCreate) -> Result<DevinSession> {
        let account = self.accounts.get(&req.account_id)?;
        text(&req.prompt, "a prompt")?;
        req.title = req
            .title
            .map(|title| title.trim().to_owned())
            .filter(|title| !title.is_empty());
        if req
            .title
            .as_ref()
            .is_some_and(|title| title.len() > 200 || title.chars().any(char::is_control))
        {
            return Err(RpcError::invalid_params(
                "Enter a title of up to 200 bytes without control characters",
            ));
        }
        if req
            .max_acu_limit
            .is_some_and(|limit| !limit.is_finite() || limit <= 0.0)
        {
            return Err(RpcError::invalid_params(
                "The ACU limit must be a positive number",
            ));
        }
        if let Some(issue) = &req.issue_url {
            if !github_issue(issue) {
                return Err(RpcError::invalid_params(
                    "Enter a GitHub issue URL like https://github.com/owner/repository/issues/123",
                ));
            }
            // The user saw the prompt; it has to be the one that names the issue.
            if !req.prompt.contains(issue.as_str()) {
                return Err(RpcError::invalid_params(
                    "The prompt must contain the issue URL",
                ));
            }
        }
        let client = self.accounts.devin(&req.account_id)?;
        if !req.confirm {
            return Err(RpcError::permission_denied(format!(
                "Starting a Devin session spends the Devin allowance of the account \"{}\". Confirm to start it.",
                account.alias
            ))
            .with_details(json!({
                "devinSpend": { "accountId": account.id, "alias": account.alias }
            })));
        }
        let asked_at = vc_store::now();
        let mut seen = self.devin_wait(client.create(&req))?;
        seen.prompt = Some(req.prompt);
        // audit-security: write the audit_log record here (actor `user`, action
        // `devin.createSession`, subject the account, decision `confirmed`, detail the vendor
        // session id). The table does not exist yet; until then the confirmation is kept as
        // `devin_sessions.confirmed_at` and in this log line.
        tracing::info!(
            account = %account.id,
            session = %seen.session_id,
            "Devin session started after the user confirmed spending the account's allowance"
        );
        let stored = lock(&self.store)?
            .devin_track(&seen, true, &asked_at)
            .map_err(|error| {
                RpcError::io(format!(
                    "Devin started the session {} but it could not be saved here: {error}",
                    seen.url
                ))
            })?;
        emit(
            &self.events,
            DEVIN_CHANGED,
            DevinSessionChanged {
                session: stored.clone(),
            },
        );
        Ok(stored)
    }
    pub(super) fn devin_list(&self, req: DevinPageParams) -> Result<DevinSessionPage> {
        let first = req.first.unwrap_or(20);
        if !(1..=100).contains(&first) {
            return Err(RpcError::invalid_params("Ask for 1–100 sessions"));
        }
        let client = self.accounts.devin(&req.account_id)?;
        let mut page = self.devin_wait(client.list(req.after.as_deref(), Some(first)))?;
        let tracked = lock(&self.store)?.devin_sessions().map_err(store_error)?;
        for item in &mut page.items {
            if let Some(known) = tracked.iter().find(|known| {
                known.account_id == item.account_id && known.session_id == item.session_id
            }) {
                item.id.clone_from(&known.id);
                item.prompt.clone_from(&known.prompt);
            }
        }
        Ok(page)
    }
    pub(super) fn devin_get(&self, req: DevinSessionRef) -> Result<DevinSession> {
        let client = self.accounts.devin(&req.account_id)?;
        let asked_at = vc_store::now();
        let seen = self.devin_wait(client.get(&req.session_id))?;
        self.devin_record(seen, &asked_at)
    }
    pub(super) fn devin_messages(&self, req: DevinPageParams) -> Result<DevinMessagePage> {
        let session = req
            .session_id
            .as_deref()
            .ok_or_else(|| RpcError::invalid_params("A session ID is required"))?;
        let first = req.first.unwrap_or(50);
        if !(1..=200).contains(&first) {
            return Err(RpcError::invalid_params("Ask for 1–200 messages"));
        }
        let client = self.accounts.devin(&req.account_id)?;
        self.devin_wait(client.messages(session, req.after.as_deref(), Some(first)))
    }
    pub(super) fn devin_send(&self, req: DevinSend) -> Result<DevinSession> {
        text(&req.message, "a message")?;
        let client = self.accounts.devin(&req.account_id)?;
        let asked_at = vc_store::now();
        let seen = self.devin_wait(client.send(&req.session_id, &req.message))?;
        let recorded = self.devin_record(seen, &asked_at)?;
        // The vendor resumes a suspended session by itself, so the reply can still say
        // `suspended` (or `finished`): keep asking until an answer shows it active or ended.
        lock(&self.store)?
            .devin_wake(&req.account_id, &req.session_id)
            .map_err(store_error)?;
        Ok(recorded)
    }
    pub(super) fn devin_terminate(&self, req: DevinTerminate) -> Result<DevinSession> {
        if !req.confirm {
            return Err(RpcError::invalid_params(
                "Confirm terminating the Devin session",
            ));
        }
        let client = self.accounts.devin(&req.account_id)?;
        let asked_at = vc_store::now();
        let seen = self.devin_wait(client.terminate(&req.session_id))?;
        self.devin_record(seen, &asked_at)
    }
    pub(super) fn devin_track(&self, req: DevinSessionRef) -> Result<DevinSession> {
        let client = self.accounts.devin(&req.account_id)?;
        let asked_at = vc_store::now();
        let seen = self.devin_wait(client.get(&req.session_id))?;
        let stored = lock(&self.store)?
            .devin_track(&seen, false, &asked_at)
            .map_err(store_error)?;
        emit(
            &self.events,
            DEVIN_CHANGED,
            DevinSessionChanged {
                session: stored.clone(),
            },
        );
        Ok(DevinSession {
            structured_output: seen.structured_output,
            ..stored
        })
    }
    pub(super) fn devin_untrack(&self, req: DevinSessionRef) -> Result<Empty> {
        let session = {
            let store = lock(&self.store)?;
            let session = store
                .devin_session(&req.account_id, &req.session_id)
                .map_err(store_error)?;
            store
                .devin_untrack(&req.account_id, &req.session_id)
                .map_err(store_error)?;
            session
        };
        if let Some(session) = session {
            // A session without a local id is one this host no longer tracks.
            emit(
                &self.events,
                DEVIN_CHANGED,
                DevinSessionChanged {
                    session: DevinSession {
                        id: None,
                        ..session
                    },
                },
            );
        }
        Ok(Empty {})
    }
    pub(super) fn devin_tracked(&self, _: Empty) -> Result<DevinSessions> {
        Ok(DevinSessions {
            sessions: lock(&self.store)?.devin_sessions().map_err(store_error)?,
        })
    }

    /// Polls while the host lives. The vendor has no streaming and no webhooks; tracked
    /// sessions are in the store, so a restarted host continues where the last one stopped.
    pub(super) fn watch_devin(host: &Arc<Self>) {
        let weak = Arc::downgrade(host);
        tokio::spawn(async move {
            let mut backoff = Backoff::default();
            loop {
                let Some(host) = weak.upgrade() else { break };
                let interval = Duration::from_millis(host.devin_interval.load(Ordering::Relaxed));
                let polled = tokio::task::spawn_blocking(move || {
                    host.devin_poll(&mut backoff, interval, Instant::now());
                    backoff
                })
                .await;
                let Ok(state) = polled else { break };
                backoff = state;
                tokio::time::sleep(interval).await;
            }
        });
    }
    /// One round: asks the vendor about every tracked session that may still change and is
    /// due. Without a Devin account there is no tracked session and nothing is sent.
    fn devin_poll(&self, backoff: &mut Backoff, interval: Duration, now: Instant) {
        backoff.accounts.retain(|_, until| *until > now);
        let active =
            match lock(&self.store).and_then(|store| store.devin_active().map_err(store_error)) {
                Ok(active) => active,
                Err(error) => {
                    tracing::warn!(code = ?error.code, "Could not read tracked Devin sessions");
                    return;
                }
            };
        backoff
            .sessions
            .retain(|id, _| active.iter().any(|session| session.id.as_ref() == Some(id)));
        for session in active {
            let Some(id) = session.id.clone() else {
                continue;
            };
            if backoff.sessions.get(&id).is_some_and(|(_, due)| *due > now)
                || backoff.accounts.contains_key(&session.account_id)
            {
                continue;
            }
            let asked_at = vc_store::now();
            let polled = self
                .accounts
                .devin(&session.account_id)
                .and_then(|client| self.devin_wait(client.get(&session.session_id)))
                .and_then(|seen| self.devin_record(seen, &asked_at));
            let Err(error) = polled else {
                backoff.sessions.remove(&id);
                continue;
            };
            let details = error.details.as_ref();
            let failures = backoff.sessions.get(&id).map_or(1, |(count, _)| count + 1);
            // The vendor's Retry-After when it sent one, else doubling from the interval.
            let wait = details
                .and_then(|details| details["retryAfterSecs"].as_u64())
                .map(Duration::from_secs)
                .unwrap_or_else(|| interval.saturating_mul(1 << failures.min(16)))
                .min(MAX_BACKOFF);
            backoff.sessions.insert(id, (failures, now + wait));
            tracing::warn!(code = ?error.code, session = %session.session_id, "Devin poll failed");
            let stored = lock(&self.store).and_then(|store| {
                store
                    .devin_poll_failed(
                        &session.account_id,
                        &session.session_id,
                        &error.message,
                        &asked_at,
                    )
                    .map_err(store_error)?;
                store
                    .devin_session(&session.account_id, &session.session_id)
                    .map_err(store_error)
            });
            if let Ok(Some(after)) = stored
                && changed(&session, &after)
            {
                emit(
                    &self.events,
                    DEVIN_CHANGED,
                    DevinSessionChanged { session: after },
                );
            }
            if details.is_some_and(|details| details["kind"] == "rate_limit") {
                backoff.accounts.insert(session.account_id, now + wait);
            }
        }
    }
}

#[cfg(test)]
#[path = "devin_tests.rs"]
mod tests;
