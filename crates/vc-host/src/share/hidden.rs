//! Files hidden from Codeshare guests. For a guest these paths do not exist: requests
//! that name them fail with `not_found`, and results and events that mention them are
//! filtered before they leave the host. See docs/SECURITY.md (Codeshare).

use std::path::{Component, Path, PathBuf};

use globset::{GlobBuilder, GlobSet, GlobSetBuilder};
use serde_json::Value;
use vc_protocol::RpcError;

/// Used when neither `share.start` nor the `share.hiddenFromGuests` setting gives a list.
pub const DEFAULT_HIDDEN: &[&str] = &[
    ".git/**",
    ".env",
    ".env.*",
    "**/.env",
    "**/.env.*",
    "*.pem",
    "*.key",
    "*.p12",
    "*.pfx",
    "id_rsa*",
    "id_ed25519*",
    "**/.aws/**",
    "**/.ssh/**",
    "**/.npmrc",
    "**/.netrc",
    "**/secrets.*",
];

/// Always hidden, whatever the owner lists: repository internals (`.git/config` can hold
/// tokens in remote URLs), including nested repositories and submodules.
const ALWAYS: &[&str] = &[".git", ".git/**"];

const MAX_PATTERNS: usize = 200;
const MAX_PATTERN_LEN: usize = 512;

/// Marker that replaces withheld diff content.
pub const WITHHELD: &str = "Viscosity Code: this file is hidden from Codeshare guests.";

pub struct Hidden {
    patterns: Vec<String>,
    set: GlobSet,
}

impl std::fmt::Debug for Hidden {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Hidden")
            .field("patterns", &self.patterns)
            .finish()
    }
}

/// Glob semantics (gitignore-like): `*` and `?` stay within one path segment and `**`
/// spans segments. A pattern without `/` matches a file or directory name at any depth;
/// a pattern with `/` matches the path relative to the shared root (a leading `/` is
/// allowed). A hidden directory hides everything below it.
fn expand(pattern: &str) -> Vec<String> {
    let anchored = pattern.trim_start_matches('/');
    let mut globs = Vec::new();
    let mut push = |glob: String| {
        if let Some(prefix) = glob.strip_suffix("/**")
            && !prefix.is_empty()
        {
            globs.push(prefix.to_owned());
        }
        globs.push(glob);
    };
    if anchored.contains('/') {
        push(anchored.to_owned());
    } else {
        push(format!("**/{anchored}"));
    }
    globs
}

impl Hidden {
    pub fn new(patterns: &[String], case_insensitive: bool) -> Result<Self, RpcError> {
        if patterns.len() > MAX_PATTERNS {
            return Err(RpcError::invalid_params(format!(
                "The hidden-files list allows at most {MAX_PATTERNS} patterns"
            )));
        }
        let mut cleaned = Vec::new();
        for pattern in patterns {
            let pattern = pattern.trim().replace('\\', "/");
            if pattern.is_empty() {
                continue;
            }
            if pattern.len() > MAX_PATTERN_LEN || pattern.contains('\0') {
                return Err(RpcError::invalid_params(
                    "A hidden-files pattern is too long",
                ));
            }
            if !cleaned.contains(&pattern) {
                cleaned.push(pattern);
            }
        }
        let mut builder = GlobSetBuilder::new();
        let always = ALWAYS.iter().map(|text| (*text).to_owned());
        for pattern in cleaned.iter().cloned().chain(always) {
            for glob in expand(&pattern) {
                let glob = GlobBuilder::new(&glob)
                    .literal_separator(true)
                    .case_insensitive(case_insensitive)
                    .backslash_escape(false)
                    .build()
                    .map_err(|error| {
                        RpcError::invalid_params(format!(
                            "Hidden-files pattern {pattern} is not valid: {error}"
                        ))
                    })?;
                builder.add(glob);
            }
        }
        let set = builder
            .build()
            .map_err(|error| RpcError::invalid_params(error.to_string()))?;
        Ok(Self {
            patterns: cleaned,
            set,
        })
    }

    /// Case-insensitive where the usual file systems are (Windows, macOS).
    pub fn for_platform(patterns: &[String]) -> Result<Self, RpcError> {
        Self::new(patterns, cfg!(any(windows, target_os = "macos")))
    }

    pub fn patterns(&self) -> &[String] {
        &self.patterns
    }

