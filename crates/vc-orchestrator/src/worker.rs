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

pub async fn turn(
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
        let error = result.events.iter().rev().find_map(|entry| {
            if let AgentEvent::Error { message, .. } = &entry.event {
                Some(message.as_str())
            } else {
                None
            }
        });
        if state.status != AgentStatus::Idle {
            return Err(RpcError::io(error.unwrap_or("Agent turn failed")));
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
) -> Result<Completion> {
    let mut answer = turn(services.clone(), tx.clone(), session.clone(), None, prompt).await?;
    let mut result = contracts::plan(&answer);
    if let Err(error) = &result {
        match turn(
            services,
            tx,
            session,
            None,
            format!(
                "The previous answer failed validation: {}\nReturn the corrected plan.\n{}",
                error.message,
                contracts::PLAN
            ),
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
) -> Result<Completion> {
    let result = crate::review_contract::run(prompt, |prompt| {
        turn(
            services.clone(),
            tx.clone(),
            session.clone(),
            Some(key.clone()),
            prompt,
        )
    })
    .await;
    Ok(Completion::Review(result.map_err(|e| e.reason)))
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
    command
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
        let (status, ()) =
            tokio::try_join!(child.wait(), capture(&mut stdout, &mut stderr, &mut tail))?;
        Ok::<_, std::io::Error>(status)
    })
    .await;
    let timed_out = finished.is_err();
    let exit_code = match finished {
        Ok(status) => status?.code(),
        Err(_) => {
            child.kill().await?;
            None
        }
    };
    let output = String::from_utf8_lossy(&tail);
    let offset = output.ceil_char_boundary(output.len().saturating_sub(16384));
    Ok(MissionValidationResult {
        command: options.argv,
        exit_code,
        output_tail: output[offset..].to_owned(),
        duration_ms: start.elapsed().as_millis() as u64,
        timed_out,
    })
}

async fn capture(
    a: &mut (impl AsyncRead + Unpin),
    b: &mut (impl AsyncRead + Unpin),
    tail: &mut Vec<u8>,
) -> std::io::Result<()> {
    let (mut a_open, mut b_open) = (true, true);
    let (mut first, mut second) = ([0; 4096], [0; 4096]);
    while a_open || b_open {
        tokio::select! {
            size=a.read(&mut first),if a_open=>{let size=size?;a_open=size>0;tail.extend_from_slice(&first[..size]);}
            size=b.read(&mut second),if b_open=>{let size=size?;b_open=size>0;tail.extend_from_slice(&second[..size]);}
        }
        if tail.len() > 16384 {
            tail.drain(..tail.len() - 16384);
        }
    }
    Ok(())
}
