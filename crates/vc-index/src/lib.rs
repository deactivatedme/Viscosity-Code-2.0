#![forbid(unsafe_code)]

mod database;
mod parse;
mod query;
mod resolve;

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
use vc_protocol::*;
use vc_search::walk::{relative, state};

type Progress<'a> = dyn Fn(&str, u32, u32) + Send + Sync + 'a;
type Sink = dyn Fn(IndexProgress) + Send + Sync;

fn err(error: rusqlite::Error) -> RpcError {
    RpcError::io(format!("Project index: {error}"))
}

pub struct Service {
    directory: PathBuf,
    pool: Arc<rayon::ThreadPool>,
    jobs: Mutex<BTreeMap<String, Work>>,
    emit: Arc<Sink>,
}

struct Work {
    root: PathBuf,
    exclude: Vec<String>,
    queued: BTreeSet<String>,
    full: bool,
    force: bool,
    active: bool,
    enabled: bool,
    due: Option<tokio::time::Instant>,
}

pub const EXCLUDE: &[&str] = &["**/node_modules/**", "**/target/**", "**/dist/**"];

impl Service {
    pub fn new(
        directory: PathBuf,
        emit: impl Fn(IndexProgress) + Send + Sync + 'static,
    ) -> Result<Arc<Self>, RpcError> {
        let threads =
            std::thread::available_parallelism().map_or(1, |count| (count.get() / 2).max(1));
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .thread_name(|index| format!("vc-index-{index}"))
            .build()
            .map_err(|error| RpcError::io(error.to_string()))?;
        Ok(Arc::new(Self {
            directory,
            pool: Arc::new(pool),
            jobs: Mutex::default(),
            emit: Arc::new(emit),
        }))
    }

    fn path(&self, id: &str) -> Result<PathBuf, RpcError> {
        if id.is_empty()
            || !id
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        {
            return Err(RpcError::invalid_params("Invalid workspace ID"));
        }
        Ok(self.directory.join(format!("{id}.db")))
    }

    pub fn configure(
        self: &Arc<Self>,
        id: &str,
        root: PathBuf,
        enabled: bool,
        exclude: Vec<String>,
        force: bool,
    ) -> Result<(), RpcError> {
        self.path(id)?;
        vc_search::walk::globs(&exclude)?;
        let mut jobs = state(&self.jobs);
        let job = jobs.entry(id.into()).or_insert(Work {
            root: root.clone(),
            exclude: Vec::new(),
            queued: BTreeSet::new(),
            full: false,
            force: false,
            active: false,
            enabled,
            due: None,
        });
        job.root = root;
        job.enabled = enabled;
        job.exclude = exclude;
        job.full = enabled;
        job.force |= force;
        job.due = None;
        if enabled && !job.active {
            job.active = true;
            self.spawn(id.to_owned());
        }
        Ok(())
    }

    pub fn changed(self: &Arc<Self>, paths: &[String]) {
        use std::time::Duration;
        use tokio::time::{Instant, sleep_until};
        let mut jobs = state(&self.jobs);
        for (id, job) in jobs.iter_mut().filter(|(_, job)| job.enabled) {
            let mut changed = false;
            for path in paths {
                if let Some(path) = relative(&job.root, Path::new(path))
                    && !path.split('/').any(|segment| segment == ".git")
                {
                    changed = true;
                    if path.ends_with(".gitignore") || path.ends_with(".ignore") || path.is_empty()
                    {
                        job.full = true;
                    } else {
                        job.queued.insert(path);
                    }
                }
            }
            if changed
                && job
                    .due
                    .replace(Instant::now() + Duration::from_millis(500))
                    .is_none()
            {
                let service = self.clone();
                let id = id.clone();
                tokio::spawn(async move {
                    loop {
                        let due = state(&service.jobs).get(&id).and_then(|job| job.due);
                        let Some(due) = due else { return };
                        sleep_until(due).await;
                        let mut jobs = state(&service.jobs);
                        let Some(job) = jobs.get_mut(&id) else { return };
                        if job.due.is_some_and(|latest| latest > due) {
                            continue;
                        }
                        job.due = None;
                        if job.enabled && !job.active && (job.full || !job.queued.is_empty()) {
                            job.active = true;
                            service.spawn(id);
                        }
                        break;
                    }
                });
            }
        }
    }

    pub fn workspace_ids(&self) -> Vec<String> {
        state(&self.jobs).keys().cloned().collect()
    }

    pub fn disable(&self, id: &str) {
        if let Some(job) = state(&self.jobs).get_mut(id) {
            job.enabled = false;
        }
    }

