use crate::{ErrorKind, Http, Provider, ProviderError, normalize_base, provider};
use std::sync::{Arc, Mutex, MutexGuard};
use vc_protocol::*;
use vc_secrets::{Secret, SecretStore};
use vc_store::Store;

type Result<T> = std::result::Result<T, RpcError>;

pub struct Accounts {
    store: Arc<Mutex<Store>>,
    secrets: Arc<dyn SecretStore>,
    operations: Mutex<()>,
    pub http: Http,
}
fn lock<T>(guard: &Mutex<T>) -> Result<MutexGuard<'_, T>> {
    guard
        .lock()
        .map_err(|_| RpcError::internal("Account storage is unavailable"))
}
fn db(error: vc_store::StoreError) -> RpcError {
    if error
        .to_string()
        .contains("UNIQUE constraint failed: provider_accounts.alias")
    {
        RpcError::already_exists("An account already has that alias")
    } else {
        RpcError::io("Could not update provider account storage")
    }
}
fn now() -> String {
    chrono::Utc::now().to_rfc3339()
}
fn missing() -> RpcError {
    RpcError::not_found("API account is unavailable")
}
fn alias(value: &str) -> Result<String> {
    let alias = value.trim();
    if alias.is_empty() || alias.len() > 120 || alias.chars().any(char::is_control) {
        return Err(RpcError::invalid_params(
            "Enter an account alias of 1–120 bytes without control characters",
        ));
    }
    Ok(alias.into())
}
pub fn valid_env_name(name: &str) -> bool {
    let mut bytes = name.bytes();
    bytes
        .next()
        .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
        && bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_')
}
fn env_name(value: Option<String>) -> Result<String> {
    value
        .filter(|name| valid_env_name(name))
        .ok_or_else(|| RpcError::invalid_params("Enter a valid environment variable name"))
}
fn secret(value: Secret) -> Result<Secret> {
    if value.expose().trim().is_empty()
        || value.expose().len() > 4096
        || !value.expose().bytes().all(|b| b.is_ascii_graphic())
    {
        return Err(RpcError::invalid_params(
            "Enter a nonempty API key without whitespace, up to 4096 bytes",
        ));
    }
    Ok(value)
}
fn safe_fields(account: &ProviderAccount, key: &Secret) -> Result<()> {
    if [&account.alias, &account.base_url]
        .into_iter()
        .any(|field| field.contains(key.expose()))
    {
        return Err(RpcError::invalid_params(
            "Account metadata cannot contain the API key",
        ));
    }
    Ok(())
}
impl Accounts {
    pub fn new(store: Arc<Mutex<Store>>, secrets: Arc<dyn SecretStore>) -> Result<Self> {
        Ok(Self {
            store,
            secrets,
            operations: Mutex::default(),
            http: Http::new()?,
        })
    }
    pub fn status(&self) -> SecretStoreStatus {
        let reason = self.secrets.available().err().map(|e| e.message);
        SecretStoreStatus {
            available: reason.is_none(),
            backend: self.secrets.backend().into(),
            reason,
        }
    }
    pub fn env_present(&self, name: &str) -> Result<bool> {
        if !valid_env_name(name) {
            return Err(RpcError::invalid_params(
                "Invalid environment variable name",
            ));
        }
        Ok(std::env::var_os(name).is_some_and(|value| !value.is_empty()))
    }
    pub fn list(&self) -> Result<Vec<ProviderAccount>> {
        let list = lock(&self.store)?.provider_accounts().map_err(db)?;
        list.into_iter()
            .map(|mut account| {
                account.has_secret = match account.auth_method {
                    AccountAuth::ApiKey => self
                        .secrets
                        .get(&account.id)
                        .ok()
                        .flatten()
                        .map(Secret::new)
                        .is_some(),
                    AccountAuth::EnvVar => account
                        .env_var
                        .as_deref()
                        .is_some_and(|name| self.env_present(name).unwrap_or(false)),
                    AccountAuth::None => false,
                };
                Ok(account)
            })
            .collect()
    }
    pub fn get(&self, id: &str) -> Result<ProviderAccount> {
        lock(&self.store)?
            .provider_account(id)
            .map_err(db)?
            .ok_or_else(missing)
    }
    pub fn models(&self, id: &str) -> Result<Vec<AccountModel>> {
        self.get(id)?;
        lock(&self.store)?.provider_models(id).map_err(db)
    }
    pub fn credential(
        &self,
        a: &ProviderAccount,
    ) -> std::result::Result<Option<Secret>, ProviderError> {
        match a.auth_method {
            AccountAuth::None => Ok(None),
            AccountAuth::ApiKey => {
                let key = self
                    .secrets
                    .get(&a.id)
                    .map_err(|error| ProviderError::auth(&error.message))?;
                key.map(Secret::new)
                    .map(Some)
                    .ok_or_else(|| ProviderError::auth("This account has no stored API key"))
            }
            AccountAuth::EnvVar => {
                let name = a
                    .env_var
                    .as_deref()
                    .filter(|name| valid_env_name(name))
                    .ok_or_else(|| {
                        ProviderError::auth("Account has an invalid environment variable name")
                    })?;
                std::env::var(name)
                    .ok()
                    .filter(|v| !v.is_empty())
                    .map(Secret::new)
                    .map(Some)
                    .ok_or_else(|| {
                        ProviderError::auth("The account's environment variable is not set")
                    })
            }
        }
    }
    pub fn create(&self, req: AccountCreate) -> Result<ProviderAccount> {
        let key = req.secret.map(secret).transpose()?;
        let p = provider(&req.provider)?;
        let info = p.info();
        if !info.auth_methods.contains(&req.auth_method) {
            return Err(RpcError::invalid_params(
                "Unsupported authentication method for this provider",
            ));
        }
        let allow_plain_http = p == Provider::Compatible && req.allow_plain_http.unwrap_or(false);
        let timestamp = now();
        let env_var = if req.auth_method == AccountAuth::EnvVar {
            Some(env_name(req.env_var)?)
        } else {
            None
        };
        let mut a = ProviderAccount {
            id: uuid::Uuid::new_v4().to_string(),
            provider: req.provider,
            alias: alias(&req.alias)?,
            auth_method: req.auth_method,
            env_var,
            base_url: normalize_base(p, req.base_url.as_deref(), allow_plain_http)?,
            metered: if p == Provider::Compatible {
                req.metered.unwrap_or(true)
            } else {
                info.metered
            },
            enabled: true,
            priority: 0,
            status: None,
            created_at: timestamp.clone(),
            updated_at: timestamp,
            allow_plain_http,
            has_secret: false,
        };
        let _operation = lock(&self.operations)?;
        if a.auth_method == AccountAuth::ApiKey {
            self.secrets.available()?;
            let key = key
                .as_ref()
                .ok_or_else(|| RpcError::invalid_params("An API key is required"))?;
            safe_fields(&a, key)?;
            self.secrets.set(&a.id, key.expose())?;
            a.has_secret = true;
        } else if key.is_some() {
            return Err(RpcError::invalid_params(
                "This account does not accept a stored API key",
            ));
        }
        if a.auth_method == AccountAuth::EnvVar
            && let Ok(Some(key)) = self.credential(&a)
        {
            safe_fields(&a, &key)?;
        }
        if let Err(error) = lock(&self.store)?.save_provider_account(&a) {
            if a.has_secret {
                self.secrets.delete(&a.id)?;
            }
            return Err(db(error));
        }
        if a.auth_method == AccountAuth::EnvVar {
            a.has_secret = self.credential(&a).is_ok();
        }
        Ok(a)
    }
    pub fn update(&self, req: AccountUpdate) -> Result<ProviderAccount> {
        let key = req.secret.map(secret).transpose()?;
        let _operation = lock(&self.operations)?;
        let mut a = self.get(&req.id)?;
        if let Some(name) = req.alias {
            a.alias = alias(&name)?;
        }
        if let Some(var) = req.env_var {
            if a.auth_method != AccountAuth::EnvVar {
                return Err(RpcError::invalid_params(
                    "This account does not use an environment variable",
                ));
            }
            a.env_var = Some(env_name(Some(var))?);
        }
        if let Some(url) = req.base_url {
            a.base_url = normalize_base(provider(&a.provider)?, Some(&url), a.allow_plain_http)?;
        }
        if let Some(enabled) = req.enabled {
            a.enabled = enabled;
        }
        if let Some(priority) = req.priority {
            a.priority = priority;
        }
        let previous = if let Some(key) = &key {
            if a.auth_method != AccountAuth::ApiKey {
                return Err(RpcError::invalid_params(
                    "This account does not accept a stored API key",
                ));
            }
            self.secrets.available()?;
            safe_fields(&a, key)?;
            let previous = self.secrets.get(&a.id)?.map(Secret::new);
            self.secrets.set(&a.id, key.expose())?;
            previous
        } else {
            if let Ok(Some(key)) = self.credential(&a) {
                safe_fields(&a, &key)?;
            }
            None
        };
        a.updated_at = now();
        if let Err(error) = lock(&self.store)?.save_provider_account(&a) {
            if key.is_some() {
                if let Some(previous) = previous {
                    self.secrets.set(&a.id, previous.expose())?;
                } else {
                    self.secrets.delete(&a.id)?;
                }
            }
            return Err(db(error));
        }
        a.has_secret = self.credential(&a).is_ok_and(|key| key.is_some());
        Ok(a)
    }
    pub fn delete(&self, id: &str) -> Result<()> {
        let _operation = lock(&self.operations)?;
        let account = self.get(id)?;
        let previous = if account.auth_method == AccountAuth::ApiKey {
            let previous = self.secrets.get(id)?.map(Secret::new);
            self.secrets.delete(id)?;
            previous
        } else {
            None
        };
        if let Err(error) = lock(&self.store)?.delete_provider_account(id) {
            if let Some(previous) = previous {
                self.secrets.set(id, previous.expose())?;
            }
            return Err(db(error));
        }
        Ok(())
    }
    pub fn check(&self, id: &str) -> Result<AccountStatus> {
        let a = self.get(id)?;
        let result = match self.credential(&a) {
            Ok(key) => {
                tokio::runtime::Handle::current().block_on(self.http.models(&a, key.as_ref()))
            }
            Err(error) => Err(error),
        };
        let status = match &result {
            Ok(models) => AccountStatus {
                state: AccountStatusKind::Ok,
                checked_at: now(),
                message: None,
                model_count: Some(models.len().try_into().unwrap_or(u32::MAX)),
            },
            Err(error) => AccountStatus {
                state: match error.kind {
                    ErrorKind::Auth => AccountStatusKind::AuthFailed,
                    ErrorKind::Unreachable => AccountStatusKind::Unreachable,
                    _ => AccountStatusKind::Error,
                },
                checked_at: now(),
                message: Some(error.message.clone()),
                model_count: None,
            },
        };
        let _operation = lock(&self.operations)?;
        if self.get(id)?.updated_at != a.updated_at {
            return Err(RpcError::conflict(
                "The account changed while the connection check was running",
            ));
        }
        lock(&self.store)?
            .update_provider_status(id, &status, result.as_deref().ok())
            .map_err(db)?;
        Ok(status)
    }
}
