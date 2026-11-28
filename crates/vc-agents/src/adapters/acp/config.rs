use serde::Deserialize;
use serde_json::{Value, json};
use vc_protocol::{AgentModelOption, AgentSessionOptions, PermissionMode};

pub const MANAGED: &str = "agent-managed";

pub fn managed() -> PermissionMode {
    super::super::mode(
        MANAGED,
        "Agent managed",
        "The agent manages its own permissions",
        false,
    )
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Setup {
    pub session_id: Option<String>,
    #[serde(default)]
    config_options: Option<Vec<ConfigOption>>,
    modes: Option<LegacyModes>,
    models: Option<LegacyModels>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ConfigOption {
    id: String,
    category: Option<String>,
    current_value: Value,
    #[serde(default)]
    options: Vec<Value>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LegacyModes {
    current_mode_id: String,
    available_modes: Vec<Choice>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LegacyModels {
    current_model_id: String,
    available_models: Vec<Choice>,
}

#[derive(Deserialize)]
struct Choice {
    #[serde(alias = "value", alias = "modelId")]
    id: String,
    name: String,
    #[serde(default)]
    description: String,
}

pub struct Selector {
    id: Option<String>,
    pub current: Option<String>,
    choices: Vec<Choice>,
    kind: &'static str,
}

impl Selector {
    pub fn set(&self, session: &str, value: &str) -> Option<(&'static str, Value)> {
        if self.current.as_deref() == Some(value)
            || !self.choices.iter().any(|choice| choice.id == value)
        {
            return None;
        }
        Some(if let Some(id) = &self.id {
            (
                "session/set_config_option",
                json!({"sessionId":session,"configId":id,"value":value}),
            )
        } else if self.kind == "mode" {
            (
                "session/set_mode",
                json!({"sessionId":session,"modeId":value}),
            )
        } else {
            (
                "session/set_model",
                json!({"sessionId":session,"modelId":value}),
            )
        })
    }
}

impl Setup {
    fn advertised(&self, kind: &'static str) -> Option<Selector> {
        if let Some(option) = self
            .config_options
            .iter()
            .flatten()
            .find(|option| option.category.as_deref() == Some(kind))
            && let Some(current) = option.current_value.as_str()
        {
            let choices = option
                .options
                .iter()
                .flat_map(|choice| {
                    choice["options"]
                        .as_array()
                        .map_or_else(|| std::slice::from_ref(choice), Vec::as_slice)
                })
                .filter_map(|choice| serde_json::from_value(choice.clone()).ok())
                .collect();
            return Some(Selector {
                id: Some(option.id.clone()),
                current: Some(current.into()),
                choices,
                kind,
            });
        }
        match kind {
            "mode" => self
                .modes
                .as_ref()
                .map(|m| (&m.current_mode_id, &m.available_modes)),
            _ => self
                .models
                .as_ref()
                .map(|m| (&m.current_model_id, &m.available_models)),
        }
        .map(|(current, choices)| Selector {
            id: None,
            current: Some(current.clone()),
            choices: choices
                .iter()
                .map(|choice| Choice {
                    id: choice.id.clone(),
                    name: choice.name.clone(),
                    description: choice.description.clone(),
                })
                .collect(),
            kind,
        })
    }

    pub fn selector(
        &self,
        kind: &'static str,
        prior: Option<&AgentSessionOptions>,
    ) -> Option<Selector> {
        self.advertised(kind).or_else(|| {
            let prior = prior?;
            let (id, choices) = if kind == "mode" {
                (
                    prior.mode_config_id.clone(),
                    prior
                        .permission_modes
                        .iter()
                        .filter(|mode| mode.id != MANAGED)
                        .map(|mode| Choice {
                            id: mode.id.clone(),
                            name: mode.label.clone(),
                            description: mode.description.clone(),
                        })
                        .collect::<Vec<_>>(),
                )
            } else {
                (
                    prior.model_config_id.clone(),
                    prior
                        .models
                        .iter()
                        .map(|model| Choice {
                            id: model.id.clone(),
                            name: model.name.clone(),
                            description: String::new(),
                        })
                        .collect(),
                )
            };
            (!choices.is_empty()).then_some(Selector {
                id,
                current: None,
                choices,
                kind,
            })
        })
    }
}

pub fn options(
    resume: bool,
    model: Option<Selector>,
    mode: Option<Selector>,
) -> AgentSessionOptions {
    AgentSessionOptions {
        resume,
        model_config_id: model.as_ref().and_then(|selector| selector.id.clone()),
        mode_config_id: mode.as_ref().and_then(|selector| selector.id.clone()),
        models: model
            .into_iter()
            .flat_map(|selector| selector.choices)
            .map(|choice| AgentModelOption {
                id: choice.id,
                name: choice.name,
            })
            .collect(),
        permission_modes: mode.map_or_else(
            || vec![managed()],
            |selector| {
                selector
                    .choices
                    .into_iter()
                    .map(|choice| {
                        super::super::mode(
                            &choice.id,
                            &choice.name,
                            &choice.description,
                            matches!(
                                choice.id.as_str(),
                                "bypass"
                                    | "bypassPermissions"
                                    | "danger-full-access"
                                    | "agent-full-access"
                            ),
                        )
                    })
                    .collect()
            },
        ),
    }
}
