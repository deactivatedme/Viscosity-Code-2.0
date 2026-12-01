use crate::{Result, Store};
use chrono::{Datelike, Days, Local, Utc};
use rusqlite::{Connection, OptionalExtension, params};
use std::collections::{BTreeMap, BTreeSet};
use vc_protocol::*;

fn provenance(value: Provenance) -> &'static str {
    match value {
        Provenance::Observed => "observed",
        Provenance::Reported => "reported",
        Provenance::Estimated => "estimated",
    }
}

pub(crate) fn record(
    db: &Connection,
    session: &AgentSession,
    event: &AgentEvent,
    ts: &str,
) -> Result<()> {
    match event {
        AgentEvent::Usage {
            provenance: p,
            input_tokens,
            output_tokens,
            cache_read_tokens,
            cache_write_tokens,
            cost_usd,
            cost_provenance,
            account_attribution,
            input_tokens_include_cache,
            share,
            ..
        } => {
            let account = session.adapter_id.strip_prefix("api:");
            let (name, metered) = if let Some(attribution) = account_attribution {
                (Some(attribution.alias.clone()), attribution.metered)
            } else if let Some(account) = account {
                db.query_row(
                    "SELECT alias,metered FROM provider_accounts WHERE id=?1",
                    [account],
                    |row| Ok((row.get::<_, Option<String>>(0)?, row.get::<_, bool>(1)?)),
                )
                .optional()?
                .unwrap_or_default()
            } else {
                (None, false)
            };
            let cost = cost_usd.filter(|cost| cost.is_finite() && *cost >= 0.0);
            let cost_kind = cost.map(|_| provenance(cost_provenance.unwrap_or(*p)));
            let sql_token =
                |token: Option<u64>| token.map(|n| i64::try_from(n).unwrap_or(i64::MAX));
            db.execute("INSERT INTO usage_records(ts,workspace_id,session_id,adapter_id,account_id,model,provenance,
                input_tokens,output_tokens,cache_read_tokens,cache_write_tokens,cost_usd,cost_provenance,adapter_name,metered,input_includes_cache,
                share_id,guest_id)
                VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18)",
                params![ts,session.workspace_id,session.id,session.adapter_id,account,session.model,provenance(*p),
                    sql_token(*input_tokens),sql_token(*output_tokens),sql_token(*cache_read_tokens),sql_token(*cache_write_tokens),
                    cost,cost_kind,name,metered,input_tokens_include_cache.unwrap_or(false),
                    share.as_ref().map(|share| share.share_id.as_str()),share.as_ref().map(|share| share.guest_id.as_str())])?;
        }
        AgentEvent::RateLimit {
            provenance: p,
            window,
            status,
            resets_at,
            utilization,
        } => save_limit(
            db,
            &session.adapter_id,
            &UsageLimit {
                adapter_id: session.adapter_id.clone(),
                window: window.clone().unwrap_or_else(|| "Unavailable".into()),
                status: Some(status.clone()),
                resets_at: *resets_at,
                utilization: *utilization,
                observed_at: ts.into(),
                provenance: Some(*p),
                current: false,
            },
        )?,
        // A turn that ended without a usage report is still a turn: it is counted as locally
        // measured, with every token and cost figure unknown. A cancelled turn did not finish,
        // so it is not counted (it would read as an unpriced turn on a metered account).
        AgentEvent::TurnCompleted { stop_reason, .. }
            if stop_reason.as_deref() != Some("cancelled") =>
        {
            let reported: bool = db.query_row(
                "SELECT EXISTS(SELECT 1 FROM agent_events WHERE session_id=?1 AND kind='usage' AND seq>
                    coalesce((SELECT max(seq) FROM agent_events WHERE session_id=?1 AND kind='userMessage'),0))",
                [&session.id],
                |row| row.get(0),
            )?;
            if !reported {
                // A Codeshare guest's funded send stays attributed to the guest.
                let prompt: Option<String> = db
                    .query_row(
                        "SELECT payload_json FROM agent_events WHERE session_id=?1 AND kind='userMessage' ORDER BY seq DESC LIMIT 1",
                        [&session.id],
                        |row| row.get(0),
                    )
                    .optional()?;
                let share = match prompt.and_then(|text| serde_json::from_str(&text).ok()) {
                    Some(AgentEvent::UserMessage {
                        proposed_by: Some(author),
                        ..
                    }) if author.direct => Some(UsageShare {
                        share_id: author.share_id,
                        guest_id: author.guest_id,
                    }),
                    _ => None,
                };
                record(
                    db,
                    session,
                    &AgentEvent::Usage {
                        provenance: Provenance::Observed,
                        input_tokens: None,
                        input_tokens_include_cache: None,
                        output_tokens: None,
                        cache_read_tokens: None,
                        cache_write_tokens: None,
                        cost_usd: None,
                        cost_provenance: None,
                        account_attribution: None,
                        context_window: None,
                        share,
                    },
                    ts,
                )?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn save_limit(db: &Connection, adapter_id: &str, limit: &UsageLimit) -> Result<()> {
    db.execute(
        "INSERT INTO rate_limit_snapshots(adapter_id,window,status,resets_at,utilization,observed_at,provenance)
        VALUES(?1,?2,?3,?4,?5,?6,?7)
        ON CONFLICT(adapter_id,window) DO UPDATE SET status=excluded.status,resets_at=excluded.resets_at,
        utilization=excluded.utilization,observed_at=excluded.observed_at,provenance=excluded.provenance",
        params![
            adapter_id,
            limit.window,
            limit.status,
            limit.resets_at.map(|value| value as i64),
            limit.utilization,
            limit.observed_at,
            provenance(limit.provenance.unwrap_or(Provenance::Reported))
        ],
    )?;
    Ok(())
}
fn parse_provenance(text: &str) -> Option<Provenance> {
    match text {
        "reported" => Some(Provenance::Reported),
        "observed" => Some(Provenance::Observed),
        "estimated" => Some(Provenance::Estimated),
        _ => None,
    }
}

/// What the store knows about an adapter's recent turns.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct AdapterFacts {
    /// The newest turn that completed without an error and was not cancelled.
    pub last_success_at: Option<String>,
    /// The newest turn error the adapter classified as a rate limit.
    pub last_rate_limit_error_at: Option<String>,
}

