use super::{Host, Result, emit, extension_format, lock, store_error};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};
use vc_protocol::*;

const REGISTRY: &str = "extensions.registry";

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Record {
    enabled: bool,
    granted_permissions: Vec<String>,
    fingerprint: String,
    acp_agents: Vec<Value>,
}

fn grants(values: &[String]) -> BTreeSet<&str> {
    values.iter().map(String::as_str).collect()
}

impl Host {
    fn extension_registry(&self) -> Result<BTreeMap<String, Record>> {
        let mut records = lock(&self.store)?.get_all("user").map_err(store_error)?;
        records
            .remove(REGISTRY)
            .map(serde_json::from_value)
            .transpose()
            .map(|table| table.unwrap_or_default())
            .map_err(|error| RpcError::io(format!("Invalid extensions registry: {error}")))
    }

    fn save_extensions(&self, records: &BTreeMap<String, Record>) -> Result<()> {
        let table =
            serde_json::to_value(records).map_err(|error| RpcError::internal(error.to_string()))?;
        lock(&self.store)?
            .set("user", REGISTRY, &table)
            .map_err(store_error)
    }

    fn extension_path(&self, id: &str) -> Result<PathBuf> {
        if !extension_format::valid_id(id) {
            return Err(RpcError::invalid_params("Invalid extension ID"));
        }
        let root = self.data_dir.join("extensions");
        if root
            .symlink_metadata()
            .is_ok_and(|meta| meta.file_type().is_symlink())
        {
            return Err(RpcError::permission_denied(
                "Extensions directory cannot be a symbolic link",
            ));
        }
        let path = root.join(id);
        if path
            .symlink_metadata()
            .is_ok_and(|meta| meta.file_type().is_symlink())
        {
            return Err(RpcError::permission_denied(
                "Installed extension directory cannot be a symbolic link",
            ));
        }
        Ok(path)
    }

    fn extension_changed(&self) {
        emit(&self.events, "extensions.changed", json!({}));
    }

    pub(super) fn extensions_inspect(&self, args: PathParams) -> Result<ExtensionInspection> {
        let path = lock(&self.paths)?.resolve(args.path)?;
        Ok(extension_format::inspect(&path).inspection)
    }

    fn collect_extensions(&self) -> Result<Vec<ExtensionInstalled>> {
        self.extension_registry()?
            .into_iter()
            .map(|(id, record)| {
                let mut inspection =
                    extension_format::inspect(&self.extension_path(&id)?).inspection;
                if inspection.fingerprint.as_deref() != Some(record.fingerprint.as_str())
                    && inspection.errors.is_empty()
                {
                    inspection.errors.push(
                        "Installed contents changed. Review and reinstall the extension.".into(),
                    );
                }
                Ok(ExtensionInstalled {
                    id,
                    enabled: record.enabled,
                    granted_permissions: record.granted_permissions,
                    inspection,
                })
            })
            .collect()
    }

    pub(super) fn extensions_list(&self, _: Empty) -> Result<Vec<ExtensionInstalled>> {
        let _guard = lock(&self.extensions_gate)?;
        self.collect_extensions()
    }

    pub(super) fn extensions_contributions(&self, _: Empty) -> Result<Vec<ExtensionManifest>> {
        let _guard = lock(&self.extensions_gate)?;
        Ok(self
            .collect_extensions()?
            .into_iter()
            .filter(|item| item.enabled && item.inspection.errors.is_empty())
            .filter_map(|item| item.inspection.manifest)
            .collect())
    }

