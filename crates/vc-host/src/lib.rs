#![forbid(unsafe_code)]

mod accounts;
mod agents;
mod arena;
mod audit;
mod backgrounds;
mod checkpoints;
mod devin;
mod extension_format;
mod extensions;
mod git;
mod github;
mod guest_policy;
mod health;
mod index;
mod lsp;
mod lsp_results;
mod memory;
mod missions;
mod ordering;
mod overview;
mod processes;
pub use ordering::{ConnectionOrder, MAX_IN_FLIGHT};
mod remote;
mod retention;
pub use vc_ssh::Configuration as RemoteConfiguration;
mod review;
mod routing;
pub mod share;
pub use share::Principal;
mod tasks;
mod timeline;
mod usage;

use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value;
use std::{
    collections::BTreeSet,
    future::Future,
    path::{Path, PathBuf},
    pin::Pin,
    sync::{Arc, Mutex, MutexGuard, Once, Weak},
};
use tokio::sync::{broadcast, mpsc};
use vc_fs::{PathPolicy, Watcher, canonical_directory};
use vc_protocol::*;
use vc_pty::{PtyEvent, PtyManager, SpawnOptions, detect_shells};
use vc_store::Store;

pub struct HostConfig {
    pub data_dir: PathBuf,
    pub launch_path: Option<PathBuf>,
    pub allowed_roots: Option<Vec<PathBuf>>,
    pub host_version: String,
    pub remote: RemoteConfiguration,
}

#[derive(Clone)]
pub struct Host {
    weak: Weak<Self>,
    health_listener: Arc<Once>,
    store: Arc<Mutex<Store>>,
    checkpoints: Arc<vc_checkpoints::Engine>,
    arena_changes: Arc<Mutex<()>>,
    /// Serialises reading a server's projects, writing its daemon.roots and saving the profile.
    project_changes: Arc<Mutex<()>>,
    data_dir: PathBuf,
    git: Arc<Mutex<vc_git::Git>>,
    paths: Arc<Mutex<PathPolicy>>,
    watcher: Arc<Mutex<Watcher>>,
    pty: Arc<PtyManager>,
    remote: Arc<vc_ssh::Manager>,
    search: Arc<vc_search::SearchService>,
    search_events: Arc<Mutex<Vec<mpsc::Sender<EventEnvelope>>>>,
    lsp: Arc<vc_lsp::Manager>,
    index: Arc<vc_index::Service>,
    extensions_gate: Arc<Mutex<()>>,
    index_watcher: Arc<Mutex<Watcher>>,
    index_events: Arc<Mutex<Option<index::Changes>>>,
    index_watches: Arc<Mutex<std::collections::BTreeMap<String, u64>>>,
    tasks: Arc<tasks::Tasks>,
    agents: Arc<vc_agents::sessions::SessionManager>,
    accounts: Arc<vc_providers::Accounts>,
    missions: Arc<vc_orchestrator::Orchestrator>,
    events: broadcast::Sender<EventEnvelope>,
    allowed_roots: Option<Arc<Vec<PathBuf>>>,
    /// A file listing further allowed roots, read on every `workspace.open` (remote daemon).
    roots_file: Arc<std::sync::OnceLock<PathBuf>>,
    host_version: String,
    instance_id: String,
    /// Milliseconds between polls of tracked Devin sessions.
    devin_interval: Arc<std::sync::atomic::AtomicU64>,
    launch_path: Option<String>,
    share: Arc<share::Shares>,
    origins: Arc<Vec<String>>,
}

type Result<T> = std::result::Result<T, RpcError>;
type DispatchFuture<'a> = Pin<Box<dyn Future<Output = Result<Value>> + Send + 'a>>;
type Handler = for<'a> fn(&'a Host, Value) -> DispatchFuture<'a>;