    /// Whether a root-relative path, or any directory above it, is hidden.
    pub fn is_hidden_relative(&self, relative: &Path) -> bool {
        let mut prefix = String::new();
        for component in relative.components() {
            let Component::Normal(part) = component else {
                continue;
            };
            if !prefix.is_empty() {
                prefix.push('/');
            }
            prefix.push_str(&part.to_string_lossy());
            if self.set.is_match(&prefix) {
                return true;
            }
        }
        false
    }

    /// Whether an absolute path below `root` is hidden. Paths outside `root` are not
    /// this filter's concern (the scope check refuses them).
    pub fn is_hidden(&self, root: &Path, path: &Path) -> bool {
        strip_root(root, path).is_some_and(|relative| self.is_hidden_relative(&relative))
    }

    /// The lexical path and, when it exists, its resolved target (symlinks followed).
    pub fn is_hidden_resolving(&self, root: &Path, path: &Path) -> bool {
        if self.is_hidden(root, path) {
            return true;
        }
        vc_platform::canonicalize(path).is_ok_and(|resolved| self.is_hidden(root, &resolved))
    }

    /// A string that is absolute (under `root`) or relative to `root`.
    pub fn is_hidden_text(&self, root: &Path, text: &str) -> bool {
        let path = Path::new(text);
        if path.is_absolute() {
            self.is_hidden(root, path)
        } else {
            self.is_hidden_relative(path)
        }
    }
}

/// Root-relative form of `path`. Platform-aware: on Windows, case-insensitive, either
/// separator, and only at component boundaries (`C:\\w` does not contain `C:\\wx`).
fn strip_root(root: &Path, path: &Path) -> Option<PathBuf> {
    vc_platform::relative_to(path, root)
}

pub fn not_found() -> RpcError {
    RpcError::not_found("No such file or directory")
}

fn uri_path(uri: &str) -> Option<PathBuf> {
    url::Url::parse(uri).ok()?.to_file_path().ok()
}

fn retain(value: &mut Value, keep: impl Fn(&Value) -> bool) {
    if let Some(items) = value.as_array_mut() {
        items.retain(|item| keep(item));
    }
}