    pub fn rescan(self: &Arc<Self>) {
        for (id, job) in state(&self.jobs).iter_mut().filter(|(_, job)| job.enabled) {
            job.full = true;
            job.due = None;
            if !job.active {
                job.active = true;
                self.spawn(id.clone());
            }
        }
    }

    fn spawn(self: &Arc<Self>, id: String) {
        let service = self.clone();
        self.pool.spawn(move || service.run(&id));
    }

    fn run(&self, id: &str) {
        let Ok(db) = self.path(id) else { return };
        loop {
            let job = {
                let mut jobs = state(&self.jobs);
                let Some(job) = jobs.get_mut(id) else { return };
                if !job.enabled || job.due.is_some() || (!job.full && job.queued.is_empty()) {
                    job.active = false;
                    None
                } else {
                    let delta = std::mem::take(&mut job.queued);
                    let full = std::mem::take(&mut job.full);
                    let force = std::mem::take(&mut job.force);
                    Some((
                        job.root.clone(),
                        job.exclude.clone(),
                        force,
                        (!full).then_some(delta),
                    ))
                }
            };
            let Some((root, exclude, force, delta)) = job else {
                (self.emit)(IndexProgress {
                    workspace_id: id.into(),
                    phase: "idle".into(),
                    done: 0,
                    total: 0,
                });
                return;
            };
            let progress = |phase: &str, done, total| {
                (self.emit)(IndexProgress {
                    workspace_id: id.into(),
                    phase: phase.into(),
                    done,
                    total,
                })
            };
            if let Err(error) =
                database::refresh(&root, &db, &exclude, force, delta.as_ref(), &progress)
            {
                tracing::warn!(%error, "Index refresh failed");
                progress("error", 0, 0);
            }
        }
    }

    fn read<T: Default>(
        &self,
        id: &str,
        enabled: bool,
        query: impl FnOnce(&rusqlite::Connection) -> Result<T, RpcError>,
    ) -> Result<T, RpcError> {
        let path = self.path(id)?;
        if !enabled || !path.is_file() {
            return Ok(T::default());
        }
        let conn = database::reader(&path)?;
        query(&conn)
    }

    pub fn status(&self, id: &str, enabled: bool) -> Result<IndexStatus, RpcError> {
        let active = state(&self.jobs).get(id).is_some_and(|job| job.active);
        let state = if !enabled {
            "disabled"
        } else if active {
            "indexing"
        } else {
            "idle"
        };
        let path = self.path(id)?;
        if enabled && path.is_file() {
            let conn = database::reader(&path)?;
            match database::status(&conn, state.into()) {
                Ok(result) => return Ok(result),
                Err(_) if active => {}
                Err(error) => return Err(error),
            }
        }
        Ok(IndexStatus {
            state: state.into(),
            files: 0,
            symbols: 0,
            imports: 0,
            resolved_imports: 0,
            skipped: IndexSkipped {
                too_large: 0,
                binary: 0,
            },
            last_indexed_at: None,
            languages: Vec::new(),
        })
    }

    pub fn symbols(
        &self,
        root: &Path,
        enabled: bool,
        args: IndexSymbols,
    ) -> Result<Vec<IndexSymbol>, RpcError> {
        self.read(&args.workspace_id.clone(), enabled, |conn| {
            query::symbols(conn, root, args)
        })
    }
    pub fn file_symbols(
        &self,
        root: &Path,
        id: &str,
        path: &str,
        enabled: bool,
    ) -> Result<Vec<IndexSymbol>, RpcError> {
        self.read(id, enabled, |conn| query::file_symbols(conn, root, path))
    }
    pub fn dependencies(
        &self,
        root: &Path,
        id: &str,
        path: &str,
        enabled: bool,
    ) -> Result<IndexDependencies, RpcError> {
        Ok(self
            .read(id, enabled, |conn| {
                query::dependencies(conn, root, path).map(Some)
            })?
            .unwrap_or(IndexDependencies {
                imports: Vec::new(),
                imported_by: Vec::new(),
            }))
    }
    pub fn graph(
        &self,
        root: &Path,
        enabled: bool,
        args: IndexGraphQuery,
    ) -> Result<IndexGraph, RpcError> {
        Ok(self
            .read(&args.workspace_id.clone(), enabled, |conn| {
                query::graph(conn, root, args).map(Some)
            })?
            .unwrap_or(IndexGraph {
                nodes: Vec::new(),
                edges: Vec::new(),
                truncated: false,
            }))
    }
    pub fn context(
        &self,
        root: &Path,
        enabled: bool,
        args: IndexContextQuery,
    ) -> Result<Vec<IndexContextFile>, RpcError> {
        self.read(&args.workspace_id.clone(), enabled, |conn| {
            query::context(conn, root, args)
        })
    }
}

#[cfg(test)]
mod tests;
