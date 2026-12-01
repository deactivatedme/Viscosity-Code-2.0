use crate::{
    Transport,
    diagnostic::{Result, failure},
};
use std::{
    net::Ipv4Addr,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};
use tokio::{
    net::TcpListener,
    sync::Mutex,
    task::{AbortHandle, JoinSet},
};
use vc_protocol::{TunnelAdd, TunnelStatus};

pub struct Tunnel {
    pub options: TunnelAdd,
    id: String,
    port: Mutex<u16>,
    runtime: Mutex<Runtime>,
    connections: AtomicU64,
    sent: AtomicU64,
    received: AtomicU64,
}
struct Runtime {
    state: String,
    reason: Option<String>,
    diagnostic: Option<vc_protocol::SshDiagnostic>,
    task: Option<AbortHandle>,
}
impl Drop for Runtime {
    fn drop(&mut self) {
        if let Some(task) = &self.task {
            task.abort();
        }
    }
}

impl Tunnel {
    pub fn new(options: TunnelAdd) -> Arc<Self> {
        Arc::new(Self {
            port: Mutex::new(options.local_port),
            options,
            id: uuid::Uuid::new_v4().to_string(),
            runtime: Mutex::new(Runtime {
                state: "unreachable".into(),
                reason: None,
                diagnostic: None,
                task: None,
            }),
            connections: AtomicU64::new(0),
            sent: AtomicU64::new(0),
            received: AtomicU64::new(0),
        })
    }

    pub async fn status(&self) -> TunnelStatus {
        let runtime = self.runtime.lock().await;
        TunnelStatus {
            tunnel_id: self.id.clone(),
            connection_id: self.options.connection_id.clone(),
            local_port: *self.port.lock().await,
            remote_host: self.options.remote_host.clone(),
            remote_port: self.options.remote_port,
            label: self.options.label.clone(),
            state: runtime.state.clone(),
            reason: runtime.reason.clone(),
            connections: self.connections.load(Ordering::Relaxed),
            bytes_sent: self.sent.load(Ordering::Relaxed),
            bytes_received: self.received.load(Ordering::Relaxed),
            diagnostic: runtime.diagnostic.clone(),
        }
    }

    pub async fn stop(&self, reason: &str) {
        let mut runtime = self.runtime.lock().await;
        if let Some(task) = runtime.task.take() {
            task.abort();
        }
        runtime.state = "unreachable".into();
        runtime.reason = Some(reason.into());
        runtime.diagnostic = None;
    }

    pub async fn check(self: &Arc<Self>, transport: Arc<Transport>) -> Result<()> {
        let mut runtime = self.runtime.lock().await;
        let listener = if runtime.task.is_none() {
            let port = *self.port.lock().await;
            match TcpListener::bind((Ipv4Addr::LOCALHOST, port)).await {
                Ok(listener) => {
                    *self.port.lock().await = listener.local_addr()?.port();
                    Some(listener)
                }
                Err(error) => {
                    let error: crate::Failure = error.into();
                    runtime.state = error.0.kind.clone();
                    runtime.reason = Some(error.to_string());
                    runtime.diagnostic = Some((*error.0).clone());
                    return Err(error);
                }
            }
        } else {
            None
        };
        match transport
            .direct(&self.options.remote_host, self.options.remote_port, 0)
            .await
        {
            Ok(channel) => {
                let _ = channel.close().await;
            }
            Err(error) => {
                if let Some(task) = runtime.task.take() {
                    task.abort();
                }
                runtime.state = "unreachable".into();
                runtime.reason = Some(error.to_string());
                runtime.diagnostic = Some((*error.0).clone());
                return Err(error);
            }
        }
        if let Some(listener) = listener {
            let this = Arc::downgrade(self);
            let task = tokio::spawn(async move {
                let mut streams = JoinSet::new();
                loop {
                    tokio::select! {
                        incoming = listener.accept() => {
                            let Ok((socket, peer)) = incoming else { break; };
                            let Some(tunnel) = this.upgrade() else { break; };
                            let ssh = transport.clone();
                            streams.spawn(async move {
                                let Ok(channel) = ssh.direct(&tunnel.options.remote_host,tunnel.options.remote_port,peer.port()).await else { return; };
                                tunnel.connections.fetch_add(1, Ordering::Relaxed);
                                let (mut local_read, mut local_write) = socket.into_split();
                                let (mut remote_read, mut remote_write) = tokio::io::split(channel.into_stream());
                                let _ = tokio::try_join!(
                                    relay(&mut local_read, &mut remote_write, &tunnel.sent),
                                    relay(&mut remote_read, &mut local_write, &tunnel.received),
                                );
                            });
                        }
                        _ = streams.join_next(), if !streams.is_empty() => {}
                    }
                }
            });
            runtime.task = Some(task.abort_handle());
        }
        runtime.state = "active".into();
        runtime.reason = None;
        runtime.diagnostic = None;
        Ok(())
    }
}

async fn relay<R: tokio::io::AsyncRead + Unpin, W: tokio::io::AsyncWrite + Unpin>(
    input: &mut R,
    output: &mut W,
    counter: &AtomicU64,
) -> std::io::Result<()> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut buffer = [0; 32768];
    loop {
        let read = input.read(&mut buffer).await?;
        if read == 0 {
            return output.shutdown().await;
        }
        let mut pending = &buffer[..read];
        while !pending.is_empty() {
            let written = output.write(pending).await?;
            if written == 0 {
                return Err(std::io::ErrorKind::WriteZero.into());
            }
            counter.fetch_add(written as u64, Ordering::Relaxed);
            pending = &pending[written..];
        }
    }
}

pub async fn internal(
    transport: Arc<Transport>,
    connection_id: String,
    port: u16,
) -> Result<Arc<Tunnel>> {
    if port == 0 {
        return Err(failure(
            "helper_not_running",
            "Helper reported an invalid port",
        ));
    }
    let tunnel = Tunnel::new(TunnelAdd {
        connection_id,
        local_port: 0,
        remote_host: "127.0.0.1".into(),
        remote_port: port,
        label: None,
    });
    tokio::time::timeout(Duration::from_secs(10), tunnel.check(transport))
        .await
        .map_err(|_| failure("helper_not_running", "Helper tunnel probe timed out"))??;
    Ok(tunnel)
}
