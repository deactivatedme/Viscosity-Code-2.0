//! Codex sign-in and plan limits through `codex app-server`, used only for reads. The
//! interface is marked experimental upstream. Wire format as researched from the Codex
//! source (docs/INTEGRATIONS.md): newline-delimited JSON-RPC over stdio, messages written
//! without the `"jsonrpc"` member and accepted with or without it. Agent turns stay on the
//! existing Codex adapters.
use crate::process;
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::{ChildStdin, ChildStdout},
};
use vc_platform::TreeChild;
use vc_protocol::{Provenance, UsageLimit};

/// Any answer that does not have the researched shape.
pub const SHAPE: &str = "Codex did not return limits in the expected form";
/// Limit reports are kept under the native CLI's id; `codex-acp` shares them.
pub const ADAPTER_ID: &str = "codex";

#[derive(Debug, Default)]
pub struct CodexRead {
    pub signed_in: Option<bool>,
    pub method: Option<String>,
    pub plan: Option<String>,
    pub limits: Vec<UsageLimit>,
    /// `limits` is Codex's whole current report (possibly empty: signed out, an API-key
    /// sign-in, no windows), so it replaces every earlier one. False when the read failed.
    pub complete: bool,
    pub problem: Option<String>,
}

/// The longest line accepted from the server; a longer one is a shape failure.
const MAX_LINE: u64 = 1024 * 1024;

/// The Codex executable the native adapter would run.
pub fn executable(requested: Option<&Path>) -> Option<PathBuf> {
    process::executable("codex", requested)
}

enum Fail {
    Shape,
    Exited,
    Io,
}

struct Connection {
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    next: u64,
}

impl Connection {
    async fn send(&mut self, message: Value) -> Result<(), Fail> {
        let mut line = message.to_string();
        line.push('\n');
        self.input
            .write_all(line.as_bytes())
            .await
            .map_err(|_| Fail::Io)?;
        self.input.flush().await.map_err(|_| Fail::Io)
    }

    /// One line from the server, at most `MAX_LINE` bytes, so a server that never writes a
    /// newline cannot grow memory until the timeout.
    async fn line(&mut self) -> Result<Vec<u8>, Fail> {
        let mut line = Vec::new();
        let read = (&mut self.output)
            .take(MAX_LINE)
            .read_until(b'\n', &mut line)
            .await
            .map_err(|_| Fail::Io)?;
        match read {
            0 => Err(Fail::Exited),
            n if n as u64 == MAX_LINE && !line.ends_with(b"\n") => Err(Fail::Shape),
            _ => Ok(line),
        }
    }

    /// Sends one request and waits for its answer: `Err` inside for a JSON-RPC error.
    /// Notifications are skipped and every request from the server is refused, so an
    /// unknown request cannot hold the read up.
    async fn request(
        &mut self,
        method: &str,
        params: Value,
    ) -> Result<Result<Value, String>, Fail> {
        self.next += 1;
        let id = self.next;
        self.send(json!({"id": id, "method": method, "params": params}))
            .await?;
        loop {
            let line = self.line().await?;
            if line.trim_ascii().is_empty() {
                continue;
            }
            let message: Value = serde_json::from_slice(&line).map_err(|_| Fail::Shape)?;
            if let Some(name) = message.get("method").and_then(Value::as_str) {
                if let Some(request) = message.get("id").filter(|id| !id.is_null()) {
                    self.send(json!({"id": request, "error": {
                        "code": -32601,
                        "message": format!("Viscosity Code does not handle {name}")
                    }}))
                    .await?;
                }
                continue;
            }
            if message.get("id") != Some(&json!(id)) {
                continue;
            }
            if let Some(error) = message.get("error") {
                let text = error["message"].as_str().ok_or(Fail::Shape)?;
                return Ok(Err(process::filtered(text)));
            }
            return message.get("result").cloned().map(Ok).ok_or(Fail::Shape);
        }
    }
}

/// Launches `codex app-server`, reads the account and its rate-limit meter, and closes it.
/// A server that does not finish within `limit` is stopped and the read reports that.
pub async fn read(path: &Path, limit: Duration, observed_at: &str) -> CodexRead {
    let mut command = match process::command(path, super::codex::ENVIRONMENT) {
        Ok(command) => command,
        Err(error) => return problem(process::scrub(&error.to_string())),
    };
    command
        .arg("app-server")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(unix)]
    command.process_group(0);
    let mut child = match vc_platform::spawn_tree(&mut command) {
        Ok(child) => child,
        Err(error) => {
            return problem(process::scrub(&format!(
                "Could not start Codex app-server: {error}"
            )));
        }
    };
    let (Some(input), Some(output)) = (child.stdin.take(), child.stdout.take()) else {
        close(child).await;
        return problem("Codex app-server did not open its standard streams".into());
    };
    let mut connection = Connection {
        input,
        output: BufReader::new(output),
        next: 0,
    };
    let result = tokio::time::timeout(limit, exchange(&mut connection, observed_at)).await;
    drop(connection);
    close(child).await;
    match result {
        Ok(Ok(read)) => read,
        Ok(Err(Fail::Shape)) => problem(SHAPE.into()),
        Ok(Err(Fail::Exited | Fail::Io)) => {
            problem("Codex app-server ended before it answered".into())
        }
        Err(_) => problem(format!(
            "Codex app-server did not answer within {} s",
            limit.as_secs()
        )),
    }
}

