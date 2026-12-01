//! The environment of processes started for agents: agent CLIs, their probes and mission
//! validation commands. This is the one place the policy is defined. User terminals and tasks
//! the user runs keep the user's environment.
//!
//! A variable passes when its name is on the allowlist (what tools need to run: search path,
//! home, user, locale, terminal, temporary directories, proxy and CA settings, the XDG and
//! Windows profile directories) or is one of the variables the started vendor CLI documents
//! (each adapter passes its own list; validation commands pass none), and its value holds no
//! secret this process knows. Everything else, including every secret-named variable such as
//! `VISCOSITYD_TOKEN`, `GITHUB_TOKEN` or another vendor's API key, is withheld. The workspace's
//! active environment profile is applied on top by the caller: what the user configured there
//! passes as given.
use std::ffi::{OsStr, OsString};

const ALLOW: &[&str] = &[
    "PATH",
    "HOME",
    "USER",
    "LOGNAME",
    "SHELL",
    "TMPDIR",
    "TMP",
    "TEMP",
    "LANG",
    "LANGUAGE",
    "TZ",
    "TERM",
    "COLORTERM",
    "NO_COLOR",
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "NO_PROXY",
    "ALL_PROXY",
    "SSL_CERT_FILE",
    "SSL_CERT_DIR",
    "NODE_EXTRA_CA_CERTS",
    "REQUESTS_CA_BUNDLE",
    "CURL_CA_BUNDLE",
    "GIT_SSL_CAINFO",
    "XDG_CONFIG_HOME",
    "XDG_DATA_HOME",
    "XDG_CACHE_HOME",
    "XDG_STATE_HOME",
    "XDG_RUNTIME_DIR",
    // Windows: a process does not start reliably without these.
    "SYSTEMROOT",
    "SYSTEMDRIVE",
    "WINDIR",
    "USERPROFILE",
    "APPDATA",
    "LOCALAPPDATA",
    "PROGRAMDATA",
    "PROGRAMFILES",
    "PROGRAMFILES(X86)",
    "COMMONPROGRAMFILES",
    "PATHEXT",
    "COMSPEC",
    "HOMEDRIVE",
    "HOMEPATH",
    "USERNAME",
    "COMPUTERNAME",
    "NUMBER_OF_PROCESSORS",
    "PROCESSOR_ARCHITECTURE",
    "OS",
];
const ALLOW_PREFIX: &[&str] = &["LC_"];
pub type Variables = Vec<(OsString, OsString)>;

/// Why a variable was not passed. Values are never reported.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Withheld {
    /// Its value contains a secret this app holds.
    KnownSecret,
    /// Its name says it holds a secret.
    SecretName,
    /// Not on the allowlist.
    NotAllowed,
}

fn allowed(name: &str) -> bool {
    // Windows variable names are case-insensitive; proxies are often lower-case on Unix.
    let upper = name.to_ascii_uppercase();
    ALLOW.contains(&upper.as_str()) || ALLOW_PREFIX.iter().any(|prefix| upper.starts_with(prefix))
}

/// Whether `name` is one of a vendor CLI's documented variables. An entry ending in `_` is a
/// prefix (`ANTHROPIC_`), any other entry an exact name (`WINDSURF_API_KEY`).
fn vendor(name: &str, documented: &[&str]) -> bool {
    let upper = name.to_ascii_uppercase();
    documented.iter().any(|entry| {
        if entry.ends_with('_') {
            upper.starts_with(entry)
        } else {
            upper == *entry
        }
    })
}

/// Decides one variable for a process of the vendor CLI that documents `documented`: `None`
/// passes it. Those names pass even when they say secret: they are how the user signs that
/// CLI in.
pub fn decide(name: &OsStr, value: &OsStr, documented: &[&str]) -> Option<Withheld> {
    let Some(name) = name.to_str() else {
        return Some(Withheld::NotAllowed);
    };
    if crate::holds_known(&value.to_string_lossy()) {
        Some(Withheld::KnownSecret)
    } else if vendor(name, documented) {
        None
    } else if crate::secret_name(name) {
        Some(Withheld::SecretName)
    } else if allowed(name) {
        None
    } else {
        Some(Withheld::NotAllowed)
    }
}

