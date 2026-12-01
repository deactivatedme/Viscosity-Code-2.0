use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum AccountAuth {
    ApiKey,
    EnvVar,
    None,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum AccountStatusKind {
    Ok,
    AuthFailed,
    Unreachable,
    Error,
}

payload!(ProviderDescriptor {
    id:String, name:String, auth_methods:Vec<AccountAuth>, default_base_url:Option<String>,
    metered:bool, notes:String,
});
payload!(ProviderCatalogue { providers:Vec<ProviderDescriptor> });
payload!(SecretStoreStatus { available:bool, backend:String, reason:Option<String> });
payload!(AccountStatus {
    state:AccountStatusKind, checked_at:String, message:Option<String>, model_count:Option<u32>,
});
payload!(ProviderAccount {
    id:String, provider:String, alias:String, auth_method:AccountAuth, env_var:Option<String>,
    base_url:String, metered:bool, enabled:bool, priority:i32, status:Option<AccountStatus>,
    created_at:String, updated_at:String, allow_plain_http:bool, has_secret:bool,
    /// A Devin account's organisation id; no other provider has one.
    #[serde(default)] org_id:Option<String>,
});
payload!(AccountList { accounts:Vec<ProviderAccount> });
payload!(AccountId { id: String });
payload!(AccountModel {
    model_id:String, display_name:Option<String>, #[ts(type="number | null")] context_window:Option<u64>,
    input_price_per_mtok:Option<f64>, output_price_per_mtok:Option<f64>, price_source:Option<String>, fetched_at:String,
});
payload!(AccountModels { models:Vec<AccountModel> });
payload!(AccountEnv { name: String });

#[derive(Debug, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct AccountCreate {
    pub provider: String,
    pub alias: String,
    pub auth_method: AccountAuth,
    #[ts(type = "string", optional)]
    pub secret: Option<super::Secret>,
    #[ts(optional)]
    pub env_var: Option<String>,
    #[ts(optional)]
    pub base_url: Option<String>,
    #[ts(optional)]
    pub metered: Option<bool>,
    #[ts(optional)]
    pub allow_plain_http: Option<bool>,
    #[ts(optional)]
    pub org_id: Option<String>,
}
#[derive(Debug, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct AccountUpdate {
    pub id: String,
    #[ts(optional)]
    pub alias: Option<String>,
    #[ts(type = "string", optional)]
    pub secret: Option<super::Secret>,
    #[ts(optional)]
    pub env_var: Option<String>,
    #[ts(optional)]
    pub base_url: Option<String>,
    #[ts(optional)]
    pub enabled: Option<bool>,
    #[ts(optional)]
    pub priority: Option<i32>,
    #[ts(optional)]
    pub org_id: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn credentials_are_redacted_in_rpc_params() {
        let raw = "fixture-credential-never-visible";
        let create:AccountCreate=serde_json::from_value(serde_json::json!({"provider":"openai","alias":"demo","authMethod":"api_key","secret":raw})).unwrap();
        let update: AccountUpdate =
            serde_json::from_value(serde_json::json!({"id":"acct","secret":raw})).unwrap();
        for printed in [format!("{create:?}"), format!("{update:?}")] {
            assert!(printed.contains("[redacted]"));
            assert!(!printed.contains(raw));
        }
    }
}