macro_rules! handlers {
    ($($name:literal => $handler:ident),+ $(,)?) => {
        static METHODS: &[(&str, Handler)] = &[
            $(($name, |host, params| Box::pin(host.typed(params, Host::$handler)))),+
        ];
        const METHOD_NAMES: &[&str] = &[$($name),+];
    };
}
handlers! {
    "host.hello" => hello,
    "workspace.open" => open,
    "workspace.recent" => recent,
    "workspace.saveState" => save_state,
    "workspace.forget" => forget,
    "workspace.forgetAll" => forget_all,
    "settings.getAll" => get_all,
    "settings.set" => set,
    "settings.remove" => remove,
    "fs.readDir" => read_dir,
    "fs.stat" => stat,
    "fs.readFile" => read_file,
    "fs.readBinary" => read_binary,
    "fs.writeFile" => write_file,
    "fs.writeBinary" => write_binary,
    "fs.createFile" => create_file,
    "fs.createDir" => create_dir,
    "fs.rename" => rename,
    "fs.copy" => copy,
    "fs.delete" => delete,
    "fs.watch" => watch,
    "fs.unwatch" => unwatch,
    "recovery.put" => recovery_put,
    "recovery.get" => recovery_get,
    "recovery.list" => recovery_list,
    "recovery.delete" => recovery_delete,
    "pty.shells" => pty_shells,
    "pty.spawn" => pty_spawn,
    "pty.write" => pty_write,
    "pty.resize" => pty_resize,
    "pty.kill" => pty_kill,
    "pty.signal" => pty_signal,
    "pty.close" => pty_close,
    "pty.list" => pty_list,
    "pty.attach" => pty_attach,
    "search.listFiles" => search_list,
    "search.start" => search_start,
    "search.cancel" => search_cancel,
    "search.replace" => search_replace,
    "backgrounds.list" => backgrounds_list,
    "backgrounds.add" => backgrounds_add,
    "backgrounds.get" => backgrounds_get,
    "backgrounds.remove" => backgrounds_remove,
    "agents.adapters" => agents_adapters,
    "agents.createSession" => agents_create,
    "agents.listSessions" => agents_list,
    "agents.getSession" => agents_get,
    "agents.send" => agents_send,
    "agents.cancel" => agents_cancel,
    "agents.respondPermission" => agents_permission,
    "agents.updateSession" => agents_update,
    "agents.deleteSession" => agents_delete,
    "agents.deleteAllSessions" => agents_delete_all,
    "agents.exportSession" => agents_export,
    "agents.searchSessions" => agents_search,
    "git.info" => git_info,
    "git.status" => git_status,
    "git.diffFile" => git_diff_file,
    "git.stage" => git_stage,
    "git.unstage" => git_unstage,
    "git.discard" => git_discard,
    "git.commit" => git_commit,
    "git.branches" => git_branches,
    "git.checkout" => git_checkout,
    "git.log" => git_log,
    "git.diffRefs" => git_diff_refs,
    "git.fileAtRef" => git_file_at_ref,
    "git.worktrees" => git_worktrees,
    "git.worktreeAdd" => git_worktree_add,
    "git.worktreeRemove" => git_worktree_remove,
    "git.mergeCheck" => git_merge_check,
    "git.merge" => git_merge,
    "git.commitAll" => git_commit_all,
    "git.remotes" => git_remotes,
    "git.fetch" => git_fetch,
    "git.push" => git_push,
    "github.status" => github_status,
    "github.prCreate" => github_pr_create,
    "github.prList" => github_pr_list,
    "github.prView" => github_pr_view,
    "github.prChecks" => github_pr_checks,
    "github.issue" => github_issue,
    "crews.list" => crews_list,
    "crews.save" => crews_save,
    "crews.delete" => crews_delete,
    "missions.create" => mission_create,
    "missions.list" => mission_list,
    "missions.get" => mission_get,
    "missions.updatePlan" => mission_update_plan,
    "missions.approvePlan" => mission_approve_plan,
    "missions.pause" => mission_pause,
    "missions.resume" => mission_resume,
    "missions.cancel" => mission_cancel,
    "missions.approveMerge" => mission_approve_merge,
    "missions.rejectTask" => mission_reject_task,
    "missions.retryTask" => mission_retry_task,
    "missions.rebuildTask" => mission_rebuild_task,
    "missions.reassignTask" => mission_reassign_task,
    "missions.acceptScope" => mission_accept_scope,
    "missions.replan" => mission_replan,
    "missions.queue" => mission_queue,
    "missions.passport" => mission_passport,
    "missions.finish" => mission_finish,
    "missions.delete" => mission_delete,
    "accounts.providers" => account_providers,
    "accounts.secretStore" => account_secret_store,
    "accounts.list" => account_list,
    "accounts.create" => account_create,
    "accounts.update" => account_update,
    "accounts.delete" => account_delete,
    "accounts.check" => account_check,
    "accounts.models" => account_models,
    "accounts.envVarPresent" => account_env,
    "usage.summary" => usage_summary,
    "usage.daily" => usage_daily,
    "usage.activeSessions" => usage_active,
    "usage.limits" => usage_limits,
    "usage.clear" => usage_clear,
    "usage.codexAccount" => usage_codex,
    "usage.availability" => usage_availability,
    "routing.getPolicy" => routing_policy,
    "routing.setPolicy" => routing_set,
    "routing.recommend" => routing_recommend,
    "agents.handoff" => agents_handoff,
    "agents.handoffPreview" => agents_handoff_preview,
    "agents.handoffs" => agents_handoffs,
    "agents.overview" => agents_overview,
    "agents.archive" => agents_archive,
    "servers.list" => servers_list,
    "servers.create" => servers_create,
    "servers.update" => servers_update,
    "servers.delete" => servers_delete,
    "servers.connect" => servers_connect,
    "servers.disconnect" => servers_disconnect,
    "servers.connections" => servers_connections,
    "servers.probe" => servers_probe,
    "servers.forgetHostKey" => servers_forget_host_key,
    "servers.log" => servers_log,
    "servers.terminal.spawn" => servers_terminal_spawn,
    "servers.terminal.write" => servers_terminal_write,
    "servers.terminal.resize" => servers_terminal_resize,
    "servers.terminal.close" => servers_terminal_close,
    "servers.terminal.attach" => servers_terminal_attach,
    "tunnels.add" => tunnels_add,
    "tunnels.list" => tunnels_list,
    "tunnels.check" => tunnels_check,
    "tunnels.remove" => tunnels_remove,
    "servers.helperStatus" => servers_helper_status,
    "servers.helperInstall" => servers_helper_install,
    "servers.helperUninstall" => servers_helper_uninstall,
    "servers.daemonStatus" => servers_daemon_status,
    "servers.daemonStop" => servers_daemon_stop,
    "servers.attach" => servers_attach,
    "servers.detach" => servers_detach,
    "servers.latency" => servers_latency,
    "servers.tools" => servers_tools,
    "servers.processes" => servers_processes,
    "servers.processStop" => servers_process_stop,
    "servers.processRestart" => servers_process_restart,
    "servers.daemonLog" => servers_daemon_log,
    "servers.projects" => servers_projects,
    "servers.projectAdd" => servers_project_add,
    "servers.projectRemove" => servers_project_remove,
    "servers.terminal.list" => servers_terminal_list,
    "host.processes" => host_processes,
    "host.processStop" => host_process_stop,
    "host.processRestart" => host_process_restart,
    "checkpoints.create" => checkpoint_create,
    "checkpoints.list" => checkpoint_list,
    "checkpoints.rename" => checkpoint_rename,
    "checkpoints.pin" => checkpoint_pin,
    "checkpoints.delete" => checkpoint_delete,
    "checkpoints.diff" => checkpoint_diff,
    "checkpoints.fileContent" => checkpoint_file_content,
    "checkpoints.restore" => checkpoint_restore,
    "checkpoints.turns" => checkpoint_turns,
    "health.run" => health_run,
    "health.history" => health_history,
    "health.latest" => health_latest,
    "tasks.run" => tasks_run,
    "tasks.cancel" => tasks_cancel,
    "memory.list" => memory_list,
    "memory.save" => memory_save,
    "memory.delete" => memory_delete,
    "memory.clear" => memory_clear,
    "memory.import" => memory_import,
    "extensions.list" => extensions_list,
    "extensions.inspect" => extensions_inspect,
    "extensions.install" => extensions_install,
    "extensions.setEnabled" => extensions_enable,
    "extensions.uninstall" => extensions_uninstall,
    "extensions.contributions" => extensions_contributions,
    "index.status" => index_status,
    "index.rebuild" => index_rebuild,
    "index.symbols" => index_symbols,
    "index.fileSymbols" => index_file_symbols,
    "index.dependencies" => index_dependencies,
    "index.graph" => index_graph,
    "index.context" => index_context,
    "lsp.status" => lsp_status,
    "lsp.open" => lsp_open,
    "lsp.change" => lsp_change,
    "lsp.save" => lsp_save,
    "lsp.close" => lsp_close,
    "lsp.stop" => lsp_stop,
    "lsp.completion" => lsp_completion,
    "lsp.resolveCompletion" => lsp_resolve_completion,
    "lsp.hover" => lsp_hover,
    "lsp.signatureHelp" => lsp_signature,
    "lsp.definition" => lsp_definition,
    "lsp.references" => lsp_references,
    "lsp.documentSymbols" => lsp_symbols,
    "lsp.prepareRename" => lsp_prepare_rename,
    "lsp.rename" => lsp_rename,
    "lsp.format" => lsp_format,
    "lsp.restart" => lsp_restart,
    "timeline.query" => timeline_query,
    "review.start" => review_start,
    "arena.create" => arena_create,
    "arena.list" => arena_list,
    "arena.get" => arena_get,
    "arena.cancel" => arena_cancel,
    "arena.pick" => arena_pick,
    "arena.merge" => arena_merge,
    "arena.cleanup" => arena_cleanup,
    "arena.scoreboard" => arena_scoreboard,
    "share.start" => share_start,
    "share.stop" => share_stop,
    "share.status" => share_status,
    "share.update" => share_update,
    "share.createInvite" => share_create_invite,
    "share.revokeInvite" => share_revoke_invite,
    "share.participants" => share_participants,
    "share.acceptJoin" => share_accept_join,
    "share.rejectJoin" => share_reject_join,
    "share.setPermissions" => share_set_permissions,
    "share.kick" => share_kick,
    "share.audit" => share_audit,
    "share.markSessionShared" => share_mark_session,
    "share.markTerminalShared" => share_mark_terminal,
    "share.chatSend" => share_chat_send,
    "share.openFile" => share_open_file,
    "share.join" => share_join,
    "share.leave" => share_leave,
    "share.reconnect" => share_reconnect,
    "collab.open" => owner_collab_open,
    "collab.update" => owner_collab_update,
    "collab.awareness" => owner_collab_awareness,
    "collab.save" => owner_collab_save,
    "collab.close" => owner_collab_close,
    "agents.proposePrompt" => owner_propose,
    "agents.resolveProposal" => owner_resolve,
    "agents.listProposals" => owner_proposals,
    "devin.info" => devin_info,
    "devin.createSession" => devin_create,
    "devin.listSessions" => devin_list,
    "devin.getSession" => devin_get,
    "devin.messages" => devin_messages,
    "devin.sendMessage" => devin_send,
    "devin.terminate" => devin_terminate,
    "devin.track" => devin_track,
    "devin.untrack" => devin_untrack,
    "devin.tracked" => devin_tracked,
    "audit.query" => audit_query,
    "audit.export" => audit_export,
    "audit.retention" => audit_retention,
}