    pub(super) fn extensions_install(&self, args: ExtensionInstall) -> Result<ExtensionInstalled> {
        let source = lock(&self.paths)?.resolve(&args.path)?;
        let snapshot = extension_format::inspect(&source);
        let fingerprint = snapshot.inspection.fingerprint.clone().ok_or_else(|| {
            RpcError::invalid_params("Invalid extension manifest")
                .with_details(json!(snapshot.inspection.errors))
        })?;
        let manifest = snapshot
            .inspection
            .manifest
            .as_ref()
            .ok_or_else(|| RpcError::invalid_params("Missing extension manifest"))?;
        if args
            .fingerprint
            .as_ref()
            .is_some_and(|value| value != &fingerprint)
        {
            return Err(RpcError::conflict(
                "The extension changed after review. Inspect it again.",
            ));
        }
        let required = grants(&manifest.permissions);
        let granted = grants(&args.granted_permissions);
        if required != granted || granted.len() != args.granted_permissions.len() {
            return Err(RpcError::permission_denied(
                "Grant exactly the permissions declared in the manifest",
            ));
        }
        let id = manifest.id.clone();
        let _guard = lock(&self.extensions_gate)?;
        let path = self.extension_path(&id)?;
        let mut registry = self.extension_registry()?;
        if (registry.contains_key(&id) || path.exists()) && args.replace != Some(true) {
            return Err(RpcError::already_exists(
                "Extension is already installed. Confirm replacement.",
            ));
        }
        for previous in self
            .collect_extensions()?
            .into_iter()
            .filter(|item| item.id != id)
        {
            if let Some(other) = previous.inspection.manifest {
                check_collisions(manifest, &other)?;
            }
        }
        let custom = lock(&self.store)?.get_all("user").map_err(store_error)?;
        if let Some(list) = custom.get("agents.acp.custom").and_then(Value::as_array)
            && manifest
                .contributes
                .acp_agents
                .iter()
                .any(|new| list.iter().any(|old| old["id"] == new["id"]))
        {
            return Err(RpcError::conflict(
                "Extension ACP agent ID collides with a user-configured agent",
            ));
        }
        let parent = path
            .parent()
            .ok_or_else(|| RpcError::internal("Invalid extensions folder"))?;
        std::fs::create_dir_all(parent)?;
        let temporary = tempfile::tempdir_in(parent)?;
        let candidate = temporary.path().join("candidate");
        let backup = temporary.path().join("backup");
        std::fs::create_dir(&candidate)?;
        for (name, bytes) in snapshot.files {
            let target = candidate.join(name);
            if let Some(folder) = target.parent() {
                std::fs::create_dir_all(folder)?;
            }
            std::fs::write(target, bytes)?;
        }
        let had_backup = path.exists();
        if had_backup {
            std::fs::rename(&path, &backup)?;
        }
        if let Err(error) = std::fs::rename(&candidate, &path) {
            if had_backup && std::fs::rename(&backup, &path).is_err() {
                return Err(RpcError::io(format!(
                    "Install failed. Original extension preserved at {}",
                    temporary.keep().join("backup").display()
                )));
            }
            return Err(error.into());
        }
        registry.insert(
            id.clone(),
            Record {
                enabled: true,
                granted_permissions: args.granted_permissions.clone(),
                fingerprint,
                acp_agents: manifest.contributes.acp_agents.clone(),
            },
        );
        if let Err(error) = self.save_extensions(&registry) {
            if std::fs::rename(&path, &candidate).is_err()
                || (had_backup && std::fs::rename(&backup, &path).is_err())
            {
                return Err(RpcError::io(format!(
                    "Could not restore extension files. Recovery folder: {}",
                    temporary.keep().display()
                )));
            }
            return Err(error);
        }
        self.extension_changed();
        Ok(ExtensionInstalled {
            id,
            enabled: true,
            granted_permissions: args.granted_permissions,
            inspection: snapshot.inspection,
        })
    }

    pub(super) fn extensions_enable(&self, args: ExtensionEnabled) -> Result<Empty> {
        let _guard = lock(&self.extensions_gate)?;
        let mut records = self.extension_registry()?;
        let item = records
            .get_mut(&args.id)
            .ok_or_else(|| RpcError::not_found("Extension is not installed"))?;
        if args.enabled
            && extension_format::inspect(&self.extension_path(&args.id)?)
                .inspection
                .fingerprint
                .as_deref()
                != Some(&item.fingerprint)
        {
            return Err(RpcError::conflict(
                "The installed extension changed. Review and reinstall it first.",
            ));
        }
        item.enabled = args.enabled;
        self.save_extensions(&records)?;
        self.extension_changed();
        Ok(Empty {})
    }

    pub(super) fn extensions_uninstall(&self, args: ExtensionId) -> Result<Empty> {
        let _guard = lock(&self.extensions_gate)?;
        let mut records = self.extension_registry()?;
        records
            .remove(&args.id)
            .ok_or_else(|| RpcError::not_found("Extension is not installed"))?;
        let path = self.extension_path(&args.id)?;
        let parent = path.parent().unwrap_or_else(|| Path::new("."));
        let temporary = tempfile::tempdir_in(parent)?;
        let backup = temporary.path().join("backup");
        let present = path.exists();
        if present {
            std::fs::rename(&path, &backup)?;
        }
        if let Err(error) = self.save_extensions(&records) {
            if present && std::fs::rename(&backup, &path).is_err() {
                return Err(RpcError::io(format!(
                    "Uninstall failed. Extension preserved at {}",
                    temporary.keep().join("backup").display()
                )));
            }
            return Err(error);
        }
        self.extension_changed();
        Ok(Empty {})
    }
}

fn check_collisions(new: &ExtensionManifest, old: &ExtensionManifest) -> Result<()> {
    let a = &new.contributes;
    let b = &old.contributes;
    for (label, lhs, rhs) in [
        ("theme", &a.themes, &b.themes),
        ("voice", &a.voices, &b.voices),
        ("workflow", &a.workflows, &b.workflows),
        ("ACP agent", &a.acp_agents, &b.acp_agents),
        (
            "environment template",
            &a.environment_templates,
            &b.environment_templates,
        ),
    ] {
        for item in lhs {
            if rhs.iter().any(|other| other["id"] == item["id"]) {
                return Err(RpcError::conflict(format!(
                    "Duplicate {label} ID {} from {}",
                    item["id"], old.id
                )));
            }
        }
    }
    for command in &a.commands {
        if b.commands.iter().any(|other| other.id == command.id) {
            return Err(RpcError::conflict(format!(
                "Command {} is already contributed by {}",
                command.id, old.id
            )));
        }
    }
    Ok(())
}