fn problem(text: String) -> CodexRead {
    CodexRead {
        problem: Some(text),
        ..CodexRead::default()
    }
}

/// Closing stdin ends the server; one that keeps running is killed with its process group.
async fn close(mut child: TreeChild) {
    if tokio::time::timeout(Duration::from_secs(2), child.wait())
        .await
        .is_err()
    {
        #[cfg(unix)]
        process::signal(child.id(), rustix::process::Signal::KILL);
        let _ = child.kill().await;
    }
}

async fn exchange(connection: &mut Connection, observed_at: &str) -> Result<CodexRead, Fail> {
    let started = connection
        .request(
            "initialize",
            json!({"clientInfo": {
                "name": "viscosity-code",
                "title": "Viscosity Code",
                "version": env!("CARGO_PKG_VERSION")
            }}),
        )
        .await?;
    if let Err(message) = started {
        return Ok(problem(format!(
            "Codex app-server refused to start: {message}"
        )));
    }
    connection.send(json!({"method": "initialized"})).await?;
    let account = match connection.request("account/read", json!({})).await? {
        Ok(result) => result,
        Err(message) => {
            return Ok(problem(format!(
                "Codex could not read the account: {message}"
            )));
        }
    };
    let mut read = match account_state(&account)? {
        Some(read) => read,
        None => {
            return Ok(CodexRead {
                signed_in: Some(false),
                complete: true,
                problem: Some("Codex is not signed in. Sign in with Codex itself.".into()),
                ..CodexRead::default()
            });
        }
    };
    if read.method.as_deref() != Some("ChatGPT") {
        read.problem = Some(
            "Codex plan limits are read only for a ChatGPT sign-in; Codex is signed in with an API key."
                .into(),
        );
        read.complete = true;
        return Ok(read);
    }
    match connection
        .request("account/rateLimits/read", json!({}))
        .await?
    {
        Ok(result) => match rate_limits(&result, observed_at) {
            Ok((limits, plan, reached)) => {
                read.limits = limits;
                read.plan = read.plan.or(plan);
                read.complete = true;
                if let Some(reached) = reached {
                    read.problem = Some(format!(
                        "Codex reports {reached} without naming a window or a reset time"
                    ));
                }
            }
            Err(_) => read.problem = Some(SHAPE.into()),
        },
        Err(message) => read.problem = Some(format!("Codex did not return limits: {message}")),
    }
    Ok(read)
}

/// `account/read` -> `{account, requiresOpenaiAuth, userId}`; `None` when not signed in.
fn account_state(result: &Value) -> Result<Option<CodexRead>, Fail> {
    let account = result.get("account").ok_or(Fail::Shape)?;
    if account.is_null() {
        return Ok(None);
    }
    let read = match account["type"].as_str() {
        Some("apiKey") => CodexRead {
            signed_in: Some(true),
            method: Some("API key".into()),
            ..CodexRead::default()
        },
        Some("chatgpt") => CodexRead {
            signed_in: Some(true),
            method: Some("ChatGPT".into()),
            plan: optional_text(&account["planType"])?,
            ..CodexRead::default()
        },
        _ => return Err(Fail::Shape),
    };
    Ok(Some(read))
}

fn optional_text(value: &Value) -> Result<Option<String>, Fail> {
    match value {
        Value::Null => Ok(None),
        Value::String(text) if !text.is_empty() && text.len() <= 64 => {
            Ok(Some(process::scrub(text)))
        }
        _ => Err(Fail::Shape),
    }
}

fn optional_int(value: &Value) -> Result<Option<i64>, Fail> {
    match value {
        Value::Null => Ok(None),
        value => value.as_i64().map(Some).ok_or(Fail::Shape),
    }
}

