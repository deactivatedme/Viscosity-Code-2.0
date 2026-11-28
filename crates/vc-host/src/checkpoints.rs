use super::{Host, Result};
use vc_protocol::*;

impl Host {
    pub(super) fn checkpoint_create(&self, req: CheckpointCreate) -> Result<Checkpoint> {
        self.checkpoints.create(req)
    }
    pub(super) fn checkpoint_list(&self, req: AgentWorkspaceParams) -> Result<Vec<Checkpoint>> {
        self.checkpoints.list(&req.workspace_id)
    }
    pub(super) fn checkpoint_rename(&self, req: CheckpointRename) -> Result<Checkpoint> {
        self.checkpoints.rename(req)
    }
    pub(super) fn checkpoint_pin(&self, req: CheckpointPin) -> Result<Checkpoint> {
        self.checkpoints.pin(req)
    }
    pub(super) fn checkpoint_delete(&self, req: CheckpointDelete) -> Result<Empty> {
        self.checkpoints.delete(req)?;
        Ok(Empty {})
    }
    pub(super) fn checkpoint_diff(&self, req: CheckpointDiff) -> Result<CheckpointChanges> {
        self.checkpoints.diff(req)
    }
    pub(super) fn checkpoint_file_content(&self, req: CheckpointPath) -> Result<CheckpointFile> {
        self.checkpoints.file(req)
    }
    pub(super) fn checkpoint_restore(&self, req: CheckpointRestore) -> Result<CheckpointRestored> {
        self.checkpoints.restore(req)
    }
    pub(super) fn checkpoint_turns(&self, req: AgentSessionId) -> Result<Vec<CheckpointTurn>> {
        Ok(self
            .checkpoints
            .turns(&req.session_id)?
            .into_iter()
            .map(|(seq, checkpoint_id)| CheckpointTurn { seq, checkpoint_id })
            .collect())
    }
}
