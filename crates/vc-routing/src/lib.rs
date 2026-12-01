#![forbid(unsafe_code)]
use std::{cmp::Ordering, collections::HashSet};
use vc_protocol::*;

pub const POLICY_KEY: &str = "routing.policy";

pub struct Candidate {
    pub adapter_id: String,
    pub name: String,
    pub kind: String,
    pub installed: bool,
    pub auth_state: AuthState,
    pub enabled: bool,
    pub metered: bool,
    pub local: bool,
    pub can_edit_files: bool,
    pub cheapest_known_input_price: Option<f64>,
    pub spend_today: f64,
    pub spend_month: f64,
    pub is_default: bool,
    /// Set while a current limit report says the provider refuses work: its reset time.
    pub limited_until: Option<String>,
}

pub fn validate(policy: &RoutingPolicy) -> Result<(), RpcError> {
    for list in std::iter::once(&policy.order).chain(
        [
            policy.per_task.chat.as_ref(),
            policy.per_task.edit.as_ref(),
            policy.per_task.plan.as_ref(),
            policy.per_task.review.as_ref(),
        ]
        .into_iter()
        .flatten(),
    ) {
        let mut seen = HashSet::new();
        if list.iter().any(|id| {
            id.trim().is_empty()
                || id.len() > 512
                || id.chars().any(char::is_control)
                || !seen.insert(id)
        }) {
            return Err(RpcError::invalid_params(
                "Routing lists require unique, nonempty adapter IDs",
            ));
        }
    }
    if [policy.spending.daily_usd, policy.spending.monthly_usd]
        .into_iter()
        .flatten()
        .any(|n| !n.is_finite() || n < 0.0)
    {
        return Err(RpcError::invalid_params(
            "Spending limits must be finite nonnegative amounts",
        ));
    }
    Ok(())
}

pub fn parse(value: serde_json::Value) -> Result<RoutingPolicy, RpcError> {
    let policy = serde_json::from_value(value)
        .map_err(|_| RpcError::invalid_params("Invalid routing policy"))?;
    validate(&policy)?;
    Ok(policy)
}

pub fn enforce(
    policy: &RoutingPolicy,
    metered: bool,
    today: f64,
    month: f64,
    allowed: bool,
) -> Result<(), RpcError> {
    if metered && !allowed {
        let (kind, limit, spent) = if let Some(limit) =
            policy.spending.daily_usd.filter(|limit| today >= *limit)
        {
            ("daily", limit, today)
        } else if let Some(limit) = policy.spending.monthly_usd.filter(|limit| month >= *limit) {
            ("monthly", limit, month)
        } else {
            return Ok(());
        };
        return Err(RpcError::conflict(format!("{kind} spending limit reached"))
            .with_details(serde_json::json!({"kind":"spending_limit","limit":kind,"limitUsd":limit,"spentUsd":spent})));
    }
    Ok(())
}

fn reason(task: &RoutingTask, policy: &RoutingPolicy, c: &Candidate) -> Option<String> {
    if !c.installed {
        Some("not installed".into())
    } else if c.auth_state == AuthState::Unauthenticated {
        Some("not signed in".into())
    } else if !c.enabled {
        Some("disabled".into())
    } else if let Some(until) = &c.limited_until {
        Some(format!("rate limited until {until}"))
    } else if task.needs_file_access && !c.can_edit_files {
        Some("cannot access files".into())
    } else {
        enforce(policy, c.metered, c.spend_today, c.spend_month, false)
            .err()
            .map(|e| e.message)
    }
}

