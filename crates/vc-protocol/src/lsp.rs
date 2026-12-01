use serde::{Deserialize, Serialize};
use serde_json::Value;
use ts_rs::TS;

macro_rules! dto {
    ($name:ident { $($(#[$attr:meta])* $field:ident : $ty:ty),* $(,)? }) => {
        #[derive(Clone, Debug, Deserialize, Serialize, TS)]
        #[serde(rename_all = "camelCase")]
        #[ts(export)]
        pub struct $name { $($(#[$attr])* pub $field: $ty,)* }
    };
}

dto!(LspDocument {
    workspace_id: String, path: String, language_id: String, version: u32,
    #[ts(optional)] text: Option<String>,
});
dto!(LspTarget {
    workspace_id: String, path: String, #[ts(optional)] position: Option<LspPosition>,
    /// Standard LSP arguments that vary by method (e.g. newName or formatting options).
    #[ts(optional)] params: Option<Value>,
});
dto!(LspPosition {
    line: u32,
    character: u32
});
dto!(LspRange {
    start: LspPosition,
    end: LspPosition
});
dto!(LspDiagnostic {
    range: LspRange,
    severity: Option<u32>,
    code: Option<Value>,
    source: Option<String>,
    message: String,
});
dto!(LspDiagnostics {
    workspace_id: String,
    path: String,
    version: Option<u32>,
    diagnostics: Vec<LspDiagnostic>,
});
dto!(LspRestart {
    workspace_id: String,
    language: String
});
dto!(LspServer {
    state: LspState,
    command: String,
    pid: Option<u32>,
    name: Option<String>,
    version: Option<String>,
    languages: Vec<String>,
    progress: Option<String>,
});
dto!(LspStatus { workspace_id: String, servers: Vec<LspServer> });
dto!(LspLog {
    workspace_id: String,
    server: String,
    level: u32,
    message: String
});

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum LspState {
    Starting,
    Ready,
    Crashed,
    Disabled,
    NotInstalled,
    /// Stopped on request: no process runs until an open document needs the server again.
    Stopped,
}
