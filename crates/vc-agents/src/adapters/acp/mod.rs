mod config;
mod transport;
mod updates;

use crate::{AgentAdapter, EventSink, TurnHandle, TurnRequest, process};
use async_trait::async_trait;
use serde::Deserialize;
use serde_json::Value;
use std::{collections::HashSet, path::PathBuf};
use vc_protocol::*;

pub use config::MANAGED;

pub const OVERRIDES_KEY: &str = "agents.acp.overrides";
pub const CUSTOM_KEY: &str = "agents.acp.custom";

#[derive(Clone, Copy)]
enum ProbeStrategy {
    Status(&'static [&'static str]),
    Npm,
    VersionOnly,
    ExecutableOnly,
}

#[derive(Clone)]
pub struct AcpAdapter {
    id: String,
    name: String,
    command: String,
    args: Vec<String>,
    probe_strategy: ProbeStrategy,
    note: Option<&'static str>,
    npm_package: Option<&'static str>,
    reuse_auth: bool,
}

impl AcpAdapter {
    pub fn builtins() -> [Self; 5] {
        [
            Self::builtin(
                "cursor-acp",
                "Cursor",
                "cursor-agent",
                &["acp"],
                ProbeStrategy::Status(&["status"]),
                None,
                None,
                true,
            ),
            Self::builtin(
                "antigravity-acp",
                "Antigravity",
                "agy",
                &["acp"],
                ProbeStrategy::VersionOnly,
                None,
                None,
                false,
            ),
            Self::builtin(
                "devin-acp",
                "Devin",
                "devin",
                &["acp", "--process-model", "in-process"],
                ProbeStrategy::Status(&["auth", "status", "--process-model", "in-process"]),
                Some("Runs Devin's own CLI in ACP mode."),
                None,
                false,
            ),
            Self::builtin(
                "claude-acp",
                "Claude Code",
                "claude-agent-acp",
                &[],
                ProbeStrategy::Npm,
                Some(
                    "Runs through the claude-agent-acp adapter, which is built on the Claude Agent SDK and maintained by the ACP project, not by this app. Authentication is handled by that adapter and Claude Code.",
                ),
                Some("@agentclientprotocol/claude-agent-acp"),
                false,
            ),
            Self::builtin(
                "codex-acp",
                "Codex",
                "codex-acp",
                &[],
                ProbeStrategy::Npm,
                Some(
                    "Runs through the codex-acp adapter maintained by the ACP project. Authentication is handled by Codex.",
                ),
                Some("@agentclientprotocol/codex-acp"),
                false,
            ),
        ]
    }

    #[allow(clippy::too_many_arguments)]
    fn builtin(
        id: &str,
        name: &str,
        command: &str,
        args: &[&str],
        probe_strategy: ProbeStrategy,
        note: Option<&'static str>,
        npm_package: Option<&'static str>,
        reuse_auth: bool,
    ) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            command: command.into(),
            args: args.iter().map(|arg| (*arg).into()).collect(),
            probe_strategy,
            note,
            npm_package,
            reuse_auth,
        }
    }

    pub fn apply_overrides(adapters: &mut [Self], value: &Value) -> Result<(), RpcError> {
        let map = value.as_object().ok_or_else(|| {
            RpcError::invalid_params(
                "ACP overrides require an object of built-in adapter IDs and executable paths",
            )
        })?;
        for (id, path) in map {
            let adapter = adapters
                .iter_mut()
                .find(|adapter| adapter.id == *id)
                .ok_or_else(|| RpcError::invalid_params("Unknown built-in ACP adapter override"))?;
            let path = path
                .as_str()
                .filter(|path| !path.contains('\0'))
                .filter(|path| std::path::Path::new(path).is_absolute())
                .ok_or_else(|| {
                    RpcError::invalid_params("ACP executable override must be an absolute path")
                })?;
            adapter.command = path.into();
        }
        Ok(())
    }

    fn executable(&self) -> Option<PathBuf> {
        let command = std::path::Path::new(&self.command);
        process::executable(&self.command, command.is_absolute().then_some(command))
    }
}

#[derive(Deserialize)]
struct Custom {
    id: String,
    name: String,
    command: String,
    args: Vec<String>,
}

