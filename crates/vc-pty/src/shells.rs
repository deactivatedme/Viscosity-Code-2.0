use std::{
    collections::HashSet,
    env,
    ffi::OsStr,
    fs,
    path::{Path, PathBuf},
};
use vc_protocol::ShellInfo;

pub fn detect_shells() -> Vec<ShellInfo> {
    let mut seen = HashSet::new();
    let mut ids = HashSet::new();
    let shells = candidates().into_iter().filter_map(|(path, label, args)| {
        if !is_executable(&path) || !seen.insert(path.canonicalize().ok()?) {
            return None;
        }
        let path_text = path.to_str()?.to_owned();
        let name = label.unwrap_or_else(|| {
            path.file_name()
                .and_then(OsStr::to_str)
                .unwrap_or(&path_text)
                .to_owned()
        });
        let mut id = name.clone();
        let mut suffix = 2;
        while !ids.insert(id.clone()) {
            id = format!("{name}-{suffix}");
            suffix += 1;
        }
        Some(ShellInfo {
            id,
            name,
            path: path_text,
            args,
            is_default: false,
        })
    });
    let mut shells: Vec<_> = shells.collect();
    if let Some(shell) = shells.first_mut() {
        shell.is_default = true;
    }
    shells
}

type Candidate = (PathBuf, Option<String>, Vec<String>);

#[cfg(unix)]
fn candidates() -> Vec<Candidate> {
    let shell = env::var_os("SHELL").map(PathBuf::from);
    let list = match fs::read_to_string("/etc/shells") {
        Ok(list) => list,
        Err(error) => {
            tracing::debug!(%error, "Cannot read /etc/shells");
            String::new()
        }
    };
    shell
        .into_iter()
        .chain(list.lines().filter_map(|line| {
            let path = Path::new(line.split('#').next()?.trim());
            path.is_absolute().then(|| path.to_owned())
        }))
        .map(|path| {
            let login = matches!(
                path.file_name().and_then(OsStr::to_str),
                Some("bash" | "zsh" | "fish")
            );
            let args = if login { vec!["-l".into()] } else { Vec::new() };
            (path, None, args)
        })
        .collect()
}

#[cfg(windows)]
fn candidates() -> Vec<Candidate> {
    let system = env::var_os("SystemRoot").map(PathBuf::from);
    let programs = env::var_os("ProgramFiles").map(PathBuf::from);
    let paths = env::var_os("PATH");
    let pwsh =
        find_program(Path::new("pwsh.exe"), Path::new("."), paths.as_deref()).or_else(|| {
            programs
                .as_ref()
                .map(|path| path.join("PowerShell/7/pwsh.exe"))
        });
    let powershell = system
        .as_ref()
        .map(|path| path.join("System32/WindowsPowerShell/v1.0/powershell.exe"));
    let cmd = env::var_os("ComSpec")
        .map(PathBuf::from)
        .filter(|path| is_executable(path))
        .or_else(|| find_program(Path::new("cmd.exe"), Path::new("."), paths.as_deref()))
        .or_else(|| system.as_ref().map(|path| path.join("System32/cmd.exe")));
    let bash = programs.map(|path| path.join("Git/bin/bash.exe"));
    [
        (pwsh, "PowerShell 7", &["-NoLogo"][..]),
        (powershell, "Windows PowerShell", &["-NoLogo"]),
        (cmd, "Command Prompt", &[]),
        (bash, "Git Bash", &["--login", "-i"]),
    ]
    .into_iter()
    .filter_map(|(path, name, args)| {
        Some((
            path?,
            Some(name.into()),
            args.iter().map(|arg| (*arg).into()).collect(),
        ))
    })
    .collect()
}

pub(crate) fn find_program(program: &Path, cwd: &Path, search: Option<&OsStr>) -> Option<PathBuf> {
    if program.is_absolute() || program.components().count() > 1 {
        return executable_candidate(cwd.join(program));
    }
    search
        .into_iter()
        .flat_map(env::split_paths)
        .find_map(|dir| executable_candidate(cwd.join(dir).join(program)))
}

fn executable_candidate(path: PathBuf) -> Option<PathBuf> {
    if is_executable(&path) {
        return Some(path);
    }
    #[cfg(windows)]
    if path.extension().is_none() {
        let exe = path.with_extension("exe");
        if is_executable(&exe) {
            return Some(exe);
        }
    }
    None
}

fn is_executable(path: &Path) -> bool {
    let Ok(metadata) = fs::metadata(path) else {
        return false;
    };
    if !metadata.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        metadata.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    true
}

#[cfg(all(test, windows))]
mod windows_tests {
    #[test]
    fn prefers_installed_powershell() {
        let shells = super::detect_shells();
        assert_eq!(
            shells.iter().filter(|shell| shell.is_default).count(),
            usize::from(!shells.is_empty())
        );
        if let Some(shell) = shells.iter().find(|shell| shell.name == "PowerShell 7") {
            assert!(shell.is_default);
            assert_eq!(shell.args, ["-NoLogo"]);
        } else if let Some(shell) = shells
            .iter()
            .find(|shell| shell.name == "Windows PowerShell")
        {
            assert!(shell.is_default);
        }
    }
}