/// The variables of `vars` a process of the vendor CLI documenting `documented` may see, and
/// the withheld names with the reason.
pub fn filter(
    vars: impl IntoIterator<Item = (OsString, OsString)>,
    documented: &[&str],
) -> (Variables, Vec<(String, Withheld)>) {
    let mut passed = Vec::new();
    let mut withheld = Vec::new();
    for (name, value) in vars {
        match decide(&name, &value, documented) {
            None => passed.push((name, value)),
            Some(reason) => withheld.push((name.to_string_lossy().into_owned(), reason)),
        }
    }
    withheld.sort();
    (passed, withheld)
}

/// The filtered environment of this process, for the vendor CLI documenting `documented`.
pub fn agent_environment(documented: &[&str]) -> Variables {
    filter(std::env::vars_os(), documented).0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vars(list: &[(&str, &str)]) -> Vec<(OsString, OsString)> {
        list.iter()
            .map(|(name, value)| (OsString::from(name), OsString::from(value)))
            .collect()
    }

    #[test]
    fn allowlist_vendor_names_and_known_values() {
        crate::remember("environment-fixture-secret");
        let all = vars(&[
            ("PATH", "/usr/bin"),
            ("LC_ALL", "C.UTF-8"),
            ("https_proxy", "http://proxy:3128"),
            ("ANTHROPIC_API_KEY", "vendor-key"),
            ("OPENAI_API_KEY", "environment-fixture-secret"),
            ("VISCOSITYD_TOKEN", "daemon"),
            ("GITHUB_TOKEN", "gh"),
            ("SSH_AUTH_SOCK", "/tmp/agent"),
            ("EDITOR_CONFIG", "has environment-fixture-secret inside"),
            ("XAI_API_KEY", "xai-key"),
            ("WINDSURF_API_KEY", "windsurf-key"),
        ]);
        let (passed, withheld) = filter(all.clone(), &["ANTHROPIC_", "CLAUDE_", "OPENAI_"]);
        let names = passed
            .iter()
            .map(|(name, _)| name.to_str().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(
            names,
            ["PATH", "LC_ALL", "https_proxy", "ANTHROPIC_API_KEY"]
        );
        assert_eq!(
            withheld,
            [
                ("EDITOR_CONFIG".into(), Withheld::KnownSecret),
                ("GITHUB_TOKEN".into(), Withheld::SecretName),
                ("OPENAI_API_KEY".into(), Withheld::KnownSecret),
                ("SSH_AUTH_SOCK".into(), Withheld::NotAllowed),
                ("VISCOSITYD_TOKEN".into(), Withheld::SecretName),
                ("WINDSURF_API_KEY".into(), Withheld::SecretName),
                ("XAI_API_KEY".into(), Withheld::SecretName),
            ]
        );
        // Each CLI gets its own names only: Devin's key reaches Devin and nothing else, and a
        // validation command (no vendor) gets no vendor key at all.
        let passes = |documented: &[&str], name: &str| {
            filter(all.clone(), documented)
                .0
                .iter()
                .any(|(passed, _)| passed == name)
        };
        assert!(passes(&["WINDSURF_API_KEY"], "WINDSURF_API_KEY"));
        assert!(!passes(&["WINDSURF_API_KEY"], "ANTHROPIC_API_KEY"));
        assert!(!passes(&["GROK_", "XAI_API_KEY"], "ANTHROPIC_API_KEY"));
        assert!(passes(&["GROK_", "XAI_API_KEY"], "XAI_API_KEY"));
        for name in ["ANTHROPIC_API_KEY", "XAI_API_KEY", "WINDSURF_API_KEY"] {
            assert!(!passes(&[], name), "{name}");
        }
    }
}
