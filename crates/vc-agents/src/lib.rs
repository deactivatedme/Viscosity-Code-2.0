#![forbid(unsafe_code)]

pub mod adapters;
pub mod handoff;
pub mod permission_mcp;
mod process;
/// Secret redaction (known values and patterns), shared with the daemon's log.
pub use process::{protect_environment, scrub};
pub mod sessions;

use async_trait::async_trait;
use std::{path::PathBuf, sync::Arc};
use vc_protocol::{AdapterDescriptor, AdapterStatus, AgentEvent, RpcError};

#[derive(Clone)]
pub struct PermissionEndpoint {
    pub addr: String,
    pub token: vc_protocol::Secret,
}

#[derive(Clone)]
pub struct TurnRequest {
    pub session_id: String,
    pub cwd: PathBuf,
    pub prompt: String,
    pub model: Option<String>,
    pub permission_mode: String,
    /// The reasoning effort to select, for agents that advertise one.
    pub effort: Option<String>,
    pub instructions: Option<String>,
    pub vendor_session_id: Option<String>,
    pub first_turn: bool,
    pub executable_override: Option<PathBuf>,
    pub permission_endpoint: Option<PermissionEndpoint>,
    pub session_options: Option<vc_protocol::AgentSessionOptions>,
    /// The workspace's active environment profile, applied on top of the filtered environment.
    pub env: std::collections::BTreeMap<String, String>,
    /// Address-space ceiling in bytes for the agent process (Linux; see `MEMORY_LIMIT_SETTING`).
    pub memory_limit: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Completed,
    Cancelled,
    Error,
}

#[derive(Clone)]
pub struct EventSink {
    event: Arc<dyn Fn(AgentEvent) + Send + Sync>,
    closed: Arc<dyn Fn(Outcome) + Send + Sync>,
}
impl EventSink {
    pub fn new(
        event: impl Fn(AgentEvent) + Send + Sync + 'static,
        closed: impl Fn(Outcome) + Send + Sync + 'static,
    ) -> Self {
        Self {
            event: Arc::new(event),
            closed: Arc::new(closed),
        }
    }
    pub fn event(&self, event: AgentEvent) {
        (self.event)(event);
    }
    pub fn close(&self, outcome: Outcome) {
        (self.closed)(outcome);
    }
}

#[async_trait]
pub trait AgentAdapter: Send + Sync {
    fn descriptor(&self) -> AdapterDescriptor;
    /// The variables its vendor CLI documents, passed through the environment policy
    /// (`vc_secrets::environment`): an entry ending in `_` is a prefix. None for an API chat.
    fn environment(&self) -> &'static [&'static str] {
        &[]
    }
    async fn probe(&self) -> AdapterStatus;
    async fn start_turn(
        &self,
        req: TurnRequest,
        sink: EventSink,
    ) -> Result<Box<dyn TurnHandle>, RpcError>;
}
pub trait TurnHandle: Send + Sync {
    fn cancel(&self);
    /// The process running the turn, when the adapter runs one on this machine.
    fn pid(&self) -> Option<u32> {
        None
    }
    fn respond(&self, _: vc_protocol::AgentPermissionParams) -> Result<(), RpcError> {
        Err(RpcError::not_found("No permission prompt is pending"))
    }
}

#[cfg(test)]
mod tests;
