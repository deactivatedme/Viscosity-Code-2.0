use crate::{Result, Store};
use rusqlite::{OptionalExtension, Row, params};
use vc_protocol::*;

fn auth(method: AccountAuth) -> &'static str {
    match method {
        AccountAuth::ApiKey => "api_key",
        AccountAuth::EnvVar => "env_var",
        AccountAuth::None => "none",
    }
}
fn account(row: &Row<'_>) -> rusqlite::Result<ProviderAccount> {
    let auth_method = match row.get::<_, String>(3)?.as_str() {
        "api_key" => AccountAuth::ApiKey,
        "env_var" => AccountAuth::EnvVar,
        _ => AccountAuth::None,
    };
    let status = row
        .get::<_, Option<String>>(9)?
        .map(|s| serde_json::from_str(&s))
        .transpose()
        .map_err(|e| {
            rusqlite::Error::FromSqlConversionFailure(9, rusqlite::types::Type::Text, Box::new(e))
        })?;
    Ok(ProviderAccount {
        id: row.get(0)?,
        provider: row.get(1)?,
        alias: row.get(2)?,
        auth_method,
        env_var: row.get(4)?,
        base_url: row.get(5)?,
        metered: row.get(6)?,
        enabled: row.get(7)?,
        priority: row.get(8)?,
        status,
        created_at: row.get(10)?,
        updated_at: row.get(11)?,
        allow_plain_http: row.get(12)?,
        has_secret: false,
        org_id: row.get(13)?,
    })
}
impl Store {
    pub fn provider_account(&self, id: &str) -> Result<Option<ProviderAccount>> {
        Ok(self
            .connection
            .query_row("SELECT * FROM provider_accounts WHERE id=?1", [id], account)
            .optional()?)
    }
    pub fn provider_accounts(&self) -> Result<Vec<ProviderAccount>> {
        Ok(self
            .connection
            .prepare("SELECT * FROM provider_accounts ORDER BY priority DESC, alias")?
            .query_map([], account)?
            .collect::<rusqlite::Result<_>>()?)
    }
    pub fn save_provider_account(&self, a: &ProviderAccount) -> Result<()> {
        let status = a.status.as_ref().map(serde_json::to_string).transpose()?;
        self.connection.execute("INSERT INTO provider_accounts VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14)
           ON CONFLICT(id) DO UPDATE SET alias=excluded.alias,env_var=excluded.env_var,base_url=excluded.base_url,enabled=excluded.enabled,
           priority=excluded.priority,status_json=excluded.status_json,updated_at=excluded.updated_at,org_id=excluded.org_id",
           params![a.id,a.provider,a.alias,auth(a.auth_method),a.env_var,a.base_url,a.metered,a.enabled,a.priority,status,a.created_at,a.updated_at,a.allow_plain_http,a.org_id])?;
        Ok(())
    }
    pub fn delete_provider_account(&self, id: &str) -> Result<()> {
        self.connection
            .execute("DELETE FROM provider_accounts WHERE id=?1", [id])?;
        Ok(())
    }
    pub fn provider_models(&self, id: &str) -> Result<Vec<AccountModel>> {
        let mut q=self.connection.prepare("SELECT model_id,display_name,context_window,input_price_per_mtok,output_price_per_mtok,price_source,fetched_at FROM provider_models WHERE account_id=?1 ORDER BY model_id")?;
        Ok(q.query_map([id], |r| {
            Ok(AccountModel {
                model_id: r.get(0)?,
                display_name: r.get(1)?,
                context_window: r.get::<_, Option<i64>>(2)?.map(|n| n as u64),
                input_price_per_mtok: r.get(3)?,
                output_price_per_mtok: r.get(4)?,
                price_source: r.get(5)?,
                fetched_at: r.get(6)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?)
    }
    pub fn update_provider_status(
        &mut self,
        id: &str,
        status: &AccountStatus,
        models: Option<&[AccountModel]>,
    ) -> Result<()> {
        let tx = self.connection.transaction()?;
        tx.execute(
            "UPDATE provider_accounts SET status_json=?2 WHERE id=?1",
            params![id, serde_json::to_string(status)?],
        )?;
        if let Some(models) = models {
            tx.execute("DELETE FROM provider_models WHERE account_id=?1", [id])?;
            for m in models {
                tx.execute("INSERT INTO provider_models VALUES(?1,?2,?3,?4,?5,?6,?7,?8) ON CONFLICT DO NOTHING",
                params![id,m.model_id,m.display_name,m.context_window.and_then(|n|i64::try_from(n).ok()),m.input_price_per_mtok,m.output_price_per_mtok,m.price_source,m.fetched_at])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn metered_account_confirmed(&self, account: &str, workspace: &str) -> Result<bool> {
        Ok(self.connection.query_row("SELECT EXISTS(SELECT 1 FROM metered_account_consent WHERE account_id=?1 AND workspace_id=?2)",[account,workspace],|r|r.get(0))?)
    }
    /// Stores the user's consent to bill a metered account from a workspace, with its audit row.
    pub fn confirm_metered_account(&self, account: &str, workspace: &str) -> Result<()> {
        let tx = self.connection.unchecked_transaction()?;
        if tx.execute(
            "INSERT OR IGNORE INTO metered_account_consent VALUES(?1,?2)",
            [account, workspace],
        )? > 0
        {
            let mut record = crate::AuditRecord::new(
                "user",
                "metered.consent",
                account,
                "approved",
                serde_json::json!({}),
            );
            record.workspace_id = Some(workspace.into());
            crate::audit::append(&tx, &record)?;
        }
        tx.commit()?;
        Ok(())
    }
}
