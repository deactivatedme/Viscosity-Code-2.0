//! Guest authorization for Codeshare. The policy table is
//! `crates/vc-protocol/guest-policy.json`; this module evaluates it before any handler runs.

use std::{
    collections::BTreeMap,
    path::{Component, Path},
    sync::LazyLock,
};

use serde::{Deserialize, Deserializer};
use serde_json::Value;
use vc_fs::PathPolicy;
use vc_protocol::{EventEnvelope, RpcError, SharePermissions};

use crate::share::{GuestIdentity, Scope};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Access {
    Denied,
    Allowed,
    AllowedWith(&'static str),
}

impl<'de> Deserialize<'de> for Access {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        match text.as_str() {
            "denied" => Ok(Self::Denied),
            "allowed" => Ok(Self::Allowed),
            other => {
                let permission = other
                    .strip_prefix("allowed_with:")
                    .and_then(|name| PERMISSIONS.iter().find(|known| **known == name))
                    .ok_or_else(|| serde::de::Error::custom(format!("Unknown access {other}")))?;
                Ok(Self::AllowedWith(permission))
            }
        }
    }
}

pub(crate) const PERMISSIONS: &[&str] = &["edit", "propose", "terminal", "git", "metered_direct"];

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Constraint {
    PathInSharedRoot,
    PathRelativeToSharedRoot,
    PathIsSharedRoot,
    GitRootIsSharedRoot,
    WorkspaceIsShared,
    SessionIsShared,
    TerminalIsShared,
    WatchOwnedByGuest,
    SearchOwnedByGuest,
    AbsentOrFalse,
}

#[derive(Debug, Deserialize)]
pub(crate) struct Rule {
    pub access: Access,
    #[serde(default)]
    pub params: BTreeMap<String, Constraint>,
}

#[derive(Deserialize)]
pub(crate) struct PolicyFile {
    #[cfg(test)]
    pub permissions: Vec<String>,
    #[cfg(test)]
    pub constraints: BTreeMap<String, String>,
    pub methods: BTreeMap<String, Rule>,
    pub events: BTreeMap<String, Constraint>,
}

pub(crate) static POLICY: LazyLock<PolicyFile> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../../vc-protocol/guest-policy.json"))
        .unwrap_or_else(|error| panic!("Invalid guest policy manifest: {error}"))
});

pub(crate) fn rule(method: &str) -> Option<&'static Rule> {
    POLICY.methods.get(method)
}

fn denied(message: impl Into<String>) -> RpcError {
    RpcError::permission_denied(message)
}

/// Checks the method's classification and every named argument constraint.
/// Runs on a blocking thread: path constraints canonicalize against the disk.
pub(crate) fn authorize(
    scope: &Scope,
    guest: &GuestIdentity,
    permissions: SharePermissions,
    method: &str,
    params: &Value,
) -> Result<&'static Rule, RpcError> {
    let rule = rule(method)
        .ok_or_else(|| denied(format!("{method} is not available to Codeshare guests")))?;
    match rule.access {
        Access::Denied => {
            return Err(denied(format!(
                "{method} is not available to Codeshare guests"
            )));
        }
        Access::AllowedWith(permission) if !permissions.has(permission) => {
            return Err(
                denied(format!("{} needs the {permission} permission", method))
                    .with_details(serde_json::json!({ "permission": permission })),
            );
        }
        _ => {}
    }
    for (field, constraint) in &rule.params {
        check(scope, guest, *constraint, params.get(field)).map_err(|refusal| match refusal {
            Refusal::Denied(message) => denied(format!("{method}: {field} {message}")),
            Refusal::Hidden => crate::share::hidden::not_found(),
        })?;
    }
    Ok(rule)
}

/// Why a constraint failed. Hidden files are reported as missing, not as refused.
enum Refusal {
    Denied(&'static str),
    Hidden,
}

impl From<&'static str> for Refusal {
    fn from(message: &'static str) -> Self {
        Self::Denied(message)
    }
}

fn strings(value: &Value) -> Result<Vec<&str>, &'static str> {
    match value {
        Value::String(text) => Ok(vec![text]),
        Value::Array(items) => items
            .iter()
            .map(|item| item.as_str().ok_or("must contain only strings"))
            .collect(),
        _ => Err("must be a string"),
    }
}

fn root_policy(scope: &Scope) -> Result<PathPolicy, &'static str> {
    let mut policy = PathPolicy::default();
    policy
        .add_root(&scope.root)
        .map_err(|_| "cannot be checked: the shared folder is unavailable")?;
    Ok(policy)
}

/// Inside the shared root (symlinks followed) and not hidden, lexically or once resolved.
fn inside(policy: &PathPolicy, scope: &Scope, path: &Path) -> Result<(), Refusal> {
    if scope.hidden.is_hidden(&scope.root, path) {
        return Err(Refusal::Hidden);
    }
    let resolved = policy
        .resolve(path)
        .map_err(|_| "is outside the shared folder")?;
    if !vc_platform::path_within(&resolved, &scope.root) {
        return Err("is outside the shared folder".into());
    }
    if scope.hidden.is_hidden(&scope.root, &resolved) {
        return Err(Refusal::Hidden);
    }
    Ok(())
}

