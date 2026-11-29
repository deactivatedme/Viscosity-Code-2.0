use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::Read,
    path::{Component, Path},
};
use vc_protocol::*;

const MANIFEST: &str = "viscosity-extension.json";
const MAX_BYTES: usize = 2 * 1024 * 1024;
const MAX_FILES: usize = 200;
const ITEM_LIMIT: usize = 64 * 1024;
type Files = BTreeMap<String, Vec<u8>>;

pub(super) struct Snapshot {
    pub inspection: ExtensionInspection,
    pub files: Files,
}

pub(super) fn valid_id(id: &str) -> bool {
    fn component(part: &str) -> bool {
        !part.is_empty()
            && part
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
    }
    id.len() <= 150
        && id
            .split_once('.')
            .is_some_and(|(first, last)| component(first) && component(last))
}

fn relative(path: &str) -> bool {
    !path.is_empty()
        && !path.contains(['\\', ':', '\0'])
        && Path::new(path)
            .components()
            .all(|part| matches!(part, Component::Normal(_)))
        && !path.split('/').any(|part| matches!(part, "." | ".." | ""))
}

fn collect(root: &Path) -> Result<Files, String> {
    fn visit(
        root: &Path,
        logical: &Path,
        ancestors: &mut Vec<std::path::PathBuf>,
        files: &mut Files,
        bytes: &mut usize,
    ) -> Result<(), String> {
        let path = root.join(logical);
        let physical = vc_platform::canonicalize(&path)
            .map_err(|error| format!("{}: {error}", logical.display()))?;
        if !physical.starts_with(root) {
            return Err(format!(
                "{} escapes the extension folder through a symlink",
                logical.display()
            ));
        }
        let metadata = physical.metadata().map_err(|error| error.to_string())?;
        if metadata.is_dir() {
            if ancestors.contains(&physical) || ancestors.len() >= 128 {
                return Err(format!(
                    "{} exceeds extension directory nesting or contains a symlink cycle",
                    logical.display()
                ));
            }
            ancestors.push(physical.clone());
            let entries = std::fs::read_dir(&physical).map_err(|error| error.to_string())?;
            for entry in entries {
                let entry = entry.map_err(|error| error.to_string())?;
                visit(
                    root,
                    &logical.join(entry.file_name()),
                    ancestors,
                    files,
                    bytes,
                )?;
            }
            ancestors.pop();
            return Ok(());
        }
        if !metadata.is_file() {
            return Err(format!("{} is not a regular file", logical.display()));
        }
        if files.len() >= MAX_FILES {
            return Err("Extension exceeds 200 files".into());
        }
        let remaining = MAX_BYTES.saturating_sub(*bytes);
        if metadata.len() > remaining as u64 {
            return Err("Extension exceeds 2 MiB".into());
        }
        let name = vc_search::walk::relative(Path::new(""), logical)
            .filter(|name| relative(name))
            .ok_or_else(|| "Invalid extension filename".to_owned())?;
        let mut data = Vec::new();
        std::fs::File::open(&physical)
            .map_err(|error| error.to_string())?
            .take(remaining as u64 + 1)
            .read_to_end(&mut data)
            .map_err(|error| error.to_string())?;
        if data.len() > remaining {
            return Err("Extension exceeds 2 MiB".into());
        }
        *bytes += data.len();
        files.insert(name, data);
        Ok(())
    }
    let root = vc_platform::canonicalize(root).map_err(|error| error.to_string())?;
    if !root.is_dir() {
        return Err("Choose an extension folder".into());
    }
    let mut files = Files::new();
    visit(&root, Path::new(""), &mut Vec::new(), &mut files, &mut 0)?;
    Ok(files)
}

fn keys(value: &Value, accepted: &[&str], label: &str, errors: &mut Vec<String>) {
    if let Some(object) = value.as_object() {
        for key in object.keys() {
            if !accepted.contains(&key.as_str()) {
                errors.push(format!("Unknown {label} key: {key}"));
            }
        }
    } else {
        errors.push(format!("{label} must be an object"));
    }
}

fn values<'a>(contributes: &'a Value, kind: &str, errors: &mut Vec<String>) -> &'a [Value] {
    match contributes.get(kind) {
        None => &[],
        Some(items) => match items.as_array() {
            Some(items) => items,
            None => {
                errors.push(format!("{kind} must be an array"));
                &[]
            }
        },
    }
}

