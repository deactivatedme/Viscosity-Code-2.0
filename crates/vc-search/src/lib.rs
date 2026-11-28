#![forbid(unsafe_code)]
mod pattern;
mod replace;
pub mod walk;

use std::{
    collections::{BTreeSet, HashMap},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use globset::GlobSet;
use ignore::WalkState;
use regex::Regex;
use vc_fs::PathPolicy;
use vc_protocol::{
    ErrorCode, RpcError, SearchDone, SearchId, SearchListParams, SearchListResult, SearchMatches,
    SearchStartParams,
};
use walk::{globs, relative, state, walk};

pub use replace::replace;

pub enum Event {
    Matches(SearchMatches),
    Done(SearchDone),
}

pub fn list_files(root: &Path, params: SearchListParams) -> Result<SearchListResult, RpcError> {
    let policy = scoped(root)?;
    let excluded = globs(&params.exclude.unwrap_or_default())?;
    let limit = params.max_files.unwrap_or(100_000) as usize;
    let files = Mutex::new((BTreeSet::new(), false));
    walk(root, params.use_ignore_files.unwrap_or(true), |path| {
        if let Some(relative) = relative(root, path)
            && !excluded.is_match(&relative)
            && policy.resolve(path).is_ok()
        {
            let mut files = state(&files);
            files.0.insert(relative);
            if files.0.len() > limit {
                files.0.pop_last();
                files.1 = true;
            }
        }
        WalkState::Continue
    });
    let (files, truncated) = files
        .into_inner()
        .unwrap_or_else(|error| error.into_inner());
    Ok(SearchListResult {
        files: files.into_iter().collect(),
        truncated,
    })
}

type Running = Arc<Mutex<HashMap<String, Arc<AtomicBool>>>>;

#[derive(Default)]
pub struct SearchService {
    running: Running,
    pacing: Arc<Mutex<Pacing>>,
}

// Search workers share a burst limit so parallel walks leave room in the event transport.
#[derive(Default)]
struct Pacing {
    batch: Option<Instant>,
    emitted: u8,
}

impl Pacing {
    fn emit(&mut self, emit: impl FnOnce()) {
        const WINDOW: Duration = Duration::from_millis(2);
        if self.emitted == 16 {
            if let Some(batch) = self.batch {
                thread::sleep(WINDOW.saturating_sub(batch.elapsed()));
            }
            self.emitted = 0;
        }
        if self.emitted == 0 {
            self.batch = Some(Instant::now());
        }
        self.emitted += 1;
        emit();
    }
}

impl SearchService {
    pub fn start(
        &self,
        root: PathBuf,
        params: SearchStartParams,
        emit: impl Fn(Event) + Send + Sync + 'static,
    ) -> Result<SearchId, RpcError> {
        let config = Configuration {
            policy: scoped(&root)?,
            pacing: self.pacing.clone(),
            root,
            regex: pattern::compile(
                &params.query,
                params.is_regex,
                params.case_sensitive,
                params.whole_word,
            )?,
            include: globs(&params.include)?,
            exclude: globs(&params.exclude)?,
            ignore: params.use_ignore_files,
            max_results: params.max_results.unwrap_or(10_000),
            max_file_size: params.max_file_size.unwrap_or(5 * 1024 * 1024),
        };
        let id = uuid::Uuid::new_v4().to_string();
        let cancelled = Arc::new(AtomicBool::new(false));
        state(&self.running).insert(id.clone(), cancelled.clone());
        let running = self.running.clone();
        let search_id = id.clone();
        if let Err(error) = thread::Builder::new()
            .name("vc-search".into())
            .spawn(move || {
                let mut done = search(config, &search_id, &cancelled, &emit);
                {
                    let mut entries = state(&running);
                    entries.remove(&search_id);
                    done.cancelled = cancelled.load(Ordering::Acquire);
                }
                emit(Event::Done(done));
            })
        {
            state(&self.running).remove(&id);
            return Err(error.into());
        }
        Ok(SearchId { search_id: id })
    }

    pub fn cancel(&self, id: &str) -> Result<(), RpcError> {
        let paths = state(&self.running);
        let found = paths
            .get(id)
            .ok_or_else(|| RpcError::not_found("Unknown search"))?;
        found.store(true, Ordering::Release);
        Ok(())
    }
}

struct Configuration {
    policy: PathPolicy,
    pacing: Arc<Mutex<Pacing>>,
    root: PathBuf,
    regex: Regex,
    include: GlobSet,
    exclude: GlobSet,
    ignore: bool,
    max_results: u32,
    max_file_size: u64,
}

fn scoped(root: &Path) -> Result<PathPolicy, RpcError> {
    let mut policy = PathPolicy::default();
    policy.add_root(root)?;
    Ok(policy)
}

fn search(
    config: Configuration,
    id: &str,
    cancelled: &AtomicBool,
    emit: &(impl Fn(Event) + Sync),
) -> SearchDone {
    let start = Instant::now();
    let counters = Mutex::new(SearchDone {
        search_id: id.into(),
        files_searched: 0,
        files_matched: 0,
        match_count: 0,
        skipped_binary: 0,
        skipped_too_large: 0,
        truncated: config.max_results == 0,
        cancelled: false,
        elapsed_ms: 0,
    });
    let limit = config.max_results as usize;
    walk(&config.root, config.ignore, |path| {
        if cancelled.load(Ordering::Acquire) || state(&counters).truncated {
            return WalkState::Quit;
        }
        let Some(relative_path) = relative(&config.root, path) else {
            return WalkState::Continue;
        };
        if (!config.include.is_empty() && !config.include.is_match(&relative_path))
            || config.exclude.is_match(&relative_path)
        {
            return WalkState::Continue;
        }
        let file = match config
            .policy
            .read_file(path, Some(config.max_file_size), None)
        {
            Ok(file) => file,
            Err(error) => {
                let mut done = state(&counters);
                match error.code {
                    ErrorCode::BinaryFile => done.skipped_binary += 1,
                    ErrorCode::TooLarge => done.skipped_too_large += 1,
                    _ => tracing::debug!(%error, "Skipping unreadable search file"),
                }
                return WalkState::Continue;
            }
        };
        let mut matches = Vec::new();
        for (line, (text, _)) in pattern::line_segments(&file.content).enumerate() {
            if cancelled.load(Ordering::Acquire) || state(&counters).truncated {
                return WalkState::Quit;
            }
            matches.extend(pattern::matching_line(
                text,
                line as u32 + 1,
                &config.regex,
                limit - matches.len(),
            ));
            if matches.len() >= limit {
                break;
            }
        }
        let mut done = state(&counters);
        if done.truncated || cancelled.load(Ordering::Acquire) {
            return WalkState::Quit;
        }
        done.files_searched += 1;
        matches.truncate((config.max_results - done.match_count) as usize);
        if !matches.is_empty() {
            done.files_matched += 1;
            done.match_count += matches.len() as u32;
            if let Some(path) = path.to_str() {
                state(&config.pacing).emit(|| {
                    emit(Event::Matches(SearchMatches {
                        search_id: id.into(),
                        path: path.into(),
                        relative_path,
                        matches,
                    }))
                });
            }
        }
        done.truncated = done.match_count >= config.max_results;
        if done.truncated {
            WalkState::Quit
        } else {
            WalkState::Continue
        }
    });
    let mut done = counters
        .into_inner()
        .unwrap_or_else(|error| error.into_inner());
    done.elapsed_ms = u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);
    done
}

#[cfg(test)]
mod tests;