fn index(order: &[String], id: &str) -> usize {
    order
        .iter()
        .position(|item| item == id)
        .unwrap_or(usize::MAX)
}
fn price(input: Option<f64>) -> Option<f64> {
    input.filter(|n| n.is_finite() && *n >= 0.0)
}
fn by_cost(a: &Candidate, b: &Candidate) -> Ordering {
    a.metered.cmp(&b.metered).then_with(|| {
        if !a.metered || !b.metered {
            return Ordering::Equal;
        }
        match (
            price(a.cheapest_known_input_price),
            price(b.cheapest_known_input_price),
        ) {
            (Some(a), Some(b)) => a.total_cmp(&b),
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            _ => Ordering::Equal,
        }
    })
}
pub fn recommend(
    task: &RoutingTask,
    policy: &RoutingPolicy,
    candidates: &[Candidate],
) -> RoutingResult {
    let task_order = match task.kind {
        TaskKind::Chat => &policy.per_task.chat,
        TaskKind::Edit => &policy.per_task.edit,
        TaskKind::Plan => &policy.per_task.plan,
        TaskKind::Review => &policy.per_task.review,
    }
    .as_deref()
    .unwrap_or_default();
    let mut eligible = Vec::new();
    let mut excluded = Vec::new();
    for c in candidates {
        if let Some(reason) = reason(task, policy, c) {
            excluded.push(RoutingExcluded {
                adapter_id: c.adapter_id.clone(),
                name: c.name.clone(),
                metered: c.metered,
                reason,
            });
        } else {
            eligible.push(c);
        }
    }
    eligible.sort_by(|a, b| {
        index(task_order, &a.adapter_id)
            .cmp(&index(task_order, &b.adapter_id))
            .then_with(|| match policy.mode {
                RoutingMode::Manual => b.is_default.cmp(&a.is_default),
                RoutingMode::Ordered => {
                    index(&policy.order, &a.adapter_id).cmp(&index(&policy.order, &b.adapter_id))
                }
                RoutingMode::Cost => by_cost(a, b),
                RoutingMode::LocalFirst => b.local.cmp(&a.local).then_with(|| by_cost(a, b)),
            })
            .then_with(|| a.name.cmp(&b.name))
            .then_with(|| a.adapter_id.cmp(&b.adapter_id))
    });
    excluded.sort_by(|a, b| {
        a.name
            .cmp(&b.name)
            .then_with(|| a.adapter_id.cmp(&b.adapter_id))
    });
    let ranked = eligible
        .into_iter()
        .map(|c| {
            let mut reasons = Vec::new();
            let task_rank = index(task_order, &c.adapter_id);
            if task_rank != usize::MAX {
                reasons.push(format!("#{} in your task order", task_rank + 1));
            }
            if policy.mode == RoutingMode::Manual && c.is_default {
                reasons.push("your default adapter".into());
            }
            if policy.mode == RoutingMode::Ordered {
                match index(&policy.order, &c.adapter_id) {
                    0 => reasons.push("first in your order".into()),
                    n if n != usize::MAX => reasons.push(format!("#{} in your order", n + 1)),
                    _ => {}
                }
            }
            if c.local {
                reasons.push("runs locally".into());
            }
            if c.metered {
                reasons.push(match price(c.cheapest_known_input_price) {
                    Some(p) => format!("provider-reported price ${p} per million input tokens"),
                    None => "price unknown".into(),
                });
            } else {
                reasons.push("not metered".into());
            }
            if c.auth_state == AuthState::Unknown {
                reasons.push("sign-in state unknown".into());
            }
            RoutingRank {
                adapter_id: c.adapter_id.clone(),
                name: c.name.clone(),
                metered: c.metered,
                reasons,
            }
        })
        .collect();
    RoutingResult { ranked, excluded }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn c(id: &str) -> Candidate {
        Candidate {
            adapter_id: id.into(),
            name: id.into(),
            kind: "native-cli".into(),
            installed: true,
            auth_state: AuthState::Authenticated,
            enabled: true,
            metered: false,
            local: false,
            can_edit_files: true,
            cheapest_known_input_price: None,
            spend_today: 0.0,
            spend_month: 0.0,
            is_default: false,
            limited_until: None,
        }
    }
    #[test]
    fn a_provider_limited_by_a_current_report_is_excluded_until_its_reset() {
        let mut limited = c("codex-acp");
        limited.limited_until = Some("2026-12-01T12:00:00+00:00".into());
        let result = recommend(
            &RoutingTask {
                kind: TaskKind::Edit,
                needs_file_access: true,
            },
            &RoutingPolicy::default(),
            &[limited, c("claude-acp")],
        );
        assert_eq!(result.ranked.len(), 1);
        assert_eq!(result.ranked[0].adapter_id, "claude-acp");
        assert_eq!(
            result.excluded[0].reason,
            "rate limited until 2026-12-01T12:00:00+00:00"
        );
    }
    #[test]
    fn exclusions_are_ordered_and_every_mode_is_stable() {
        let mut p = RoutingPolicy::default();
        let mut a = c("a");
        a.installed = false;
        a.enabled = false;
        let mut b = c("b");
        b.auth_state = AuthState::Unauthenticated;
        b.enabled = false;
        let mut d = c("d");
        d.enabled = false;
        d.can_edit_files = false;
        let mut e = c("e");
        e.metered = true;
        e.can_edit_files = false;
        e.spend_today = 5.0;
        let mut daily = c("daily");
        daily.metered = true;
        daily.spend_today = 5.0;
        daily.spend_month = 8.0;
        let mut monthly = c("monthly");
        monthly.metered = true;
        monthly.spend_today = 0.9;
        monthly.spend_month = 8.0;
        let mut z = c("z");
        z.is_default = true;
        z.auth_state = AuthState::Unknown;
        let mut h = c("high");
        h.metered = true;
        h.cheapest_known_input_price = Some(9.0);
        let mut l = c("low");
        l.metered = true;
        l.local = true;
        l.cheapest_known_input_price = Some(1.0);
        let mut u = c("unknown");
        u.metered = true;
        let task = RoutingTask {
            kind: TaskKind::Edit,
            needs_file_access: true,
        };
        p.spending = RoutingSpending {
            daily_usd: Some(5.0),
            monthly_usd: Some(8.0),
        };
        let mut list = vec![a, b, d, e, daily, monthly, z, h, l, u, c("free")];
        let initial = recommend(&task, &p, &list);
        assert_eq!(
            initial
                .excluded
                .iter()
                .map(|e| e.reason.as_str())
                .collect::<Vec<_>>(),
            [
                "not installed",
                "not signed in",
                "disabled",
                "daily spending limit reached",
                "cannot access files",
                "monthly spending limit reached"
            ]
        );
        assert_eq!(initial.ranked[0].adapter_id, "z");
        assert!(
            initial.ranked[0]
                .reasons
                .iter()
                .any(|r| r == "sign-in state unknown")
        );
        for (mode, expected) in [
            (
                RoutingMode::Manual,
                vec!["z", "free", "high", "low", "unknown"],
            ),
            (
                RoutingMode::Ordered,
                vec!["high", "free", "low", "unknown", "z"],
            ),
            (
                RoutingMode::Cost,
                vec!["free", "z", "low", "high", "unknown"],
            ),
            (
                RoutingMode::LocalFirst,
                vec!["low", "free", "z", "high", "unknown"],
            ),
        ] {
            p.mode = mode;
            p.order = vec!["high".into()];
            let result = recommend(&task, &p, &list);
            assert_eq!(
                result
                    .ranked
                    .iter()
                    .map(|r| r.adapter_id.as_str())
                    .collect::<Vec<_>>(),
                expected
            );
            assert!(
                result
                    .ranked
                    .iter()
                    .find(|r| r.adapter_id == "unknown")
                    .unwrap()
                    .reasons
                    .contains(&"price unknown".into())
            );
            list.reverse();
            assert_eq!(
                serde_json::to_value(&result).unwrap(),
                serde_json::to_value(recommend(&task, &p, &list)).unwrap()
            );
        }
        p.per_task.edit = Some(vec!["high".into(), "unknown".into()]);
        assert_eq!(
            recommend(&task, &p, &list)
                .ranked
                .iter()
                .take(2)
                .map(|r| r.adapter_id.as_str())
                .collect::<Vec<_>>(),
            ["high", "unknown"]
        );
    }
    #[test]
    fn spending_bypass_and_invalid_limits() {
        let mut p = RoutingPolicy::default();
        p.spending.daily_usd = Some(0.01);
        assert!(enforce(&p, true, 0.009, 1.0, false).is_ok());
        assert_eq!(
            enforce(&p, true, 0.01, 1.0, false)
                .unwrap_err()
                .details
                .unwrap()["limit"],
            "daily"
        );
        assert!(enforce(&p, true, 2.0, 2.0, true).is_ok());
        assert!(enforce(&p, false, 2.0, 2.0, false).is_ok());
        p.spending.monthly_usd = Some(f64::NAN);
        assert!(validate(&p).is_err());
    }
}