fn document(value: &Value, files: &Files) -> Result<Value, String> {
    let data = if let Some(path) = value.as_str() {
        if !relative(path) {
            return Err(format!(
                "Contribution file has a non-relative or escaping path: {path}"
            ));
        }
        let content = files
            .get(path)
            .ok_or_else(|| format!("Contribution file does not exist: {path}"))?;
        if content.len() > ITEM_LIMIT {
            return Err(format!("Contribution exceeds 64 KiB: {path}"));
        }
        serde_json::from_slice::<Value>(content).map_err(|error| format!("{path}: {error}"))?
    } else {
        value.clone()
    };
    if serde_json::to_vec(&data).is_ok_and(|bytes| bytes.len() > ITEM_LIMIT) {
        return Err("Contribution exceeds 64 KiB".into());
    }
    Ok(data)
}

fn text(value: &Value) -> Option<&str> {
    value
        .as_str()
        .filter(|item| !item.trim().is_empty() && !item.contains('\0'))
}

fn theme(value: &Value) -> Result<(), String> {
    if value["schema"] != "viscosity-theme/1"
        || !matches!(value["type"].as_str(), Some("dark" | "light"))
    {
        return Err("Theme must use viscosity-theme/1 and a light or dark type".into());
    }
    let ink: Value = serde_json::from_str(include_str!("../../../src/design/themes/ink.json"))
        .map_err(|error| error.to_string())?;
    for section in ["colors", "syntax", "terminal"] {
        let actual = value[section]
            .as_object()
            .ok_or_else(|| format!("Theme {section} must be an object"))?;
        let expected = ink[section]
            .as_object()
            .ok_or_else(|| "Missing built-in color schema".to_owned())?;
        for key in expected.keys() {
            let color = actual
                .get(key)
                .and_then(text)
                .ok_or_else(|| format!("Missing theme color {section}.{key}"))?;
            if !valid_color(color) {
                return Err(format!("Invalid theme color {section}.{key}"));
            }
        }
        if let Some(extra) = actual.keys().find(|key| !expected.contains_key(*key)) {
            return Err(format!("Unknown theme color {section}.{extra}"));
        }
    }
    if let Some(shape) = value.get("shape") {
        let shape = shape
            .as_object()
            .ok_or_else(|| "Theme shape must be an object".to_owned())?;
        for (key, val) in shape {
            let radius = val
                .as_str()
                .and_then(|value| value.strip_suffix("px"))
                .and_then(|value| value.parse::<f64>().ok());
            if !matches!(key.as_str(), "radius-1" | "radius-2")
                || !radius.is_some_and(|value| (0.0..=16.0).contains(&value))
            {
                return Err(format!("Invalid theme shape.{key}"));
            }
        }
    }
    if let Some(typography) = value.get("typography") {
        let typography = typography
            .as_object()
            .ok_or_else(|| "Theme typography must be an object".to_owned())?;
        for (key, val) in typography {
            if !matches!(key.as_str(), "display" | "prose")
                || !matches!(val.as_str(), Some("sans" | "serif"))
            {
                return Err(format!("Invalid theme typography.{key}"));
            }
        }
    }
    Ok(())
}

fn valid_color(value: &str) -> bool {
    if let Some(hex) = value.strip_prefix('#') {
        return matches!(hex.len(), 3 | 4 | 6 | 8)
            && hex.bytes().all(|byte| byte.is_ascii_hexdigit());
    }
    // Portable extension themes may also use CSS named colors and numeric color functions.
    value.bytes().all(|byte| byte.is_ascii_alphabetic())
        || [
            "rgb(", "rgba(", "hsl(", "hsla(", "oklch(", "oklab(", "color(",
        ]
        .iter()
        .any(|prefix| {
            value.starts_with(prefix)
                && value.ends_with(')')
                && value[prefix.len()..value.len() - 1]
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b" ,./%+-".contains(&byte))
        })
}