const ACCOUNTS_CHANGED: &str = "accounts.changed";
const DEVIN_CHANGED: &str = "devin.sessionChanged";
const MISSION_CHANGED: &str = "missions.changed";
const MISSION_TASK: &str = "missions.taskChanged";
const MISSION_LOG: &str = "missions.log";
const SEARCH_MATCHES: &str = "search.matches";
const SEARCH_DONE: &str = "search.done";
const AGENT_EVENT: &str = "agents.event";
const AGENT_CHANGED: &str = "agents.sessionChanged";
const SETTINGS_CHANGED: &str = "settings.changed";
const PTY_DATA: &str = "pty.data";
const PTY_EXIT: &str = "pty.exit";
pub(crate) const FS_CHANGED: &str = "fs.changed";

impl Host {
    pub fn new(config: HostConfig) -> anyhow::Result<Arc<Self>> {
        Self::new_with_secrets(config, Arc::new(vc_secrets::KeyringStore))
    }

    pub fn new_with_memory_secrets(config: HostConfig) -> anyhow::Result<Arc<Self>> {
        Self::new_with_secrets(config, Arc::new(vc_secrets::MemoryStore::default()))
    }

    fn new_with_secrets(
        config: HostConfig,
        secrets: Arc<dyn vc_secrets::SecretStore>,
    ) -> anyhow::Result<Arc<Self>> {
        let allowed_roots = config
            .allowed_roots
            .map(|roots| {
                roots
                    .iter()
                    .map(|root| {
                        canonical_directory(root).map_err(|error| {
                            anyhow::anyhow!("Allowed root {}: {error}", root.display())
                        })
                    })
                    .collect::<anyhow::Result<Vec<_>>>()
            })
            .transpose()?
            .map(Arc::new);
        std::fs::create_dir_all(&config.data_dir)?;
        let store = Arc::new(Mutex::new(Store::open(config.data_dir.join("state.db"))?));
        lock(&store)?.prune_usage()?;
        lock(&store)?.arena_interrupt()?;
        let (events, _) = broadcast::channel(256);
        let accounts = Arc::new(vc_providers::Accounts::new(store.clone(), secrets)?);
        let agent_events = events.clone();
        let agents = vc_agents::sessions::SessionManager::new(
            store.clone(),
            accounts.clone(),
            move |event| match event {
                vc_agents::sessions::Event::Entry(entry) => emit(&agent_events, AGENT_EVENT, entry),
                // The checkout is observed when a session is read, not on every change: a
                // client keeps the branch it has until it reads the session again.
                vc_agents::sessions::Event::Session(mut session) => {
                    session.environment = agents::environment();
                    emit(
                        &agent_events,
                        AGENT_CHANGED,
                        AgentSessionChanged { session: *session },
                    );
                }
            },
        )?;
        let watch_events = events.clone();
        let pty_events = events.clone();
        let pty = PtyManager::new(move |event| match event {
            PtyEvent::Data {
                pty_id,
                offset,
                bytes,
            } => emit(
                &pty_events,
                PTY_DATA,
                PtyData {
                    pty_id,
                    offset,
                    data_base64: STANDARD.encode(bytes),
                },
            ),
            PtyEvent::Exit {
                pty_id,
                exit_code,
                signal,
            } => emit(
                &pty_events,
                PTY_EXIT,
                PtyExit {
                    pty_id,
                    exit_code,
                    signal,
                },
            ),
        });
        let git = Arc::new(Mutex::new(vc_git::Git::default()));
        let paths = Arc::new(Mutex::new(PathPolicy::default()));
        let checkpoint_events = events.clone();
        let checkpoints = Arc::new(vc_checkpoints::Engine::new(
            &config.data_dir,
            store.clone(),
            paths.clone(),
            move |workspace| {
                emit(
                    &checkpoint_events,
                    "checkpoints.changed",
                    CheckpointsChanged {
                        workspace_id: workspace.into(),
                    },
                );
            },
        ));
        let before = checkpoints.clone();
        agents.set_before_turn(move |session| {
            before.automatic(&session.workspace_id, &session.id, session.last_seq + 1)
        })?;
        if config.data_dir.join("checkpoints").is_dir() {
            let maintenance = checkpoints.clone();
            std::thread::Builder::new()
                .name("checkpoint-maintenance".into())
                .spawn(move || {
                    let result = (|| -> anyhow::Result<()> {
                        // Git runs through `Handle::block_on`, which does not drive a
                        // current-thread runtime: its child would never be seen to exit
                        // and the cleanup would hold the engine's lock for good.
                        let runtime = tokio::runtime::Builder::new_multi_thread()
                            .worker_threads(1)
                            .enable_all()
                            .build()?;
                        let _runtime = runtime.enter();
                        maintenance.cleanup()?;
                        Ok(())
                    })();
                    if let Err(error) = result {
                        tracing::warn!(%error,"Checkpoint startup cleanup failed");
                    }
                })?;
        }
        let mission_events = events.clone();
        let missions = Arc::new(vc_orchestrator::Orchestrator::new(
            vc_orchestrator::Dependencies {
                data_dir: config.data_dir.clone(),
                store: store.clone(),
                git: git.clone(),
                paths: paths.clone(),
                agents: agents.clone(),
                events: events.clone(),
            },
            move |event| match event {
                vc_orchestrator::Event::Mission(payload) => {
                    emit(&mission_events, MISSION_CHANGED, payload)
                }
                vc_orchestrator::Event::Task(payload) => {
                    emit(&mission_events, MISSION_TASK, payload)
                }
                vc_orchestrator::Event::Log(payload) => emit(&mission_events, MISSION_LOG, payload),
            },
        )?);
        let origins = Arc::new(config.remote.origins.clone());
        let remote_events = events.clone();
        let remote_store = store.clone();
        let known = vc_ssh::KnownKeys::new(&config.data_dir, dirs::home_dir().as_deref());
        let remote = vc_ssh::Manager::new(
            known,
            config.remote,
            config.host_version.clone(),
            move |event| match event {
                vc_ssh::Event::State(state) => {
                    let db = remote_store.clone();
                    let id = state.server_id.clone();
                    let message = state.reason.clone().unwrap_or_else(|| state.state.clone());
                    let level = if state.diagnostic.is_some() {
                        "warn"
                    } else {
                        "info"
                    };
                    tokio::task::spawn_blocking(move || {
                        if let Err(error) = lock(&db).and_then(|store| {
                            store
                                .server_record(&id, level, &message)
                                .map_err(store_error)
                        }) {
                            tracing::warn!(%error,"Could not write SSH connection log");
                        }
                    });
                    emit(&remote_events, "servers.state", state);
                }
                vc_ssh::Event::TerminalData(data) => {
                    emit(&remote_events, "servers.terminal.data", data)
                }
                vc_ssh::Event::TerminalExit(exit) => {
                    emit(&remote_events, "servers.terminal.exit", exit)
                }
                vc_ssh::Event::Tunnel(status) => emit(&remote_events, "tunnels.changed", status),
                vc_ssh::Event::Latency(latency) => emit(&remote_events, "servers.latency", latency),
            },
        );
        let index = index::manager(config.data_dir.join("index"), events.clone())?;
        let (index_sender, index_events) = tokio::sync::mpsc::unbounded_channel();
        Ok(Arc::new_cyclic(|weak| Self {
            weak: weak.clone(),
            health_listener: Arc::new(Once::new()),
            store,
            checkpoints,
            arena_changes: Arc::new(Mutex::new(())),
            project_changes: Arc::new(Mutex::new(())),
            agents,
            accounts,
            data_dir: config.data_dir,
            git,
            missions,
            paths,
            watcher: Arc::new(Mutex::new(Watcher::new(move |event| {
                emit(&watch_events, FS_CHANGED, event)
            }))),
            pty: Arc::new(pty),
            remote,
            search: Arc::new(vc_search::SearchService::default()),
            search_events: Arc::default(),
            lsp: lsp::manager(events.clone()),
            index,
            extensions_gate: Default::default(),
            index_watcher: Arc::new(Mutex::new(Watcher::new(move |event| {
                let _ = index_sender.send(
                    event
                        .changes
                        .into_iter()
                        .map(|change| change.path)
                        .collect(),
                );
            }))),
            index_events: Arc::new(Mutex::new(Some(index_events))),
            index_watches: Default::default(),
            tasks: Arc::new(tasks::Tasks::new(events.clone())),
            share: Arc::default(),
            origins,
            events,
            allowed_roots,
            roots_file: Arc::default(),
            host_version: config.host_version,
            instance_id: uuid::Uuid::new_v4().to_string(),
            devin_interval: Arc::new(devin::INTERVAL_MS.into()),
            launch_path: config
                .launch_path
                .and_then(|path| path.into_os_string().into_string().ok()),
        }))
    }

