#![deny(unsafe_code)]

mod process;
pub use process::{TreeChild, limit_memory, raw_command, spawn_tree, terminate_owned};

#[cfg(target_os = "linux")]
#[allow(unsafe_code)]
mod limits;

#[cfg(windows)]
#[allow(unsafe_code)]
pub mod windows_process;

use std::{
    env,
    ffi::{OsStr, OsString},
    io,
    path::{Path, PathBuf},
    process::Command,
};

pub use dunce::canonicalize;
#[cfg(windows)]
use std::fs;

/// Rebuild native separators, retaining verbatim prefixes when Windows requires them.
pub fn native_path(path: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        dunce::simplified(path).components().collect()
    }
    #[cfg(not(windows))]
    path.to_owned()
}

/// Compares filesystem identities after resolving aliases such as Windows 8.3 names.
pub fn paths_equal(left: &Path, right: &Path) -> bool {
    if left == right {
        return true;
    }
    let normalized = |path: &Path| canonicalize(path).unwrap_or_else(|_| native_path(path));
    let (left, right) = (normalized(left), normalized(right));
    #[cfg(windows)]
    if let (Some(left), Some(right)) = (left.to_str(), right.to_str()) {
        return left.to_lowercase() == right.to_lowercase();
    }
    left == right
}

/// The part of `path` below `base`, compared lexically component by component (no file
/// system access). On Windows the comparison ignores case and a removable `\\?\` prefix,
/// and both separators count, as the file system does. `None` when `path` is not `base` or
/// below it; a `..` in the remainder is kept (see [`path_within`]).
pub fn relative_to(path: &Path, base: &Path) -> Option<PathBuf> {
    #[cfg(windows)]
    let (path, base) = (dunce::simplified(path), dunce::simplified(base));
    let mut rest = path.components();
    for expected in base.components() {
        if !same_component(rest.next()?, expected) {
            return None;
        }
    }
    Some(rest.as_path().to_path_buf())
}

/// Whether `path` is `base` or below it without climbing out through `..`; see
/// [`relative_to`]. Use on paths that are already resolved, or as a lexical pre-check.
pub fn path_within(path: &Path, base: &Path) -> bool {
    relative_to(path, base).is_some_and(|rest| {
        rest.components()
            .all(|component| !matches!(component, std::path::Component::ParentDir))
    })
}

fn same_component(left: std::path::Component<'_>, right: std::path::Component<'_>) -> bool {
    #[cfg(windows)]
    {
        left.as_os_str().to_string_lossy().to_lowercase()
            == right.as_os_str().to_string_lossy().to_lowercase()
    }
    #[cfg(not(windows))]
    {
        left == right
    }
}

pub fn is_executable(path: &Path) -> bool {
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

pub fn find_program(program: &Path, cwd: &Path, search: Option<&OsStr>) -> Option<PathBuf> {
    if program.as_os_str().is_empty() || program == Path::new(".") || program == Path::new("..") {
        return None;
    }
    if program.is_absolute() || program.components().count() > 1 {
        return executable_candidate(cwd.join(program));
    }
    search
        .into_iter()
        .flat_map(env::split_paths)
        .find_map(|dir| executable_candidate(cwd.join(dir).join(program)))
}

pub fn executable_candidate(path: PathBuf) -> Option<PathBuf> {
    #[cfg(windows)]
    if path.extension().is_none() {
        let extensions = env::var("PATHEXT").unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".into());
        return extensions
            .split(';')
            .filter_map(|extension| {
                let extension = extension.trim().strip_prefix('.')?;
                matches!(
                    extension.to_ascii_lowercase().as_str(),
                    "exe" | "com" | "cmd" | "bat"
                )
                .then(|| path.with_extension(extension))
            })
            .find(|candidate| is_executable(candidate));
    }
    is_executable(&path).then_some(path)
}

pub struct Launch {
    pub program: PathBuf,
    pub prefix: Vec<OsString>,
}

pub fn launch(program: &Path, search: Option<&OsStr>) -> io::Result<Launch> {
    #[cfg(windows)]
    if program
        .extension()
        .and_then(OsStr::to_str)
        .is_some_and(|extension| matches!(extension.to_ascii_lowercase().as_str(), "cmd" | "bat"))
    {
        return npm_shim(program, search);
    }
    let _ = search;
    Ok(Launch {
        program: native_path(program),
        prefix: Vec::new(),
    })
}

pub fn command(program: &Path) -> io::Result<Command> {
    let path = env::var_os("PATH");
    command_in(program, &env::current_dir()?, path.as_deref())
}

pub fn command_in(program: &Path, cwd: &Path, search: Option<&OsStr>) -> io::Result<Command> {
    let resolved = find_program(program, cwd, search).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            format!("Program not found: {}", program.display()),
        )
    })?;
    let Launch { program, prefix } = launch(&resolved, search)?;
    let mut command = raw_command(program);
    command.args(prefix);
    Ok(command)
}