#[derive(Default)]
struct Totals {
    sessions: BTreeSet<String>,
    turns: u32,
    tokens: [Option<u64>; 4],
    provenance: BTreeSet<String>,
    reported: Option<f64>,
    estimated: Option<f64>,
    without_cost: u32,
}
struct Record {
    session: Option<String>,
    tokens: [Option<u64>; 4],
    kind: String,
    cost: Option<f64>,
    cost_kind: Option<String>,
}
impl Totals {
    fn append(&mut self, row: &Record) {
        if let Some(id) = &row.session {
            self.sessions.insert(id.clone());
        }
        self.turns += 1;
        for (total, value) in self.tokens.iter_mut().zip(row.tokens) {
            if let Some(value) = value {
                *total = Some(total.unwrap_or_default().saturating_add(value));
            }
        }
        if row.tokens.iter().any(Option::is_some) {
            self.provenance.insert(row.kind.clone());
        }
        if let Some(cost) = row.cost {
            // A cost this app measured itself is not a vendor report: it counts as an estimate.
            let total = if row.cost_kind.as_deref() == Some("reported") {
                &mut self.reported
            } else {
                &mut self.estimated
            };
            *total = Some(total.unwrap_or_default() + cost);
        } else {
            self.without_cost += 1;
        }
    }
    fn row(self, adapter_id: String, adapter_name: String, account_id: Option<String>) -> UsageRow {
        UsageRow {
            adapter_id,
            adapter_name,
            account_id,
            sessions: self.sessions.len() as u32,
            turns: self.turns,
            input_tokens: self.tokens[0],
            output_tokens: self.tokens[1],
            cache_read_tokens: self.tokens[2],
            cache_write_tokens: self.tokens[3],
            token_provenance: self.provenance.into_iter().collect(),
            cost_reported_usd: self.reported,
            cost_estimated_usd: self.estimated,
            turns_without_cost: self.without_cost,
        }
    }
}
fn builtin(id: &str) -> &str {
    match id {
        "claude-code" => "Claude Code (CLI)",
        "codex" => "Codex (CLI)",
        "claude-acp" => "Claude Code",
        "codex-acp" => "Codex",
        "devin-acp" => "Devin",
        "cursor-acp" => "Cursor",
        "antigravity-acp" => "Antigravity",
        "opencode-acp" => "OpenCode",
        "grok-acp" => "Grok Build",
        _ => id,
    }
}
impl Store {
    pub fn prune_usage(&self) -> Result<()> {
        let days = self
            .get_all("user")?
            .get("privacy.usageRetentionDays")
            .and_then(serde_json::Value::as_i64)
            .filter(|n| (1..=3650).contains(n))
            .unwrap_or(365);
        let cutoff = (Utc::now() - chrono::Duration::days(days)).to_rfc3339();
        self.connection.execute(
            "DELETE FROM usage_records WHERE julianday(ts)<julianday(?1)",
            [cutoff],
        )?;
        Ok(())
    }