    pub const fn method_names() -> &'static [&'static str] {
        METHOD_NAMES
    }
    pub const fn event_names() -> &'static [&'static str] {
        &[
            SETTINGS_CHANGED,
            FS_CHANGED,
            PTY_DATA,
            PTY_EXIT,
            SEARCH_MATCHES,
            SEARCH_DONE,
            AGENT_EVENT,
            AGENT_CHANGED,
            "agents.sessionsCleared",
            MISSION_CHANGED,
            MISSION_TASK,
            MISSION_LOG,
            ACCOUNTS_CHANGED,
            "servers.state",
            "servers.terminal.data",
            "servers.terminal.exit",
            "tunnels.changed",
            "servers.latency",
            "checkpoints.changed",
            "health.changed",
            "tasks.output",
            "tasks.exit",
            "lsp.diagnostics",
            "lsp.statusChanged",
            "lsp.log",
            "index.progress",
            "memory.changed",
            "extensions.changed",
            "arena.changed",
            "share.state",
            "share.participantsChanged",
            "share.joinRequested",
            "share.audit",
            "share.chat",
            "share.guestState",
            "share.guestScope",
            "share.ended",
            "collab.updated",
            "collab.awareness",
            "collab.saved",
            "collab.externalChange",
            "share.proposal",
            DEVIN_CHANGED,
            overview::OVERVIEW_CHANGED,
            // Delivered by a transport, never sent on the bus.
            EVENTS_LOST,
        ]
    }

    pub fn subscribe(&self) -> broadcast::Receiver<EventEnvelope> {
        self.events.subscribe()
    }

    /// Search results cannot be reconstructed after a broadcast receiver lags.
    /// Their bounded queue applies backpressure to the search worker instead.
    pub fn subscribe_search(&self) -> mpsc::Receiver<EventEnvelope> {
        let (send, receive) = mpsc::channel(128);
        let mut subscribers = self
            .search_events
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        subscribers.retain(|sink| !sink.is_closed());
        subscribers.push(send);
        receive
    }

    pub async fn dispatch(&self, method: &str, params: Value) -> Result<Value> {
        self.dispatch_as(&Principal::Owner, method, params).await
    }

    /// Dispatches for a principal. Guest requests pass the guest policy before any handler.
    pub async fn dispatch_as(
        &self,
        principal: &Principal,
        method: &str,
        params: Value,
    ) -> Result<Value> {
        // Tauri creates the host on its main thread, before entering Tokio.
        self.health_listener.call_once(|| {
            if let Some(host) = self.weak.upgrade() {
                Self::watch_health(&host);
                Self::watch_index(&host);
                Self::watch_devin(&host);
                Self::watch_overview(&host);
                Self::watch_audit(&host);
                Self::watch_event_retention(&host);
            }
        });
        let (_, handler) = METHODS
            .iter()
            .find(|(name, _)| *name == method)
            .ok_or_else(|| RpcError::method_not_found(format!("Unknown method: {method}")))?;
        match principal {
            Principal::Owner => handler(self, params).await,
            Principal::Guest(guest) => self.dispatch_guest(guest, method, params, *handler).await,
        }
    }

    async fn typed<P, R>(&self, params: Value, handler: fn(&Self, P) -> Result<R>) -> Result<Value>
    where
        P: DeserializeOwned + Send + 'static,
        R: Serialize + 'static,
    {
        if !params.is_object() {
            return Err(RpcError::invalid_params("Params must be an object"));
        }
        let params = serde_json::from_value(params)
            .map_err(|error| RpcError::invalid_params(error.to_string()))?;
        let host = self.clone();
        tokio::task::spawn_blocking(move || encode(handler(&host, params)?))
            .await
            .map_err(|error| RpcError::internal(error.to_string()))?
    }

    /// Ends every child process this host owns: each agent, task, validation and language
    /// server tree (its whole process group on Unix) and every terminal. Called once when the
    /// daemon or the desktop app shuts down. Returns how many process trees were ended.
    pub fn shutdown(&self) -> usize {
        for terminal in self.pty.list() {
            if !terminal.exited
                && let Err(error) = self.pty.kill(&terminal.pty_id)
            {
                tracing::warn!(%error, "Could not end a terminal at shutdown");
            }
        }
        vc_platform::terminate_owned()
    }

    /// Restricts `workspace.open` to the directories listed in `path` (JSON
    /// `{"roots": [absolute paths]}`), read again on every open, as well as to the configured
    /// allowed roots. No file: no further restriction. An unreadable file allows nothing.
    /// The remote daemon uses `<data_dir>/daemon.roots`, which the desktop writes from the
    /// server profile's project directories.
    pub fn restrict_to_roots_file(&self, path: PathBuf) {
        if self.roots_file.set(path).is_err() {
            tracing::warn!("The allowed-roots file was already set");
        }
    }

    /// The roots the roots file allows, or None when there is no file.
    fn file_roots(&self) -> Result<Option<Vec<PathBuf>>> {
        let Some(path) = self.roots_file.get() else {
            return Ok(None);
        };
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => {
                tracing::warn!(%error, "Could not read the allowed-roots file");
                return Ok(Some(Vec::new()));
            }
        };
        let Some(roots) = serde_json::from_str::<Value>(&text)
            .ok()
            .and_then(|value| value["roots"].as_array().cloned())
        else {
            tracing::warn!("The allowed-roots file is not a {{\"roots\": [...]}} object");
            return Ok(Some(Vec::new()));
        };
        // A listed directory that no longer exists allows nothing.
        Ok(Some(
            roots
                .iter()
                .filter_map(Value::as_str)
                .filter_map(|root| vc_platform::canonicalize(Path::new(root)).ok())
                .collect(),
        ))
    }

    /// Identifies this start of the host; `host.hello` reports the same value.
    pub fn instance_id(&self) -> &str {
        &self.instance_id
    }

    fn hello(&self, _: Empty) -> Result<HelloResult> {
        let hostname = hostname::get()?
            .into_string()
            .map_err(|_| RpcError::unsupported("Host name is not valid UTF-8"))?;
        let capabilities = Self::method_names()
            .iter()
            .filter_map(|method| method.split_once('.'))
            .map(|(namespace, _)| {
                if matches!(namespace, "servers" | "tunnels") {
                    "remote".into()
                } else {
                    namespace.to_owned()
                }
            })
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        Ok(HelloResult {
            protocol_version: PROTOCOL_VERSION,
            host_version: Some(self.host_version.clone()),
            launch_path: self.launch_path.clone(),
            data_dir: Some(self.data_dir.to_string_lossy().into_owned()),
            os: std::env::consts::OS.into(),
            arch: std::env::consts::ARCH.into(),
            hostname,
            capabilities,
            instance_id: Some(self.instance_id.clone()),
        })
    }

    fn open(&self, params: PathParams) -> Result<Workspace> {
        let file_roots = self.file_roots()?;
        let workspace = lock(&self.paths)?.add_root_with(Path::new(&params.path), |root| {
            let outside = |roots: &[PathBuf]| {
                !roots
                    .iter()
                    .any(|allowed| vc_platform::path_within(root, allowed))
            };
            if self
                .allowed_roots
                .as_deref()
                .is_some_and(|roots| outside(roots))
                || file_roots.as_deref().is_some_and(outside)
            {
                return Err(RpcError::path_outside_workspace(
                    "Directory is outside the host's allowed roots",
                ));
            }
            if root.to_str().is_none() {
                return Err(RpcError::unsupported("Workspace path is not valid UTF-8"));
            }
            lock(&self.store)?.upsert_by_root(root).map_err(store_error)
        })?;
        if let Err(error) = self.register_git_worktrees(&workspace) {
            tracing::warn!(%error, "Could not register managed Git worktrees");
        }
        if let Err(error) = self.reconcile_index(&workspace.id, false) {
            tracing::warn!(%error, "Project index could not start");
        }
        Ok(workspace)
    }

    fn recent(&self, params: RecentParams) -> Result<RecentResult> {
        let mut workspaces = lock(&self.store)?
            .recent(params.limit.unwrap_or(20))
            .map_err(store_error)?;
        for workspace in &mut workspaces {
            workspace.missing = (!Path::new(&workspace.root_path).is_dir()).then_some(true);
        }
        Ok(RecentResult { workspaces })
    }

    fn save_state(&self, params: SaveStateParams) -> Result<Empty> {
        if !lock(&self.store)?
            .save_state(&params.id, &params.state)
            .map_err(store_error)?
        {
            return Err(RpcError::not_found("Workspace does not exist"));
        }
        Ok(Empty {})
    }

    fn forget(&self, params: WorkspaceIdParams) -> Result<Empty> {
        if self.agents.active_workspace(&params.id)? {
            return Err(RpcError::conflict(
                "Stop active agent turns before removing the workspace",
            ));
        }
        lock(&self.store)?.forget(&params.id).map_err(store_error)?;
        self.lsp.stop(&params.id);
        self.forget_index(&params.id)?;
        Ok(Empty {})
    }

    fn forget_all(&self, params: ConfirmParams) -> Result<Empty> {
        if !params.confirm {
            return Err(RpcError::invalid_params(
                "Clearing recent workspaces requires confirmation",
            ));
        }
        self.agents.forget_workspaces()?;
        for id in self.index.workspace_ids() {
            self.forget_index(&id)?;
        }
        Ok(Empty {})
    }

    fn get_all(&self, params: ScopeParams) -> Result<SettingsResult> {
        validate_scope(&params.scope)?;
        Ok(SettingsResult {
            values: lock(&self.store)?
                .get_all(&params.scope)
                .map_err(store_error)?,
        })
    }

    fn set(&self, params: SetSettingParams) -> Result<Empty> {
        if params.key == "extensions.registry" {
            return Err(RpcError::permission_denied(
                "Use extension management methods to change the extension registry",
            ));
        }
        if params.key == vc_agents::adapters::acp::CUSTOM_KEY {
            if params.scope != "user" {
                return Err(RpcError::invalid_params(
                    "Custom ACP agents are a user setting",
                ));
            }
            vc_agents::adapters::acp::custom_agents(&params.value)?;
        }
        if params.key == vc_agents::adapters::acp::OVERRIDES_KEY {
            if params.scope != "user" {
                return Err(RpcError::invalid_params(
                    "ACP executable overrides are a user setting",
                ));
            }
            let mut adapters = vc_agents::adapters::acp::AcpAdapter::builtins();
            vc_agents::adapters::acp::AcpAdapter::apply_overrides(&mut adapters, &params.value)?;
        }
        if params.key == github::EXECUTABLE_SETTING
            && (params.scope != "user"
                || !params.value.as_str().is_some_and(github::valid_executable))
        {
            return Err(RpcError::invalid_params(
                "The GitHub CLI path is a user setting: an absolute path, or a program name \
                 looked up on PATH",
            ));
        }
        if params.key == "agents.includeProjectMemory"
            && (!params.scope.starts_with("workspace:") || !params.value.is_boolean())
        {
            return Err(RpcError::invalid_params(
                "Project memory inclusion is a workspace boolean setting",
            ));
        }
        if params.key == "index.enabled" && !params.value.is_boolean() {
            return Err(RpcError::invalid_params("index.enabled must be a boolean"));
        }
        if params.key == "index.exclude" {
            let patterns: Vec<String> = serde_json::from_value(params.value.clone())
                .map_err(|_| RpcError::invalid_params("index.exclude must contain glob strings"))?;
            vc_search::walk::globs(&patterns)?;
        }
        if params.key == "workflows.items"
            && (params.scope != "user"
                || !params
                    .value
                    .as_array()
                    .is_some_and(|items| items.len() <= 50))
        {
            return Err(RpcError::invalid_params(
                "Store up to 50 workflows in user settings",
            ));
        }
        if params.key == "environments.profiles" {
            tasks::profiles(params.value.clone())?;
        }
        audit::validate_setting(&params.scope, &params.key, &params.value)?;
        retention::validate_setting(&params.scope, &params.key, &params.value)?;
        if params.key == vc_agents::sessions::MEMORY_LIMIT_SETTING
            && (params.scope != "user"
                || !params.value.as_u64().is_some_and(|mib| mib <= 1024 * 1024))
        {
            return Err(RpcError::invalid_params(
                "The agent memory ceiling is a user setting from 0 to 1048576 MiB",
            ));
        }
        if params.key == "health.runAfterAgentTurn" && !params.value.is_boolean() {
            return Err(RpcError::invalid_params(
                "Automatic health checks require a boolean setting",
            ));
        }
        if params.key == "environments.active" && !params.value.is_string() {
            return Err(RpcError::invalid_params(
                "Active environment must be a profile ID",
            ));
        }
        if matches!(params.key.as_str(), "lsp.enabled" | "lsp.servers") {
            if params.scope != "user" {
                return Err(RpcError::invalid_params(
                    "Language-server configuration is a user setting",
                ));
            }
            if params.key == "lsp.servers" {
                lsp::parse_overrides(params.value.clone())?;
            } else if !params.value.is_boolean() {
                return Err(RpcError::invalid_params("lsp.enabled must be a boolean"));
            }
        }
        if params.key == vc_routing::POLICY_KEY {
            vc_routing::parse(params.value.clone())?;
        }
        if params.key == "privacy.usageRetentionDays"
            && !params
                .value
                .as_u64()
                .is_some_and(|days| (1..=3650).contains(&days))
        {
            return Err(RpcError::invalid_params(
                "Usage retention must be 1–3650 days",
            ));
        }
        validate_scope(&params.scope)?;
        let store = lock(&self.store)?;
        store
            .set(&params.scope, &params.key, &params.value)
            .map_err(store_error)?;
        if params.key == vc_orchestrator::MAX_PROCESSES_SETTING {
            self.missions.slots().refresh(&store);
        }
        drop(store);
        if matches!(params.key.as_str(), "index.enabled" | "index.exclude") {
            self.refresh_index_settings(&params.scope);
        }
        emit(
            &self.events,
            SETTINGS_CHANGED,
            SettingsChangedEvent {
                scope: params.scope,
                key: params.key,
                value: params.value,
            },
        );
        Ok(Empty {})
    }

    fn remove(&self, params: SettingKeyParams) -> Result<Empty> {
        if params.key == "extensions.registry" {
            return Err(RpcError::permission_denied(
                "Use extension management methods to change the extension registry",
            ));
        }
        validate_scope(&params.scope)?;
        let store = lock(&self.store)?;
        store
            .remove(&params.scope, &params.key)
            .map_err(store_error)?;
        if params.key == vc_orchestrator::MAX_PROCESSES_SETTING {
            self.missions.slots().refresh(&store);
        }
        drop(store);
        if matches!(params.key.as_str(), "index.enabled" | "index.exclude") {
            self.refresh_index_settings(&params.scope);
        }
        emit(
            &self.events,
            SETTINGS_CHANGED,
            SettingsChangedEvent {
                scope: params.scope,
                key: params.key,
                value: Value::Null,
            },
        );
        Ok(Empty {})
    }

    fn read_dir(&self, params: PathParams) -> Result<ReadDirResult> {
        Ok(ReadDirResult {
            entries: lock(&self.paths)?.read_dir(Path::new(&params.path))?,
        })
    }

    fn stat(&self, params: PathParams) -> Result<DirEntry> {
        lock(&self.paths)?.stat(Path::new(&params.path))
    }

    fn read_file(&self, params: ReadFileParams) -> Result<ReadFileResult> {
        check_read_limit(params.max_bytes, 64)?;
        lock(&self.paths)?.read_file(
            Path::new(&params.path),
            params.max_bytes,
            params.encoding.as_deref(),
        )
    }

    fn read_binary(&self, params: ReadBinaryParams) -> Result<ReadBinaryResult> {
        check_read_limit(params.max_bytes, 64)?;
        lock(&self.paths)?.read_binary(Path::new(&params.path), params.max_bytes)
    }

    fn write_binary(&self, params: WriteBinaryParams) -> Result<WriteFileResult> {
        lock(&self.paths)?.write_binary(params)
    }

    fn write_file(&self, params: WriteFileParams) -> Result<WriteFileResult> {
        lock(&self.paths)?.write_file(params)
    }

    fn create_file(&self, params: PathParams) -> Result<Empty> {
        lock(&self.paths)?.create_file(Path::new(&params.path))?;
        Ok(Empty {})
    }

    fn create_dir(&self, params: PathParams) -> Result<Empty> {
        lock(&self.paths)?.create_dir(Path::new(&params.path))?;
        Ok(Empty {})
    }

    fn rename(&self, params: RenameParams) -> Result<Empty> {
        lock(&self.paths)?.rename(Path::new(&params.from), Path::new(&params.to))?;
        Ok(Empty {})
    }

    fn copy(&self, params: RenameParams) -> Result<Empty> {
        lock(&self.paths)?.copy(Path::new(&params.from), Path::new(&params.to))?;
        Ok(Empty {})
    }

    fn delete(&self, params: DeleteParams) -> Result<Empty> {
        lock(&self.paths)?.delete(Path::new(&params.path), params.permanent.unwrap_or(false))?;
        Ok(Empty {})
    }

    fn watch(&self, params: PathParams) -> Result<WatchId> {
        let paths = lock(&self.paths)?;
        let path = paths.resolve(&params.path)?;
        let watch_id = lock(&self.watcher)?.watch(&path, true)?;
        Ok(WatchId { watch_id })
    }

    fn unwatch(&self, params: WatchId) -> Result<Empty> {
        lock(&self.watcher)?.unwatch(params.watch_id)?;
        Ok(Empty {})
    }

    fn recovery_put(&self, params: PutRecoveryParams) -> Result<Empty> {
        lock(&self.store)?
            .recovery_put(&params)
            .map_err(store_error)?;
        Ok(Empty {})
    }

    fn recovery_get(&self, params: RecoveryPathParams) -> Result<RecoveryResult> {
        Ok(RecoveryResult {
            entry: lock(&self.store)?
                .recovery_get(&params.workspace_id, &params.path)
                .map_err(store_error)?,
        })
    }

    fn recovery_list(&self, params: ListRecoveryParams) -> Result<RecoveryListResult> {
        Ok(RecoveryListResult {
            entries: lock(&self.store)?
                .recovery_list(&params.workspace_id)
                .map_err(store_error)?,
        })
    }

    fn recovery_delete(&self, params: RecoveryPathParams) -> Result<Empty> {
        lock(&self.store)?
            .recovery_delete(&params.workspace_id, &params.path)
            .map_err(store_error)?;
        Ok(Empty {})
    }
    fn search_root(&self, root: &str) -> Result<PathBuf> {
        let path = lock(&self.paths)?.resolve(root)?;
        if !std::fs::metadata(&path)?.is_dir() {
            return Err(RpcError::invalid_params("Search root is not a directory"));
        }
        Ok(path)
    }

    fn search_list(&self, params: SearchListParams) -> Result<SearchListResult> {
        vc_search::list_files(&self.search_root(&params.root)?, params)
    }

    fn search_start(&self, params: SearchStartParams) -> Result<SearchId> {
        let root = self.search_root(&params.root)?;
        let subscribers = self.search_events.clone();
        self.search.start(root, params, move |event| {
            let (name, payload) = match event {
                vc_search::Event::Matches(matches) => (SEARCH_MATCHES, encode(matches)),
                vc_search::Event::Done(done) => (SEARCH_DONE, encode(done)),
            };
            let payload = match payload {
                Ok(payload) => payload,
                Err(error) => {
                    tracing::error!(%error, name, "Cannot serialize search event");
                    return;
                }
            };
            let destinations = {
                let mut subscribers = subscribers
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                subscribers.retain(|sink| !sink.is_closed());
                subscribers.clone()
            };
            let event = EventEnvelope {
                event: name.into(),
                payload,
            };
            for sink in destinations {
                // The transport drops its receiver on disconnect, releasing a blocked sender.
                let _ = sink.blocking_send(event.clone());
            }
        })
    }

    fn search_cancel(&self, params: SearchId) -> Result<Empty> {
        self.search.cancel(&params.search_id)?;
        Ok(Empty {})
    }

    fn search_replace(&self, params: SearchReplaceParams) -> Result<SearchReplaceResult> {
        vc_search::replace(&self.search_root(&params.root)?, params)
    }

    fn pty_shells(&self, _: Empty) -> Result<PtyShellsResult> {
        Ok(PtyShellsResult {
            shells: detect_shells(),
        })
    }

    fn pty_spawn(&self, params: PtySpawnParams) -> Result<PtyInfo> {
        let cwd = lock(&self.paths)?.resolve(&params.cwd)?;
        if !std::fs::metadata(&cwd)?.is_dir() {
            return Err(RpcError::invalid_params("Terminal cwd is not a directory"));
        }
        if params.program.is_some() && params.shell_id.is_some() {
            return Err(RpcError::invalid_params("Choose either shellId or program"));
        }
        let (program, default_name, args) = if let Some(program) = params.program {
            let path = PathBuf::from(program);
            let name = path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("Terminal")
                .to_owned();
            (path, name, params.args.unwrap_or_default())
        } else {
            let shell = detect_shells()
                .into_iter()
                .find(|shell| {
                    params
                        .shell_id
                        .as_deref()
                        .map_or(shell.is_default, |id| shell.id == id)
                })
                .ok_or_else(|| RpcError::not_found("Requested terminal shell is not installed"))?;
            (
                PathBuf::from(shell.path),
                shell.name,
                params.args.unwrap_or(shell.args),
            )
        };
        let env = params.env.unwrap_or_default();
        if env
            .iter()
            .any(|(key, val)| key.is_empty() || key.contains(['=', '\0']) || val.contains('\0'))
        {
            return Err(RpcError::invalid_params(
                "Terminal environment contains an invalid setting",
            ));
        }
        self.terminal_room()?;
        self.pty.spawn(SpawnOptions {
            program,
            args,
            cwd,
            env,
            cols: params.cols,
            rows: params.rows,
            name: params
                .name
                .filter(|name| !name.trim().is_empty())
                .unwrap_or(default_name),
        })
    }

    fn pty_write(&self, params: PtyWriteParams) -> Result<Empty> {
        self.pty.write(&params.pty_id, params.data.as_bytes())?;
        Ok(Empty {})
    }

    fn pty_resize(&self, params: PtyResizeParams) -> Result<Empty> {
        self.pty.resize(&params.pty_id, params.cols, params.rows)?;
        Ok(Empty {})
    }

    fn pty_kill(&self, params: PtyId) -> Result<Empty> {
        self.pty.kill(&params.pty_id)?;
        Ok(Empty {})
    }

    fn pty_signal(&self, params: PtySignalParams) -> Result<Empty> {
        self.pty.signal(&params.pty_id, params.signal)?;
        Ok(Empty {})
    }

    fn pty_close(&self, params: PtyId) -> Result<Empty> {
        self.pty.close(&params.pty_id)?;
        Ok(Empty {})
    }

    fn pty_list(&self, _: Empty) -> Result<PtyListResult> {
        Ok(PtyListResult {
            sessions: self.pty.list(),
        })
    }

    fn pty_attach(&self, params: PtyId) -> Result<PtyAttachResult> {
        let result = self.pty.attach(&params.pty_id)?;
        Ok(PtyAttachResult {
            data_base64: STANDARD.encode(result.bytes),
            offset: result.offset,
            next_offset: result.next_offset,
        })
    }
}