/// `account/rateLimits/read` -> `{rateLimits: {primary, secondary, rateLimitReachedType,
/// planType, ...}}`. Each window is `{usedPercent, windowDurationMins, resetsAt}` with the
/// reset in Unix seconds. Nothing is derived beyond the unit change of `usedPercent`.
/// The third value is a reached type that no used-up window explains (for example a credit
/// condition): it is reported as a status of the whole account, with no reset.
type Snapshot = (Vec<UsageLimit>, Option<String>, Option<String>);
fn rate_limits(result: &Value, observed_at: &str) -> Result<Snapshot, Fail> {
    let snapshot = result
        .get("rateLimits")
        .filter(|value| value.is_object())
        .ok_or(Fail::Shape)?;
    let reached = optional_text(snapshot.get("rateLimitReachedType").unwrap_or(&Value::Null))?;
    let plan = optional_text(snapshot.get("planType").unwrap_or(&Value::Null))?;
    let now = chrono::Utc::now().timestamp() as f64;
    let mut windows = Vec::new();
    for name in ["primary", "secondary"] {
        let window = snapshot.get(name).unwrap_or(&Value::Null);
        if window.is_null() {
            continue;
        }
        let used = window["usedPercent"].as_f64().ok_or(Fail::Shape)?;
        if !(0.0..=1000.0).contains(&used) {
            return Err(Fail::Shape);
        }
        let minutes = optional_int(&window["windowDurationMins"])?;
        let resets_at = optional_int(&window["resetsAt"])?.map(|seconds| seconds as f64);
        let label = match minutes {
            Some(m) if m > 0 && m % 1440 == 0 => format!("{name} ({}d)", m / 1440),
            Some(m) if m > 0 && m % 60 == 0 => format!("{name} ({}h)", m / 60),
            Some(m) if m > 0 => format!("{name} ({m} min)"),
            _ => name.into(),
        };
        windows.push(UsageLimit {
            adapter_id: ADAPTER_ID.into(),
            window: label,
            status: None,
            resets_at,
            utilization: Some(used / 100.0),
            observed_at: observed_at.into(),
            provenance: Some(Provenance::Reported),
            current: resets_at.is_some_and(|reset| reset > now),
        });
    }
    // The reached type belongs to the snapshot, not to a window: only a window that is itself
    // used up carries it (and its reset). Otherwise it stays an account status with no reset.
    let mut unexplained = reached.clone();
    if let Some(reached) = reached {
        for window in &mut windows {
            if window.utilization.is_some_and(|u| u >= 1.0) {
                window.status = Some(reached.clone());
                unexplained = None;
            }
        }
    }
    Ok((windows, plan, unexplained))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_resets_and_utilisation_are_read_as_reported() {
        let future = chrono::Utc::now().timestamp() + 3600;
        let (limits, plan, reached) = rate_limits(
            &json!({"rateLimits": {
                "limitId": "codex", "planType": "pro", "credits": null,
                "primary": {"usedPercent": 42, "windowDurationMins": 300, "resetsAt": future},
                "secondary": {"usedPercent": 100, "windowDurationMins": 10080, "resetsAt": 1000},
                "rateLimitReachedType": "rate_limit_reached"
            }, "rateLimitsByLimitId": null}),
            "2026-12-01T00:00:00Z",
        )
        .ok()
        .unwrap();
        assert_eq!(plan.as_deref(), Some("pro"));
        assert_eq!(
            reached, None,
            "the used-up window explains the reached type"
        );
        assert_eq!(limits.len(), 2);
        assert_eq!(limits[0].window, "primary (5h)");
        assert_eq!(limits[0].utilization, Some(0.42));
        assert_eq!(limits[0].resets_at, Some(future as f64));
        assert_eq!(limits[0].status, None);
        assert!(limits[0].current);
        assert_eq!(limits[1].window, "secondary (7d)");
        assert_eq!(limits[1].status.as_deref(), Some("rate_limit_reached"));
        assert!(!limits[1].current, "a reset in the past is not current");
        assert_eq!(limits[1].provenance, Some(Provenance::Reported));
    }

    #[test]
    fn unexpected_shapes_are_refused_not_guessed() {
        for bad in [
            json!({}),
            json!({"rateLimits": null}),
            json!({"rateLimits": {"primary": {"usedPercent": "most"}}}),
            json!({"rateLimits": {"primary": {"usedPercent": 10, "resetsAt": "soon"}}}),
            json!({"rateLimits": {"primary": {"usedPercent": -5}}}),
            json!({"rateLimits": {"rateLimitReachedType": 3}}),
        ] {
            assert!(rate_limits(&bad, "now").is_err(), "{bad}");
        }
        assert!(matches!(
            account_state(&json!({"account": {"type": "other"}})),
            Err(Fail::Shape)
        ));
        assert!(matches!(account_state(&json!({})), Err(Fail::Shape)));
        assert!(matches!(account_state(&json!({"account": null})), Ok(None)));
        let api =
            account_state(&json!({"account": {"type": "apiKey"}, "requiresOpenaiAuth": true}))
                .ok()
                .flatten()
                .unwrap();
        assert_eq!(api.method.as_deref(), Some("API key"));
        // Window-less snapshot: nothing is reported, nothing is made up.
        let (limits, _, _) = rate_limits(&json!({"rateLimits": {"primary": null}}), "now")
            .ok()
            .unwrap();
        assert!(limits.is_empty());
    }

    #[test]
    fn a_reached_type_marks_only_used_up_windows() {
        let (limits, _, reached) = rate_limits(
            &json!({"rateLimits": {
                "primary": {"usedPercent": 40, "windowDurationMins": 300, "resetsAt": 4000000000u64},
                "secondary": {"usedPercent": 7, "windowDurationMins": 10080, "resetsAt": 4000000000u64},
                "rateLimitReachedType": "credits_depleted"
            }}),
            "now",
        )
        .ok()
        .unwrap();
        assert!(limits.iter().all(|limit| limit.status.is_none()));
        assert!(limits.iter().all(|limit| !vc_protocol::limit_exhausted(
            limit.status.as_deref(),
            limit.utilization
        )));
        assert_eq!(reached.as_deref(), Some("credits_depleted"));
    }
}