fn check(
    scope: &Scope,
    guest: &GuestIdentity,
    constraint: Constraint,
    value: Option<&Value>,
) -> Result<(), Refusal> {
    // An absent optional argument falls back to a default that another constrained
    // argument already scopes (for example the whole repository of a checked root).
    let Some(value) = value.filter(|value| !value.is_null()) else {
        return Ok(());
    };
    match constraint {
        Constraint::AbsentOrFalse => match value {
            Value::Bool(false) => Ok(()),
            _ => Err("is not available to guests".into()),
        },
        Constraint::PathInSharedRoot => {
            let policy = root_policy(scope)?;
            for path in strings(value)? {
                let path = Path::new(path);
                if !path.is_absolute() {
                    return Err("must be an absolute path".into());
                }
                inside(&policy, scope, path)?;
            }
            Ok(())
        }
        Constraint::PathRelativeToSharedRoot => {
            let policy = root_policy(scope)?;
            for path in strings(value)? {
                let relative = Path::new(path);
                if path.is_empty()
                    || !relative
                        .components()
                        .all(|part| matches!(part, Component::Normal(_) | Component::CurDir))
                {
                    return Err("must be a relative path inside the shared folder".into());
                }
                inside(&policy, scope, &scope.root.join(relative))?;
            }
            Ok(())
        }
        Constraint::PathIsSharedRoot | Constraint::GitRootIsSharedRoot => {
            let policy = root_policy(scope)?;
            let [path] = strings(value)?[..] else {
                return Err("must be one path".into());
            };
            let resolved = policy
                .resolve(Path::new(path))
                .map_err(|_| "is not the shared folder")?;
            if resolved != scope.root {
                return Err("is not the shared folder".into());
            }
            if constraint == Constraint::GitRootIsSharedRoot
                && std::fs::symlink_metadata(scope.root.join(".git")).is_err()
            {
                return Err("is not the top level of a Git repository".into());
            }
            Ok(())
        }
        Constraint::WorkspaceIsShared => match value.as_str() {
            Some(id) if id == scope.workspace_id => Ok(()),
            _ => Err("is not the shared workspace".into()),
        },
        Constraint::SessionIsShared => match value.as_str() {
            Some(id) if scope.sessions.contains(id) => Ok(()),
            _ => Err("is not a shared session".into()),
        },
        Constraint::TerminalIsShared => match value.as_str() {
            Some(id) if scope.terminals.contains(id) => Ok(()),
            _ => Err("is not a shared terminal".into()),
        },
        Constraint::WatchOwnedByGuest => match value.as_u64() {
            Some(id) if guest.owns_watch(id) => Ok(()),
            _ => Err("was not created by this guest".into()),
        },
        Constraint::SearchOwnedByGuest => match value.as_str() {
            Some(id) if guest.owns_search(id) => Ok(()),
            _ => Err("was not started by this guest".into()),
        },
    }
}

/// The form of an event a guest connection may receive, or `None`. Unknown events never pass.
pub(crate) fn guest_event(
    scope: &Scope,
    guest: &GuestIdentity,
    event: &EventEnvelope,
) -> Option<EventEnvelope> {
    let payload = &event.payload;
    let Some(constraint) = POLICY.events.get(&event.event) else {
        let mut event = crate::share::share_event(scope, guest, event)?;
        return crate::share::hidden::filter_event(
            &scope.root,
            &scope.hidden,
            &event.event,
            &mut event.payload,
        )
        .then_some(event);
    };
    let visible = match constraint {
        Constraint::WatchOwnedByGuest => payload["watchId"]
            .as_u64()
            .is_some_and(|id| guest.owns_watch(id)),
        Constraint::SearchOwnedByGuest => payload["searchId"]
            .as_str()
            .is_some_and(|id| guest.owns_search(id)),
        Constraint::TerminalIsShared => payload["ptyId"]
            .as_str()
            .is_some_and(|id| scope.terminals.contains(id)),
        Constraint::SessionIsShared => payload["sessionId"]
            .as_str()
            .or_else(|| payload["session"]["id"].as_str())
            .is_some_and(|id| scope.sessions.contains(id)),
        Constraint::WorkspaceIsShared => {
            payload["workspaceId"].as_str() == Some(scope.workspace_id.as_str())
                && payload["path"]
                    .as_str()
                    .is_none_or(|path| vc_platform::path_within(Path::new(path), &scope.root))
        }
        _ => false,
    };
    if !visible {
        return None;
    }
    let mut event = event.clone();
    crate::share::hidden::filter_event(&scope.root, &scope.hidden, &event.event, &mut event.payload)
        .then_some(event)
}
