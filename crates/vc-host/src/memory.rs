use super::{Host, Result, emit, lock, store_error};
use vc_protocol::*;

fn validate(input: &MemoryInput) -> Result<()> {
    if input.title.trim().is_empty() || input.body.trim().is_empty() {
        return Err(RpcError::invalid_params(
            "A memory item needs a title and body",
        ));
    }
    if input.title.chars().count() > 200 || input.body.len() > 64 * 1024 {
        return Err(RpcError::too_large(
            "Limit memory titles to 200 characters and bodies to 64 KiB",
        ));
    }
    Ok(())
}

impl Host {
    fn memory_changed(&self, workspace_id: String) {
        emit(
            &self.events,
            "memory.changed",
            AgentWorkspaceParams { workspace_id },
        );
    }

    pub(super) fn memory_list(&self, query: AgentWorkspaceParams) -> Result<Vec<MemoryItem>> {
        self.workspace_root(&query.workspace_id)?;
        lock(&self.store)?
            .memory_list(&query.workspace_id)
            .map_err(store_error)
    }

    pub(super) fn memory_save(&self, input: MemoryInput) -> Result<MemoryItem> {
        self.workspace_root(&input.workspace_id)?;
        validate(&input)?;
        if let Some(id) = &input.id
            && !lock(&self.store)?
                .memory_list(&input.workspace_id)
                .map_err(store_error)?
                .iter()
                .any(|item| &item.id == id)
        {
            return Err(RpcError::not_found(
                "Memory item was not found in this workspace",
            ));
        }
        let item = lock(&self.store)?.memory_save(input).map_err(store_error)?;
        self.memory_changed(item.workspace_id.clone());
        Ok(item)
    }

    pub(super) fn memory_delete(&self, input: MemoryId) -> Result<Empty> {
        self.workspace_root(&input.workspace_id)?;
        if !lock(&self.store)?
            .memory_delete(&input.workspace_id, &input.id)
            .map_err(store_error)?
        {
            return Err(RpcError::not_found(
                "Memory item was not found in this workspace",
            ));
        }
        self.memory_changed(input.workspace_id);
        Ok(Empty {})
    }

    pub(super) fn memory_clear(&self, input: MemoryClear) -> Result<Empty> {
        self.workspace_root(&input.workspace_id)?;
        if !input.confirm {
            return Err(RpcError::invalid_params(
                "Clearing project memory requires confirmation",
            ));
        }
        lock(&self.store)?
            .memory_clear(&input.workspace_id)
            .map_err(store_error)?;
        self.memory_changed(input.workspace_id);
        Ok(Empty {})
    }

    pub(super) fn memory_import(&self, mut input: MemoryImport) -> Result<Vec<MemoryItem>> {
        self.workspace_root(&input.workspace_id)?;
        if input.items.len() > 1000 {
            return Err(RpcError::too_large(
                "Import at most 1,000 memory items at once",
            ));
        }
        for item in &mut input.items {
            item.workspace_id = input.workspace_id.clone();
            item.id = None;
            validate(item)?;
        }
        let items = lock(&self.store)?
            .memory_import(input.items)
            .map_err(store_error)?;
        self.memory_changed(input.workspace_id);
        Ok(items)
    }
}
