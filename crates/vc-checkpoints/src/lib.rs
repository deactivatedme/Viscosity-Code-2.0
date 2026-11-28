#![forbid(unsafe_code)]
mod shadow;
use shadow::{Shadow, safe_relative};
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard},
};
use vc_fs::PathPolicy;
use vc_git::Git;
use vc_protocol::*;
use vc_store::Store;

type Result<T> = std::result::Result<T, RpcError>;
fn lock<T>(shared: &Mutex<T>) -> Result<MutexGuard<'_, T>> {
    shared
        .lock()
        .map_err(|_| RpcError::internal("Checkpoint storage is unavailable"))
}
fn db(error: vc_store::StoreError) -> RpcError {
    RpcError::io(error.to_string())
}
const HEAD: &str = "refs/viscosity/head";

pub struct Engine {
    data: PathBuf,
    store: Arc<Mutex<Store>>,
    paths: Arc<Mutex<PathPolicy>>,
    serial: Mutex<()>,
    emit: Arc<dyn Fn(&str) + Send + Sync>,
}
pub(crate) struct Limits {
    files: u32,
    bytes: u64,
    exclude: Vec<String>,
    managed: Option<String>,
    keep: usize,
    age: i64,
    auto: bool,
}
impl Limits {
    fn includes(&self, path: &str) -> bool {
        safe_relative(path)
            && self.managed.as_deref().is_none_or(|managed| {
                path != managed
                    && !path
                        .strip_prefix(managed)
                        .is_some_and(|tail| tail.starts_with('/'))
            })
    }
    fn from_store(store: &Store, workspace: &str) -> Result<Self> {
        let settings = store.checkpoint_settings(workspace).map_err(db)?;
        let number = |name: &str, default| {
            settings
                .get(name)
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(default)
        };
        Ok(Self {
            files: number("checkpoints.maxFiles", 50_000).clamp(1, 1_000_000) as u32,
            bytes: number("checkpoints.maxBytes", 1024 * 1024 * 1024).clamp(1, 1024 * 1024 * 1024),
            managed: None,
            exclude: settings
                .get("checkpoints.exclude")
                .and_then(serde_json::Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(serde_json::Value::as_str)
                .filter(|rule| !rule.contains(['\n', '\r', '\0']))
                .map(str::to_owned)
                .collect(),
            keep: number("checkpoints.keepAutomatic", 50).min(10_000) as usize,
            age: number("checkpoints.maxAgeDays", 30).min(3650) as i64,
            auto: settings
                .get("checkpoints.auto")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(true),
        })
    }
}
struct Workspace {
    root: PathBuf,
    policy: PathPolicy,
    shadow: PathBuf,
    limits: Limits,
}

impl Engine {
    pub fn new(
        data: &Path,
        store: Arc<Mutex<Store>>,
        paths: Arc<Mutex<PathPolicy>>,
        emit: impl Fn(&str) + Send + Sync + 'static,
    ) -> Self {
        Self {
            data: data.join("checkpoints"),
            store,
            paths,
            serial: Mutex::new(()),
            emit: Arc::new(emit),
        }
    }
    fn workspace(&self, id: &str) -> Result<Workspace> {
        uuid::Uuid::parse_str(id).map_err(|_| RpcError::not_found("Workspace not found"))?;
        let (root, mut limits) = {
            let store = lock(&self.store)?;
            (
                store
                    .workspace_root(id)
                    .map_err(db)?
                    .ok_or_else(|| RpcError::not_found("Workspace not found"))?,
                Limits::from_store(&store, id)?,
            )
        };
        let root = lock(&self.paths)?.resolve(root)?;
        let profile = self
            .data
            .parent()
            .ok_or_else(|| RpcError::internal("Profile path is unavailable"))?;
        let profile = vc_platform::canonicalize(profile)?;
        if let Some(relative) = profile.ancestors().find_map(|ancestor| {
            vc_platform::paths_equal(ancestor, &root)
                .then(|| profile.strip_prefix(ancestor).ok())
                .flatten()
        }) {
            if relative.as_os_str().is_empty() {
                return Err(RpcError::invalid_params(
                    "The host data directory cannot checkpoint itself",
                ));
            }
            limits.managed = Some(relative.to_string_lossy().replace('\\', "/"));
        }
        let mut policy = PathPolicy::default();
        policy.add_root_with(&root, |_| Ok(()))?;
        Ok(Workspace {
            root,
            policy,
            shadow: self.data.join(format!("{id}.git")),
            limits,
        })
    }
    pub fn list(&self, workspace: &str) -> Result<Vec<Checkpoint>> {
        lock(&self.store)?.checkpoints(workspace).map_err(db)
    }
    pub fn get(&self, id: &str) -> Result<Checkpoint> {
        lock(&self.store)?
            .checkpoint(id)
            .map_err(db)?
            .ok_or_else(|| RpcError::not_found("Checkpoint not found"))
    }
    pub fn turns(&self, session: &str) -> Result<Vec<(u64, String)>> {
        lock(&self.store)?.checkpoint_turns(session).map_err(db)
    }
    pub fn automatic(&self, workspace: &str, session: &str, seq: u64) -> Result<()> {
        let _operation = lock(&self.serial)?;
        if !Limits::from_store(&*lock(&self.store)?, workspace)?.auto {
            return Ok(());
        }
        let checkpoint = self.create_inner(
            CheckpointCreate {
                workspace_id: workspace.into(),
                reason: CheckpointReason::BeforeAgentTurn,
                name: None,
                session_id: Some(session.into()),
                mission_id: None,
                note: None,
            },
            Some(seq),
        )?;
        lock(&self.store)?
            .checkpoint_link_turn(&checkpoint.id, session, seq)
            .map_err(db)?;
        (self.emit)(workspace);
        Ok(())
    }
    pub fn create(&self, req: CheckpointCreate) -> Result<Checkpoint> {
        let _operation = lock(&self.serial)?;
        self.create_inner(req, None)
    }
    fn scan(&self, workspace: &Workspace, git: &Git) -> Result<(tempfile::TempDir, Vec<String>)> {
        let temp = tempfile::tempdir()?;
        let scan = Shadow {
            root: &workspace.root,
            git,
            path: temp.path().to_owned(),
        };
        scan.init()?;
        scan.excludes(&workspace.limits)?;
        let paths = scan.scan(&workspace.limits)?;
        Ok((temp, paths))
    }
    fn create_inner(&self, req: CheckpointCreate, seq: Option<u64>) -> Result<Checkpoint> {
        let workspace = self.workspace(&req.workspace_id)?;
        let git = Git::default();
        let (_scan, paths) = self.scan(&workspace, &git)?;
        let shadow = Shadow {
            root: &workspace.root,
            git: &git,
            path: workspace.shadow.clone(),
        };
        fs::create_dir_all(&self.data)?;
        if !shadow.path.exists() {
            shadow.init()?;
        }
        shadow.excludes(&workspace.limits)?;
        let previous = self.list(&req.workspace_id)?.into_iter().next();
        let tree = shadow.tree(&paths)?;
        if req.reason != CheckpointReason::Manual
            && let Some(last) = previous.as_ref()
            && last.tree_sha == tree
        {
            return Ok(last.clone());
        }
        let id = uuid::Uuid::new_v4().to_string();
        let name = clean(req.name);
        let message = name.as_deref().unwrap_or("Viscosity checkpoint");
        let mut args = vec!["commit-tree", &tree, "-m", message];
        if let Some(previous) = &previous {
            args.extend(["-p", &previous.commit_sha]);
        }
        let commit = shadow.hash(&args)?;
        let reference = format!("refs/viscosity/checkpoints/{id}");
        shadow.run(&["update-ref", &reference, &commit], 1024)?;
        let snapshot = (|| {
            let repo = git
                .discover(&workspace.root, &workspace.policy)
                .ok()
                .flatten()?;
            let status = repo.status().ok()?;
            let info = repo.info(String::new()).ok()?;
            Some((
                repo.resolve_ref("HEAD").ok(),
                info.branch,
                Some(!status.files.is_empty()),
            ))
        })()
        .unwrap_or_default();
        let checkpoint = Checkpoint {
            id,
            workspace_id: req.workspace_id,
            commit_sha: commit,
            tree_sha: tree,
            name,
            reason: req.reason,
            session_id: req.session_id,
            mission_id: req.mission_id,
            note: req.note,
            files: paths.len() as u32,
            created_at: chrono::Utc::now().to_rfc3339(),
            pinned: false,
            git_head: snapshot.0,
            git_branch: snapshot.1,
            git_dirty: snapshot.2,
            turn_seq: seq,
        };
        if let Err(error) = lock(&self.store)?
            .checkpoint_insert(&checkpoint)
            .map_err(db)
        {
            let _ = shadow.run(&["update-ref", "-d", &reference], 1024);
            return Err(error);
        }
        shadow.run(&["update-ref", HEAD, &checkpoint.commit_sha], 1024)?;
        if let Err(error) = self.prune(
            &shadow,
            &checkpoint.workspace_id,
            &workspace.limits,
            Some(&checkpoint.id),
        ) {
            tracing::warn!(%error,"Checkpoint cleanup failed");
        }
        (self.emit)(&checkpoint.workspace_id);
        Ok(checkpoint)
    }
    pub fn rename(&self, req: CheckpointRename) -> Result<Checkpoint> {
        let _operation = lock(&self.serial)?;
        let checkpoint = self.get(&req.id)?;
        lock(&self.store)?
            .checkpoint_rename(&req.id, clean(req.name))
            .map_err(db)?;
        (self.emit)(&checkpoint.workspace_id);
        self.get(&req.id)
    }
    pub fn pin(&self, req: CheckpointPin) -> Result<Checkpoint> {
        let _operation = lock(&self.serial)?;
        let checkpoint = self.get(&req.id)?;
        lock(&self.store)?
            .checkpoint_pin(&req.id, req.pinned)
            .map_err(db)?;
        (self.emit)(&checkpoint.workspace_id);
        self.get(&req.id)
    }
    pub fn delete(&self, req: CheckpointDelete) -> Result<()> {
        let _operation = lock(&self.serial)?;
        let checkpoint = self.get(&req.id)?;
        if checkpoint.pinned && !req.force.unwrap_or(false) {
            return Err(RpcError::conflict(
                "Unpin this checkpoint before deleting it",
            ));
        }
        let workspace = self.workspace(&checkpoint.workspace_id)?;
        let git = Git::default();
        let shadow = Shadow {
            root: &workspace.root,
            git: &git,
            path: workspace.shadow,
        };
        self.erase(&shadow, &checkpoint)?;
        self.move_head(&shadow, &checkpoint.workspace_id)?;
        (self.emit)(&checkpoint.workspace_id);
        Ok(())
    }
    fn erase(&self, shadow: &Shadow, checkpoint: &Checkpoint) -> Result<()> {
        shadow.run(
            &[
                "update-ref",
                "-d",
                &format!("refs/viscosity/checkpoints/{}", checkpoint.id),
            ],
            1024,
        )?;
        lock(&self.store)?
            .checkpoint_delete(&checkpoint.id)
            .map_err(db)
    }
    fn move_head(&self, shadow: &Shadow, workspace: &str) -> Result<()> {
        if let Some(first) = self.list(workspace)?.first() {
            shadow.run(&["update-ref", HEAD, &first.commit_sha], 1024)?;
        } else {
            shadow.run(&["update-ref", "-d", HEAD], 1024)?;
        }
        Ok(())
    }
    fn prune(
        &self,
        shadow: &Shadow,
        workspace: &str,
        limits: &Limits,
        exclude: Option<&str>,
    ) -> Result<()> {
        let cutoff = chrono::Utc::now() - chrono::Duration::days(limits.age);
        let mut automatic = 0;
        for checkpoint in self.list(workspace)? {
            if checkpoint.pinned
                || checkpoint.name.is_some()
                || checkpoint.reason == CheckpointReason::Manual
            {
                continue;
            }
            automatic += 1;
            if exclude != Some(checkpoint.id.as_str())
                && (automatic > limits.keep
                    || chrono::DateTime::parse_from_rfc3339(&checkpoint.created_at)
                        .is_ok_and(|date| date < cutoff))
            {
                self.erase(shadow, &checkpoint)?;
            }
        }
        self.move_head(shadow, workspace)?;
        shadow.run(&["gc", "--auto"], 8192)?;
        Ok(())
    }
    pub fn cleanup(&self) -> Result<()> {
        let _operation = lock(&self.serial)?;
        let workspaces = lock(&self.store)?.recent(u32::MAX).map_err(db)?;
        for workspace in workspaces {
            let path = self.data.join(format!("{}.git", workspace.id));
            let root = Path::new(&workspace.root_path);
            if !path.is_dir() || !root.is_dir() {
                continue;
            }
            let limits = Limits::from_store(&*lock(&self.store)?, &workspace.id)?;
            let shadow = Shadow {
                root,
                path,
                git: &Git::default(),
            };
            self.prune(&shadow, &workspace.id, &limits, None)?;
        }
        Ok(())
    }
    fn current(&self, workspace: &Workspace, shadow: &Shadow) -> Result<String> {
        let (_scan, paths) = self.scan(workspace, shadow.git)?;
        shadow.excludes(&workspace.limits)?;
        shadow.tree(&paths)
    }
    pub fn diff(&self, req: CheckpointDiff) -> Result<CheckpointChanges> {
        let _operation = lock(&self.serial)?;
        let checkpoint = self.get(&req.id)?;
        let workspace = self.workspace(&checkpoint.workspace_id)?;
        let git = Git::default();
        let shadow = Shadow {
            root: &workspace.root,
            git: &git,
            path: workspace.shadow.clone(),
        };
        let working = req.against == "working";
        let target = if working {
            self.current(&workspace, &shadow)?
        } else {
            let other = self.get(&req.against)?;
            if other.workspace_id != checkpoint.workspace_id {
                return Err(RpcError::invalid_params(
                    "Checkpoints belong to different workspaces",
                ));
            }
            other.tree_sha
        };
        let mut files = shadow.diff(&checkpoint.tree_sha, &target)?;
        if working {
            let ignored: BTreeSet<_> = shadow.ignored(&files)?.into_iter().collect();
            files.retain(|file| {
                !ignored.contains(&file.path) && workspace.limits.includes(&file.path)
            });
        }
        Ok(CheckpointChanges { files })
    }
    pub fn file(&self, req: CheckpointPath) -> Result<CheckpointFile> {
        let _operation = lock(&self.serial)?;
        if !safe_relative(&req.path) {
            return Err(RpcError::invalid_params(
                "Expected an included workspace-relative path",
            ));
        }
        let checkpoint = self.get(&req.id)?;
        let workspace = self.workspace(&checkpoint.workspace_id)?;
        let shadow = Shadow {
            root: &workspace.root,
            git: &Git::default(),
            path: workspace.shadow,
        };
        let Some((bytes, _)) = shadow.blob(&checkpoint.tree_sha, &req.path)? else {
            return Ok(CheckpointFile {
                content: None,
                binary: false,
            });
        };
        match vc_fs::decode(&bytes, None) {
            Ok((content, _, _)) => Ok(CheckpointFile {
                content: Some(content),
                binary: false,
            }),
            Err(error) if error.code == ErrorCode::BinaryFile => Ok(CheckpointFile {
                content: None,
                binary: true,
            }),
            Err(error) => Err(error),
        }
    }
    pub fn patch(&self, id: &str, limit: usize) -> Result<(String, bool)> {
        let _operation = lock(&self.serial)?;
        let checkpoint = self.get(id)?;
        let workspace = self.workspace(&checkpoint.workspace_id)?;
        let git = Git::default();
        let shadow = Shadow {
            root: &workspace.root,
            git: &git,
            path: workspace.shadow.clone(),
        };
        let current = self.current(&workspace, &shadow)?;
        let (patch, truncated) = git.shadow(
            &workspace.root,
            &shadow.path,
            &[
                "diff",
                "--no-ext-diff",
                "--no-textconv",
                "--no-renames",
                &checkpoint.tree_sha,
                &current,
                "--",
            ],
            limit,
        )?;
        Ok((String::from_utf8_lossy(&patch).into_owned(), truncated))
    }
    pub fn restore(&self, req: CheckpointRestore) -> Result<CheckpointRestored> {
        if !req.confirm {
            return Err(RpcError::invalid_params(
                "Checkpoint restoration requires confirmation",
            ));
        }
        let _operation = lock(&self.serial)?;
        let target = self.get(&req.id)?;
        let workspace = self.workspace(&target.workspace_id)?;
        let git = Git::default();
        let shadow = Shadow {
            root: &workspace.root,
            git: &git,
            path: workspace.shadow.clone(),
        };
        let current = self.current(&workspace, &shadow)?;
        let mut files = shadow.diff(&target.tree_sha, &current)?;
        let ignored: BTreeSet<_> = shadow.ignored(&files)?.into_iter().collect();
        let requested = req
            .paths
            .as_ref()
            .map(|paths| paths.iter().collect::<BTreeSet<_>>());
        if req
            .paths
            .as_ref()
            .is_some_and(|paths| paths.iter().any(|path| !safe_relative(path)))
        {
            return Err(RpcError::invalid_params("Invalid checkpoint restore path"));
        }
        files.retain(|file| {
            workspace.limits.includes(&file.path)
                && !ignored.contains(&file.path)
                && requested
                    .as_ref()
                    .is_none_or(|paths| paths.contains(&file.path))
        });
        let dirty = req
            .dirty_paths
            .as_ref()
            .map(|paths| paths.iter().collect::<BTreeSet<_>>())
            .unwrap_or_default();
        let conflicts: Vec<_> = files
            .iter()
            .filter(|file| {
                dirty.contains(&file.path)
                    || workspace
                        .root
                        .join(&file.path)
                        .to_str()
                        .is_some_and(|absolute| dirty.iter().any(|path| path.as_str() == absolute))
            })
            .map(|file| &file.path)
            .collect();
        if !conflicts.is_empty() && !req.discard_unsaved_buffers.unwrap_or(false) {
            return Err(
                RpcError::conflict("Unsaved editor buffers block checkpoint restoration")
                    .with_details(serde_json::json!({"paths":conflicts})),
            );
        }
        for change in &files {
            let path = workspace.root.join(&change.path);
            let resolved = workspace.policy.resolve(&path)?;
            if resolved != path || fs::symlink_metadata(&path).is_ok_and(|meta| !meta.is_file()) {
                return Err(RpcError::conflict(format!(
                    "Checkpoint target is not a regular path: {}",
                    change.path
                )));
            }
        }
        let safety = self.create_inner(
            CheckpointCreate {
                workspace_id: target.workspace_id.clone(),
                reason: CheckpointReason::BeforeRestore,
                name: None,
                session_id: None,
                mission_id: None,
                note: Some(format!("Before restoring {}", target.id)),
            },
            None,
        )?;
        let mut result = CheckpointRestored {
            restored: 0,
            removed: 0,
            not_removed: vec![],
            safety_checkpoint_id: safety.id,
        };
        for file in files.iter().filter(|file| file.status == "A") {
            match workspace
                .policy
                .delete(&workspace.root.join(&file.path), false)
            {
                Ok(()) => result.removed += 1,
                Err(error) if error.code == ErrorCode::Unavailable => {
                    result.not_removed.push(file.path.clone())
                }
                Err(error) => return Err(error),
            }
        }
        for file in files.iter().filter(|file| file.status != "A") {
            if let Some((bytes, executable)) = shadow.blob(&target.tree_sha, &file.path)? {
                workspace.policy.restore_regular_file(
                    &workspace.root.join(&file.path),
                    &bytes,
                    executable,
                )?;
                result.restored += 1;
            }
        }
        (self.emit)(&target.workspace_id);
        Ok(result)
    }
}
fn clean(value: Option<String>) -> Option<String> {
    value
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
}

#[cfg(test)]
mod tests;
