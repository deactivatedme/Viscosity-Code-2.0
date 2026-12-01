//! The one redactor: known secret values of this process plus secret-shaped patterns. Used for
//! agent output, log output, audit details and the agent environment filter.
use serde_json::Value;
use std::{
    io,
    sync::{Mutex, OnceLock, PoisonError},
};

use crate::{Secret, redact};

/// Shorter values would redact ordinary words; they are not tracked.
const MIN_KNOWN: usize = 8;
static KNOWN: Mutex<Vec<Secret>> = Mutex::new(Vec::new());

/// Records a secret value this process holds (a credential read from or written to the
/// credential store, a daemon token) so every later redaction removes it.
pub fn remember(value: &str) {
    let value = value.trim();
    if value.len() < MIN_KNOWN {
        return;
    }
    let mut known = KNOWN.lock().unwrap_or_else(PoisonError::into_inner);
    if !known.iter().any(|secret| secret.expose() == value) {
        known.push(Secret::new(value.into()));
    }
}

/// Whether `value` contains a secret value this process holds.
pub fn holds_known(value: &str) -> bool {
    KNOWN
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .any(|secret| value.contains(secret.expose()))
}

fn patterns() -> Option<&'static regex::Regex> {
    static RE: OnceLock<Option<regex::Regex>> = OnceLock::new();
    RE.get_or_init(|| {
        regex::Regex::new(concat!(
            r"(?i)(?:\b[A-Z0-9._%+\-]+@[A-Z0-9.\-]+\.[A-Z]{2,}\b",
            r"|\bsk-[A-Za-z0-9_-]{12,}",
            r"|\beyJ[A-Za-z0-9_\-]+\.[A-Za-z0-9_\-]+\.[A-Za-z0-9_\-]+",
            r"|\b(?:ghp|gho|ghu|ghs|ghr)_[A-Za-z0-9]{20,}|\bgithub_pat_[A-Za-z0-9_]{20,}",
            r"|\bxox[abpr]-[A-Za-z0-9-]{10,}",
            r"|\bAKIA[0-9A-Z]{16}\b",
            r"|\bBearer\s+[A-Za-z0-9._~+/=-]{12,})"
        ))
        .ok()
    })
    .as_ref()
}

/// Removes every known secret value and every secret-shaped token from `text`.
pub fn scrub(text: &str) -> String {
    let known = KNOWN.lock().unwrap_or_else(PoisonError::into_inner);
    let values = known.iter().map(Secret::expose).collect::<Vec<_>>();
    let text = if values.is_empty() {
        text.to_owned()
    } else {
        redact(text, &values)
    };
    drop(known);
    patterns().map_or_else(
        || text.clone(),
        |re| re.replace_all(&text, "[redacted]").into_owned(),
    )
}

/// Whether a variable or field name says it holds a secret (`GITHUB_TOKEN`, `apiKey`, ...).
pub fn secret_name(name: &str) -> bool {
    let name = name.to_ascii_lowercase().replace(['_', '-', '.'], "");
    [
        "token",
        "secret",
        "password",
        "passwd",
        "passphrase",
        "apikey",
        "accesskey",
        "privatekey",
        "credential",
        "authorization",
        "cookie",
    ]
    .iter()
    .any(|word| name.contains(word))
}

/// A JSON value with every string scrubbed and every secret-named field replaced.
pub fn scrub_value(mut value: Value) -> Value {
    match &mut value {
        Value::String(text) => *text = scrub(text),
        Value::Array(items) => items
            .iter_mut()
            .for_each(|item| *item = scrub_value(item.take())),
        Value::Object(entries) => {
            for (key, item) in entries {
                *item = if secret_name(key) && !item.is_null() && !item.is_boolean() {
                    Value::String("[redacted]".into())
                } else {
                    scrub_value(item.take())
                };
            }
        }
        _ => {}
    }
    value
}

/// A log writer that scrubs each record before it reaches `W`. `tracing-subscriber` writes one
/// formatted event per call.
pub struct Redacting<W>(pub W);

impl<W: io::Write> io::Write for Redacting<W> {
    fn write(&mut self, record: &[u8]) -> io::Result<usize> {
        self.0
            .write_all(scrub(&String::from_utf8_lossy(record)).as_bytes())?;
        Ok(record.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::io::Write;

    #[test]
    fn known_values_patterns_and_names_are_removed() {
        remember("known-fixture-value-1234");
        remember("short");
        assert!(holds_known("x known-fixture-value-1234 y"));
        assert_eq!(scrub("short and sweet"), "short and sweet");
        assert_eq!(
            scrub("key known-fixture-value-1234 ghp_abcdefghijklmnopqrstuvwxyz0123 ok"),
            "key [redacted] [redacted] ok"
        );
        assert_eq!(
            scrub_value(
                json!({"apiKey":"plain","inputTokens":3,"note":"sk-abcdefghijklmnop","nested":[{"password":"p"}],"tokenPresent":true})
            ),
            json!({"apiKey":"[redacted]","inputTokens":"[redacted]","note":"[redacted]","nested":[{"password":"[redacted]"}],"tokenPresent":true})
        );
        let mut out = Redacting(Vec::new());
        out.write_all(b"leaked known-fixture-value-1234\n").unwrap();
        assert_eq!(String::from_utf8(out.0).unwrap(), "leaked [redacted]\n");
    }

    #[test]
    fn secret_names() {
        for name in [
            "GITHUB_TOKEN",
            "AWS_SECRET_ACCESS_KEY",
            "apiKey",
            "DB_PASSWORD",
            "NPM_AUTH_TOKEN",
            "VISCOSITYD_TOKEN",
        ] {
            assert!(secret_name(name), "{name}");
        }
        for name in ["PATH", "HOME", "LANG", "HTTPS_PROXY"] {
            assert!(!secret_name(name), "{name}");
        }
    }
}