fn check_read_limit(max_bytes: Option<u64>, max_mib: u64) -> Result<()> {
    if max_bytes.is_some_and(|size| size > max_mib * 1024 * 1024) {
        return Err(RpcError::invalid_params(format!(
            "maxBytes cannot exceed {max_mib} MiB"
        )));
    }
    Ok(())
}

fn lock<T>(mutex: &Mutex<T>) -> Result<MutexGuard<'_, T>> {
    mutex
        .lock()
        .map_err(|_| RpcError::internal("Host service lock is poisoned"))
}
fn store_error(error: vc_store::StoreError) -> RpcError {
    RpcError::io(error.to_string())
}
fn encode(value: impl Serialize) -> Result<Value> {
    serde_json::to_value(value).map_err(|error| RpcError::internal(error.to_string()))
}
fn validate_scope(scope: &str) -> Result<()> {
    if scope == "user"
        || scope
            .strip_prefix("workspace:")
            .is_some_and(|id| uuid::Uuid::parse_str(id).is_ok())
    {
        Ok(())
    } else {
        Err(RpcError::invalid_params(
            "Scope must be user or workspace:<uuid>",
        ))
    }
}
fn emit(events: &broadcast::Sender<EventEnvelope>, event: &str, payload: impl Serialize) {
    match encode(payload) {
        Ok(payload) => {
            let _ = events.send(EventEnvelope {
                event: event.into(),
                payload,
            });
        }
        Err(error) => tracing::error!(%error, event, "Cannot serialize host event"),
    }
}

#[cfg(all(test, unix))]
mod audit_tests;
#[cfg(all(test, unix))]
mod github_tests;
#[cfg(test)]
mod retention_tests;
#[cfg(test)]
mod tests;

// The fixture uses a POSIX shebang and executable bits. The complete mission
// integration is not exercised on Windows.
#[cfg(all(test, unix))]
mod mission_tests;

#[cfg(all(test, unix))]
mod overview_tests;

#[cfg(test)]
mod review_tests;

// The stand-in agents are POSIX scripts.
#[cfg(all(test, unix))]
mod adapter_contract_tests;

#[cfg(test)]
mod arena_tests;
#[cfg(all(test, unix))]
mod handoff_tests;
#[cfg(test)]
mod usage_tests;

#[cfg(test)]
mod share_tests;

#[cfg(test)]
mod share_net_tests;

#[cfg(test)]
mod share_hidden_tests;

#[cfg(test)]
mod share_collab_tests;

#[cfg(test)]
mod share_agents_tests;