fn contribution_documents(
    kind: &str,
    items: &[Value],
    files: &Files,
    errors: &mut Vec<String>,
) -> Vec<Value> {
    let mut ids = BTreeSet::new();
    let mut results = Vec::new();
    for (index, value) in items.iter().enumerate() {
        let result = (|| {
            let item = document(value, files)?;
            let id = text(&item["id"]).ok_or_else(|| format!("{kind} contribution needs an id"))?;
            if !ids.insert(id.to_owned()) {
                return Err(format!("Duplicate {kind} ID: {id}"));
            }
            if text(&item["name"]).is_none() {
                return Err(format!("{kind} contribution needs a name"));
            }
            if kind == "themes" {
                if matches!(
                    id,
                    "auto"
                        | "ink"
                        | "paper"
                        | "mono-light"
                        | "mono-dark"
                        | "clay"
                        | "clay-dark"
                        | "femboy"
                        | "femboy-night"
                ) {
                    return Err(format!("Theme ID collides with a built-in: {id}"));
                }
                theme(&item)?;
            } else {
                if matches!(id, "default" | "femboy") {
                    return Err(format!("Voice ID collides with a built-in: {id}"));
                }
                if item["schema"] != "viscosity-voice/1"
                    || !item["strings"]
                        .as_object()
                        .is_some_and(|strings| strings.values().all(Value::is_string))
                {
                    return Err("Voice must use viscosity-voice/1 and contain string values".into());
                }
            }
            Ok(item)
        })();
        match result {
            Ok(item) => results.push(item),
            Err(error) => errors.push(format!("{kind}[{index}]: {error}")),
        }
    }
    results
}

