use serde::Deserialize;
use std::{
    collections::BTreeMap,
    ffi::OsStr,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Override {
    pub command: String,
    pub args: Vec<String>,
    #[serde(default)]
    pub disabled: bool,
}

#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct ServerSpec {
    pub command: String,
    pub args: Vec<String>,
}

pub const LANGUAGES: &[&str] = &[
    "rust",
    "typescript",
    "typescriptreact",
    "javascript",
    "javascriptreact",
    "python",
    "go",
    "c",
    "cpp",
];

pub fn spec(language: &str, overrides: &BTreeMap<String, Override>) -> Option<(ServerSpec, bool)> {
    if let Some(custom) = overrides.get(language) {
        return Some((
            ServerSpec {
                command: custom.command.clone(),
                args: custom.args.clone(),
            },
            custom.disabled,
        ));
    }
    let (command, args): (_, &[_]) = match language {
        "rust" => ("rust-analyzer", &[]),
        "typescript" | "typescriptreact" | "javascript" | "javascriptreact" => {
            ("typescript-language-server", &["--stdio"])
        }
        "python" if executable("pyright-langserver").is_none() => ("pylsp", &[]),
        "python" => ("pyright-langserver", &["--stdio"]),
        "go" => ("gopls", &[]),
        "c" | "cpp" => ("clangd", &[]),
        _ => return None,
    };
    Some((
        ServerSpec {
            command: command.into(),
            args: args.iter().map(|arg| (*arg).into()).collect(),
        },
        false,
    ))
}

pub fn executable(command: &str) -> Option<PathBuf> {
    let path = Path::new(command);
    if path.is_absolute() {
        return executable_file(path).then(|| path.to_owned());
    }
    // Do not resolve relative paths against the host or workspace directory.
    if path.components().count() != 1 || matches!(command, "" | "." | "..") {
        return None;
    }
    let suffixes = if cfg!(windows) && path.extension().is_none() {
        &[".exe", ".com"][..]
    } else {
        &[""][..]
    };
    std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
        .filter(|dir| dir.is_absolute())
        .flat_map(|dir| {
            suffixes.iter().map(move |suffix| {
                let mut file = OsStr::new(command).to_os_string();
                file.push(suffix);
                dir.join(file)
            })
        })
        .find(|path| executable_file(path))
}

fn executable_file(path: &Path) -> bool {
    let Ok(metadata) = path.metadata() else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        metadata.is_file() && metadata.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    metadata.is_file()
}
