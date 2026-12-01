use super::{
    Result,
    actor::{Completion, Message},
    contracts,
    services::Services,
};
use std::{
    process::Stdio,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncRead, AsyncReadExt},
    process::Command,
    sync::{broadcast, mpsc},
};
use vc_protocol::*;

async fn blocking<T: Send + 'static>(
    run: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T> {
    tokio::task::spawn_blocking(run)
        .await
        .map_err(|e| RpcError::internal(e.to_string()))?
}

/// One agent turn, bounded by `timeout_secs`: on expiry the turn is cancelled (its process
/// ends) and the error is `timeout`. A turn the user cancelled is `cancelled`, never an answer.
/// A failed turn's error carries the agent's error code as `details.kind`.
pub async fn turn(
    services: Arc<Services>,
    tx: mpsc::WeakUnboundedSender<Message>,
    session: String,
    key: Option<String>,
    prompt: String,
    timeout_secs: u32,
) -> Result<String> {
    let run = run_turn(services.clone(), tx, session.clone(), key, prompt);
    match tokio::time::timeout(Duration::from_secs(timeout_secs.into()), run).await {
        Ok(result) => result,
        Err(_) => {
            let agents = services.deps.agents.clone();
            let id = session.clone();
            if let Err(error) = blocking(move || agents.cancel(&id)).await {
                tracing::warn!(%error, "Could not cancel a timed-out mission turn");
            }
            // The slot is released only once the agent's process has ended, so a retry or
            // the next task never runs beside it.
            let deadline = Instant::now() + Duration::from_secs(10);
            while services.deps.agents.running(&session).unwrap_or(false)
                && Instant::now() < deadline
            {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            Err(
                RpcError::timeout(format!("Agent turn timed out after {timeout_secs} s"))
                    .with_details(serde_json::json!({"kind": "timeout"})),
            )
        }
    }
}

async fn run_turn(
    services: Arc<Services>,
    tx: mpsc::WeakUnboundedSender<Message>,
    session: String,
    key: Option<String>,
    prompt: String,
) -> Result<String> {
    let mut events = services.deps.events.subscribe();
    let previous = services.deps.agents.session(&session)?.last_seq;
    let starter = services.clone();
    let id = session.clone();
    blocking(move || {
        starter.send_turn(AgentSendParams {
            session_id: id,
            text: prompt,
            context: None,
            override_spending_limit: None,
            proposed_by: None,
        })
    })
    .await?;
    loop {
        let check = match events.recv().await {
            Ok(envelope)
                if envelope.event == "agents.sessionChanged"
                    && envelope.payload["session"]["id"] == session =>
            {
                true
            }
            Ok(_) => false,
            Err(broadcast::error::RecvError::Lagged(_)) => true,
            Err(broadcast::error::RecvError::Closed) => {
                return Err(RpcError::unavailable("Agent event stream ended"));
            }
        };
        if !check {
            continue;
        }
        let state = services.deps.agents.session(&session)?;
        if let Some(key) = &key
            && let Some(tx) = tx.upgrade()
        {
            let _ = tx.send(Message::Permission(
                key.clone(),
                state.status == AgentStatus::AwaitingPermission,
            ));
        }
        if matches!(
            state.status,
            AgentStatus::Running | AgentStatus::AwaitingPermission
        ) || state.last_seq <= previous
        {
            continue;
        }
        let agents = services.deps.agents.clone();
        let id = session.clone();
        let result = blocking(move || {
            agents.get(AgentGetParams {
                session_id: id,
                after_seq: Some(previous),
                before_seq: None,
                limit: Some(20_000),
            })
        })
        .await?;
        if result.events.iter().any(|entry| {
            matches!(&entry.event, AgentEvent::TurnCompleted { stop_reason: Some(reason), .. } if reason == "cancelled")
        }) {
            return Err(RpcError::cancelled("The agent turn was cancelled"));
        }
        let error = result.events.iter().rev().find_map(|entry| {
            if let AgentEvent::Error { message, code, .. } = &entry.event {
                Some((message.as_str(), code))
            } else {
                None
            }
        });
        if state.status != AgentStatus::Idle {
            let (message, code) = error.unzip();
            return Err(RpcError::io(message.unwrap_or("Agent turn failed"))
                .with_details(serde_json::json!({"kind": code})));
        }
        let answer = result
            .events
            .iter()
            .filter_map(|entry| {
                if let AgentEvent::AssistantMessage { text, .. } = &entry.event {
                    Some(text.as_str())
                } else {
                    None
                }
            })
            .next_back()
            .unwrap_or_default();
        return Ok(answer.to_owned());
    }
}

pub async fn plan(
    services: Arc<Services>,
    tx: mpsc::WeakUnboundedSender<Message>,
    session: String,
    prompt: String,
    timeout_secs: u32,
) -> Result<Completion> {
    // The planner reports its permission state under its reserved key, "".
    let mut answer = turn(
        services.clone(),
        tx.clone(),
        session.clone(),
        Some(String::new()),
        prompt,
        timeout_secs,
    )
    .await?;
    let mut result = contracts::plan(&answer);
    if let Err(error) = &result {
        match turn(
            services,
            tx,
            session,
            Some(String::new()),
            format!(
                "The previous answer failed validation: {}\nReturn the corrected plan.\n{}",
                error.message,
                contracts::PLAN
            ),
            timeout_secs,
        )
        .await
        {
            Ok(retry) => {
                answer = retry;
                result = contracts::plan(&answer);
            }
            Err(error) => {
                return Ok(Completion::Plan(answer, Err(error.message)));
            }
        }
    }
    Ok(Completion::Plan(answer, result.map_err(|e| e.message)))
}

pub async fn review(
    services: Arc<Services>,
    tx: mpsc::WeakUnboundedSender<Message>,
    session: String,
    key: String,
    prompt: String,
    timeout_secs: u32,
) -> Result<Completion> {
    let result = crate::review_contract::run(prompt, |prompt| {
        turn(
            services.clone(),
            tx.clone(),
            session.clone(),
            Some(key.clone()),
            prompt,
            timeout_secs,
        )
    })
    .await;
    match result {
        // A reviewer turn that was cancelled or timed out stops the task; it is no answer.
        Err(failure)
            if failure.turn_error.as_ref().is_some_and(|error| {
                matches!(error.code, ErrorCode::Cancelled | ErrorCode::Timeout)
            }) =>
        {
            Err(failure
                .turn_error
                .unwrap_or_else(|| RpcError::internal(failure.reason)))
        }
        result => Ok(Completion::Review(result.map_err(|e| e.reason))),
    }
}

pub async fn validate(options: MissionValidation, cwd: String) -> Result<Completion> {
    validate_command(options, cwd)
        .await
        .map(Completion::Validation)
}

pub async fn validate_command(
    options: MissionValidation,
    cwd: String,
) -> Result<MissionValidationResult> {
    let (program, args) = options
        .argv
        .split_first()
        .ok_or_else(|| RpcError::invalid_params("Validation command is empty"))?;
    let start = Instant::now();
    let mut command = Command::from(vc_platform::command_in(
        std::path::Path::new(program),
        std::path::Path::new(&cwd),
        std::env::var_os("PATH").as_deref(),
    )?);
    // A validation command runs agent-written code: it gets the agent environment, with no
    // vendor CLI's variables (no agent's API key).
    vc_agents::protect_environment(&mut command, &[])
        .args(args)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let mut child = vc_platform::spawn_tree(&mut command)?;
    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| RpcError::io("Validation stdout is unavailable"))?;
    let mut stderr = child
        .stderr
        .take()
        .ok_or_else(|| RpcError::io("Validation stderr is unavailable"))?;
    let mut tail = Vec::new();
    let duration = Duration::from_secs(options.timeout_secs.into());
    let finished = tokio::time::timeout(duration, async {
        let (status, dropped) =
            tokio::try_join!(child.wait(), capture(&mut stdout, &mut stderr, &mut tail))?;
        Ok::<_, std::io::Error>((status, dropped))
    })
    .await;
    let timed_out = finished.is_err();
    let (exit_code, dropped) = match finished {
        Ok(finished) => {
            let (status, dropped) = finished?;
            (status.code(), dropped)
        }
        Err(_) => {
            child.kill().await?;
            // The capture stopped mid-read: its first line may be a fragment.
            (None, true)
        }
    };
    Ok(MissionValidationResult {
        command: options.argv,
        exit_code,
        output_tail: tail_text(&tail, dropped),
        duration_ms: start.elapsed().as_millis() as u64,
        timed_out,
    })
}

