use super::{Host, Result, audit, lock, store_error};
use serde_json::json;
use vc_protocol::*;

fn wait<T>(future: impl Future<Output = vc_ssh::Result<T>>) -> Result<T> {
    tokio::runtime::Handle::current()
        .block_on(future)
        .map_err(Into::into)
}

fn wait_result<T>(future: impl Future<Output = Result<T>>) -> Result<T> {
    tokio::runtime::Handle::current().block_on(future)
}

fn valid_host(host: &str, port: u16) -> bool {
    port != 0
        && !host.is_empty()
        && host
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b".-_:".contains(&byte))
}
fn require_host(host: &str, port: u16) -> Result<()> {
    if valid_host(host, port) {
        Ok(())
    } else {
        Err(RpcError::invalid_params(
            "Enter a hostname or IP address and a nonzero port",
        ))
    }
}

impl Host {
    pub(super) fn servers_list(&self, _: Empty) -> Result<Vec<ServerProfile>> {
        lock(&self.store)?.servers().map_err(store_error)
    }
    fn profile(&self, id: &str) -> Result<ServerProfile> {
        lock(&self.store)?
            .server(id)
            .map_err(store_error)?
            .ok_or_else(|| RpcError::not_found("SSH server profile not found"))
    }
    fn save_server(&self, id: &str, mut options: ServerOptions) -> Result<ServerProfile> {
        options.host = options.host.trim().to_owned();
        options.name = options.name.trim().to_owned();
        options.username = options.username.trim().to_owned();
        require_host(&options.host, options.port)?;
        if options.name.is_empty()
            || options.username.is_empty()
            || options.username.chars().any(char::is_control)
        {
            return Err(RpcError::invalid_params("Name and username are required"));
        }
        if !(1..=300).contains(&options.connect_timeout_secs) || options.keepalive_secs > 3600 {
            return Err(RpcError::invalid_params(
                "Connection timeout must be 1–300 seconds and keepalive 0–3600 seconds",
            ));
        }
        if options.auth_method == SshAuth::Key
            && options.key_path.as_ref().is_none_or(|path| path.is_empty())
        {
            return Err(RpcError::invalid_params("Select a private key file"));
        }
        let store = lock(&self.store)?;
        let profiles = store.servers().map_err(store_error)?;
        if profiles
            .iter()
            .any(|profile| profile.id != id && profile.options.name == options.name)
        {
            return Err(RpcError::conflict("Another server already has this name"));
        }
        if let Some(jump) = &options.jump_server_id {
            let hop = profiles
                .iter()
                .find(|profile| &profile.id == jump)
                .ok_or_else(|| RpcError::not_found("Jump server profile not found"))?;
            if id == jump
                || hop.options.jump_server_id.is_some()
                || profiles
                    .iter()
                    .any(|profile| profile.options.jump_server_id.as_deref() == Some(id))
            {
                return Err(RpcError::invalid_params(
                    "Only one jump hop is supported and cycles are not allowed",
                ));
            }
        }
        store.server_save(id, options).map_err(store_error)
    }
    pub(super) fn servers_create(&self, mut request: ServerOptions) -> Result<ServerProfile> {
        request.helper_mode.get_or_insert(HelperMode::Persistent);
        self.save_server(&uuid::Uuid::new_v4().to_string(), request)
    }
    pub(super) fn servers_update(&self, mut request: ServerUpdate) -> Result<ServerProfile> {
        let stored = self.profile(&request.server_id)?;
        // A client that predates the field must not change the mode by omitting it.
        if request.options.helper_mode.is_none() {
            request.options.helper_mode = stored.options.helper_mode;
        }
        self.save_server(&request.server_id, request.options)
    }
    pub(super) fn servers_delete(&self, request: ServerId) -> Result<Empty> {
        self.profile(&request.server_id)?;
        for active in tokio::runtime::Handle::current().block_on(self.remote.connections()) {
            if active.server_id == request.server_id {
                wait(self.remote.disconnect(&active.connection_id))?;
            }
        }
        lock(&self.store)?
            .server_delete(&request.server_id)
            .map_err(store_error)?;
        Ok(Empty {})
    }
    pub(super) fn servers_connect(&self, request: ServerConnect) -> Result<ServerConnected> {
        let profile = self.profile(&request.server_id)?;
        let jump = profile
            .options
            .jump_server_id
            .as_ref()
            .map(|id| self.profile(id))
            .transpose()?;
        let server = &profile.options;
        let target = format!("{}@{}:{}", server.username, server.host, server.port);
        for (key, host) in [
            (&request.accept_host_key, &server.host),
            (
                &request.accept_jump_host_key,
                &jump
                    .as_ref()
                    .map(|jump| jump.options.host.clone())
                    .unwrap_or_default(),
            ),
        ] {
            if let Some(key) = key {
                self.record(vc_store::AuditRecord::new(
                    audit::USER,
                    "server.hostKeyTrust",
                    &profile.id,
                    if key.remember {
                        "trusted_and_saved"
                    } else {
                        "trusted_once"
                    },
                    json!({"host": host, "fingerprintSha256": key.fingerprint_sha256}),
                ))?;
            }
        }
        let id = profile.id.clone();
        self.audited("server.connect", &id, json!({"target": target}), || {
            wait(
                self.remote
                    .connect(vc_ssh::ConnectPlan::new(profile, jump, request)),
            )
        })
    }
    pub(super) fn servers_disconnect(&self, req: ConnectionId) -> Result<Empty> {
        let server = self.server_of(&req.connection_id).unwrap_or_default();
        let detail = json!({"connectionId": req.connection_id});
        self.audited("server.disconnect", &server, detail, || {
            wait(self.remote.disconnect(&req.connection_id))
        })?;
        Ok(Empty {})
    }
    pub(super) fn servers_connections(&self, _: Empty) -> Result<Vec<ServerState>> {
        Ok(tokio::runtime::Handle::current().block_on(self.remote.connections()))
    }
    pub(super) fn servers_probe(&self, req: ConnectionId) -> Result<ServerFacts> {
        wait(self.remote.probe(&req.connection_id))
    }
    pub(super) fn servers_forget_host_key(&self, req: ServerForgetKey) -> Result<Empty> {
        require_host(&req.host, req.port)?;
        if !req.confirm {
            return Err(RpcError::invalid_params(
                "Confirmation is required to forget a stored key",
            ));
        }
        let detail = json!({"host": req.host, "port": req.port});
        self.audited("server.hostKeyForget", &req.host, detail, || {
            wait(self.remote.forget(&req.host, req.port))
        })?;
        Ok(Empty {})
    }
    pub(super) fn servers_log(&self, req: ServerId) -> Result<Vec<ServerLog>> {
        lock(&self.store)?
            .server_log(&req.server_id)
            .map_err(store_error)
    }
    pub(super) fn servers_terminal_spawn(
        &self,
        req: RemoteTerminalSpawn,
    ) -> Result<RemoteTerminalId> {
        self.terminal_room()?;
        wait(self.remote.spawn_terminal(req))
    }
    /// Local and SSH terminals share one host-wide limit: each keeps at most the same
    /// scrollback, so the count bounds the host's scrollback memory. shortcut: checked
    /// before the spawn, so concurrent spawns can pass it together (vc-pty checks its own
    /// terminals again under its lock); a shared reservation would close that gap.
    pub(super) fn terminal_room(&self) -> Result<()> {
        let open = self.pty.open()
            + tokio::runtime::Handle::current().block_on(self.remote.terminal_count());
        if open >= vc_pty::MAX_TERMINALS {
            return Err(vc_pty::limit_error(vc_pty::MAX_TERMINALS));
        }
        Ok(())
    }
    pub(super) fn servers_terminal_write(&self, req: RemoteTerminalWrite) -> Result<Empty> {
        if req.data.len() > 1024 * 1024 {
            return Err(RpcError::invalid_params("Terminal input exceeds 1 MiB"));
        }
        wait(self.remote.terminal_write(req))?;
        Ok(Empty {})
    }
    pub(super) fn servers_terminal_resize(&self, req: RemoteTerminalResize) -> Result<Empty> {
        wait(self.remote.terminal_resize(req))?;
        Ok(Empty {})
    }
    pub(super) fn servers_terminal_close(&self, req: RemoteTerminalId) -> Result<Empty> {
        wait(self.remote.terminal_close(req))?;
        Ok(Empty {})
    }
    pub(super) fn servers_terminal_attach(
        &self,
        req: RemoteTerminalId,
    ) -> Result<RemoteTerminalScrollback> {
        wait(self.remote.terminal_attach(req))
    }
    pub(super) fn tunnels_add(&self, req: TunnelAdd) -> Result<TunnelStatus> {
        require_host(&req.remote_host, req.remote_port)?;
        wait(self.remote.tunnel_add(req))
    }
    pub(super) fn tunnels_list(&self, _: Empty) -> Result<Vec<TunnelStatus>> {
        Ok(tokio::runtime::Handle::current().block_on(self.remote.tunnels()))
    }
    pub(super) fn tunnels_check(&self, req: TunnelId) -> Result<TunnelStatus> {
        wait(self.remote.tunnel_check(&req.tunnel_id))
    }
    pub(super) fn tunnels_remove(&self, req: TunnelId) -> Result<Empty> {
        tokio::runtime::Handle::current().block_on(self.remote.tunnel_remove(&req.tunnel_id));
        Ok(Empty {})
    }
    pub(super) fn servers_helper_status(&self, req: ConnectionId) -> Result<HelperStatus> {
        wait(self.remote.helper_status(&req.connection_id))
    }
    pub(super) fn servers_helper_install(&self, req: ConnectionId) -> Result<HelperInstalled> {
        wait_result(self.remote.helper_install(&req.connection_id))
    }
    pub(super) fn servers_helper_uninstall(&self, req: HelperUninstall) -> Result<HelperRemoved> {
        if !req.confirm {
            return Err(RpcError::invalid_params(
                "Confirmation is required to uninstall the helper and its data",
            ));
        }
        let server = self.server_of(&req.connection_id).unwrap_or_default();
        self.audited("daemon.uninstall", &server, json!({}), || {
            wait(self.remote.helper_uninstall(&req.connection_id))
        })
    }
    pub(super) fn servers_daemon_status(&self, req: ConnectionId) -> Result<DaemonStatus> {
        wait(self.remote.daemon_status(&req.connection_id))
    }
    pub(super) fn servers_daemon_stop(&self, req: DaemonStop) -> Result<DaemonStatus> {
        if !req.confirm {
            return Err(RpcError::invalid_params(
                "Confirmation is required to stop the remote daemon and its running work",
            ));
        }
        let server = self.server_of(&req.connection_id).unwrap_or_default();
        self.audited("daemon.stop", &server, json!({}), || {
            wait(self.remote.daemon_stop(&req.connection_id))
        })
    }
    /// The directories a server's daemon may open: the profile's project directories.
    fn project_roots(&self, server: &str) -> Result<Vec<String>> {
        Ok(lock(&self.store)?
            .server_projects(server)
            .map_err(store_error)?
            .into_iter()
            .map(|project| project.path)
            .collect())
    }
    pub(super) fn servers_attach(&self, req: ServerAttach) -> Result<ServerAttached> {
        let connection = req.connection_id.clone();
        let server = self.server_of(&connection);
        let _changes = lock(&self.project_changes)?;
        // The daemon may open the profile's project directories and the one being opened.
        let roots = server
            .as_deref()
            .map(|server| self.project_roots(server))
            .transpose()?;
        let attached = wait(self.remote.attach(req, roots))?;
        // The directory was opened: keep it among the server's project directories.
        if let Some(server) = server {
            lock(&self.store)?
                .server_project_save(&server, &attached.directory)
                .map_err(store_error)?;
        }
        Ok(attached)
    }
    /// The profile a live connection belongs to.
    fn server_of(&self, connection_id: &str) -> Option<String> {
        tokio::runtime::Handle::current()
            .block_on(self.remote.connections())
            .into_iter()
            .find(|state| state.connection_id == connection_id)
            .map(|state| state.server_id)
    }
    pub(super) fn servers_latency(&self, req: ConnectionId) -> Result<ServerLatency> {
        wait(self.remote.latency(&req.connection_id))
    }
    pub(super) fn servers_tools(&self, req: ConnectionId) -> Result<ServerTools> {
        wait(self.remote.tools(&req.connection_id))
    }
    fn daemon_call<T: serde::de::DeserializeOwned>(
        &self,
        connection_id: &str,
        method: &str,
        params: serde_json::Value,
    ) -> Result<T> {
        let result = wait_result(self.remote.daemon_call(connection_id, method, params))?;
        serde_json::from_value(result)
            .map_err(|_| RpcError::unavailable("The remote service sent an unreadable answer"))
    }
    pub(super) fn servers_processes(&self, req: ConnectionId) -> Result<Vec<OwnedProcess>> {
        self.daemon_call(&req.connection_id, "host.processes", serde_json::json!({}))
    }
    pub(super) fn servers_process_stop(&self, req: RemoteProcessId) -> Result<Empty> {
        let server = self.server_of(&req.connection_id).unwrap_or_default();
        self.audited(
            "process.stop",
            &server,
            json!({"pid": req.pid, "remote": true}),
            || {
                self.daemon_call(
                    &req.connection_id,
                    "host.processStop",
                    serde_json::json!({ "pid": req.pid }),
                )
            },
        )
    }
    pub(super) fn servers_process_restart(&self, req: RemoteProcessId) -> Result<Empty> {
        let server = self.server_of(&req.connection_id).unwrap_or_default();
        self.audited(
            "process.restart",
            &server,
            json!({"pid": req.pid, "remote": true}),
            || {
                self.daemon_call(
                    &req.connection_id,
                    "host.processRestart",
                    serde_json::json!({ "pid": req.pid }),
                )
            },
        )
    }
    pub(super) fn servers_daemon_log(&self, req: ConnectionId) -> Result<DaemonLog> {
        wait(self.remote.daemon_log(&req.connection_id))
    }
    pub(super) fn servers_projects(&self, req: ServerId) -> Result<Vec<ServerProject>> {
        lock(&self.store)?
            .server_projects(&req.server_id)
            .map_err(store_error)
    }
    pub(super) fn servers_project_add(&self, req: ServerProjectAdd) -> Result<Vec<ServerProject>> {
        let server = self
            .server_of(&req.connection_id)
            .ok_or_else(|| RpcError::not_found("Server is not connected"))?;
        let directory = req.directory.trim();
        if directory.is_empty() || directory.contains('\0') {
            return Err(RpcError::invalid_params("Enter a directory on the server"));
        }
        let resolved = wait(self.remote.project_directory(&req.connection_id, directory))?;
        let _changes = lock(&self.project_changes)?;
        // The daemon's list is written first: a failure leaves the profile unchanged, so the
        // error the caller sees is the whole outcome.
        let mut roots = self.project_roots(&server)?;
        if !roots.contains(&resolved) {
            roots.push(resolved.clone());
        }
        wait(self.remote.allowed_roots(&req.connection_id, &roots))?;
        lock(&self.store)?
            .server_project_save(&server, &resolved)
            .map_err(store_error)?;
        lock(&self.store)?
            .server_projects(&server)
            .map_err(store_error)
    }
    pub(super) fn servers_project_remove(
        &self,
        req: ServerProjectRemove,
    ) -> Result<Vec<ServerProject>> {
        let _changes = lock(&self.project_changes)?;
        // A connected server's daemon stops accepting the directory first, so a failed write
        // leaves the profile unchanged and the error is the outcome. A reconnecting one gets
        // the list when it reattaches; a disconnected one on its next attach.
        let roots: Vec<String> = self
            .project_roots(&req.server_id)?
            .into_iter()
            .filter(|root| *root != req.path)
            .collect();
        let connections = tokio::runtime::Handle::current().block_on(self.remote.connections());
        for state in connections.iter().filter(|state| {
            state.server_id == req.server_id
                && matches!(state.state.as_str(), "connected" | "reconnecting")
        }) {
            wait(self.remote.allowed_roots(&state.connection_id, &roots))?;
        }
        lock(&self.store)?
            .server_project_remove(&req.server_id, &req.path)
            .map_err(store_error)?;
        lock(&self.store)?
            .server_projects(&req.server_id)
            .map_err(store_error)
    }
    pub(super) fn servers_terminal_list(
        &self,
        req: ConnectionId,
    ) -> Result<Vec<RemoteTerminalInfo>> {
        wait(self.remote.terminals(&req.connection_id))
    }
    pub(super) fn servers_detach(&self, req: ConnectionId) -> Result<Empty> {
        wait(self.remote.detach(&req.connection_id))?;
        Ok(Empty {})
    }
}