/// Removes hidden paths from a guest-allowed method's result.
pub fn filter_result(root: &Path, hidden: &Hidden, method: &str, result: &mut Value) {
    let text_hidden = |value: &Value| {
        value
            .as_str()
            .is_some_and(|t| hidden.is_hidden_text(root, t))
    };
    let uri_hidden = |value: &Value| {
        value
            .as_str()
            .and_then(uri_path)
            .is_some_and(|path| hidden.is_hidden_resolving(root, &path))
    };
    match method {
        "fs.readDir" => retain(&mut result["entries"], |entry| {
            let Some(path) = entry["path"].as_str() else {
                return false;
            };
            let path = Path::new(path);
            if entry["kind"] == "symlink" {
                !hidden.is_hidden_resolving(root, path)
            } else {
                !hidden.is_hidden(root, path)
            }
        }),
        "search.listFiles" => retain(&mut result["files"], |file| !text_hidden(file)),
        "search.replace" => retain(&mut result["results"], |file| !text_hidden(&file["path"])),
        "index.symbols" | "index.fileSymbols" => retain(result, |item| !text_hidden(&item["path"])),
        "index.context" => {
            retain(result, |item| !text_hidden(&item["path"]));
            if let Some(files) = result.as_array_mut() {
                for file in files {
                    // Reasons name related files ("imports src/secrets.ts").
                    retain(&mut file["reasons"], |reason| {
                        !reason.as_str().is_some_and(|text| {
                            text.split_whitespace().any(|word| {
                                hidden.is_hidden_text(
                                    root,
                                    word.trim_matches(['"', '\'', ',', '(', ')']),
                                )
                            })
                        })
                    });
                }
            }
        }
        "index.dependencies" => {
            if let Some(imports) = result["imports"].as_array_mut() {
                for import in imports {
                    if text_hidden(&import["resolvedPath"]) {
                        import["resolvedPath"] = Value::Null;
                    }
                }
            }
            retain(&mut result["importedBy"], |item| {
                !text_hidden(&item["path"])
            });
        }
        "index.graph" => {
            let node_hidden = |id: &str| {
                id.split_once(':').is_some_and(|(kind, path)| {
                    kind != "external" && hidden.is_hidden_relative(Path::new(path))
                })
            };
            retain(&mut result["nodes"], |node| {
                !node["id"].as_str().is_some_and(node_hidden)
            });
            retain(&mut result["edges"], |edge| {
                !edge["from"].as_str().is_some_and(node_hidden)
                    && !edge["to"].as_str().is_some_and(node_hidden)
            });
            if let Some(edges) = result["edges"].as_array_mut() {
                for edge in edges {
                    retain(&mut edge["locations"], |item| !text_hidden(&item["path"]));
                }
            }
        }
        "lsp.definition" | "lsp.references" => {
            let location_hidden =
                |item: &Value| uri_hidden(&item["uri"]) || uri_hidden(&item["targetUri"]);
            if result.is_array() {
                retain(result, |item| !location_hidden(item));
            } else if result.is_object() && location_hidden(result) {
                *result = Value::Null;
            }
        }
        "lsp.documentSymbols" => retain(result, |item| !uri_hidden(&item["location"]["uri"])),
        "lsp.rename" => {
            if let Some(changes) = result["changes"].as_object_mut() {
                changes.retain(|uri, _| !uri_hidden(&Value::String(uri.clone())));
            }
            retain(&mut result["documentChanges"], |change| {
                !uri_hidden(&change["textDocument"]["uri"])
                    && !uri_hidden(&change["uri"])
                    && !uri_hidden(&change["oldUri"])
                    && !uri_hidden(&change["newUri"])
            });
        }
        "git.status" => retain(&mut result["files"], |file| {
            !text_hidden(&file["path"]) && !text_hidden(&file["origPath"])
        }),
        "git.diffRefs" => {
            if let Some(files) = result["files"].as_array_mut() {
                for file in files {
                    if text_hidden(&file["path"]) || text_hidden(&file["origPath"]) {
                        file["additions"] = Value::Null;
                        file["deletions"] = Value::Null;
                    }
                }
            }
            if let Some(patch) = result["patch"].as_str() {
                result["patch"] = Value::String(withhold_patch(root, hidden, patch));
            }
        }
        "workspace.open" => {
            // The owner's window layout and open tabs are not part of the share.
            result["state"] = Value::Object(Default::default());
        }
        "lsp.status" => {
            if let Some(servers) = result["servers"].as_array_mut() {
                for server in servers {
                    server["pid"] = Value::Null;
                    if let Some(command) = server["command"].as_str() {
                        // An absolute command reveals the owner's home and tool paths.
                        let name = Path::new(command)
                            .file_name()
                            .map(|name| name.to_string_lossy().into_owned())
                            .unwrap_or_default();
                        server["command"] = Value::String(name);
                    }
                }
            }
        }
        "pty.list" => {
            if let Some(sessions) = result["sessions"].as_array_mut() {
                for session in sessions {
                    session["pid"] = Value::Null;
                    scope_cwd(root, &mut session["cwd"]);
                }
            }
        }
        "agents.listSessions" => {
            if let Some(sessions) = result["sessions"].as_array_mut() {
                sessions
                    .iter_mut()
                    .for_each(|session| redact_session(root, session));
            }
        }
        "agents.getSession" => redact_session(root, &mut result["session"]),
        "git.info" => redact_remote(&mut result["upstream"]),
        "git.branches" => {
            if let Some(branches) = result["branches"].as_array_mut() {
                for branch in branches {
                    redact_remote(&mut branch["upstream"]);
                }
            }
        }
        _ => {}
    }
}

/// Paths outside the shared folder (worktrees in the data directory, the owner's home)
/// are shown as the shared folder.
fn scope_cwd(root: &Path, value: &mut Value) {
    if value
        .as_str()
        .is_some_and(|cwd| !vc_platform::path_within(Path::new(cwd), root))
    {
        *value = Value::String(root.to_string_lossy().into_owned());
    }
}

/// Session fields that identify the owner's provider account or machine.
pub fn redact_session(root: &Path, session: &mut Value) {
    if let Some(map) = session.as_object_mut() {
        map.insert("vendorSessionId".into(), Value::Null);
        map.remove("handoff");
        // The owner's hostname and the absolute path of a linked worktree; the branch
        // stays, `git.info` already shares it.
        map.remove("environment");
        map.remove("worktree");
    }
    scope_cwd(root, &mut session["cwd"]);
}

