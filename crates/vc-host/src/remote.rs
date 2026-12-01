use super::{Host, Result, lock, store_error};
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
        wait(
            self.remote
                .connect(vc_ssh::ConnectPlan::new(profile, jump, request)),
        )
    }
    pub(super) fn servers_disconnect(&self, req: ConnectionId) -> Result<Empty> {
        wait(self.remote.disconnect(&req.connection_id))?;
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
        wait(self.remote.forget(&req.host, req.port))?;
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
        wait(self.remote.spawn_terminal(req))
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
        wait(self.remote.helper_uninstall(&req.connection_id))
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
        wait(self.remote.daemon_stop(&req.connection_id))
    }
    pub(super) fn servers_attach(&self, req: ServerAttach) -> Result<ServerAttached> {
        wait(self.remote.attach(req))
    }
    pub(super) fn servers_detach(&self, req: ConnectionId) -> Result<Empty> {
        wait(self.remote.detach(&req.connection_id))?;
        Ok(Empty {})
    }
}
