use reqwest::Url;
use vc_protocol::{AccountAuth, ProviderDescriptor, RpcError};
#[derive(Clone, Copy, Eq, PartialEq)]
pub enum Provider {
    OpenAi,
    Anthropic,
    Gemini,
    OpenRouter,
    Ollama,
    LmStudio,
    Compatible,
    /// Devin's cloud agent API: sessions, not chat. See `devin.rs`.
    Devin,
}
impl Provider {
    fn descriptor(self) -> ProviderDescriptor {
        let (id, name, base, notes) = match self {
            Self::OpenAi => (
                "openai",
                "OpenAI",
                Some("https://api.openai.com/v1"),
                "OpenAI Chat Completions",
            ),
            Self::Anthropic => (
                "anthropic",
                "Anthropic",
                Some("https://api.anthropic.com"),
                "Anthropic Messages",
            ),
            Self::Gemini => (
                "gemini",
                "Gemini",
                Some("https://generativelanguage.googleapis.com"),
                "Gemini generateContent",
            ),
            Self::OpenRouter => (
                "openrouter",
                "OpenRouter",
                Some("https://openrouter.ai/api/v1"),
                "OpenAI-compatible chat with provider-reported model prices",
            ),
            Self::Ollama => (
                "ollama",
                "Ollama",
                Some("http://localhost:11434"),
                "Local OpenAI-compatible API",
            ),
            Self::LmStudio => (
                "lmstudio",
                "LM Studio",
                Some("http://localhost:1234/v1"),
                "Local OpenAI-compatible API",
            ),
            Self::Compatible => (
                "openai-compatible",
                "OpenAI-compatible",
                None,
                "Custom endpoint",
            ),
            Self::Devin => (
                vc_protocol::DEVIN_PROVIDER,
                "Devin",
                Some(crate::devin::BASE),
                "Devin cloud sessions (REST API v3). Not a chat provider; billed by Devin",
            ),
        };
        let auth_methods = if matches!(self, Self::Ollama | Self::LmStudio) {
            vec![AccountAuth::None]
        } else if self == Self::Compatible {
            vec![AccountAuth::ApiKey, AccountAuth::EnvVar, AccountAuth::None]
        } else if self == Self::Devin {
            // The key lives only in the OS credential store.
            vec![AccountAuth::ApiKey]
        } else {
            vec![AccountAuth::ApiKey, AccountAuth::EnvVar]
        };
        ProviderDescriptor {
            id: id.into(),
            name: name.into(),
            auth_methods,
            default_base_url: base.map(str::to_owned),
            metered: !matches!(self, Self::Ollama | Self::LmStudio),
            notes: notes.into(),
        }
    }
    pub(crate) fn models_path(self) -> &'static [&'static str] {
        match self {
            Self::Anthropic | Self::Ollama => &["v1", "models"],
            Self::Gemini => &["v1beta", "models"],
            _ => &["models"],
        }
    }
    pub(crate) fn chat_path(self) -> &'static [&'static str] {
        if self == Self::Ollama {
            &["v1", "chat", "completions"]
        } else {
            &["chat", "completions"]
        }
    }
    pub fn info(self) -> ProviderDescriptor {
        self.descriptor()
    }
}
const PROVIDERS: [Provider; 8] = [
    Provider::OpenAi,
    Provider::Anthropic,
    Provider::Gemini,
    Provider::OpenRouter,
    Provider::Ollama,
    Provider::LmStudio,
    Provider::Compatible,
    Provider::Devin,
];
pub fn catalogue() -> Vec<ProviderDescriptor> {
    PROVIDERS.map(Provider::descriptor).into()
}
pub fn provider(id: &str) -> Result<Provider, RpcError> {
    PROVIDERS
        .into_iter()
        .find(|p| p.descriptor().id == id)
        .ok_or_else(|| RpcError::invalid_params("Unknown API provider"))
}
pub fn normalize_base(
    p: Provider,
    base: Option<&str>,
    allow_plain: bool,
) -> Result<String, RpcError> {
    let info = p.descriptor();
    let base = base
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or(info.default_base_url.as_deref())
        .ok_or_else(|| RpcError::invalid_params("A base URL is required"))?;
    let url =
        Url::parse(base).map_err(|_| RpcError::invalid_params("Enter a valid API base URL"))?;
    if !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(RpcError::invalid_params(
            "Base URLs cannot contain credentials, queries, or fragments",
        ));
    }
    let loopback = url.host_str().is_some_and(|host| {
        host == "localhost"
            || host
                .trim_matches(['[', ']'])
                .parse::<std::net::IpAddr>()
                .is_ok_and(|ip| ip.is_loopback())
    });
    if url.scheme() != "https"
        && !(url.scheme() == "http" && (loopback || p == Provider::Compatible && allow_plain))
    {
        return Err(RpcError::invalid_params(
            "Use HTTPS, or HTTP on loopback. A custom provider can explicitly allow plain HTTP.",
        ));
    }
    let mut url = url.to_string().trim_end_matches('/').to_owned();
    if p == Provider::Ollama && url.ends_with("/v1") {
        url.truncate(url.len() - 3);
    }
    if !matches!(
        p,
        Provider::Compatible | Provider::Ollama | Provider::LmStudio
    ) && info.default_base_url.as_deref() != Some(&url)
    {
        return Err(RpcError::invalid_params(
            "This provider uses its documented base URL",
        ));
    }
    Ok(url)
}

pub fn is_loopback_base(base: &str) -> bool {
    Url::parse(base)
        .ok()
        .and_then(|url| url.host_str().map(str::to_owned))
        .is_some_and(|host| {
            host == "localhost"
                || host
                    .trim_matches(['[', ']'])
                    .parse::<std::net::IpAddr>()
                    .is_ok_and(|ip| ip.is_loopback())
        })
}