/// An upstream is shown as `remote/branch`; anything that looks like a URL (which can
/// carry credentials) is removed.
fn redact_remote(value: &mut Value) {
    if value
        .as_str()
        .is_some_and(|text| text.contains("://") || text.contains('@') || text.contains(':'))
    {
        *value = Value::Null;
    }
}

/// Replaces the sections of a unified diff that touch hidden files with a marker.
pub fn withhold_patch(root: &Path, hidden: &Hidden, patch: &str) -> String {
    let mut out = String::with_capacity(patch.len());
    let mut skipping = false;
    for line in patch.split_inclusive('\n') {
        if let Some(header) = line.strip_prefix("diff --git ") {
            let paths = header.trim_end();
            let touched = paths
                .split(' ')
                .filter_map(|part| part.strip_prefix("a/").or_else(|| part.strip_prefix("b/")))
                .any(|path| hidden.is_hidden_text(root, path.trim_matches('"')));
            skipping = touched;
            out.push_str(line);
            if touched {
                out.push_str("# ");
                out.push_str(WITHHELD);
                out.push('\n');
            }
            continue;
        }
        if !skipping {
            out.push_str(line);
        }
    }
    out
}

/// Filters an event payload for a guest; `false` drops the event.
pub fn filter_event(root: &Path, hidden: &Hidden, event: &str, payload: &mut Value) -> bool {
    let text_hidden = |value: &Value| {
        value
            .as_str()
            .is_some_and(|t| hidden.is_hidden_text(root, t))
    };
    match event {
        "fs.changed" => {
            retain(&mut payload["changes"], |change| {
                !text_hidden(&change["path"])
            });
            payload["changes"]
                .as_array()
                .is_some_and(|changes| !changes.is_empty())
        }
        "search.matches" | "lsp.diagnostics" => !text_hidden(&payload["path"]),
        "agents.sessionChanged" => {
            redact_session(root, &mut payload["session"]);
            true
        }
        event if event.starts_with("collab.") => !text_hidden(&payload["path"]),
        _ => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn defaults(case_insensitive: bool) -> Hidden {
        let list = DEFAULT_HIDDEN
            .iter()
            .map(|s| (*s).to_owned())
            .collect::<Vec<_>>();
        Hidden::new(&list, case_insensitive).unwrap()
    }

    #[test]
    fn a_session_change_names_neither_the_machine_nor_a_path_outside_the_share() {
        let mut payload = serde_json::json!({"session": {
            "id": "s", "cwd": "/data/worktrees/x", "vendorSessionId": "vendor-1",
            "handoff": {"from": "other"}, "environment": "owners-laptop",
            "worktree": "/data/worktrees/x", "branch": "side",
        }});
        assert!(filter_event(
            Path::new("/share"),
            &defaults(false),
            "agents.sessionChanged",
            &mut payload
        ));
        assert_eq!(
            payload["session"],
            serde_json::json!({"id": "s", "cwd": "/share", "vendorSessionId": null, "branch": "side"})
        );
    }

    #[test]
    fn default_patterns_hide_secrets_at_any_depth_and_nothing_else() {
        let hidden = defaults(false);
        for path in [
            ".git",
            ".git/config",
            "sub/.git/config",
            "vendor/lib/.git/HEAD",
            ".env",
            ".env.local",
            "app/.env",
            "app/deep/.env.production",
            "cert.pem",
            "keys/server.key",
            "a/b/c/store.p12",
            "id_rsa",
            "id_rsa.pub",
            "home/id_ed25519",
            ".aws",
            ".aws/credentials",
            "x/.aws/config",
            "x/.ssh/known_hosts",
            ".npmrc",
            "pkg/.npmrc",
            ".netrc",
            "config/secrets.yml",
            "secrets.json",
        ] {
            assert!(
                hidden.is_hidden_relative(Path::new(path)),
                "{path} should be hidden"
            );
        }
        for path in [
            "src/main.rs",
            "environment.ts",
            "env/settings.json",
            ".envrc.example/README",
            "docs/key-points.md",
            "my.pem.txt",
            "secret.txt",
            ".gitignore",
            ".github/workflows/ci.yml",
            "aws/config",
        ] {
            assert!(
                !hidden.is_hidden_relative(Path::new(path)),
                "{path} should be visible"
            );
        }
    }

    #[test]
    fn case_follows_the_platform_flag() {
        let sensitive = defaults(false);
        let insensitive = defaults(true);
        for path in [
            ".ENV",
            "Cert.PEM",
            ".Git/config",
            "App/.Aws/credentials",
            "ID_RSA",
        ] {
            assert!(!sensitive.is_hidden_relative(Path::new(path)), "{path}");
            assert!(insensitive.is_hidden_relative(Path::new(path)), "{path}");
        }
    }

    #[test]
    fn anchored_and_custom_patterns() {
        let hidden = Hidden::new(
            &[
                "/build/secret/**".into(),
                "private".into(),
                "notes/*.md".into(),
            ],
            false,
        )
        .unwrap();
        assert!(hidden.is_hidden_relative(Path::new("build/secret")));
        assert!(hidden.is_hidden_relative(Path::new("build/secret/a/b.txt")));
        assert!(!hidden.is_hidden_relative(Path::new("x/build/secret/a.txt")));
        assert!(hidden.is_hidden_relative(Path::new("deep/private/file.rs")));
        assert!(hidden.is_hidden_relative(Path::new("notes/a.md")));
        assert!(!hidden.is_hidden_relative(Path::new("notes/sub/a.md")));
        // `.git` is hidden even when the owner removes every pattern.
        let empty = Hidden::new(&[], false).unwrap();
        assert!(empty.is_hidden_relative(Path::new(".git/config")));
        assert!(empty.is_hidden_relative(Path::new("sub/.git")));
        assert!(!empty.is_hidden_relative(Path::new(".env")));
        assert!(Hidden::new(&["[".into()], false).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn windows_paths_match_with_either_separator_and_any_case() {
        let hidden = Hidden::for_platform(
            &DEFAULT_HIDDEN
                .iter()
                .map(|s| (*s).to_owned())
                .collect::<Vec<_>>(),
        )
        .unwrap();
        for relative in [
            r".git\config",
            r".GIT\Config",
            r"sub\.git\HEAD",
            r"app\.Env",
            r"x\.aws\credentials",
            ".git/config",
        ] {
            assert!(hidden.is_hidden_relative(Path::new(relative)), "{relative}");
            assert!(
                hidden.is_hidden_text(Path::new(r"C:\w"), relative),
                "{relative}"
            );
        }
        let root = Path::new(r"C:\Users\Runner\Work");
        for absolute in [
            r"C:\Users\Runner\Work\.git\config",
            r"c:\users\runner\work\.ENV",
            r"C:/Users/Runner/Work/app/.env",
            r"\\?\C:\Users\Runner\Work\.git\config",
        ] {
            assert!(hidden.is_hidden(root, Path::new(absolute)), "{absolute}");
        }
        // Only whole components count: a sibling folder whose name extends the root's
        // name is outside the root, not a path "below" it.
        let narrow = Hidden::new(&["/b/**".into()], true).unwrap();
        assert!(narrow.is_hidden(Path::new(r"C:\w"), Path::new(r"C:\W\b\x.txt")));
        assert!(!narrow.is_hidden(Path::new(r"C:\w"), Path::new(r"C:\wb\x.txt")));
        assert!(!hidden.is_hidden(root, Path::new(r"C:\Users\Runner\README.md")));
        assert!(!hidden.is_hidden(root, Path::new(r"C:\Users\Runner\Work\src\main.rs")));
    }

    #[test]
    fn diff_sections_for_hidden_files_are_withheld() {
        let hidden = defaults(false);
        let patch = "diff --git a/src/a.rs b/src/a.rs\n--- a/src/a.rs\n+++ b/src/a.rs\n@@ -1 +1 @@\n-a\n+b\n\
diff --git a/.env b/.env\n--- a/.env\n+++ b/.env\n@@ -1 +1 @@\n-TOKEN=old\n+TOKEN=new\n\
diff --git a/README.md b/README.md\n@@ -1 +1 @@\n-x\n+y\n";
        let out = withhold_patch(Path::new("/w"), &hidden, patch);
        assert!(!out.contains("TOKEN"));
        assert!(out.contains(WITHHELD));
        assert!(out.contains("+b\n") && out.contains("+y\n"));
        assert!(out.contains("diff --git a/.env b/.env\n"));
    }
}
