use super::{Dependencies, Event, Result, db, lock, missing, now};
use std::{
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
};
use vc_git::Repo;
use vc_protocol::*;

pub struct Services {
    pub slots: std::sync::Arc<crate::Slots>,
    pub deps: Dependencies,
    pub live: std::sync::Mutex<bool>,
    pub cancelled_turns: std::sync::Mutex<std::collections::HashSet<String>>,
    pub emit: Box<dyn Fn(Event) + Send + Sync>,
}

impl Services {
    pub fn details(&self, id: &str) -> Result<MissionDetails> {
        lock(&self.deps.store)?
            .mission_get(id)
            .map_err(db)?
            .ok_or_else(missing)
    }

    pub fn workspace(&self, id: &str) -> Result<String> {
        lock(&self.deps.store)?
            .workspace_root(id)
            .map_err(db)?
            .ok_or_else(|| RpcError::invalid_params("Workspace was not found"))
    }

    pub fn save(
        &self,
        snapshot: &mut MissionDetails,
        key: Option<&str>,
        kind: &str,
        message: &str,
        passport: Option<&MissionPassport>,
    ) -> Result<()> {
        // Shutdown and persisting a snapshot must be ordered. A blocking worker may
        // outlive the receiver and must never overwrite the next host's recovery.
        let live = lock(&self.live)?;
        if !*live {
            return Err(RpcError::cancelled("Mission host has shut down"));
        }
        let ts = now();
        snapshot.mission.updated_at = ts.clone();
        snapshot.mission.total = snapshot.tasks.len() as u32;
        snapshot.mission.merged = snapshot
            .tasks
            .iter()
            .filter(|task| task.status == MissionTaskStatus::Merged)
            .count() as u32;
        let mut entry = MissionEntry {
            seq: 0,
            ts,
            task_key: key.map(str::to_owned),
            kind: kind.into(),
            message: message.into(),
        };
        lock(&self.deps.store)?
            .mission_save(&snapshot.mission, &snapshot.tasks, &mut entry, passport)
            .map_err(db)?;
        let id = snapshot.mission.id.clone();
        (self.emit)(Event::Mission(Box::new(MissionChanged {
            mission: snapshot.mission.clone(),
        })));
        if let Some(key) = key
            && let Some(task) = snapshot.tasks.iter().find(|task| task.key == key)
        {
            (self.emit)(Event::Task(Box::new(MissionTaskChanged {
                mission_id: id.clone(),
                task: task.clone(),
            })));
        }
        (self.emit)(Event::Log(MissionLogChanged {
            mission_id: id,
            entry,
        }));
        Ok(())
    }

    pub fn repo<T>(&self, root: &str, operation: impl FnOnce(&Repo<'_>) -> Result<T>) -> Result<T> {
        let git = lock(&self.deps.git)?;
        let paths = lock(&self.deps.paths)?.clone();
        let repo = git
            .discover(Path::new(root), &paths)?
            .ok_or_else(|| RpcError::not_found("This folder is not a Git repository"))?;
        if !vc_platform::paths_equal(repo.root(), Path::new(root)) {
            return Err(RpcError::invalid_params(
                "Open the repository root as the mission workspace",
            ));
        }
        operation(&repo)
    }

    fn managed(&self, id: &str, create: bool) -> Result<PathBuf> {
        uuid::Uuid::parse_str(id).map_err(|_| RpcError::invalid_params("Invalid workspace ID"))?;
        let mut directory = vc_platform::canonicalize(&self.deps.data_dir)?;
        for part in ["worktrees", id] {
            directory.push(part);
            match directory.symlink_metadata() {
                Ok(metadata) if metadata.is_dir() && !metadata.is_symlink() => {}
                Err(error) if error.kind() == ErrorKind::NotFound && create => {
                    fs::create_dir(&directory)?
                }
                Err(error) => return Err(error.into()),
                _ => {
                    return Err(RpcError::permission_denied(
                        "Invalid managed worktree directory",
                    ));
                }
            }
        }
        Ok(directory)
    }

    pub fn add(&self, id: &str, root: &str, name: &str, base: &str) -> Result<GitWorktreeAdded> {
        let parent = self.managed(id, true)?;
        let tree = self.repo(root, |repo| {
            repo.validate_worktree_name(name)?;
            repo.worktree_add(&parent.join(name), name, Some(base))
        })?;
        lock(&self.deps.paths)?.add_root(&tree.path)?;
        Ok(tree)
    }

    pub fn remove(
        &self,
        mission: &Mission,
        path: &str,
        branch: &str,
        delete: bool,
        force: bool,
    ) -> Result<()> {
        let root = self.workspace(&mission.workspace_id)?;
        let parent = self.managed(&mission.workspace_id, false)?;
        let path = Path::new(path);
        if !path
            .parent()
            .is_some_and(|actual| vc_platform::paths_equal(actual, &parent))
            || path
                .file_name()
                .and_then(|name| name.to_str())
                .map(|name| format!("viscosity/{name}"))
                .as_deref()
                != Some(branch)
        {
            return Err(RpcError::permission_denied(
                "Only the mission's managed worktrees may be removed",
            ));
        }
        self.repo(&root, |repo| {
            if let Some(tree) = repo
                .worktrees()?
                .worktrees
                .into_iter()
                .find(|t| vc_platform::paths_equal(Path::new(&t.path), path) && !t.is_main)
            {
                if path.symlink_metadata().is_ok_and(|meta| meta.is_symlink()) {
                    return Err(RpcError::permission_denied("Invalid managed worktree path"));
                }
                repo.worktree_remove(&tree, false, force)?;
                lock(&self.deps.paths)?.remove_root(Path::new(&tree.path));
            }
            if delete {
                repo.delete_branch(branch)?;
            }
            Ok(())
        })
    }

    pub fn send_turn(&self, req: AgentSendParams) -> Result<()> {
        let cancelled = lock(&self.cancelled_turns)?;
        if cancelled.contains(&req.session_id) {
            return Err(RpcError::cancelled("The mission turn was cancelled"));
        }
        self.deps.agents.send(req)
    }

    pub fn republish_session(&self, id: &str) -> Result<()> {
        self.deps.agents.republish(id)
    }

    pub fn cancel_turn(&self, id: &str) -> Result<()> {
        let mut cancelled = lock(&self.cancelled_turns)?;
        cancelled.insert(id.into());
        self.deps.agents.cancel(id)
    }

    pub fn session(
        &self,
        mission: &Mission,
        role: &Role,
        cwd: &str,
        title: String,
    ) -> Result<AgentSession> {
        lock(&self.deps.paths)?.resolve(cwd)?;
        self.deps.agents.create_with_mission(
            AgentCreateParams {
                workspace_id: mission.workspace_id.clone(),
                adapter_id: role.adapter_id.clone(),
                title: Some(title),
                model: role.model.clone(),
                permission_mode: Some(role.permission_mode.clone()),
                persona_id: None,
                confirm_metered: None,
                task_kind: None,
                instructions: role.instructions.clone(),
            },
            cwd.to_owned(),
            Some(mission.id.clone()),
        )
    }
}
