use super::{ACCOUNTS_CHANGED, Host, Result, emit};
use serde_json::json;
use vc_protocol::*;

impl Host {
    pub(super) fn account_providers(&self, _: Empty) -> Result<ProviderCatalogue> {
        Ok(ProviderCatalogue {
            providers: vc_providers::catalogue(),
        })
    }
    pub(super) fn account_secret_store(&self, _: Empty) -> Result<SecretStoreStatus> {
        Ok(self.accounts.status())
    }
    pub(super) fn account_list(&self, _: Empty) -> Result<AccountList> {
        Ok(AccountList {
            accounts: self.accounts.list()?,
        })
    }
    pub(super) fn account_create(&self, req: AccountCreate) -> Result<ProviderAccount> {
        let detail = json!({"provider": req.provider, "authMethod": req.auth_method,
            "secretStored": req.secret.is_some()});
        let provider = req.provider.clone();
        let account = self.audited_account("credential.create", &provider, detail, || {
            self.accounts.create(req)
        })?;
        emit(
            &self.events,
            ACCOUNTS_CHANGED,
            AccountId {
                id: account.id.clone(),
            },
        );
        Ok(account)
    }
    pub(super) fn account_update(&self, req: AccountUpdate) -> Result<ProviderAccount> {
        let detail = json!({"secretReplaced": req.secret.is_some()});
        let id = req.id.clone();
        let account = self.audited_account("credential.update", &id, detail, || {
            self.accounts.update(req)
        })?;
        emit(
            &self.events,
            ACCOUNTS_CHANGED,
            AccountId {
                id: account.id.clone(),
            },
        );
        Ok(account)
    }
    /// Like `audited`, but the alias, variable name and URL come from the account the provider
    /// layer stored: until it accepts them they may hold the key (it refuses exactly that), so a
    /// failed attempt records none of them and is named by `failed_subject`.
    fn audited_account(
        &self,
        action: &str,
        failed_subject: &str,
        detail: serde_json::Value,
        run: impl FnOnce() -> Result<ProviderAccount>,
    ) -> Result<ProviderAccount> {
        self.audited_as(
            action,
            detail,
            run,
            |account, detail| {
                detail["alias"] = account.alias.clone().into();
                detail["envVar"] = json!(account.env_var);
                detail["baseUrl"] = account.base_url.clone().into();
                account.id.clone()
            },
            failed_subject,
        )
    }
    pub(super) fn account_delete(&self, req: AccountId) -> Result<Empty> {
        let detail = self
            .accounts
            .list()?
            .into_iter()
            .find(|account| account.id == req.id)
            .map_or_else(
                || json!({}),
                |account| json!({"provider": account.provider, "alias": account.alias}),
            );
        self.audited("credential.delete", &req.id, detail, || {
            self.accounts.delete(&req.id)
        })?;
        emit(&self.events, ACCOUNTS_CHANGED, req);
        Ok(Empty {})
    }
    pub(super) fn account_check(&self, req: AccountId) -> Result<AccountStatus> {
        let result = self.accounts.check(&req.id)?;
        emit(&self.events, ACCOUNTS_CHANGED, req);
        Ok(result)
    }
    pub(super) fn account_models(&self, req: AccountId) -> Result<AccountModels> {
        Ok(AccountModels {
            models: self.accounts.models(&req.id)?,
        })
    }
    pub(super) fn account_env(&self, req: AccountEnv) -> Result<bool> {
        self.accounts.env_present(&req.name)
    }
}