pub fn custom_agents(value: &Value) -> Result<Vec<AcpAdapter>, RpcError> {
    let list: Vec<Custom> = serde_json::from_value(value.clone()).map_err(|_| {
        RpcError::invalid_params("ACP agents must have an ID, name, command and argument list")
    })?;
    if list.len() > 20 {
        return Err(RpcError::invalid_params(
            "At most 20 custom ACP agents are supported",
        ));
    }
    let mut ids = HashSet::from(["claude-code".to_owned(), "codex".to_owned()]);
    ids.extend(AcpAdapter::builtins().into_iter().map(|adapter| adapter.id));
    list.into_iter()
        .map(|item| {
            if item.id.is_empty()
                || item.id.len() > 32
                || !item
                    .id
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
            {
                return Err(RpcError::invalid_params(
                    "ACP agent IDs must be 1–32 lowercase letters, digits or hyphens",
                ));
            }
            if !ids.insert(item.id.clone()) {
                return Err(RpcError::invalid_params(format!(
                    "Duplicate or reserved ACP agent ID: {}",
                    item.id
                )));
            }
            if item.command.trim().is_empty() || item.name.trim().is_empty() {
                return Err(RpcError::invalid_params(
                    "ACP agent name and command must not be empty",
                ));
            }
            Ok(AcpAdapter {
                id: item.id,
                name: item.name,
                command: item.command,
                args: item.args,
                probe_strategy: ProbeStrategy::ExecutableOnly,
                note: None,
                npm_package: None,
                reuse_auth: false,
            })
        })
        .collect()
}

#[async_trait]
impl AgentAdapter for AcpAdapter {
    fn descriptor(&self) -> AdapterDescriptor {
        AdapterDescriptor {
            note: self.note.map(str::to_owned),
            npm_package: self.npm_package.map(str::to_owned),
            id: self.id.clone(),
            name: self.name.clone(),
            kind: "acp".into(),
            permission_modes: vec![config::managed()],
            default_mode: MANAGED.into(),
            capabilities: AdapterCapabilities {
                streaming: true,
                resume: false,
                permission_prompts: true,
                model_selection: false,
                persona_injection: PersonaInjection::PromptPrefix,
            },
            model_suggestions: vec![],
        }
    }

    async fn probe(&self) -> AdapterStatus {
        let path = self.executable();
        match self.probe_strategy {
            ProbeStrategy::Status(args) => {
                process::probe(path, &self.name, args, |output, _| {
                    let output = output.to_ascii_lowercase();
                    let state = if [
                        "not logged in",
                        "not signed in",
                        "not authenticated",
                        "unauthenticated",
                    ]
                    .into_iter()
                    .any(|text| output.contains(text))
                    {
                        AuthState::Unauthenticated
                    } else if ["logged in", "signed in", "authenticated"]
                        .into_iter()
                        .any(|text| output.contains(text))
                    {
                        AuthState::Authenticated
                    } else {
                        AuthState::Unknown
                    };
                    AgentAuth {
                        state,
                        method: None,
                        plan: None,
                    }
                })
                .await
            }
            ProbeStrategy::Npm => {
                let Some(path) = path else {
                    let package = self.npm_package.unwrap_or_default();
                    let problems = vec![format!("npm install -g {package}")];
                    let node_required = process::executable("npm", None).is_none();
                    return AdapterStatus {
                        install_hint: Some(InstallHint::NpmPackage {
                            package: package.to_owned(),
                            node_required,
                        }),
                        installed: false,
                        executable_path: None,
                        version: None,
                        auth: process::unknown_auth(),
                        problems,
                    };
                };
                let mut status = process::probe(Some(path.clone()), &self.name, &[], |_, _| {
                    process::unknown_auth()
                })
                .await;
                if status.version.as_deref().is_none_or(str::is_empty) {
                    status.version = transport::initialize_version(&path, &self.args).await;
                    if status.version.is_some() {
                        status.problems.clear();
                    }
                }
                status
            }
            ProbeStrategy::VersionOnly => {
                process::probe(path, &self.name, &[], |_, _| process::unknown_auth()).await
            }
            ProbeStrategy::ExecutableOnly => AdapterStatus {
                install_hint: None,
                installed: path.is_some(),
                executable_path: path.as_ref().map(|p| p.to_string_lossy().into_owned()),
                version: None,
                auth: process::unknown_auth(),
                problems: if path.is_none() {
                    vec![format!("{} executable was not found", self.name)]
                } else {
                    vec![]
                },
            },
        }
    }

    async fn start_turn(
        &self,
        req: TurnRequest,
        sink: EventSink,
    ) -> Result<Box<dyn TurnHandle>, RpcError> {
        let path = req
            .executable_override
            .clone()
            .or_else(|| self.executable())
            .ok_or_else(|| {
                RpcError::not_found(format!("{} executable was not found", self.name))
            })?;
        transport::start(
            path,
            &self.args,
            self.name.clone(),
            self.reuse_auth,
            req,
            sink,
        )
    }
}