fn manifest(value: Value, files: &Files, errors: &mut Vec<String>) -> Option<ExtensionManifest> {
    keys(
        &value,
        &[
            "apiVersion",
            "id",
            "name",
            "version",
            "description",
            "author",
            "permissions",
            "contributes",
        ],
        "manifest",
        errors,
    );
    if value["apiVersion"].as_u64() != Some(1) {
        errors.push("apiVersion must be 1".into());
    }
    if !value["id"].as_str().is_some_and(valid_id) {
        errors.push("Extension id must be lowercase publisher.name".into());
    }
    if !value["version"]
        .as_str()
        .is_some_and(|item| semver::Version::parse(item).is_ok())
    {
        errors.push("Extension version must be semver".into());
    }
    let contribution = &value["contributes"];
    keys(
        contribution,
        &[
            "themes",
            "voices",
            "workflows",
            "keybindings",
            "environmentTemplates",
            "acpAgents",
            "commands",
        ],
        "contribution",
        errors,
    );
    let themes = contribution_documents(
        "themes",
        values(contribution, "themes", errors),
        files,
        errors,
    );
    let voices = contribution_documents(
        "voices",
        values(contribution, "voices", errors),
        files,
        errors,
    );
    let work = values(contribution, "workflows", errors).to_vec();
    let profiles = values(contribution, "environmentTemplates", errors).to_vec();
    let acp = values(contribution, "acpAgents", errors).to_vec();
    let commands = values(contribution, "commands", errors);
    let parsed = serde_json::from_value::<Vec<ExtensionCommand>>(Value::Array(commands.to_vec()))
        .unwrap_or_else(|reason| {
            errors.push(format!("Invalid command contribution: {reason}"));
            Vec::new()
        });
    if !value.is_object() {
        return None;
    }
    let mut cleaned = value.clone();
    cleaned["contributes"] = serde_json::json!({
        "themes":themes,"voices":voices,"workflows":work,"environmentTemplates":profiles,"acpAgents":acp,
        "commands":parsed,"keybindings":contribution.get("keybindings").cloned().unwrap_or_else(|| serde_json::json!({})),
    });
    let result: ExtensionManifest = match serde_json::from_value(cleaned) {
        Ok(result) => result,
        Err(error) => {
            errors.push(format!("Invalid manifest fields: {error}"));
            return None;
        }
    };
    if text(&Value::String(result.name.clone())).is_none() {
        errors.push("Extension name is required".into());
    }
    if !result
        .permissions
        .iter()
        .all(|value| matches!(value.as_str(), "process" | "network"))
        || result.permissions.iter().collect::<BTreeSet<_>>().len() != result.permissions.len()
    {
        errors.push("Permissions must be unique process or network entries".into());
    }
    let permission = |kind: &str| {
        result
            .permissions
            .iter()
            .any(|permission| permission == kind)
    };
    if !result.contributes.acp_agents.is_empty() && !permission("process") {
        errors.push("ACP agents require process permission".into());
    }
    if let Err(error) = vc_agents::adapters::acp::custom_agents(&Value::Array(
        result.contributes.acp_agents.clone(),
    )) {
        errors.push(error.message);
    }
    if !result.contributes.environment_templates.is_empty()
        && let Err(error) = super::tasks::profiles(Value::Array(
            result.contributes.environment_templates.clone(),
        ))
    {
        errors.push(format!("Invalid environment template: {}", error.message));
    }
    for item in &result.contributes.workflows {
        if text(&item["id"]).is_none()
            || text(&item["name"]).is_none()
            || text(&item["goalTemplate"]).is_none()
            || !item["variables"].is_array()
            || serde_json::from_value::<Crew>(item["crew"].clone()).is_err()
            || serde_json::from_value::<MissionOptions>(item["options"].clone()).is_err()
        {
            errors.push("Workflow contributions require id, name, goalTemplate, variables, crew and options".into());
        }
    }
    let mut seen = BTreeSet::new();
    for command in &result.contributes.commands {
        let reserved = [
            "view",
            "workspace",
            "editor",
            "terminal",
            "agents",
            "tasks",
            "missions",
            "git",
            "index",
            "health",
            "workflows",
            "extensions",
            "intelligence",
            "settings",
            "appearance",
            "search",
            "remote",
            "file",
            "files",
            "panel",
            "notifications",
            "toast",
            "share",
            "checkpoints",
            "lsp",
            "arena",
            "stats",
            "themes",
            "timeline",
            "environments",
            "palette",
            "explorer",
            "sourceControl",
            "window",
            "stack",
            "background",
        ];
        if command.id.is_empty()
            || !command
                .id
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
            || !seen.insert(&command.id)
            || reserved.contains(&command.id.split('.').next().unwrap_or(""))
        {
            errors.push(format!(
                "Duplicate, invalid or built-in command ID: {}",
                command.id
            ));
        }
        if command.title.trim().is_empty() || command.category.trim().is_empty() {
            errors.push(format!("Command {} needs a title and category", command.id));
        }
        match &command.run {
            ExtensionAction::Task { argv } => {
                if !permission("process") {
                    errors.push(format!(
                        "Task command {} requires process permission",
                        command.id
                    ));
                }
                if argv.first().is_none_or(|item| item.trim().is_empty())
                    || argv.iter().any(|arg| arg.contains('\0'))
                {
                    errors.push(format!(
                        "Task command {} needs an argument vector",
                        command.id
                    ));
                }
            }
            ExtensionAction::OpenUrl { url } => {
                if !permission("network") {
                    errors.push(format!(
                        "URL command {} requires network permission",
                        command.id
                    ));
                }
                if !url::Url::parse(url).is_ok_and(|url| {
                    url.scheme() == "https"
                        && url.host().is_some()
                        && url.username().is_empty()
                        && url.password().is_none()
                }) {
                    errors.push(format!(
                        "URL command {} needs an HTTPS URL without credentials",
                        command.id
                    ));
                }
            }
            ExtensionAction::AgentPrompt { template } if template.trim().is_empty() => errors.push(
                format!("Agent prompt command {} has an empty template", command.id),
            ),
            _ => {}
        }
    }
    for (key, chord) in &result.contributes.keybindings {
        if key.trim().is_empty() || chord.trim().is_empty() {
            errors.push("Keybindings need a command ID and chord".into());
        }
    }
    Some(result)
}

