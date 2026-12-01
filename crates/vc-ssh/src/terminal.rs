use crate::{
    Event, Transport,
    diagnostic::{Result, failure, timed},
    transport::quote,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use russh::ChannelMsg;
use std::{sync::Arc, time::Duration};
use tokio::sync::{Mutex, mpsc};
use vc_protocol::{RemoteTerminalData, RemoteTerminalExit, RemoteTerminalScrollback};

pub struct Terminal {
    input: mpsc::Sender<Input>,
    scrollback: Arc<Mutex<vc_pty::Scrollback>>,
    pub directory: Option<String>,
    pub created_at: String,
}
enum Input {
    Write(String),
    Resize(u16, u16),
    Close(Option<String>),
}

impl Terminal {
    pub async fn spawn(
        transport: &Transport,
        id: String,
        directory: Option<&str>,
        cols: u16,
        rows: u16,
        emit: Arc<dyn Fn(Event) + Send + Sync>,
    ) -> Result<Self> {
        let mut channel = transport.channel().await?;
        let dimension = |n: u16| u32::from(n.max(1));
        channel
            .request_pty(
                true,
                "xterm-256color",
                dimension(cols),
                dimension(rows),
                0,
                0,
                &[],
            )
            .await?;
        timed(Duration::from_secs(10), async {
            match channel.wait().await {
                Some(ChannelMsg::Success) => Ok(()),
                _ => Err(failure(
                    "channel_open_failed",
                    "The server did not grant a PTY",
                )),
            }
        })
        .await?;
        if let Some(directory) = directory {
            if directory.contains('\0') {
                return Err(failure("protocol", "Directory contains a NUL byte"));
            }
            let script = format!(
                "cd -- {} && exec \"${{SHELL:-/bin/sh}}\" -l",
                quote(directory)
            );
            channel.exec(true, script).await?;
        } else {
            channel.request_shell(true).await?;
        }
        let (input, mut inputs) = mpsc::channel(32);
        let scrollback = Arc::new(Mutex::new(vc_pty::Scrollback::default()));
        let buffer = scrollback.clone();
        tokio::spawn(async move {
            let mut exit_code = None;
            let reason = loop {
                tokio::select! {
                    input = inputs.recv() => match input {
                        Some(Input::Write(data)) => if channel.data_bytes(data.into_bytes()).await.is_err() { break Some("connection lost".into()); },
                        Some(Input::Resize(cols,rows)) => if channel.window_change(dimension(cols), dimension(rows), 0, 0).await.is_err() { break Some("connection lost".into()); },
                        Some(Input::Close(reason)) => break reason,
                        None => break None,
                    },
                    received = channel.wait() => match received {
                        Some(ChannelMsg::Data { data } | ChannelMsg::ExtendedData { data, .. }) => {
                            let offset = buffer.lock().await.append(&data);
                            emit(Event::TerminalData(RemoteTerminalData { terminal_id: id.clone(), offset, data_base64: STANDARD.encode(data) }));
                        }
                        Some(ChannelMsg::ExitStatus { exit_status }) => exit_code = Some(exit_status),
                        Some(ChannelMsg::Failure) => break Some("server rejected the terminal request".into()),
                        Some(ChannelMsg::Close) => break None,
                        None => break exit_code.is_none().then(|| "connection lost".into()),
                        _ => {}
                    }
                }
            };
            let _ = channel.close().await;
            emit(Event::TerminalExit(RemoteTerminalExit {
                terminal_id: id,
                exit_code,
                reason,
            }));
        });
        Ok(Self {
            input,
            scrollback,
            directory: directory.map(str::to_owned),
            created_at: chrono::Utc::now().to_rfc3339(),
        })
    }

    /// Whether the remote shell is still running: its channel task has not ended.
    pub fn running(&self) -> bool {
        !self.input.is_closed()
    }
    pub async fn write(&self, data: String) -> Result<()> {
        self.input
            .send(Input::Write(data))
            .await
            .map_err(|_| failure("disconnected", "Terminal has exited"))
    }
    pub async fn resize(&self, cols: u16, rows: u16) -> Result<()> {
        self.input
            .send(Input::Resize(cols, rows))
            .await
            .map_err(|_| failure("disconnected", "Terminal has exited"))
    }
    pub async fn close(&self, reason: Option<String>) {
        let _ = self.input.send(Input::Close(reason)).await;
    }
    pub async fn attach(&self) -> RemoteTerminalScrollback {
        let contents = self.scrollback.lock().await.attach();
        RemoteTerminalScrollback {
            data_base64: STANDARD.encode(contents.bytes),
            offset: contents.offset,
            next_offset: contents.next_offset,
        }
    }
}
