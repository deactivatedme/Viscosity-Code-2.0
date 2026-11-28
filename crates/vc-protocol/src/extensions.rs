use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use ts_rs::TS;

macro_rules! dto {
    ($name:ident { $($(#[$attr:meta])* $field:ident : $ty:ty),* $(,)? }) => {
        #[derive(Clone, Debug, Deserialize, Serialize, TS)]
        #[serde(rename_all = "camelCase")]
        #[ts(export)]
        pub struct $name { $($(#[$attr])* pub $field: $ty,)* }
    };
}

dto!(ExtensionContributes {
    #[serde(default)] themes: Vec<Value>, #[serde(default)] voices: Vec<Value>,
    #[serde(default)] keybindings: BTreeMap<String, String>, #[serde(default)] workflows: Vec<Value>,
    #[serde(default)] environment_templates: Vec<Value>, #[serde(default)] acp_agents: Vec<Value>,
    #[serde(default)] commands: Vec<ExtensionCommand>,
});
dto!(ExtensionManifest {
    api_version: u32, id: String, name: String, version: String, description: Option<String>, author: Option<String>,
    permissions: Vec<String>, contributes: ExtensionContributes,
});
dto!(ExtensionCommand {
    id: String,
    title: String,
    category: String,
    run: ExtensionAction
});
dto!(ExtensionInspection { manifest: Option<ExtensionManifest>, errors: Vec<String>, fingerprint: Option<String> });
dto!(ExtensionInstalled { id: String, enabled: bool, granted_permissions: Vec<String>, inspection: ExtensionInspection });
dto!(ExtensionInstall { path: String, granted_permissions: Vec<String>, #[ts(optional)] replace: Option<bool>, #[ts(optional)] fingerprint: Option<String> });
dto!(ExtensionId { id: String });
dto!(ExtensionEnabled {
    id: String,
    enabled: bool
});

#[derive(Clone, Debug, Deserialize, Serialize, TS)]
#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
#[ts(export)]
pub enum ExtensionAction {
    Task { argv: Vec<String> },
    OpenUrl { url: String },
    AgentPrompt { template: String },
}
