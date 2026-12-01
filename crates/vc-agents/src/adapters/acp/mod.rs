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

/// Where an agent puts a turn's token usage in its `session/prompt` response. Only fields
/// read in the vendor's own source are listed (`docs/INTEGRATIONS.md`); every other agent
/// reports nothing this app may rely on.
#[derive(Clone, Copy, Default, PartialEq)]
enum UsageField {
    #[default]
    None,
    /// OpenCode: `usage` `{inputTokens, outputTokens, totalTokens}`.
    Prompt,
    /// Grok Build: `_meta.usage`, camelCase, with cost in ticks.
    Meta,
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
    env: &'static [(&'static str, &'static str)],
    /// The variables the vendor CLI documents (docs/INTEGRATIONS.md), passed through the
    /// environment policy; every other vendor's keys are withheld from it.
    documented: &'static [&'static str],
    usage: UsageField,
    /// The oldest major version of the agent this integration was written against.
    min_major: Option<u32>,
    /// Configuration problems found when the stored settings were read; reported with
    /// the probe.
    problems: Vec<String>,
}

impl AcpAdapter {
    pub fn builtins() -> [Self; 7] {
        [
            Self {
                documented: &["CURSOR_API_KEY"],
                ..Self::builtin(
                    "cursor-acp",
                    "Cursor",
                    "cursor-agent",
                    &["acp"],
                    ProbeStrategy::Status(&["status"]),
                    None,
                    None,
                    true,
                )
            },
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
            // `devin acp` reads WINDSURF_API_KEY before its stored login.
            Self {
                documented: &["WINDSURF_API_KEY"],
                ..Self::builtin(
                    "devin-acp",
                    "Devin",
                    "devin",
                    &["acp", "--process-model", "in-process"],
                    ProbeStrategy::Status(&["auth", "status", "--process-model", "in-process"]),
                    Some("Runs Devin's own CLI in ACP mode."),
                    None,
                    false,
                )
            },
            Self {
                documented: super::claude_code::ENVIRONMENT,
                ..Self::builtin(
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
                )
            },
            // codex-acp's own variables besides Codex's (docs/INTEGRATIONS.md, codex-acp row).
            Self {
                documented: &[
                    "CODEX_",
                    "OPENAI_",
                    "MODEL_PROVIDER",
                    "DEFAULT_AUTH_REQUEST",
                    "INITIAL_AGENT_MODE",
                    "NO_BROWSER",
                    "APP_SERVER_LOGS",
                ],
                ..Self::builtin(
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
                )
            },
            // `opencode acp` is the whole launch line of OpenCode 2; OpenCode 1 shares the
            // command name and is told apart by the version it reports.
            Self {
                usage: UsageField::Prompt,
                min_major: Some(2),
                documented: &["OPENCODE_"],
                ..Self::builtin(
                    "opencode-acp",
                    "OpenCode",
                    "opencode",
                    &["acp"],
                    ProbeStrategy::VersionOnly,
                    Some(
                        "Runs OpenCode's own CLI in ACP mode with the providers it is signed in to. Not affiliated with OpenCode.",
                    ),
                    None,
                    false,
                )
            },
            // Without `--no-leader` the process proxies a shared leader that writes messages
            // outside ACP. The variable keeps a turn from starting a self-update.
            Self {
                usage: UsageField::Meta,
                env: &[("GROK_DISABLE_AUTOUPDATER", "1")],
                documented: &["GROK_", "XAI_API_KEY", "RUST_LOG"],
                ..Self::builtin(
                    "grok-acp",
                    "Grok Build",
                    "grok",
                    &["agent", "--no-leader", "stdio"],
                    ProbeStrategy::VersionOnly,
                    Some("Runs xAI's own grok CLI in ACP mode with its own sign-in."),
                    None,
                    false,
                )
            },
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
            env: &[],
            documented: &[],
            usage: UsageField::None,
            min_major: None,
            problems: Vec::new(),
        }
    }