pub(super) fn inspect(folder: &Path) -> Snapshot {
    let mut errors = Vec::new();
    let files = match collect(folder) {
        Ok(files) => files,
        Err(error) => {
            errors.push(error);
            Default::default()
        }
    };
    let normalized = if let Some(source) = files.get(MANIFEST) {
        match serde_json::from_slice::<Value>(source) {
            Ok(value) => manifest(value, &files, &mut errors),
            Err(error) => {
                errors.push(format!("Invalid {MANIFEST}: {error}"));
                None
            }
        }
    } else {
        if errors.is_empty() {
            errors.push(format!("Missing {MANIFEST}"));
        }
        None
    };
    let fingerprint = if errors.is_empty() {
        let mut digest = Sha256::new();
        for (name, content) in &files {
            digest.update(name.len().to_le_bytes());
            digest.update(name.as_bytes());
            digest.update(content.len().to_le_bytes());
            digest.update(content);
        }
        Some(hex::encode(digest.finalize()))
    } else {
        None
    };
    Snapshot {
        inspection: ExtensionInspection {
            manifest: normalized,
            errors,
            fingerprint,
        },
        files,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::fs;

    fn base() -> Value {
        json!({"apiVersion":1,"id":"fixture.sample","name":"Fixture","version":"1.0.0","permissions":[],"contributes":{}})
    }

    fn reject(mut value: Value, path: &[&str], bad: Value, expected: &str) {
        let folder = tempfile::tempdir().unwrap();
        let mut field = &mut value;
        for key in path {
            field = &mut field[*key];
        }
        *field = bad;
        fs::write(folder.path().join(MANIFEST), value.to_string()).unwrap();
        let result = inspect(folder.path());
        assert!(result.inspection.fingerprint.is_none());
        assert!(
            result
                .inspection
                .errors
                .iter()
                .any(|text| text.contains(expected)),
            "{expected}: {:?}",
            result.inspection.errors
        );
    }

    #[test]
    fn rejects_invalid_manifests_contributions_and_paths() {
        for (path, value, reason) in [
            (vec!["apiVersion"], json!(2), "apiVersion"),
            (vec!["id"], json!("Fixture"), "publisher.name"),
            (vec!["version"], json!("1"), "semver"),
            (vec!["unknown"], json!(true), "Unknown manifest key"),
            (
                vec!["contributes", "unknown"],
                json!([]),
                "Unknown contribution",
            ),
            (
                vec!["contributes", "themes"],
                json!(["../outside.json"]),
                "escaping path",
            ),
            (
                vec!["contributes", "themes"],
                json!(["/absolute.json"]),
                "escaping path",
            ),
            (
                vec!["contributes", "voices"],
                json!([{"id":"default","name":"Fake"}]),
                "collides with a built-in",
            ),
            (
                vec!["contributes", "commands"],
                json!([{"id":"editor.open","title":"Hi","category":"Fixture","run":{"type":"agentPrompt","template":"Hi"}}]),
                "built-in command ID",
            ),
            (
                vec!["contributes", "commands"],
                json!([{"id":"fixture.sample.task","title":"Task","category":"Fixture","run":{"type":"task","argv":["node"]}}]),
                "requires process permission",
            ),
            (
                vec!["contributes", "commands"],
                json!([{"id":"fixture.sample.url","title":"Url","category":"Fixture","run":{"type":"openUrl","url":"http://example.com"}}]),
                "requires network permission",
            ),
            (
                vec!["contributes", "acpAgents"],
                json!([{"id":"sample","name":"Sample","command":"sample","args":[]}]),
                "ACP agents require process",
            ),
            (
                vec!["permissions"],
                json!(["network", "network"]),
                "unique process or network",
            ),
        ] {
            reject(base(), &path, value, reason);
        }
    }

    #[test]
    fn enforces_snapshot_and_document_limits() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        let mut value = base();
        value["contributes"]["themes"] = json!(["big.json"]);
        fs::write(root.join(MANIFEST), value.to_string()).unwrap();
        fs::write(root.join("big.json"), vec![b' '; ITEM_LIMIT + 1]).unwrap();
        assert!(
            inspect(root)
                .inspection
                .errors
                .iter()
                .any(|item| item.contains("64 KiB"))
        );
        fs::write(root.join("big.json"), vec![b' '; MAX_BYTES + 1]).unwrap();
        assert!(
            inspect(root)
                .inspection
                .errors
                .iter()
                .any(|item| item.contains("2 MiB"))
        );
        fs::remove_file(root.join("big.json")).unwrap();
        for id in 0..MAX_FILES {
            fs::write(root.join(format!("f{id}")), []).unwrap();
        }
        assert!(
            inspect(root)
                .inspection
                .errors
                .iter()
                .any(|item| item.contains("200 files"))
        );
    }

    #[cfg(unix)]
    #[test]
    fn refuses_symlink_escape() {
        let folder = tempfile::tempdir().unwrap();
        let outside = tempfile::NamedTempFile::new().unwrap();
        fs::write(folder.path().join(MANIFEST), base().to_string()).unwrap();
        std::os::unix::fs::symlink(outside.path(), folder.path().join("escape")).unwrap();
        let result = inspect(folder.path());
        assert!(
            result
                .inspection
                .errors
                .iter()
                .any(|item| item.contains("escapes the extension folder"))
        );
        assert!(result.inspection.fingerprint.is_none());
    }
}
