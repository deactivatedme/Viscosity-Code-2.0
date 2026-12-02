use crate::{
    ConnectPlan, KnownKeys, Transport,
    diagnostic::{Failure, Result, failure},
    helper::{self, Configuration, Helper},
    terminal::Terminal,
    tunnel::Tunnel,
};
use std::{
    collections::BTreeMap,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::sync::{Mutex, RwLock};
use vc_protocol::*;

#[derive(Clone)]
pub enum Event {
    State(ServerState),
    TerminalData(RemoteTerminalData),
    TerminalExit(RemoteTerminalExit),
    Tunnel(TunnelStatus),
    Latency(ServerLatency),
}

pub struct Manager {
    known: KnownKeys,
    configuration: Configuration,
    version: String,
    connections: RwLock<BTreeMap<String, Arc<Connection>>>,
    tunnels: RwLock<BTreeMap<String, Arc<Tunnel>>>,
    emit: Arc<dyn Fn(Event) + Send + Sync>,
}
struct Connection {
    id: String,
    plan: ConnectPlan,
    can_reconnect: bool,
    transition: Mutex<()>,
    state: Mutex<ServerState>,
    transport: RwLock<Option<Arc<Transport>>>,
    terminals: RwLock<BTreeMap<String, Arc<Terminal>>>,
    helper: Mutex<Option<Helper>>,
    /// The daemon's allowed directories as last set; written again when a reconnect
    /// reattaches, so a change made while the connection was down is not lost.
    roots: Mutex<Option<Vec<String>>>,
    ended: AtomicBool,
    stop: tokio::sync::Notify,
}

impl Connection {
    /// A persistent daemon outlives this connection: dropping its helper drops only the tunnel.
    fn persistent(&self) -> bool {
        self.plan.profile.options.helper_mode == Some(HelperMode::Persistent)
    }
    /// Whether a session helper is running. `None` for a persistent daemon, which runs
    /// whether or not this connection is attached to it.
    fn attached(&self, helper: &Option<Helper>) -> Option<bool> {
        (!self.persistent()).then_some(helper.is_some())
    }
}

impl Manager {
    pub fn new(
        known: KnownKeys,
        configuration: Configuration,
        version: String,
        emit: impl Fn(Event) + Send + Sync + 'static,
    ) -> Arc<Self> {
        Arc::new(Self {
            known,
            configuration,
            version,
            connections: RwLock::default(),
            tunnels: RwLock::default(),
            emit: Arc::new(emit),
        })
    }
    async fn connection(&self, id: &str) -> Result<Arc<Connection>> {
        self.connections
            .read()
            .await
            .get(id)
            .cloned()
            .ok_or_else(|| failure("disconnected", "Connection does not exist"))
    }
    async fn connected(&self, id: &str) -> Result<(Arc<Connection>, Arc<Transport>)> {
        let connection = self.connection(id).await?;
        let transport = connection
            .transport
            .read()
            .await
            .clone()
            .filter(|transport| !transport.is_closed())
            .ok_or_else(|| failure("disconnected", "Server is not connected"))?;
        Ok((connection, transport))
    }
    async fn state(&self, connection: &Connection, state: &str, diagnostic: Option<SshDiagnostic>) {
        let state = ServerState {
            connection_id: connection.id.clone(),
            server_id: connection.plan.profile.id.clone(),
            state: state.into(),
            reason: diagnostic.as_ref().map(|error| error.summary.clone()),
            diagnostic,
        };
        *connection.state.lock().await = state.clone();
        (self.emit)(Event::State(state));
    }
    pub async fn connect(self: &Arc<Self>, plan: ConnectPlan) -> Result<ServerConnected> {
        let id = uuid::Uuid::new_v4().to_string();
        let state = ServerState {
            connection_id: id.clone(),
            server_id: plan.profile.id.clone(),
            state: "connecting".into(),
            reason: None,
            diagnostic: None,
        };
        let can_reconnect = plan.profile.options.auto_reconnect
            && plan.profile.options.auth_method != SshAuth::Password
            && plan
                .jump
                .as_ref()
                .is_none_or(|jump| jump.options.auth_method != SshAuth::Password)
            && plan.request.passphrase.is_none()
            && plan.request.jump_passphrase.is_none();
        let mut reconnect = plan.clone();
        reconnect.request.passphrase = None;
        reconnect.request.password = None;
        reconnect.request.jump_passphrase = None;
        reconnect.request.jump_password = None;
        let connection = Arc::new(Connection {
            id: id.clone(),
            plan: reconnect,
            can_reconnect,
            transition: Mutex::new(()),
            state: Mutex::new(state),
            transport: RwLock::default(),
            terminals: RwLock::default(),
            helper: Mutex::new(None),
            roots: Mutex::new(None),
            ended: AtomicBool::new(false),
            stop: tokio::sync::Notify::new(),
        });
        {
            let mut connections = self.connections.write().await;
            if connections
                .values()
                .any(|existing| existing.plan.profile.id == connection.plan.profile.id)
            {
                return Err(failure(
                    "protocol",
                    "A connection already exists for this server",
                ));
            }
            connections.insert(id.clone(), connection.clone());
        }
        self.state(&connection, "connecting", None).await;
        let setup = async {
            let transport = Arc::new(Transport::connect(&self.known, &plan).await?);
            let facts = transport
                .probe(connection.plan.profile.options.default_dir.as_deref())
                .await?;
            Ok::<_, Failure>((transport, facts))
        };
        let (transport, facts) = match tokio::select! {
            setup = setup => setup,
            _ = connection.stop.notified() => Err(failure("disconnected","Connect was cancelled")),
        } {
            Ok(result) => result,
            Err(error) => {
                self.connections.write().await.remove(&id);
                self.state(&connection, "disconnected", Some((*error.0).clone()))
                    .await;
                return Err(error);
            }
        };
        drop(plan);
        let _transition = connection.transition.lock().await;
        if connection.ended.load(Ordering::Acquire) {
            transport.close().await;
            return Err(failure("disconnected", "Connect was cancelled"));
        }
        *connection.transport.write().await = Some(transport);
        self.state(&connection, "connected", None).await;
        let manager = Arc::downgrade(self);
        let weak = Arc::downgrade(&connection);
        tokio::spawn(async move {
            let mut elapsed = 0;
            loop {
                tokio::time::sleep(Duration::from_secs(1)).await;
                let (Some(manager), Some(connection)) = (manager.upgrade(), weak.upgrade()) else {
                    break;
                };
                if connection.ended.load(Ordering::Acquire) {
                    break;
                }
                let closed = connection
                    .transport
                    .read()
                    .await
                    .as_ref()
                    .is_none_or(|handle| handle.is_closed());
                if closed {
                    if !manager.recover(&connection).await {
                        break;
                    }
                    elapsed = 0;
                } else {
                    elapsed += 1;
                    if elapsed == 30 {
                        elapsed = 0;
                        manager.health(&connection).await;
                        manager.measure(&connection).await;
                    }
                }
            }
        });
        Ok(ServerConnected {
            connection_id: id,
            facts,
        })
    }
    async fn health(&self, connection: &Connection) {
        let mut helper = connection.helper.lock().await;
        let Some(active) = helper.as_ref() else {
            return;
        };
        if let Err(error) = helper::hello(&active.info.url, &active.info.token).await {
            let directory = active.info.directory.clone();
            if let Some(old) = helper.take() {
                old.stop().await;
            }
            self.state(connection, "connected", Some(*error.0)).await;
            // Persistent mode re-discovers the daemon and starts one only when none is running.
            if connection.plan.profile.options.auto_reconnect
                && let Some(transport) = connection.transport.read().await.clone()
            {
                match helper::attach(
                    transport,
                    &connection.id,
                    &self.configuration,
                    &self.version,
                    Some(directory),
                    connection.persistent(),
                    connection.roots.lock().await.clone(),
                )
                .await
                {
                    Ok(new) => {
                        *helper = Some(new);
                        self.state(connection, "connected", None).await;
                    }
                    Err(error) => self.state(connection, "connected", Some(*error.0)).await,
                }
            }
        }
    }
    /// Measures the SSH round trip and, when a remote workspace is attached, `host.hello`
    /// through its tunnel, and publishes both.
    async fn measure(&self, connection: &Connection) -> ServerLatency {
        let transport = connection.transport.read().await.clone();
        let ssh_ms = match transport {
            Some(transport) => transport.ping().await.ok(),
            None => None,
        };
        let attached = connection
            .helper
            .lock()
            .await
            .as_ref()
            .map(|helper| (helper.info.url.clone(), helper.info.token.clone()));
        let hello_ms = match attached {
            Some((url, token)) => {
                let start = std::time::Instant::now();
                helper::hello(&url, &token)
                    .await
                    .ok()
                    .map(|_| u32::try_from(start.elapsed().as_millis()).unwrap_or(u32::MAX))
            }
            None => None,
        };
        let latency = ServerLatency {
            connection_id: connection.id.clone(),
            server_id: connection.plan.profile.id.clone(),
            measured_at: chrono::Utc::now().to_rfc3339(),
            ssh_ms,
            hello_ms,
        };
        (self.emit)(Event::Latency(latency.clone()));
        latency
    }
    pub async fn latency(&self, id: &str) -> Result<ServerLatency> {
        let (connection, _) = self.connected(id).await?;
        Ok(self.measure(&connection).await)
    }
    /// One probe for every supported agent CLI and runtime dependency. With a remote
    /// workspace attached, the daemon's own view of each agent's sign-in is added.
    pub async fn tools(&self, id: &str) -> Result<ServerTools> {
        let (_, transport) = self.connected(id).await?;
        let mut tools = transport.tools().await?;
        if let Ok(adapters) = self
            .daemon_call(id, "agents.adapters", serde_json::json!({}))
            .await
        {
            for adapter in adapters["adapters"].as_array().into_iter().flatten() {
                let status = &adapter["status"];
                if status["auth"]["state"] != "unauthenticated" {
                    continue;
                }
                let Some(path) = status["executablePath"].as_str() else {
                    continue;
                };
                if let Some(tool) = tools
                    .tools
                    .iter_mut()
                    .find(|tool| tool.path.as_deref() == Some(path))
                {
                    tool.diagnostic = Some(
                        *failure(
                            "agent_signed_out",
                            format!(
                                "{} reports that it is not signed in on the server.",
                                tool.name
                            ),
                        )
                        .0,
                    );
                }
            }
        }
        Ok(tools)
    }
    /// Calls a method on the daemon of the attached remote workspace.
    pub async fn daemon_call(
        &self,
        id: &str,
        method: &str,
        params: serde_json::Value,
    ) -> std::result::Result<serde_json::Value, RpcError> {
        let (connection, _) = self.connected(id).await?;
        let (url, token) = connection
            .helper
            .lock()
            .await
            .as_ref()
            .map(|helper| (helper.info.url.clone(), helper.info.token.clone()))
            .ok_or_else(|| {
                failure(
                    "helper_not_attached",
                    "The remote service is reached through an open remote workspace.",
                )
            })?;
        helper::call(&url, &token, method, params).await
    }
    pub async fn daemon_log(&self, id: &str) -> Result<DaemonLog> {
        let (_, transport) = self.connected(id).await?;
        helper::daemon_log(&transport, &self.version).await
    }
    /// Resolves a project directory on the server; it must exist and be readable and writable.
    pub async fn project_directory(&self, id: &str, directory: &str) -> Result<String> {
        let (_, transport) = self.connected(id).await?;
        transport.directory(directory, true).await
    }
    async fn recover(&self, connection: &Connection) -> bool {
        connection.transport.write().await.take();
        let directory = self.close_children(connection, "connection lost").await;
        let mut reason = failure("disconnected", "The SSH transport closed").0;
        if connection.can_reconnect {
            self.state(connection, "reconnecting", Some((*reason).clone()))
                .await;
            for attempt in 0..10 {
                let delay = backoff_ms(attempt, rand::random_range(0..400));
                let support = async {
                    tokio::time::sleep(Duration::from_millis(delay)).await;
                    Transport::connect(&self.known, &connection.plan).await
                };
                let next = tokio::select! {
                    next = support => next,
                    _ = connection.stop.notified() => return false,
                };
                match next {
                    Ok(transport) => {
                        let _transition = connection.transition.lock().await;
                        if connection.ended.load(Ordering::Acquire) {
                            transport.close().await;
                            return false;
                        }
                        let transport = Arc::new(transport);
                        *connection.transport.write().await = Some(transport.clone());
                        for tunnel in self.forwarding(&connection.id).await {
                            let _ = tunnel.check(transport.clone()).await;
                            (self.emit)(Event::Tunnel(tunnel.status().await));
                        }
                        if let Some(directory) = directory.clone() {
                            match helper::attach(
                                transport,
                                &connection.id,
                                &self.configuration,
                                &self.version,
                                Some(directory),
                                connection.persistent(),
                                connection.roots.lock().await.clone(),
                            )
                            .await
                            {
                                Ok(helper) => *connection.helper.lock().await = Some(helper),
                                Err(error) => {
                                    self.state(connection, "connected", Some(*error.0)).await;
                                    return true;
                                }
                            }
                        }
                        self.state(connection, "connected", None).await;
                        return true;
                    }
                    Err(mut error) => {
                        // These credentials opened this very connection before.
                        if error.0.kind == "auth_failed" {
                            let expired = failure("auth_expired", "").0;
                            // A jump server's failure keeps its prefix and hop.
                            error.0.summary = error
                                .0
                                .summary
                                .replace(&failure("auth_failed", "").0.summary, &expired.summary);
                            error.0.kind = expired.kind;
                            error.0.suggestion = expired.suggestion;
                        }
                        reason = error.0;
                        if matches!(
                            reason.kind.as_str(),
                            "host_key_mismatch"
                                | "host_key_unknown"
                                | "passphrase_required"
                                | "auth_expired"
                        ) {
                            break;
                        }
                        // Why this attempt failed, while the next one is still to come.
                        self.state(connection, "reconnecting", Some((*reason).clone()))
                            .await;
                    }
                }
            }
        }
        self.state(connection, "disconnected", Some(*reason)).await;
        self.connections.write().await.remove(&connection.id);
        false
    }
    async fn forwarding(&self, connection_id: &str) -> Vec<Arc<Tunnel>> {
        self.tunnels
            .read()
            .await
            .values()
            .filter(|tunnel| tunnel.options.connection_id == connection_id)
            .cloned()
            .collect()
    }
    async fn close_children(&self, connection: &Connection, reason: &str) -> Option<String> {
        let directory = if let Some(helper) = connection.helper.lock().await.take() {
            let directory = helper.info.directory.clone();
            helper.stop().await;
            Some(directory)
        } else {
            None
        };
        for terminal in connection.terminals.read().await.values() {
            terminal.close(Some(reason.into())).await;
        }
        for tunnel in self.forwarding(&connection.id).await {
            tunnel.stop(reason).await;
            (self.emit)(Event::Tunnel(tunnel.status().await));
        }
        directory
    }
    pub async fn disconnect(&self, id: &str) -> Result<()> {
        let connection = self.connection(id).await?;
        connection.ended.store(true, Ordering::Release);
        connection.stop.notify_one();
        let _transition = connection.transition.lock().await;
        self.close_children(&connection, "disconnected").await;
        if let Some(transport) = connection.transport.write().await.take() {
            transport.close().await;
        }
        self.tunnels
            .write()
            .await
            .retain(|_, tunnel| tunnel.options.connection_id != id);
        self.connections.write().await.remove(id);
        self.state(&connection, "disconnected", None).await;
        Ok(())
    }
    /// How many terminals are open across every connection.
    pub async fn terminal_count(&self) -> usize {
        let connections = self
            .connections
            .read()
            .await
            .values()
            .cloned()
            .collect::<Vec<_>>();
        let mut count = 0;
        for connection in connections {
            count += connection.terminals.read().await.len();
        }
        count
    }
    pub async fn connections(&self) -> Vec<ServerState> {
        let connections = self
            .connections
            .read()
            .await
            .values()
            .cloned()
            .collect::<Vec<_>>();
        let mut output = Vec::with_capacity(connections.len());
        for connection in connections {
            output.push(connection.state.lock().await.clone());
        }
        output
    }
    pub async fn probe(&self, id: &str) -> Result<ServerFacts> {
        let (connection, transport) = self.connected(id).await?;
        transport
            .probe(connection.plan.profile.options.default_dir.as_deref())
            .await
    }
    pub async fn forget(&self, host: &str, port: u16) -> Result<()> {
        self.known.forget(host, port).await
    }

    pub async fn spawn_terminal(&self, request: RemoteTerminalSpawn) -> Result<RemoteTerminalId> {
        let (connection, transport) = self.connected(&request.connection_id).await?;
        let id = uuid::Uuid::new_v4().to_string();
        let directory =
            request
                .directory
                .as_deref()
                .or(connection.plan.profile.options.default_dir.as_deref());
        // Otherwise the shell would start, print the error and exit at once.
        let directory = match directory {
            Some(directory) => Some(transport.directory(directory, false).await?),
            None => None,
        };
        let directory = directory.as_deref();
        let terminal = Terminal::spawn(
            &transport,
            id.clone(),
            directory,
            request.cols,
            request.rows,
            self.emit.clone(),
        )
        .await?;
        connection
            .terminals
            .write()
            .await
            .insert(id.clone(), Arc::new(terminal));
        Ok(RemoteTerminalId {
            connection_id: request.connection_id,
            terminal_id: id,
        })
    }
    /// The terminals of a connection whose shells are still running.
    pub async fn terminals(&self, id: &str) -> Result<Vec<RemoteTerminalInfo>> {
        let connection = self.connection(id).await?;
        let mut terminals = connection
            .terminals
            .read()
            .await
            .iter()
            .filter(|(_, terminal)| terminal.running())
            .map(|(terminal_id, terminal)| RemoteTerminalInfo {
                connection_id: id.to_owned(),
                terminal_id: terminal_id.clone(),
                directory: terminal.directory.clone(),
                created_at: terminal.created_at.clone(),
            })
            .collect::<Vec<_>>();
        terminals.sort_by(|left, right| left.created_at.cmp(&right.created_at));
        Ok(terminals)
    }
    async fn terminal(&self, connection: &str, terminal: &str) -> Result<Arc<Terminal>> {
        self.connection(connection)
            .await?
            .terminals
            .read()
            .await
            .get(terminal)
            .cloned()
            .ok_or_else(|| failure("disconnected", "Terminal does not exist"))
    }
    pub async fn terminal_write(&self, req: RemoteTerminalWrite) -> Result<()> {
        self.terminal(&req.connection_id, &req.terminal_id)
            .await?
            .write(req.data)
            .await
    }
    pub async fn terminal_resize(&self, req: RemoteTerminalResize) -> Result<()> {
        self.terminal(&req.connection_id, &req.terminal_id)
            .await?
            .resize(req.cols, req.rows)
            .await
    }
    pub async fn terminal_attach(&self, req: RemoteTerminalId) -> Result<RemoteTerminalScrollback> {
        Ok(self
            .terminal(&req.connection_id, &req.terminal_id)
            .await?
            .attach()
            .await)
    }
    pub async fn terminal_close(&self, req: RemoteTerminalId) -> Result<()> {
        let connection = self.connection(&req.connection_id).await?;
        if let Some(terminal) = connection.terminals.write().await.remove(&req.terminal_id) {
            terminal.close(None).await;
        }
        Ok(())
    }
    pub async fn tunnel_add(&self, req: TunnelAdd) -> Result<TunnelStatus> {
        let (_, transport) = self.connected(&req.connection_id).await?;
        let tunnel = Tunnel::new(req);
        let _ = tunnel.check(transport).await;
        let status = tunnel.status().await;
        self.tunnels
            .write()
            .await
            .insert(status.tunnel_id.clone(), tunnel);
        (self.emit)(Event::Tunnel(status.clone()));
        Ok(status)
    }
    pub async fn tunnels(&self) -> Vec<TunnelStatus> {
        let tunnels = self
            .tunnels
            .read()
            .await
            .values()
            .cloned()
            .collect::<Vec<_>>();
        let mut output = Vec::with_capacity(tunnels.len());
        for tunnel in tunnels {
            output.push(tunnel.status().await);
        }
        output
    }
    pub async fn tunnel_check(&self, id: &str) -> Result<TunnelStatus> {
        let tunnel = self
            .tunnels
            .read()
            .await
            .get(id)
            .cloned()
            .ok_or_else(|| failure("disconnected", "Forward does not exist"))?;
        let (_, transport) = self.connected(&tunnel.options.connection_id).await?;
        let _ = tunnel.check(transport).await;
        let status = tunnel.status().await;
        (self.emit)(Event::Tunnel(status.clone()));
        Ok(status)
    }
    pub async fn tunnel_remove(&self, id: &str) {
        if let Some(tunnel) = self.tunnels.write().await.remove(id) {
            tunnel.stop("Forward removed").await;
            let mut status = tunnel.status().await;
            status.state = "removed".into();
            (self.emit)(Event::Tunnel(status));
        }
    }
    pub async fn helper_status(&self, id: &str) -> Result<HelperStatus> {
        let (connection, transport) = self.connected(id).await?;
        let facts = transport.probe(None).await?;
        let helper = connection.helper.lock().await;
        helper::status(
            &transport,
            &self.configuration,
            &self.version,
            &facts,
            connection.attached(&helper),
        )
        .await
    }
    pub async fn helper_install(&self, id: &str) -> std::result::Result<HelperInstalled, RpcError> {
        let (connection, transport) = self.connected(id).await?;
        let facts = transport.probe(None).await?;
        let helper = connection.helper.lock().await;
        helper::install(
            &transport,
            &self.configuration,
            &self.version,
            &facts,
            connection.attached(&helper),
        )
        .await
    }
    pub async fn helper_uninstall(&self, id: &str) -> Result<HelperRemoved> {
        let (connection, transport) = self.connected(id).await?;
        let mut helper = connection.helper.lock().await;
        if let Some(active) = helper.take() {
            active.stop().await;
        }
        helper::uninstall(&transport, &self.version).await
    }
    pub async fn daemon_status(&self, id: &str) -> Result<DaemonStatus> {
        let (_, transport) = self.connected(id).await?;
        helper::daemon_status(&transport, &self.version).await
    }
    /// Stops the persistent daemon on the server, ending the work it runs.
    pub async fn daemon_stop(&self, id: &str) -> Result<DaemonStatus> {
        let (connection, transport) = self.connected(id).await?;
        let mut helper = connection.helper.lock().await;
        if let Some(active) = helper.take() {
            active.stop().await;
        }
        helper::stop_daemon(&transport, &self.version).await
    }
    /// Replaces the directories the attached server's daemon may open (`daemon.roots`).
    /// While the connection is reconnecting the list is kept and written when it reattaches.
    pub async fn allowed_roots(&self, id: &str, roots: &[String]) -> Result<()> {
        let connection = self.connection(id).await?;
        // A reconnect sets the transport and reattaches under this lock.
        let _transition = connection.transition.lock().await;
        let transport = connection.transport.read().await.clone();
        if let Some(transport) = transport.filter(|transport| !transport.is_closed()) {
            helper::allowed_roots(&transport, &self.version, roots).await?;
        }
        *connection.roots.lock().await = Some(roots.to_vec());
        Ok(())
    }
    /// Attaches to the server's daemon. `roots`: the directories it may open besides the
    /// one being opened; None leaves its allowed-roots file as it is.
    pub async fn attach(
        &self,
        req: ServerAttach,
        roots: Option<Vec<String>>,
    ) -> Result<ServerAttached> {
        let (connection, transport) = self.connected(&req.connection_id).await?;
        let mut helper = connection.helper.lock().await;
        let directory = req
            .directory
            .or_else(|| connection.plan.profile.options.default_dir.clone());
        if let Some(active) = helper.as_ref()
            && directory
                .as_ref()
                .is_none_or(|requested| requested == &active.info.directory)
            && helper::hello(&active.info.url, &active.info.token)
                .await
                .is_ok()
        {
            return Ok(active.info.clone());
        }
        if let Some(prior) = helper.take() {
            prior.stop().await;
        }
        let attached = helper::attach(
            transport,
            &connection.id,
            &self.configuration,
            &self.version,
            directory,
            connection.persistent(),
            roots.clone(),
        )
        .await?;
        if roots.is_some() {
            *connection.roots.lock().await = roots;
        }
        let info = attached.info.clone();
        *helper = Some(attached);
        Ok(info)
    }
    pub async fn detach(&self, id: &str) -> Result<()> {
        let connection = self.connection(id).await?;
        if let Some(helper) = connection.helper.lock().await.take() {
            helper.stop().await;
        }
        Ok(())
    }
}

impl ConnectPlan {
    pub fn new(
        profile: ServerProfile,
        jump: Option<ServerProfile>,
        request: ServerConnect,
    ) -> Self {
        Self {
            profile,
            jump,
            request,
        }
    }
}

/// Delay before reconnect attempt `attempt` (0-based): 1, 2, 4, ... seconds capped at 30, plus jitter.
fn backoff_ms(attempt: u32, jitter_ms: u64) -> u64 {
    (1_u64 << attempt.min(5)).min(30) * 1000 + jitter_ms
}

#[cfg(test)]
mod tests {
    use super::backoff_ms;

    #[test]
    fn reconnect_backoff_doubles_from_one_second_and_caps_at_thirty() {
        let base: Vec<u64> = (0..10).map(|attempt| backoff_ms(attempt, 0)).collect();
        assert_eq!(
            base,
            [
                1000, 2000, 4000, 8000, 16000, 30000, 30000, 30000, 30000, 30000
            ]
        );
        assert_eq!(backoff_ms(64, 399), 30399);
        assert_eq!(backoff_ms(0, 399), 1399);
    }
}