#[cfg(windows)]
fn npm_shim(shim: &Path, search: Option<&OsStr>) -> io::Result<Launch> {
    use std::io::Read;
    let unsupported = || {
        io::Error::new(
            io::ErrorKind::Unsupported,
            "Unsupported Windows command shim. Select the underlying executable or interpreter and script directly.",
        )
    };
    let parent = shim.parent().ok_or_else(unsupported)?;
    if let Some(stem) = shim.file_stem().and_then(OsStr::to_str)
        && matches!(stem.to_ascii_lowercase().as_str(), "npm" | "npx")
    {
        let tool = stem.to_ascii_lowercase();
        let cli = parent
            .join("node_modules/npm/bin")
            .join(format!("{tool}-cli.js"));
        let node = parent.join("node.exe");
        if cli.is_file() && is_executable(&node) {
            return Ok(Launch {
                program: node,
                prefix: vec![canonicalize(cli)?.into_os_string()],
            });
        }
    }
    let mut source = String::new();
    fs::File::open(shim)?
        .take(16 * 1024)
        .read_to_string(&mut source)?;
    // npm/cmd-shim emits SET dp0=%~dp0 and an explicit final target with %*.
    // Treat the file as data. Never evaluate it or interpolate user arguments into cmd.exe.
    if !source
        .lines()
        .any(|line| line.trim().eq_ignore_ascii_case("SET dp0=%~dp0"))
    {
        return Err(unsupported());
    }
    let (line, relative) = source
        .lines()
        .rev()
        .find_map(|line| {
            if !line.trim_end().ends_with(" %*") {
                return None;
            }
            let (_, target) = line.split_once("\"%dp0%")?;
            let (relative, suffix) = target.split_once('"')?;
            (suffix.trim() == "%*").then_some((line, relative.trim_start_matches(['/', '\\'])))
        })
        .ok_or_else(unsupported)?;
    if relative.is_empty()
        || relative.contains(['%', '!', '\r', '\n'])
        || Path::new(relative).is_absolute()
    {
        return Err(unsupported());
    }
    let payload = canonicalize(parent.join(relative))?;
    let prefix = line.split_once("\"%dp0%").map_or("", |(prefix, _)| prefix);
    if prefix.trim().is_empty() || prefix.trim().ends_with("&") {
        if !is_executable(&payload)
            || !payload
                .extension()
                .and_then(OsStr::to_str)
                .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
        {
            return Err(unsupported());
        }
        return Ok(Launch {
            program: payload,
            prefix: Vec::new(),
        });
    }
    if !source
        .lines()
        .any(|line| line.trim().eq_ignore_ascii_case("SET \"_prog=node\""))
        || !prefix.trim_end().ends_with("\"%_prog%\"")
        || !payload.is_file()
    {
        return Err(unsupported());
    }
    let node = parent.join("node.exe");
    let interpreter = if is_executable(&node) {
        node
    } else {
        find_program(Path::new("node.exe"), parent, search).ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                "Node.js was not found for the npm shim",
            )
        })?
    };
    Ok(Launch {
        program: interpreter,
        prefix: vec![payload.into_os_string()],
    })
}

#[cfg(test)]
mod path_tests {
    use super::*;

    #[test]
    fn containment_is_by_whole_components_and_refuses_climbing_out() {
        let base = Path::new("/work/project");
        assert_eq!(
            relative_to(Path::new("/work/project/src/a.rs"), base),
            Some(PathBuf::from("src/a.rs"))
        );
        assert_eq!(relative_to(base, base), Some(PathBuf::new()));
        assert!(path_within(Path::new("/work/project/src"), base));
        assert!(!path_within(Path::new("/work/projectile/a.rs"), base));
        assert!(!path_within(Path::new("/work/project/../secret"), base));
        assert!(!path_within(Path::new("/work"), base));
        #[cfg(not(windows))]
        assert!(!path_within(Path::new("/work/Project/a.rs"), base));
    }

