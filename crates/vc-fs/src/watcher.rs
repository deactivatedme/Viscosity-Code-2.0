use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use notify::{EventKind, RecommendedWatcher, RecursiveMode, event::ModifyKind};
use notify_debouncer_full::{
    Config, DebounceEventResult, Debouncer, RecommendedCache, new_debouncer_opt,
};
use vc_protocol::{ChangeKind, FsChange, FsChangedEvent, RpcError};

pub struct Watcher {
    emit: Arc<dyn Fn(FsChangedEvent) + Send + Sync>,
    next_id: u64,
    watches: HashMap<u64, (PathBuf, Debouncer<RecommendedWatcher, RecommendedCache>)>,
}

impl Watcher {
    pub fn new(emit: impl Fn(FsChangedEvent) + Send + Sync + 'static) -> Self {
        Self {
            emit: Arc::new(emit),
            next_id: 1,
            watches: HashMap::new(),
        }
    }

    pub fn watch(&mut self, path: &Path, recursive: bool) -> Result<u64, RpcError> {
        let watch_id = self.next_id;
        self.next_id = self
            .next_id
            .checked_add(1)
            .ok_or_else(|| RpcError::internal("Watch IDs exhausted"))?;
        let emit = self.emit.clone();
        let root = path.to_owned();
        let config = Config::default()
            .with_timeout(Duration::from_millis(150))
            .with_notify_config(notify::Config::default().with_follow_symlinks(false));
        let mut debouncer = new_debouncer_opt(
            config,
            move |result: DebounceEventResult| {
                let events = match result {
                    Ok(events) => events,
                    Err(errors) => {
                        tracing::warn!(?errors, watch_id, "File watcher failed");
                        return;
                    }
                };
                let mut changes = Vec::new();
                for event in events {
                    let kind = match event.kind {
                        EventKind::Create(_) => ChangeKind::Created,
                        EventKind::Modify(ModifyKind::Name(_)) => ChangeKind::Renamed,
                        EventKind::Modify(_) => ChangeKind::Modified,
                        EventKind::Remove(_) => ChangeKind::Removed,
                        _ => continue,
                    };
                    for path in &event.paths {
                        let path = vc_platform::native_path(path);
                        if let Ok(relative) = path.strip_prefix(&root)
                            && !ignored(relative)
                            && let Some(path) = path.to_str()
                        {
                            changes.push(FsChange {
                                path: path.into(),
                                kind,
                            });
                        }
                    }
                }
                if !changes.is_empty() {
                    emit(FsChangedEvent { watch_id, changes });
                }
            },
            RecommendedCache::new(),
        )
        .map_err(watch_error)?;
        let mode = if recursive {
            RecursiveMode::Recursive
        } else {
            RecursiveMode::NonRecursive
        };
        debouncer.watch(path, mode).map_err(watch_error)?;
        self.watches.insert(watch_id, (path.to_owned(), debouncer));
        Ok(watch_id)
    }

    pub fn unwatch(&mut self, id: u64) -> Result<(), RpcError> {
        let (path, mut debouncer) = self
            .watches
            .remove(&id)
            .ok_or_else(|| RpcError::not_found("Watch does not exist"))?;
        debouncer.unwatch(path).map_err(watch_error)?;
        Ok(())
    }
}

fn watch_error(error: notify::Error) -> RpcError {
    RpcError::io(error.to_string())
}

fn ignored(path: &Path) -> bool {
    let mut parts = path.components();
    while let Some(part) = parts.next() {
        if part.as_os_str() == ".git" {
            return match (parts.next(), parts.next()) {
                (None, _) => false,
                (Some(file), None) => file.as_os_str() != "HEAD" && file.as_os_str() != "index",
                _ => true,
            };
        }
    }
    false
}
