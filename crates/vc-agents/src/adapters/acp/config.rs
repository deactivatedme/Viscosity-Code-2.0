use serde::{Deserialize, Deserializer, de::DeserializeOwned};
use serde_json::{Value, json};
use vc_protocol::{AgentModelOption, AgentSessionOptions, PermissionMode};

/// An optional part of a response in a shape this client does not know is left out; it must
/// not fail the session.
fn lenient<'de, D: Deserializer<'de>, T: DeserializeOwned + Default>(
    deserializer: D,
) -> Result<T, D::Error> {
    Ok(Value::deserialize(deserializer)
        .ok()
        .and_then(|value| serde_json::from_value(value).ok())
        .unwrap_or_default())
}

pub const MANAGED: &str = "agent-managed";
/// The ACP config option category of a reasoning effort selector.
pub const EFFORT: &str = "thought_level";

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
    #[serde(default, deserialize_with = "lenient")]
    config_options: Vec<Value>,
    #[serde(default, deserialize_with = "lenient")]
    modes: Option<LegacyModes>,
    #[serde(default, deserialize_with = "lenient")]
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
    /// The ids of the choices the agent offers for this selector.
    pub fn ids(&self) -> Vec<String> {
        self.choices.iter().map(|c| c.id.clone()).collect()
    }

    pub fn set(&self, session: &str, value: &str) -> Option<(&'static str, Value)> {
        if self.current.as_deref() == Some(value)
            || !self.choices.iter().any(|choice| choice.id == value)
        {
            return None;
        }
        if self.id.is_none() && self.kind == EFFORT {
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
            .filter_map(|option| serde_json::from_value::<ConfigOption>(option.clone()).ok())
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
            // Efforts exist only as a config option.
            EFFORT => None,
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
                let (id, models) = if kind == EFFORT {
                    (&prior.effort_config_id, &prior.efforts)
                } else {
                    (&prior.model_config_id, &prior.models)
                };
                (
                    id.clone(),
                    models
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

fn choices(selector: Option<Selector>) -> Vec<AgentModelOption> {
    selector
        .into_iter()
        .flat_map(|selector| selector.choices)
        .map(|choice| AgentModelOption {
            id: choice.id,
            name: choice.name,
        })
        .collect()
}

pub fn options(
    resume: bool,
    model: Option<Selector>,
    mode: Option<Selector>,
    effort: Option<Selector>,
) -> AgentSessionOptions {
    AgentSessionOptions {
        resume,
        capabilities: None,
        effort: effort
            .as_ref()
            .and_then(|selector| selector.current.clone()),
        effort_config_id: effort.as_ref().and_then(|selector| selector.id.clone()),
        efforts: choices(effort),
        model_config_id: model.as_ref().and_then(|selector| selector.id.clone()),
        mode_config_id: mode.as_ref().and_then(|selector| selector.id.clone()),
        models: choices(model),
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