    #[cfg(windows)]
    #[test]
    fn windows_containment_ignores_case_separators_and_the_verbatim_prefix() {
        let base = Path::new(r"C:\Users\Runner\Work");
        for path in [
            r"C:\Users\Runner\Work\.git\config",
            r"c:\users\runner\work\.git\config",
            r"C:/Users/Runner/Work/.git/config",
            r"\\?\C:\Users\Runner\Work\.git\config",
            r"C:\USERS\RUNNER\WORK\.GIT\CONFIG",
        ] {
            let rest = relative_to(Path::new(path), base).unwrap_or_else(|| panic!("{path}"));
            assert_eq!(
                rest.to_string_lossy().to_lowercase().replace('/', "\\"),
                r".git\config",
                "{path}"
            );
            assert!(path_within(Path::new(path), base), "{path}");
        }
        assert!(path_within(Path::new(r"\\?\c:\users\runner\work"), base));
        for path in [
            r"C:\Users\Runner\Workspace\a.txt",
            r"D:\Users\Runner\Work\a.txt",
            r"C:\Users\Runner\Work\..\secret.txt",
            r"\\server\share\Users\Runner\Work",
        ] {
            assert!(!path_within(Path::new(path), base), "{path}");
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn npm_shim_passes_literal_arguments_to_installed_node() {
        let Some(search) = env::var_os("PATH") else {
            return;
        };
        let cwd = env::current_dir().unwrap();
        if find_program(Path::new("node.exe"), &cwd, Some(&search)).is_none() {
            eprintln!("Node.js is optional outside the Windows workflow");
            return;
        }
        let temp = tempfile::tempdir().unwrap();
        let shim = temp.path().join("tool.bat");
        fs::write(
            temp.path().join("tool.js"),
            "console.log(JSON.stringify(process.argv.slice(2)));",
        )
        .unwrap();
        fs::write(&shim, "@ECHO off\r\nSET dp0=%~dp0\r\nSET \"_prog=node\"\r\n\"%_prog%\" \"%dp0%\\tool.js\" %*\r\n").unwrap();
        let output = command(&shim)
            .unwrap()
            .args(["literal %PATH%", "quoted \"text\""])
            .output()
            .unwrap();
        assert!(output.status.success());
        assert_eq!(
            String::from_utf8_lossy(&output.stdout).trim(),
            r#"["literal %PATH%","quoted \"text\""]"#
        );
    }

    #[test]
    fn pathext_finds_npm_shim_and_keeps_arguments_opaque() {
        let dir = tempfile::tempdir().unwrap();
        let shim = dir.path().join("demo.cmd");
        let node = dir.path().join("node.exe");
        let payload = dir.path().join("demo.js");
        fs::write(&node, b"fixture interpreter").unwrap();
        fs::write(&payload, b"// fixture").unwrap();
        fs::write(&shim, "@ECHO off\r\nSET dp0=%~dp0\r\nSET \"_prog=node\"\r\n\"%_prog%\" \"%dp0%\\demo.js\" %*\r\n").unwrap();

        let path = env::join_paths([dir.path()]).unwrap();
        let found = find_program(Path::new("demo"), dir.path(), Some(&path)).unwrap();
        // PATHEXT supplies the extension spelling. Windows can open the same shim.
        assert!(paths_equal(&found, &shim));
        assert_eq!(fs::read(&found).unwrap(), fs::read(&shim).unwrap());
        let launch = launch(&shim, Some(&path)).unwrap();
        assert_eq!(launch.program, node);
        assert_eq!(launch.prefix, [canonicalize(payload).unwrap().as_os_str()]);
        let mut command = command(&shim).unwrap();
        command.arg("argument with spaces and % text");
        assert_eq!(
            command.get_args().last(),
            Some(OsStr::new("argument with spaces and % text"))
        );
        fs::write(&shim, "@echo off\r\necho unrelated").unwrap();
        assert_eq!(
            super::launch(&shim, Some(&path)).err().unwrap().kind(),
            io::ErrorKind::Unsupported
        );
    }
}
