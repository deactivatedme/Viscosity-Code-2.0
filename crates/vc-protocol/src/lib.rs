#![forbid(unsafe_code)]
mod agents;
mod arena;
mod audit;
pub use arena::*;
pub use audit::*;
mod review;
pub use review::*;
mod tasks;
mod timeline;
pub use tasks::*;
pub use timeline::*;
mod checkpoints;
mod extensions;
mod intelligence;
pub use extensions::*;
mod lsp;
pub use checkpoints::*;
pub use intelligence::*;
pub use lsp::*;
mod remote;
mod secret;
mod share;
pub use agents::*;
pub use remote::*;
pub use secret::Secret;
pub use share::*;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{collections::BTreeMap, fmt};
use ts_rs::TS;

/// 2: destructive Git methods and `missions.finish` with `merge_into_base` require `confirm`.
pub const PROTOCOL_VERSION: u32 = 2;
pub const METHODS_JSON: &str = include_str!("../methods.json");

macro_rules! error_codes {
    ($( $variant:ident => $constructor:ident ),+ $(,)?) => {
        #[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
        #[serde(rename_all = "snake_case")]
        #[ts(export)]
        pub enum ErrorCode { $( $variant ),+ }

        impl RpcError {
            $(pub fn $constructor(message: impl Into<String>) -> Self {
                Self { code: ErrorCode::$variant, message: message.into(), details: None }
            })+
        }
    };
}

error_codes! {
    InvalidRequest => invalid_request,
    MethodNotFound => method_not_found,
    InvalidParams => invalid_params,
    NotFound => not_found,
    AlreadyExists => already_exists,
    PermissionDenied => permission_denied,
    PathOutsideWorkspace => path_outside_workspace,
    Conflict => conflict,
    TooLarge => too_large,
    BinaryFile => binary_file,
    Io => io,
    Unsupported => unsupported,
    Unavailable => unavailable,
    Cancelled => cancelled,
    Timeout => timeout,
    Internal => internal,
}

