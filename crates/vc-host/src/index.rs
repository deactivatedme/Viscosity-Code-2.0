use super::{Host, Result, emit, lock, store_error};
use serde_json::Value;
use std::{
    path::{Component, Path},
    sync::Arc,
};
use vc_protocol::*;

pub(super) type Changes = tokio::sync::mpsc::UnboundedReceiver<Vec<String>>;

impl Host {
    fn index_preferences(&self, id: &str) -> Result<(bool, Vec<String>)> {
        let store = lock(&self.store)?;
        let user = store.get_all("user").map_err(store_error)?;
        let workspace = store
            .get_all(&format!("workspace:{id}"))
            .map_err(store_error)?;
        let get = |key: &str| workspace.get(key).or_else(|| user.get(key));
        let enabled = get("index.enabled")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let exclude = get("index.exclude")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_else(|| {
                vc_index::EXCLUDE
                    .iter()
                    .map(|value| (*value).into())
                    .collect()
            });
        Ok((enabled, exclude))
    }

    pub(super) fn reconcile_index(&self, id: &str, force: bool) -> Result<()> {
        let root = self.workspace_root(id)?;
        let (enabled, exclude) = self.index_preferences(id)?;
        let mut watches = lock(&self.index_watches)?;
        if enabled && !watches.contains_key(id) {
            let watch_id = lock(&self.index_watcher)?.watch(&root, true)?;
            watches.insert(id.to_owned(), watch_id);
        } else if !enabled && let Some(watch) = watches.remove(id) {
            lock(&self.index_watcher)?.unwatch(watch)?;
        }
        drop(watches);
        self.index.configure(id, root, enabled, exclude, force)
    }

    pub(super) fn refresh_index_settings(&self, scope: &str) {
        let ids = if let Some(id) = scope.strip_prefix("workspace:") {
            vec![id.to_owned()]
        } else {
            self.index.workspace_ids()
        };
        for id in ids {
            if let Err(error) = self.reconcile_index(&id, false) {
                tracing::warn!(%error, "Project index settings could not be refreshed");
            }
        }
    }

    pub(super) fn forget_index(&self, id: &str) -> Result<()> {
        self.index.disable(id);
        if let Some(watch) = lock(&self.index_watches)?.remove(id) {
            lock(&self.index_watcher)?.unwatch(watch)?;
        }
        Ok(())
    }

    pub(super) fn watch_index(host: &Arc<Self>) {
        let weak = Arc::downgrade(&host.index);
        let Some(mut pending) = lock(&host.index_events)
            .ok()
            .and_then(|mut value| value.take())
        else {
            return;
        };
        tokio::spawn(async move {
            while let Some(paths) = pending.recv().await {
                let Some(index) = weak.upgrade() else { return };
                index.changed(&paths);
            }
        });
    }

    pub(super) fn index_status(&self, args: AgentWorkspaceParams) -> Result<IndexStatus> {
        self.workspace_root(&args.workspace_id)?;
        self.index.status(
            &args.workspace_id,
            self.index_preferences(&args.workspace_id)?.0,
        )
    }

    pub(super) fn index_rebuild(&self, args: AgentWorkspaceParams) -> Result<Empty> {
        self.reconcile_index(&args.workspace_id, true)?;
        Ok(Empty {})
    }

    pub(super) fn index_symbols(&self, args: IndexSymbols) -> Result<Vec<IndexSymbol>> {
        let root = self.workspace_root(&args.workspace_id)?;
        self.index
            .symbols(&root, self.index_preferences(&args.workspace_id)?.0, args)
    }

    pub(super) fn index_file_symbols(&self, args: IndexPath) -> Result<Vec<IndexSymbol>> {
        let (root, path) = self.index_path(&args)?;
        self.index.file_symbols(
            &root,
            &args.workspace_id,
            &path,
            self.index_preferences(&args.workspace_id)?.0,
        )
    }

    pub(super) fn index_dependencies(&self, args: IndexPath) -> Result<IndexDependencies> {
        let (root, path) = self.index_path(&args)?;
        self.index.dependencies(
            &root,
            &args.workspace_id,
            &path,
            self.index_preferences(&args.workspace_id)?.0,
        )
    }

    pub(super) fn index_graph(&self, args: IndexGraphQuery) -> Result<IndexGraph> {
        let root = self.workspace_root(&args.workspace_id)?;
        if let IndexGraphScope::Directory { directory } = &args.scope
            && Path::new(directory)
                .components()
                .any(|part| !matches!(part, Component::Normal(_)))
        {
            return Err(RpcError::invalid_params(
                "Graph directory must be workspace-relative",
            ));
        }
        self.index
            .graph(&root, self.index_preferences(&args.workspace_id)?.0, args)
    }

    pub(super) fn index_context(&self, args: IndexContextQuery) -> Result<Vec<IndexContextFile>> {
        let root = self.workspace_root(&args.workspace_id)?;
        self.index
            .context(&root, self.index_preferences(&args.workspace_id)?.0, args)
    }

    fn index_path(&self, args: &IndexPath) -> Result<(std::path::PathBuf, String)> {
        let root = self.workspace_root(&args.workspace_id)?;
        let path = lock(&self.paths)?.resolve(root.join(&args.path))?;
        let path = vc_search::walk::relative(&root, &path).ok_or_else(|| {
            RpcError::path_outside_workspace("File is outside the index workspace")
        })?;
        Ok((root, path))
    }
}

pub(super) fn manager(
    directory: std::path::PathBuf,
    events: tokio::sync::broadcast::Sender<EventEnvelope>,
) -> Result<Arc<vc_index::Service>> {
    vc_index::Service::new(directory, move |event| {
        emit(&events, "index.progress", event)
    })
}