    fn manifest(&self) -> CapabilityManifest {
        use CapabilitySupport::{PerSession, Supported, Unsupported};
        CapabilityManifest {
            // Only a status command tells before a session; otherwise the agent answers
            // `auth_required` or accepts when a session starts.
            authentication: match self.probe_strategy {
                ProbeStrategy::Status(_) => Supported,
                _ => PerSession,
            },
            // `session/new` carries the model list, `initialize` says whether sessions load.
            model_discovery: PerSession,
            session_resumption: PerSession,
            usage_reporting: if self.usage == UsageField::None {
                Unsupported
            } else {
                Supported
            },
            ..super::process_manifest()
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

    async fn status(&self) -> AdapterStatus {
        let path = self.executable();
        match self.probe_strategy {
            ProbeStrategy::Status(args) => {
                process::probe(
                    path,
                    &self.name,
                    args,
                    self.env,
                    self.documented,
                    |output, _| {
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
                    },
                )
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
                let mut status = process::probe(
                    Some(path.clone()),
                    &self.name,
                    &[],
                    self.env,
                    self.documented,
                    |_, _| process::unknown_auth(),
                )
                .await;
                if status.version.as_deref().is_none_or(str::is_empty) {
                    status.version =
                        transport::initialize_version(&path, &self.args, self.documented).await;
                    if status.version.is_some() {
                        status.problems.clear();
                    }
                }
                status
            }
            ProbeStrategy::VersionOnly => {
                // The agent's launch environment applies to every start of its binary,
                // the version probe included (Grok Build's auto-update guard).
                process::probe(path, &self.name, &[], self.env, self.documented, |_, _| {
                    process::unknown_auth()
                })
                .await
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
                env: &[],
                documented: &[],
                usage: UsageField::None,
                min_major: None,
                problems: Vec::new(),
            })
        })
        .collect()
}

/// Agents read from stored settings (`origin` says which). A build before a built-in
/// existed accepted its ID for a custom agent: such an entry is left out and reported as
/// a problem of that built-in, instead of failing every adapter lookup. `settings.set`
/// keeps the strict check of `custom_agents`.
pub fn stored_agents(
    builtins: &mut [AcpAdapter],
    value: &Value,
    origin: &str,
) -> Result<Vec<AcpAdapter>, RpcError> {
    let mut kept = value.clone();
    if let Some(list) = kept.as_array_mut() {
        list.retain(|item| {
            let taken = builtins
                .iter_mut()
                .find(|builtin| item["id"] == builtin.id.as_str());
            if let Some(builtin) = taken {
                builtin.problems.push(format!(
                    "{origin} also defines an ACP agent with the ID {}. That ID now belongs to the built-in {} agent, so the entry is ignored. Rename or remove it.",
                    builtin.id, builtin.name
                ));
                false
            } else {
                true
            }
        });
    }
    custom_agents(&kept)
}

#[async_trait]
impl AgentAdapter for AcpAdapter {
    fn environment(&self) -> &'static [&'static str] {
        self.documented
    }
    fn descriptor(&self) -> AdapterDescriptor {
        AdapterDescriptor {
            note: self.note.map(str::to_owned),
            npm_package: self.npm_package.map(str::to_owned),
            id: self.id.clone(),
            name: self.name.clone(),
            kind: "acp".into(),
            permission_modes: vec![config::managed()],
            default_mode: MANAGED.into(),
            // The two flags say the client can; the manifest says the agent decides per session.
            capabilities: AdapterCapabilities {
                streaming: true,
                resume: true,
                permission_prompts: true,
                model_selection: true,
                persona_injection: PersonaInjection::PromptPrefix,
                manifest: self.manifest(),
            },
            model_suggestions: vec![],
        }
    }

    async fn probe(&self) -> AdapterStatus {
        let mut status = self.status().await;
        status.problems.extend(self.problems.iter().cloned());
        status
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
        transport::start(path, self.clone(), req, sink)
    }
}
