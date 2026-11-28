use super::{Host, Result, emit, lock, store_error};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::Arc,
};
use tokio::sync::broadcast;
use vc_lsp::{Event, LANGUAGES, Manager, Override, ServerSpec, SyncAction, executable, spec};
use vc_protocol::*;

pub(super) fn manager(events: broadcast::Sender<EventEnvelope>) -> Arc<Manager> {
    Arc::new(Manager::new(move |event| match event {
        Event::Status { workspace_id } => emit(
            &events,
            "lsp.statusChanged",
            AgentWorkspaceParams { workspace_id },
        ),
        Event::Diagnostics(payload) => emit(&events, "lsp.diagnostics", payload),
        Event::Log(payload) => emit(&events, "lsp.log", payload),
    }))
}

macro_rules! sync_handlers {
    ($($name:ident => $kind:ident),* $(,)?) => {$(
        pub(super) fn $name(&self, document: LspDocument) -> Result<Empty> {
            self.lsp_sync(SyncAction::$kind, document)
        }
    )*};
}

macro_rules! request_handlers {
    ($($name:ident => $method:literal),* $(,)?) => {$(
        pub(super) fn $name(&self, target: LspTarget) -> Result<Value> {
            self.lsp_request($method, target)
        }
    )*};
}

impl Host {
    sync_handlers! {
        lsp_open => Open,
        lsp_change => Change,
        lsp_save => Save,
        lsp_close => Close,
    }

    request_handlers! {
        lsp_completion => "textDocument/completion",
        lsp_resolve_completion => "completionItem/resolve",
        lsp_hover => "textDocument/hover",
        lsp_signature => "textDocument/signatureHelp",
        lsp_definition => "textDocument/definition",
        lsp_references => "textDocument/references",
        lsp_symbols => "textDocument/documentSymbol",
        lsp_prepare_rename => "textDocument/prepareRename",
        lsp_rename => "textDocument/rename",
        lsp_format => "textDocument/formatting",
    }

    pub(super) fn workspace_root(&self, workspace_id: &str) -> Result<PathBuf> {
        let root = lock(&self.store)?
            .workspace_root(workspace_id)
            .map_err(store_error)?
            .ok_or_else(|| RpcError::not_found("Workspace does not exist"))?;
        lock(&self.paths)?.resolve(root)
    }

    fn lsp_settings(&self) -> Result<(bool, BTreeMap<String, Override>)> {
        let values = lock(&self.store)?.get_all("user").map_err(store_error)?;
        let enabled = values
            .get("lsp.enabled")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let overrides = values
            .get("lsp.servers")
            .map(|value| parse_overrides(value.clone()))
            .transpose()?
            .unwrap_or_default();
        Ok((enabled, overrides))
    }

    fn lsp_sync(&self, action: SyncAction, mut document: LspDocument) -> Result<Empty> {
        let root = self.workspace_root(&document.workspace_id)?;
        let path = lock(&self.paths)?.resolve(&document.path)?;
        if !path.starts_with(&root) {
            return Err(RpcError::path_outside_workspace(
                "Document is outside the active language server workspace",
            ));
        }
        document.path = path
            .to_str()
            .ok_or_else(|| RpcError::unsupported("Language-server paths must be UTF-8"))?
            .to_owned();
        let (enabled, overrides) = self.lsp_settings()?;
        if enabled
            && let Some((spec, false)) = spec(&document.language_id, &overrides)
            && let Some(binary) = executable(&spec.command)
        {
            self.lsp.sync(root, spec, binary, action, document)?;
        }
        Ok(Empty {})
    }

    fn lsp_request(&self, method: &str, target: LspTarget) -> Result<Value> {
        let root = self.workspace_root(&target.workspace_id)?;
        let path = lock(&self.paths)?.resolve(&target.path)?;
        if !path.starts_with(root) {
            return Err(RpcError::path_outside_workspace(
                "Document is outside the active language server workspace",
            ));
        }
        let mut params = target.params.unwrap_or_else(|| json!({}));
        if !params.is_object() {
            return Err(RpcError::invalid_params(
                "Language-server params must be an object",
            ));
        }
        if let Some(position) = target.position {
            params["position"] = json!(position);
        }
        let result = tokio::runtime::Handle::current().block_on(self.lsp.request(
            &target.workspace_id,
            method,
            Path::new(&path),
            params,
        ))?;
        Ok(super::lsp_results::project(method, result))
    }

    pub(super) fn lsp_status(&self, request: AgentWorkspaceParams) -> Result<LspStatus> {
        self.workspace_root(&request.workspace_id)?;
        let (enabled, overrides) = self.lsp_settings()?;
        let mut grouped = BTreeMap::<(ServerSpec, bool), Vec<String>>::new();
        for language in LANGUAGES
            .iter()
            .copied()
            .chain(overrides.keys().map(String::as_str))
        {
            if let Some((spec, disabled)) = spec(language, &overrides) {
                let languages = grouped.entry((spec, disabled)).or_default();
                if !languages.iter().any(|item| item == language) {
                    languages.push(language.into());
                }
            }
        }
        let servers = grouped
            .into_iter()
            .map(|((spec, disabled), languages)| {
                if enabled
                    && !disabled
                    && let Some(mut server) = self.lsp.status(&request.workspace_id, &spec)
                {
                    server.languages = languages;
                    return server;
                }
                let state = if !enabled || disabled {
                    LspState::Disabled
                } else if executable(&spec.command).is_some() {
                    LspState::Starting
                } else {
                    LspState::NotInstalled
                };
                LspServer {
                    state,
                    command: spec.command,
                    pid: None,
                    name: None,
                    version: None,
                    languages,
                    progress: None,
                }
            })
            .collect();
        Ok(LspStatus {
            workspace_id: request.workspace_id,
            servers,
        })
    }

    pub(super) fn lsp_restart(&self, req: LspRestart) -> Result<Empty> {
        self.workspace_root(&req.workspace_id)?;
        let (enabled, overrides) = self.lsp_settings()?;
        if !enabled {
            return Err(RpcError::unavailable("Language servers are disabled"));
        }
        let (spec, disabled) = spec(&req.language, &overrides)
            .ok_or_else(|| RpcError::not_found("Language server is not configured"))?;
        if disabled {
            return Err(RpcError::unavailable("Language server is disabled"));
        }
        self.lsp.restart(&req.workspace_id, &spec);
        Ok(Empty {})
    }

    pub(super) fn lsp_stop(&self, req: AgentWorkspaceParams) -> Result<Empty> {
        self.lsp.stop(&req.workspace_id);
        Ok(Empty {})
    }
}

pub(super) fn parse_overrides(value: Value) -> Result<BTreeMap<String, Override>> {
    let overrides: BTreeMap<String, Override> = serde_json::from_value(value)
        .map_err(|error| RpcError::invalid_params(error.to_string()))?;
    if overrides.iter().any(|(language, config)| {
        language.trim().is_empty()
            || config.command.trim().is_empty()
            || config.command.contains('\0')
            || config.args.iter().any(|arg| arg.contains('\0'))
    }) {
        return Err(RpcError::invalid_params(
            "Language-server settings require a language and executable command with valid arguments",
        ));
    }
    Ok(overrides)
}
