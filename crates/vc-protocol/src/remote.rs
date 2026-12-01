use crate::{HelloResult, Secret};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

macro_rules! dto {
    ($(#[$extra:meta])* $name:ident { $($(#[$attr:meta])* $field:ident: $ty:ty),* $(,)? }) => {
        $(#[$extra])*
        #[derive(Clone, Debug, Serialize, Deserialize, TS)]
        #[serde(rename_all = "camelCase")]
        #[ts(export)]
        pub struct $name { $($(#[$attr])* pub $field: $ty,)* }
    };
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum SshAuth {
    Key,
    Agent,
    Password,
}

/// How the remote daemon's lifetime relates to the SSH connection.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum HelperMode {
    /// Started over the SSH channel; exits when the channel closes.
    Session,
    /// Runs detached on the server; connections only attach to it.
    Persistent,
}

dto!(ServerOptions {
    name: String, host: String, port: u16, username: String, auth_method: SshAuth,
    key_path: Option<String>, jump_server_id: Option<String>, default_dir: Option<String>,
    connect_timeout_secs: u16, keepalive_secs: u16, auto_reconnect: bool,
    /// Always present in results. Absent in `servers.create` means `persistent`;
    /// absent in `servers.update` keeps the stored mode.
    #[serde(default)] #[ts(optional)] helper_mode: Option<HelperMode>,
});
dto!(ServerProfile {
    id: String,
    options: ServerOptions,
    created_at: String,
    updated_at: String
});
dto!(ServerId { server_id: String });
dto!(ServerUpdate {
    server_id: String,
    options: ServerOptions
});
dto!(ServerLog {
    ts: String,
    level: String,
    message: String
});
dto!(AcceptHostKey {
    fingerprint_sha256: String,
    remember: bool
});
#[derive(Clone, Debug, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ServerConnect {
    pub server_id: String,
    #[ts(type = "string", optional)]
    pub passphrase: Option<Secret>,
    #[ts(type = "string", optional)]
    pub password: Option<Secret>,
    #[ts(optional)]
    pub accept_host_key: Option<AcceptHostKey>,
    #[ts(type = "string", optional)]
    pub jump_passphrase: Option<Secret>,
    #[ts(type = "string", optional)]
    pub jump_password: Option<Secret>,
    #[ts(optional)]
    pub accept_jump_host_key: Option<AcceptHostKey>,
}
dto!(ServerForgetKey {
    host: String,
    port: u16,
    confirm: bool
});
dto!(ConnectionId {
    connection_id: String
});
dto!(ServerState {
    connection_id: String, server_id: String, state: String, reason: Option<String>,
    diagnostic: Option<SshDiagnostic>,
});
dto!(SshDiagnostic {
    kind: String,
    summary: String,
    detail: String,
    suggestion: String,
    #[serde(flatten)]
    #[ts(flatten)]
    extra: HostKeyDetails,
});
dto!(#[derive(Default)] HostKeyDetails {
    #[serde(skip_serializing_if = "Option::is_none")] #[ts(optional)] key_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")] #[ts(optional)] fingerprint_sha256: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")] #[ts(optional)] fingerprint_presented: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")] #[ts(optional)] fingerprints_known: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")] #[ts(optional)] source_file: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")] #[ts(optional)] line: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")] #[ts(optional)] hop: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")] #[ts(optional)] managed: Option<bool>,
});
dto!(ServerFacts {
    read_at: String, os: Option<String>, arch: Option<String>, distribution: Option<String>,
    hostname: Option<String>, cpu_count: Option<u32>, load: Option<String>,
    #[ts(type = "number | null")] memory_total_kib: Option<u64>,
    #[ts(type = "number | null")] memory_available_kib: Option<u64>,
    #[ts(type = "number | null")] disk_total_kib: Option<u64>,
    #[ts(type = "number | null")] disk_available_kib: Option<u64>,
    git: Option<bool>, rg: Option<bool>, claude: Option<bool>, codex: Option<bool>,
    /// Seconds since the server booted. Linux only.
    #[serde(default)] #[ts(type = "number | null")] uptime_secs: Option<u64>,
    /// The filesystem that holds the remote data directory (`~/.viscosity-code`).
    #[serde(default)] #[ts(type = "number | null")] data_disk_total_kib: Option<u64>,
    #[serde(default)] #[ts(type = "number | null")] data_disk_available_kib: Option<u64>,
    /// Measured round trip of one SSH request and its reply when these facts were read.
    #[serde(default)] latency_ms: Option<u32>,
});
dto!(
    /// Measured round trips for one connection. `None` means not measured.
    ServerLatency {
    connection_id: String, server_id: String, measured_at: String,
    /// One SSH request and its reply.
    ssh_ms: Option<u32>,
    /// `host.hello` through the tunnel, connection setup included. `None` when no remote
    /// workspace is attached.
    hello_ms: Option<u32>,
});
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum ToolKind {
    Agent,
    Runtime,
}
dto!(
    /// One agent CLI or runtime dependency looked for on the server. `path` is `None` when it
    /// was not found.
    ServerTool {
    name: String, kind: ToolKind, path: Option<String>, version: Option<String>,
    /// Why this tool cannot be used as it is: not installed, or signed out.
    diagnostic: Option<SshDiagnostic>,
});
dto!(ServerTools {
    read_at: String,
    /// The directories searched: the login shell's PATH and the usual user install directories.
    search_path: Vec<String>,
    /// Whether `systemctl --user` reaches a user session. `None` when systemctl was not found.
    user_session: Option<bool>,
    tools: Vec<ServerTool>,
});
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum ProcessKind {
    Agent,
    Terminal,
    Task,
    LanguageServer,
}
dto!(
    /// A child process a host started and still owns.
    OwnedProcess {
    pid: u32, kind: ProcessKind,
    /// What it belongs to: the session id, terminal id, task run id or workspace id.
    owner: String,
    /// The program, as the host started it.
    label: String,
    started_at: Option<String>,
    /// Resident memory and CPU time from `/proc`. Linux only.
    #[ts(type = "number | null")] rss_kib: Option<u64>,
    #[ts(type = "number | null")] cpu_ms: Option<u64>,
});
dto!(ProcessId { pid: u32 });
dto!(RemoteProcessId {
    connection_id: String,
    pid: u32
});
dto!(
    /// The end of the persistent daemon's log file. `text` is empty when there is no file.
    DaemonLog {
        path: String,
        text: String
    }
);
dto!(ServerProject {
    path: String,
    last_opened_at: String
});
dto!(ServerProjectAdd {
    connection_id: String,
    directory: String
});
dto!(ServerProjectRemove {
    server_id: String,
    path: String
});
dto!(RemoteTerminalInfo {
    connection_id: String,
    terminal_id: String,
    directory: Option<String>,
    created_at: String
});
dto!(ServerConnected {
    connection_id: String,
    facts: ServerFacts
});
dto!(RemoteTerminalSpawn {
    connection_id: String, #[ts(optional)] directory: Option<String>, cols: u16, rows: u16,
});
dto!(RemoteTerminalId {
    connection_id: String,
    terminal_id: String
});
dto!(RemoteTerminalWrite {
    connection_id: String,
    terminal_id: String,
    data: String
});
dto!(RemoteTerminalResize {
    connection_id: String,
    terminal_id: String,
    cols: u16,
    rows: u16
});
dto!(RemoteTerminalData {
    terminal_id: String,
    #[ts(type = "number")]
    offset: u64,
    data_base64: String,
});
dto!(RemoteTerminalScrollback {
    data_base64: String,
    #[ts(type = "number")]
    offset: u64,
    #[ts(type = "number")]
    next_offset: u64,
});
dto!(RemoteTerminalExit { terminal_id: String, exit_code: Option<u32>, reason: Option<String> });
dto!(TunnelAdd {
    connection_id: String, local_port: u16, remote_host: String, remote_port: u16,
    #[ts(optional)] label: Option<String>,
});
dto!(TunnelId { tunnel_id: String });
dto!(TunnelStatus {
    tunnel_id: String, connection_id: String, local_port: u16, remote_host: String,
    remote_port: u16, label: Option<String>, state: String, reason: Option<String>,
    #[ts(type = "number")] connections: u64,
    #[ts(type = "number")] bytes_sent: u64,
    #[ts(type = "number")] bytes_received: u64,
    /// Why the forward is not active, with the suggested fix.
    #[serde(default)] diagnostic: Option<SshDiagnostic>,
});
dto!(HelperStatus {
    installed: bool, installed_version: Option<String>, path: String, running: bool,
    compatible: Option<bool>, binary_name: Option<String>,
    #[ts(type = "number | null")] binary_size: Option<u64>,
});
dto!(HelperInstalled {
    status: HelperStatus,
    hash_verified: bool,
    /// How attach will start the persistent daemon: `systemd` through the user unit,
    /// `detached` as a process of its own. `None` for a session-mode profile.
    #[serde(default)] service: Option<DaemonManager>,
    /// Why this install did not install and enable the user unit: the reason the service
    /// runs `detached` (a unit that is installed without lingering is not used to start it),
    /// or why a unit installed earlier (`systemd`) was put back as it was. `None` when the
    /// unit was installed and enabled.
    #[serde(default)] service_note: Option<String>,
});
dto!(HelperUninstall {
    connection_id: String,
    confirm: bool
});
dto!(HelperRemoved { removed: Vec<String> });
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum DaemonManager {
    Systemd,
    Detached,
}
dto!(
    /// The persistent daemon on a server. Every `Option` is `None` when none is running.
    DaemonStatus {
    running: bool, pid: Option<u32>, port: Option<u16>, instance_id: Option<String>,
    managed_by: Option<DaemonManager>,
    /// The version of the running daemon, which may differ from this client's.
    host_version: Option<String>,
    /// Set only by `servers.daemonStop`: the daemon ignored the request and was killed, so
    /// agent processes it had started may still be running on the server.
    forced: bool,
    /// Why systemd will end this daemon although nobody stopped it: set while the user unit
    /// runs it and lingering is off for the account, so the unit, its agent turns and its
    /// terminals are stopped when the account's last session on the server ends. `None`
    /// for a detached daemon and for a unit with lingering.
    #[serde(default)] service_note: Option<String>,
});
dto!(DaemonStop {
    connection_id: String,
    confirm: bool
});
dto!(ServerAttach { connection_id: String, #[ts(optional)] directory: Option<String> });

/// Only the authenticated attach RPC may serialize this ephemeral credential.
#[derive(Clone, Debug, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ServerAttached {
    pub url: String,
    #[ts(type = "string")]
    pub token: Secret,
    pub hello: HelloResult,
    pub directory: String,
}
impl Serialize for ServerAttached {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut result = serializer.serialize_struct("ServerAttached", 4)?;
        result.serialize_field("url", &self.url)?;
        result.serialize_field("token", self.token.expose())?;
        result.serialize_field("hello", &self.hello)?;
        result.serialize_field("directory", &self.directory)?;
        result.end()
    }
}