macro_rules! payload {
    ($name:ident { $($(#[$attr:meta])* $field:ident : $ty:ty),* $(,)? }) => {
        #[derive(Clone, Debug, Deserialize, Serialize, TS)]
        #[serde(rename_all = "camelCase")]
        #[ts(export)]
        pub struct $name { $($(#[$attr])* pub $field: $ty),* }
    };
}

mod usage;
pub use usage::*;
mod routing;
pub use routing::*;
mod accounts;
pub use accounts::*;
mod devin;
pub use devin::*;
mod git;
pub use git::*;
mod github;
pub use github::*;
mod missions;
pub use missions::*;
mod handoff;
pub use handoff::*;
mod overview;
pub use overview::*;

payload!(RpcError {
    code: ErrorCode,
    message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    details: Option<Value>,
});
impl RpcError {
    pub fn with_details(mut self, details: Value) -> Self {
        self.details = Some(details);
        self
    }
}
impl fmt::Display for RpcError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.message.fmt(f)
    }
}
impl std::error::Error for RpcError {}
impl From<std::io::Error> for RpcError {
    fn from(error: std::io::Error) -> Self {
        use std::io::ErrorKind;
        let message = error.to_string();
        match error.kind() {
            ErrorKind::NotFound => Self::not_found(message),
            ErrorKind::AlreadyExists => Self::already_exists(message),
            ErrorKind::PermissionDenied => Self::permission_denied(message),
            _ => Self::io(message),
        }
    }
}

payload!(Request {
    #[ts(type = "number")]
    id: u64,
    method: String,
    params: Value,
});
payload!(EventEnvelope {
    event: String,
    payload: Value
});
pub const EVENTS_LOST: &str = "host.eventsLost";
payload!(EventsLost {
    #[ts(type = "number")]
    count: u64,
});
impl EventEnvelope {
    /// What a transport delivers in place of `count` bus events it dropped for a slow
    /// client. The client refetches the streams it shows from their own cursors.
    pub fn events_lost(count: u64) -> Self {
        Self {
            event: EVENTS_LOST.into(),
            payload: serde_json::json!({ "count": count }),
        }
    }
}
#[derive(Debug)]
pub struct Response {
    pub id: u64,
    pub outcome: Result<Value, RpcError>,
}
impl Serialize for Response {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut response = serializer.serialize_struct("Response", 3)?;
        response.serialize_field("id", &self.id)?;
        response.serialize_field("ok", &self.outcome.is_ok())?;
        match &self.outcome {
            Ok(result) => response.serialize_field("result", result)?,
            Err(error) => response.serialize_field("error", error)?,
        }
        response.end()
    }
}

payload!(Empty {});
payload!(ConfirmParams { confirm: bool });
payload!(HelloResult {
    launch_path: Option<String>,
    /// Absent for Codeshare guests.
    data_dir: Option<String>,
    protocol_version: u32,
    /// Absent for Codeshare guests.
    host_version: Option<String>,
    os: String,
    arch: String,
    hostname: String,
    capabilities: Vec<String>,
    /// Random per host start: the same value after a reconnect means running work continued.
    /// Absent for Codeshare guests and for hosts that predate the field.
    instance_id: Option<String>,
});
payload!(PathParams { path: String });
payload!(Workspace {
    id: String,
    root_path: String,
    name: String,
    last_opened_at: String,
    state: Value,
    #[serde(default, skip_serializing_if = "is_false")]
    #[ts(type = "boolean", optional = nullable)]
    missing: Option<bool>,
});
fn is_false(value: &Option<bool>) -> bool {
    *value != Some(true)
}
payload!(RecentParams {
    #[ts(optional)]
    limit: Option<u32>,
});
payload!(RecentResult { workspaces: Vec<Workspace> });
payload!(SaveStateParams {
    id: String,
    state: Value
});
payload!(WorkspaceIdParams { id: String });
payload!(ScopeParams { scope: String });
payload!(SettingsResult { values: BTreeMap<String, Value> });
payload!(SettingKeyParams {
    scope: String,
    key: String
});
payload!(SetSettingParams {
    scope: String,
    key: String,
    value: Value
});
payload!(SettingsChangedEvent {
    scope: String,
    key: String,
    value: Value
});

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum FileKind {
    File,
    Dir,
    Symlink,
}

payload!(DirEntry {
    name: String,
    path: String,
    kind: FileKind,
    #[ts(type = "number")]
    size: u64,
    #[ts(type = "number")]
    mtime_ms: i64,
});
payload!(ReadDirResult { entries: Vec<DirEntry> });
payload!(ReadFileParams {
    path: String,
    #[ts(optional)]
    encoding: Option<String>,
    #[ts(type = "number", optional)]
    max_bytes: Option<u64>,
});
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum LineEnding {
    Lf,
    Crlf,
    Mixed,
    None,
}

payload!(WriteBinaryParams {
    path: String,
    data_base64: String,
    overwrite: bool
});
payload!(ReadBinaryParams {
    path: String,
    #[ts(type = "number", optional)]
    max_bytes: Option<u64>,
});
payload!(ReadBinaryResult {
    data_base64: String,
    #[ts(type = "number")]
    size: u64,
    #[ts(type = "number")]
    mtime_ms: i64,
});
payload!(ReadFileResult {
    content: String,
    encoding: String,
    has_bom: bool,
    line_ending: LineEnding,
    #[ts(type = "number")]
    mtime_ms: i64,
    #[ts(type = "number")]
    size: u64,
    hash: String,
});
payload!(WriteFileParams {
    path: String,
    content: String,
    #[ts(optional)]
    encoding: Option<String>,
    #[ts(optional)]
    has_bom: Option<bool>,
    #[ts(optional = nullable)]
    expected_hash: Option<String>,
    #[ts(optional)]
    force: Option<bool>,
});
payload!(WriteFileResult {
    #[ts(type = "number")]
    mtime_ms: i64,
    #[ts(type = "number")]
    size: u64,
    hash: String,
});
payload!(RenameParams {
    from: String,
    to: String
});
payload!(DeleteParams {
    path: String,
    #[ts(optional)]
    permanent: Option<bool>,
});
payload!(WatchId {
    #[ts(type = "number")]
    watch_id: u64,
});
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum ChangeKind {
    Created,
    Modified,
    Removed,
    Renamed,
}

payload!(FsChange {
    path: String,
    kind: ChangeKind
});
payload!(FsChangedEvent {
    #[ts(type = "number")]
    watch_id: u64,
    changes: Vec<FsChange>,
});
payload!(PutRecoveryParams {
    workspace_id: String,
    path: String,
    content: String,
    #[ts(optional = nullable)]
    base_hash: Option<String>,
});
payload!(RecoveryPathParams {
    workspace_id: String,
    path: String
});
payload!(ListRecoveryParams {
    workspace_id: String
});
payload!(RecoveryEntry { path: String, base_hash: Option<String>, updated_at: String });
payload!(RecoveryBuffer { path: String, content: String, base_hash: Option<String>, updated_at: String });
payload!(RecoveryResult { entry: Option<RecoveryBuffer> });
payload!(RecoveryListResult { entries: Vec<RecoveryEntry> });

payload!(ShellInfo {
    id: String,
    name: String,
    path: String,
    args: Vec<String>,
    is_default: bool,
});
payload!(PtyShellsResult { shells: Vec<ShellInfo> });
payload!(PtySpawnParams {
    #[ts(optional)]
    shell_id: Option<String>,
    #[ts(optional)]
    program: Option<String>,
    #[ts(optional)]
    args: Option<Vec<String>>,
    cwd: String,
    #[ts(optional)]
    env: Option<BTreeMap<String, String>>,
    cols: u16,
    rows: u16,
    #[ts(optional)]
    name: Option<String>,
});
payload!(PtyInfo {
    pty_id: String,
    pid: Option<u32>,
    name: String,
    program: String,
    cwd: String,
    cols: u16,
    rows: u16,
    exited: bool,
    exit_code: Option<u32>,
    created_at: String,
});
payload!(PtyId { pty_id: String });
/// A signal for the foreground process group of a terminal.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum PtySignal {
    /// SIGINT on Unix; Ctrl+C typed into the console on Windows.
    Interrupt,
    /// SIGTERM on Unix; ends the terminal's process tree on Windows.
    Terminate,
    /// SIGKILL on Unix; ends the terminal's process tree on Windows.
    Kill,
    /// SIGHUP on Unix; ends the terminal's process tree on Windows.
    Hangup,
}
payload!(PtySignalParams {
    pty_id: String,
    signal: PtySignal
});
payload!(PtyWriteParams {
    pty_id: String,
    data: String
});
payload!(PtyResizeParams {
    pty_id: String,
    cols: u16,
    rows: u16
});
payload!(PtyListResult { sessions: Vec<PtyInfo> });
payload!(PtyData {
    pty_id: String,
    #[ts(type = "number")]
    offset: u64,
    data_base64: String,
});
payload!(PtyAttachResult {
    data_base64: String,
    #[ts(type = "number")]
    offset: u64,
    #[ts(type = "number")]
    next_offset: u64,
});
payload!(PtyExit {
    pty_id: String,
    exit_code: Option<u32>,
    signal: Option<String>,
});

payload!(SearchListParams {
    root: String,
    #[ts(optional)]
    max_files: Option<u32>,
    #[ts(optional)]
    exclude: Option<Vec<String>>,
    #[ts(optional)]
    use_ignore_files: Option<bool>,
});
payload!(SearchListResult { files: Vec<String>, truncated: bool });
payload!(SearchStartParams {
    root: String, query: String, is_regex: bool, case_sensitive: bool, whole_word: bool,
    include: Vec<String>, exclude: Vec<String>, use_ignore_files: bool,
    #[ts(optional)]
    max_results: Option<u32>,
    #[ts(type = "number", optional)]
    max_file_size: Option<u64>,
});
payload!(SearchId { search_id: String });
payload!(SearchMatch {
    line: u32,
    start_column: u32,
    end_column: u32,
    preview: String,
    preview_match_start: u32,
    preview_match_end: u32,
});
payload!(SearchMatches { search_id: String, path: String, relative_path: String, matches: Vec<SearchMatch> });
payload!(SearchDone {
    search_id: String,
    files_searched: u32,
    files_matched: u32,
    match_count: u32,
    skipped_binary: u32,
    skipped_too_large: u32,
    truncated: bool,
    cancelled: bool,
    #[ts(type = "number")]
    elapsed_ms: u64,
});
payload!(SearchReplaceParams {
    root: String, query: String, is_regex: bool, case_sensitive: bool, whole_word: bool,
    replacement: String, paths: Vec<String>,
});
payload!(SearchReplaceError {
    code: ErrorCode,
    message: String
});
payload!(SearchReplaceFile { path: String, replacements: u32, error: Option<SearchReplaceError> });
payload!(SearchReplaceResult { results: Vec<SearchReplaceFile>, total_replacements: u32 });

payload!(BackgroundItem {
    id: String,
    name: String,
    mime: String,
    #[ts(type = "number")]
    size: u64,
    created_at: String,
});
payload!(BackgroundId { id: String });
payload!(BackgroundList { items: Vec<BackgroundItem> });
payload!(BackgroundAddParams {
    name: String,
    data_base64: String
});
payload!(BackgroundData {
    data_base64: String,
    mime: String
});
