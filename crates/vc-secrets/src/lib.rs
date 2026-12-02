#![forbid(unsafe_code)]
use std::{collections::HashMap, sync::Mutex};
use vc_protocol::RpcError;
pub use vc_protocol::Secret;
pub mod environment;
mod redaction;
pub use redaction::{Redacting, holds_known, remember, scrub, scrub_value, secret_name};
type Result<T> = std::result::Result<T, RpcError>;

pub fn redact(text: &str, secrets: &[&str]) -> String {
    let mut needles = secrets
        .iter()
        .copied()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>();
    needles.sort_unstable_by_key(|s| std::cmp::Reverse(s.len()));
    let mut remaining = text;
    let mut output = String::new();
    while let Some((offset, needle)) = needles
        .iter()
        .filter_map(|needle| remaining.find(needle).map(|at| (at, *needle)))
        .min_by_key(|(at, _)| *at)
    {
        output.push_str(&remaining[..offset]);
        output.push_str("[redacted]");
        remaining = &remaining[offset + needle.len()..];
    }
    output.push_str(remaining);
    output
}

pub trait SecretStore: Send + Sync {
    fn available(&self) -> Result<()>;
    fn set(&self, key: &str, secret: &str) -> Result<()>;
    fn get(&self, key: &str) -> Result<Option<String>>;
    fn delete(&self, key: &str) -> Result<()>;
    fn backend(&self) -> &'static str;
}
#[derive(Default)]
pub struct MemoryStore(Mutex<HashMap<String, Secret>>);
impl SecretStore for MemoryStore {
    fn available(&self) -> Result<()> {
        Ok(())
    }
    fn set(&self, key: &str, secret: &str) -> Result<()> {
        self.0
            .lock()
            .map_err(|_| RpcError::unavailable("Memory secret store is unavailable"))?
            .insert(key.into(), Secret::new(secret.into()));
        remember(secret);
        Ok(())
    }
    fn get(&self, key: &str) -> Result<Option<String>> {
        Ok(self
            .0
            .lock()
            .map_err(|_| RpcError::unavailable("Memory secret store is unavailable"))?
            .get(key)
            .map(|s| s.expose().to_owned())
            .inspect(|value| remember(value)))
    }
    fn delete(&self, key: &str) -> Result<()> {
        self.0
            .lock()
            .map_err(|_| RpcError::unavailable("Memory secret store is unavailable"))?
            .remove(key);
        Ok(())
    }
    fn backend(&self) -> &'static str {
        "Process memory (development only)"
    }
}
pub struct KeyringStore;
fn backend() -> &'static str {
    if cfg!(target_os = "linux") {
        "Linux Secret Service"
    } else if cfg!(target_os = "macos") {
        "macOS Keychain"
    } else if cfg!(windows) {
        "Windows Credential Manager"
    } else {
        "OS credential store"
    }
}
fn unavailable() -> RpcError {
    if cfg!(target_os = "linux") {
        RpcError::unavailable(
            "Linux Secret Service is unavailable. A running, unlocked Secret Service session is required.",
        )
    } else {
        RpcError::unavailable(format!("{} is unavailable or locked", backend()))
    }
}

#[cfg(any(target_os = "linux", target_os = "macos", windows))]
impl KeyringStore {
    fn entry(key: &str) -> Result<keyring::Entry> {
        keyring::Entry::new("com.viscosity.code", key).map_err(|_| unavailable())
    }
}
impl SecretStore for KeyringStore {
    fn available(&self) -> Result<()> {
        #[cfg(target_os = "linux")]
        if std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_none() {
            return Err(RpcError::unavailable(
                "Linux Secret Service is unavailable because there is no D-Bus session bus",
            ));
        }
        self.get("availability-probe").map(|_| ())
    }
    fn set(&self, key: &str, secret: &str) -> Result<()> {
        #[cfg(any(target_os = "linux", target_os = "macos", windows))]
        {
            remember(secret);
            Self::entry(key)?
                .set_password(secret)
                .map_err(|_| unavailable())
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
        {
            let _ = (key, secret);
            Err(unavailable())
        }
    }
    fn get(&self, key: &str) -> Result<Option<String>> {
        #[cfg(any(target_os = "linux", target_os = "macos", windows))]
        {
            match Self::entry(key)?.get_password() {
                Ok(s) => {
                    remember(&s);
                    Ok(Some(s))
                }
                Err(keyring::Error::NoEntry) => Ok(None),
                Err(_) => Err(unavailable()),
            }
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
        {
            let _ = key;
            Err(unavailable())
        }
    }
    fn delete(&self, key: &str) -> Result<()> {
        #[cfg(any(target_os = "linux", target_os = "macos", windows))]
        {
            match Self::entry(key)?.delete_credential() {
                Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
                Err(_) => Err(unavailable()),
            }
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
        {
            let _ = key;
            Err(unavailable())
        }
    }
    fn backend(&self) -> &'static str {
        backend()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn memory_round_trip_and_redaction() {
        let store = MemoryStore::default();
        store.set("test", "fixture secret").unwrap();
        let secret = Secret::new(store.get("test").unwrap().unwrap());
        assert_eq!(format!("{secret} {secret:?}"), "[redacted] [redacted]");
        assert_eq!(
            redact("bad fixture secret", &[secret.expose()]),
            "bad [redacted]"
        );
        store.delete("test").unwrap();
        assert!(store.get("test").unwrap().is_none());
    }
    #[test]
    #[ignore = "needs an unlocked OS credential store; opt in: cargo test -p vc-secrets -- --ignored native_keyring"]
    fn native_keyring_round_trip() {
        let store = KeyringStore;
        store.available().unwrap();
        let name = format!(
            "test-probe-{}-{:?}",
            std::process::id(),
            std::time::SystemTime::now()
        );
        store.set(&name, "test-value").unwrap();
        let value = store.get(&name);
        store.delete(&name).unwrap();
        assert_eq!(value.unwrap().as_deref(), Some("test-value"));
    }
}