/// The captured tail as redacted text. When older output was dropped, the first line is a
/// fragment: a secret cut there matches neither a known value nor a pattern, so the fragment
/// goes before redaction (secrets do not span lines).
fn tail_text(tail: &[u8], dropped: bool) -> String {
    let output = String::from_utf8_lossy(tail);
    let offset = output.ceil_char_boundary(output.len().saturating_sub(16384));
    let output = &output[offset..];
    let whole = match dropped || offset > 0 {
        true => output.find('\n').map_or("", |line| &output[line + 1..]),
        false => output,
    };
    vc_agents::scrub(whole)
}

/// Keeps the last 16 KiB of both streams; whether older output was dropped.
async fn capture(
    a: &mut (impl AsyncRead + Unpin),
    b: &mut (impl AsyncRead + Unpin),
    tail: &mut Vec<u8>,
) -> std::io::Result<bool> {
    let mut dropped = false;
    let (mut a_open, mut b_open) = (true, true);
    let (mut first, mut second) = ([0; 4096], [0; 4096]);
    while a_open || b_open {
        tokio::select! {
            size=a.read(&mut first),if a_open=>{let size=size?;a_open=size>0;tail.extend_from_slice(&first[..size]);}
            size=b.read(&mut second),if b_open=>{let size=size?;b_open=size>0;tail.extend_from_slice(&second[..size]);}
        }
        if tail.len() > 16384 {
            dropped = true;
            tail.drain(..tail.len() - 16384);
        }
    }
    Ok(dropped)
}

#[cfg(test)]
mod tests {
    use super::tail_text;

    #[test]
    fn a_dropped_head_takes_its_fragment_line_with_it() {
        // The cut fell inside `sk-ant-…`: what is left matches no pattern, so the line goes.
        let fragment = b"-api03-FRAGMENTEDSECRETTAIL0123\nok sk-abcdefghijklmnop\nlast\n";
        assert_eq!(tail_text(fragment, true), "ok [redacted]\nlast\n");
        // Nothing dropped: the first line is whole and is kept (redacted).
        assert_eq!(
            tail_text(b"key sk-abcdefghijklmnop\nlast\n", false),
            "key [redacted]\nlast\n"
        );
        // More than the window: the head is cut here, so its first line goes too.
        let long = [b"x".repeat(20_000), b"\nkept\n".to_vec()].concat();
        assert_eq!(tail_text(&long, false), "kept\n");
    }
}
