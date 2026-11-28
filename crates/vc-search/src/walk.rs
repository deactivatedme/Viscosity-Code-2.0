use globset::{GlobBuilder, GlobSet, GlobSetBuilder};
use ignore::{WalkBuilder, WalkState};
use std::{path::Path, sync::Mutex};
use vc_protocol::RpcError;

pub fn globs(patterns: &[String]) -> Result<GlobSet, RpcError> {
    let mut builder = GlobSetBuilder::new();
    for pattern in patterns {
        if pattern.is_empty() {
            continue;
        }
        let expanded = if pattern.contains('/') {
            pattern.clone()
        } else {
            format!("**/{pattern}")
        };
        builder.add(
            GlobBuilder::new(&expanded)
                .literal_separator(true)
                .build()
                .map_err(|error| RpcError::invalid_params(error.to_string()))?,
        );
    }
    builder
        .build()
        .map_err(|error| RpcError::invalid_params(error.to_string()))
}

pub fn relative(root: &Path, path: &Path) -> Option<String> {
    path.strip_prefix(root)
        .ok()?
        .components()
        .map(|part| part.as_os_str().to_str())
        .collect::<Option<Vec<_>>>()
        .map(|parts| parts.join("/"))
}

pub fn walk(root: &Path, ignore_files: bool, visitor: impl Fn(&Path) -> WalkState + Sync) {
    walk_with_threads(root, ignore_files, 0, visitor);
}

pub fn walk_with_threads(
    root: &Path,
    ignore_files: bool,
    threads: usize,
    visitor: impl Fn(&Path) -> WalkState + Sync,
) {
    let mut builder = WalkBuilder::new(root);
    builder.threads(threads);
    builder
        .standard_filters(ignore_files)
        .hidden(false)
        .require_git(false)
        .follow_links(false)
        .filter_entry(|entry| {
            entry.depth() == 0
                || entry.file_name() != ".git"
                || !entry.file_type().is_some_and(|kind| kind.is_dir())
        });
    builder.build_parallel().run(|| {
        let visitor = &visitor;
        Box::new(move |entry| match entry {
            Ok(entry) if entry.file_type().is_some_and(|kind| kind.is_file()) => {
                visitor(entry.path())
            }
            Ok(_) => WalkState::Continue,
            Err(error) => {
                tracing::debug!(%error, "Skipping an unreadable search entry");
                WalkState::Continue
            }
        })
    });
}

pub fn state<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|error| error.into_inner())
}
