use super::{ACCOUNTS_CHANGED, Host, Result, emit};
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
        let account = self.accounts.create(req)?;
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
        let account = self.accounts.update(req)?;
        emit(
            &self.events,
            ACCOUNTS_CHANGED,
            AccountId {
                id: account.id.clone(),
            },
        );
        Ok(account)
    }
    pub(super) fn account_delete(&self, req: AccountId) -> Result<Empty> {
        self.accounts.delete(&req.id)?;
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