    pub fn usage_summary(&self, params: UsageSummaryParams) -> Result<UsageSummary> {
        let hours = match params.range {
            UsageRange::Hours24 => Some(24),
            UsageRange::Days7 => Some(168),
            UsageRange::Days30 => Some(720),
            UsageRange::All => None,
        };
        let cutoff = hours.map(|hours| (Utc::now() - chrono::Duration::hours(hours)).to_rfc3339());
        let first_recorded_at = self
            .connection
            .query_row(
                "SELECT ts FROM usage_records
            WHERE (?1 IS NULL OR julianday(ts)>=julianday(?1)) AND (?2 IS NULL OR workspace_id=?2)
            ORDER BY julianday(ts) LIMIT 1",
                params![cutoff, params.workspace_id],
                |r| r.get::<_, String>(0),
            )
            .optional()?;
        let mut statement=self.connection.prepare("SELECT u.session_id,u.adapter_id,u.account_id,coalesce(a.alias,u.adapter_name),
            u.input_tokens,u.output_tokens,u.cache_read_tokens,u.cache_write_tokens,u.provenance,u.cost_usd,u.cost_provenance,u.input_includes_cache
            FROM usage_records u LEFT JOIN provider_accounts a ON a.id=u.account_id
            WHERE (?1 IS NULL OR julianday(u.ts)>=julianday(?1)) AND (?2 IS NULL OR u.workspace_id=?2) ORDER BY u.id")?;
        let mut rows = statement.query(params![cutoff, params.workspace_id])?;
        let mut groups = BTreeMap::<(String, Option<String>), (String, Totals)>::new();
        let mut totals = Totals::default();
        let mut total_tokens: Option<u64> = None;
        while let Some(row) = rows.next()? {
            let id: String = row.get(1)?;
            let account: Option<String> = row.get(2)?;
            let name = row
                .get::<_, Option<String>>(3)?
                .unwrap_or_else(|| builtin(&id).into());
            let token = |index: usize| {
                row.get::<_, Option<i64>>(index)
                    .map(|n| n.map(|n| n.max(0) as u64))
            };
            let record = Record {
                session: row.get(0)?,
                tokens: [token(4)?, token(5)?, token(6)?, token(7)?],
                kind: row.get(8)?,
                cost: row.get(9)?,
                cost_kind: row.get(10)?,
            };
            groups
                .entry((id, account))
                .or_insert_with(|| (name, Totals::default()))
                .1
                .append(&record);
            let includes_cache: bool = row.get(11)?;
            let counted = if includes_cache {
                &record.tokens[..2]
            } else {
                &record.tokens[..]
            };
            for count in counted.iter().flatten() {
                total_tokens = Some(total_tokens.unwrap_or_default().saturating_add(*count));
            }
            totals.append(&record);
        }
        let mut cloud = Vec::new();
        if params.workspace_id.is_none() {
            let mut statement = self.connection.prepare(
                "SELECT a.id,a.alias,count(d.id),sum(d.acus_consumed),max(d.acus_provenance)
                FROM provider_accounts a LEFT JOIN devin_sessions d ON d.account_id=a.id
                    AND (?1 IS NULL OR julianday(coalesce(d.created_at,d.tracked_at))>=julianday(?1))
                WHERE a.provider=?2 GROUP BY a.id ORDER BY a.alias,a.id",
            )?;
            let mut rows = statement.query(params![cutoff, DEVIN_PROVIDER])?;
            while let Some(row) = rows.next()? {
                let acus: Option<f64> = row.get(3)?;
                cloud.push(UsageCloudRow {
                    provider: DEVIN_PROVIDER.into(),
                    account_id: row.get(0)?,
                    account_name: row.get(1)?,
                    sessions: row.get(2)?,
                    acus_consumed: acus,
                    acus_provenance: acus
                        .and(row.get::<_, Option<String>>(4)?)
                        .and_then(|text| parse_provenance(&text)),
                });
            }
        }
        Ok(UsageSummary {
            cloud,
            first_recorded_at,
            total_tokens,
            rows: groups
                .into_iter()
                .map(|((id, account), (name, total))| total.row(id, name, account))
                .collect(),
            totals: totals.row(String::new(), "Total".into(), None),
        })
    }

    pub fn usage_daily(&self, days: u32) -> Result<UsageDaily> {
        let today = Local::now().date_naive();
        let first = today
            .checked_sub_days(Days::new(days.saturating_sub(1) as u64))
            .unwrap_or(today);
        let mut statement=self.connection.prepare("SELECT date(ts,'localtime'),adapter_id,
            CASE WHEN count(input_tokens)+count(output_tokens)+count(cache_read_tokens)+count(cache_write_tokens)=0 THEN NULL ELSE
            total(coalesce(input_tokens,0)+coalesce(output_tokens,0)+CASE WHEN input_includes_cache THEN 0 ELSE coalesce(cache_read_tokens,0)+coalesce(cache_write_tokens,0) END) END,
            count(*) FROM usage_records WHERE date(ts,'localtime') BETWEEN ?1 AND ?2 GROUP BY 1,2 ORDER BY 1,2")?;
        let mut grouped = BTreeMap::<String, Vec<UsageDailyAdapter>>::new();
        let mut rows = statement.query(params![first.to_string(), today.to_string()])?;
        while let Some(row) = rows.next()? {
            grouped
                .entry(row.get(0)?)
                .or_default()
                .push(UsageDailyAdapter {
                    adapter_id: row.get(1)?,
                    tokens: row.get::<_, Option<f64>>(2)?.map(|n| n as u64),
                    turns: row.get(3)?,
                });
        }
        let days = (0..days)
            .filter_map(|offset| first.checked_add_days(Days::new(offset as u64)))
            .map(|date| {
                let date = date.to_string();
                let per_adapter = grouped.remove(&date).unwrap_or_default();
                UsageDay { date, per_adapter }
            })
            .collect();
        Ok(UsageDaily { days })
    }

    pub fn active_usage_sessions(&self) -> Result<UsageActive> {
        let mut statement=self.connection.prepare("SELECT s.id,s.title,s.adapter_id,a.alias,s.model,s.workspace_id,w.name,
            coalesce((SELECT ts FROM agent_events e WHERE e.session_id=s.id AND e.kind='userMessage' ORDER BY seq DESC LIMIT 1),s.updated_at),
            s.status FROM agent_sessions s JOIN workspaces w ON s.workspace_id=w.id
            LEFT JOIN provider_accounts a ON s.adapter_id=('api:'||a.id) WHERE s.status IN ('running','awaiting_permission') ORDER BY 8")?;
        let sessions = statement
            .query_map([], |row| {
                let adapter_id: String = row.get(2)?;
                Ok(UsageActiveSession {
                    session_id: row.get(0)?,
                    title: row.get(1)?,
                    adapter_name: row
                        .get::<_, Option<String>>(3)?
                        .unwrap_or_else(|| builtin(&adapter_id).into()),
                    adapter_id,
                    model: row.get(4)?,
                    workspace_id: row.get(5)?,
                    workspace_name: row.get(6)?,
                    started_at: row.get(7)?,
                    status: if row.get::<_, String>(8)? == "running" {
                        AgentStatus::Running
                    } else {
                        AgentStatus::AwaitingPermission
                    },
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(UsageActive { sessions })
    }

    pub fn usage_limits(&self) -> Result<UsageLimits> {
        let now = Utc::now().timestamp() as f64;
        let mut statement=self.connection.prepare("SELECT adapter_id,window,status,resets_at,utilization,observed_at,provenance FROM rate_limit_snapshots ORDER BY observed_at DESC,adapter_id,window")?;
        let limits = statement
            .query_map([], |r| {
                let resets_at = r.get::<_, Option<i64>>(3)?.map(|n| n as f64);
                Ok(UsageLimit {
                    adapter_id: r.get(0)?,
                    window: r.get(1)?,
                    status: r.get(2)?,
                    resets_at,
                    utilization: r.get(4)?,
                    observed_at: r.get(5)?,
                    provenance: parse_provenance(&r.get::<_, String>(6)?),
                    // After the reset the provider has not said anything about the new window.
                    current: resets_at.is_some_and(|reset| reset > now),
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(UsageLimits { limits })
    }

    /// A provider's complete limit report read outside an agent turn (Codex
    /// `account/rateLimits/read`): it replaces every earlier report kept for `adapter_id`, so a
    /// window the provider no longer reports is not shown as its last report.
    pub fn replace_limits(&mut self, adapter_id: &str, limits: &[UsageLimit]) -> Result<()> {
        let tx = self.connection.transaction()?;
        tx.execute(
            "DELETE FROM rate_limit_snapshots WHERE adapter_id=?1",
            [adapter_id],
        )?;
        for limit in limits {
            save_limit(&tx, adapter_id, limit)?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Per adapter id: the newest successful turn and the newest rate-limit error.
    pub fn adapter_facts(&self) -> Result<BTreeMap<String, AdapterFacts>> {
        let mut facts = BTreeMap::<String, AdapterFacts>::new();
        let mut statement = self.connection.prepare(
            "SELECT s.adapter_id,
                max(CASE WHEN e.kind='turnCompleted' AND json_extract(e.payload_json,'$.isError')=0
                    AND coalesce(json_extract(e.payload_json,'$.stopReason'),'')<>'cancelled' THEN e.ts END),
                max(CASE WHEN e.kind='error' AND json_extract(e.payload_json,'$.code')='rate_limit' THEN e.ts END)
            FROM agent_sessions s JOIN agent_events e ON e.session_id=s.id AND e.kind IN ('turnCompleted','error')
            GROUP BY s.adapter_id",
        )?;
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            facts.insert(
                row.get(0)?,
                AdapterFacts {
                    last_success_at: row.get(1)?,
                    last_rate_limit_error_at: row.get(2)?,
                },
            );
        }
        Ok(facts)
    }

    /// Records that the user sent past a spending limit on a metered account.
    pub fn spending_override(
        &self,
        session: &AgentSession,
        kind: &str,
        limit_usd: f64,
        spent_usd: f64,
    ) -> Result<()> {
        let tx = self.connection.unchecked_transaction()?;
        tx.execute(
            "INSERT INTO spending_overrides(ts,session_id,workspace_id,adapter_id,limit_kind,limit_usd,spent_usd)
            VALUES(?1,?2,?3,?4,?5,?6,?7)",
            params![Utc::now().to_rfc3339(), session.id, session.workspace_id, session.adapter_id, kind, limit_usd, spent_usd],
        )?;
        crate::audit::append(
            &tx,
            &crate::AuditRecord::new(
                "user",
                "metered.limitOverride",
                &session.adapter_id,
                "approved",
                serde_json::json!({"limit": kind, "limitUsd": limit_usd, "spentUsd": spent_usd}),
            )
            .session(&session.id, &session.workspace_id),
        )?;
        tx.commit()?;
        Ok(())
    }

    /// The spending-limit overrides recorded for a session: (limit kind, limit, spent).
    pub fn spending_overrides(&self, session_id: &str) -> Result<Vec<(String, f64, f64)>> {
        let mut statement = self.connection.prepare(
            "SELECT limit_kind,limit_usd,spent_usd FROM spending_overrides WHERE session_id=?1 ORDER BY id",
        )?;
        let rows = statement
            .query_map([session_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(rows)
    }

    pub fn clear_usage(&mut self) -> Result<()> {
        let tx = self.connection.transaction()?;
        tx.execute("DELETE FROM usage_records", [])?;
        tx.execute("DELETE FROM rate_limit_snapshots", [])?;
        tx.commit()?;
        Ok(())
    }

    pub fn metered_spend(&self) -> Result<(f64, f64)> {
        let today = Local::now().date_naive();
        let month = today.with_day(1).unwrap_or(today);
        Ok(self.connection.query_row(
            "SELECT total(CASE WHEN date(ts,'localtime')=?1 THEN cost_usd END), total(cost_usd)
            FROM usage_records WHERE metered=1 AND date(ts,'localtime') BETWEEN ?2 AND ?1",
            params![today.to_string(), month.to_string()],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?)
    }
}

impl Store {
    /// Usage rows a Codeshare guest's funded sends caused: (rows, total reported cost).
    pub fn share_usage(&self, share_id: &str, guest_id: &str) -> Result<(u64, f64)> {
        Ok(self.connection.query_row(
            "SELECT count(*), coalesce(sum(cost_usd),0) FROM usage_records WHERE share_id=?1 AND guest_id=?2",
            [share_id, guest_id],
            |row| Ok((row.get::<_, i64>(0)?.max(0) as u64, row.get::<_, f64>(1)?)),
        )?)
    }
}
