#![forbid(unsafe_code)]
mod accounts;
mod catalogue;
pub mod devin;
mod stream;
pub use accounts::{Accounts, valid_env_name};
pub use catalogue::{Provider, catalogue, is_loopback_base, normalize_base, provider};

use futures_util::Stream;
use reqwest::{Client, RequestBuilder, Response, Url, header};
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    fmt,
    pin::Pin,
    time::{Duration, SystemTime},
};
use vc_protocol::{AccountModel, ProviderAccount, RpcError};
use vc_secrets::{Secret, redact};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ErrorKind {
    Auth,
    RateLimit,
    NotFound,
    InvalidRequest,
    Overloaded,
    Unreachable,
    Protocol,
    Other,
}
#[derive(Debug)]
pub struct ProviderError {
    pub kind: ErrorKind,
    pub status: Option<u16>,
    pub message: String,
    pub retry_after_secs: Option<u64>,
}
type Result<T> = std::result::Result<T, ProviderError>;
impl fmt::Display for ProviderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.message.fmt(f)
    }
}
impl std::error::Error for ProviderError {}
impl ProviderError {
    fn new(kind: ErrorKind, text: &str, secret: Option<&Secret>) -> Self {
        let text = secret.map_or_else(|| text.to_owned(), |key| redact(text, &[key.expose()]));
        Self {
            kind,
            status: None,
            message: text[..text.floor_char_boundary(2048)].into(),
            retry_after_secs: None,
        }
    }
    pub fn auth(message: &str) -> Self {
        Self::new(ErrorKind::Auth, message, None)
    }
    fn protocol(message: &str) -> Self {
        Self::new(ErrorKind::Protocol, message, None)
    }
}
fn http_kind(status: u16) -> ErrorKind {
    match status {
        401 | 403 => ErrorKind::Auth,
        429 => ErrorKind::RateLimit,
        404 => ErrorKind::NotFound,
        400 | 405 | 413 | 422 => ErrorKind::InvalidRequest,
        502 | 503 | 504 | 529 => ErrorKind::Overloaded,
        _ => ErrorKind::Other,
    }
}
fn vendor_message(value: &Value) -> Option<&str> {
    value["error"]["message"]
        .as_str()
        .or_else(|| value["error"].as_str())
        .or_else(|| value["message"].as_str())
        // RFC 9457 problem details (Devin): the explanation, else the summary.
        .or_else(|| value["detail"].as_str())
        .or_else(|| value["title"].as_str())
}
fn transport(error: reqwest::Error) -> ProviderError {
    let msg = if error.is_timeout() {
        "Provider request timed out"
    } else {
        "Provider connection failed or was interrupted"
    };
    ProviderError::new(ErrorKind::Unreachable, msg, None)
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Usage {
    pub input: Option<u64>,
    pub output: Option<u64>,
    pub cache_read: Option<u64>,
    pub cache_write: Option<u64>,
}
#[derive(Debug, PartialEq, Eq)]
pub enum ChatChunk {
    Text(String),
    Usage(Usage),
    Finish(Option<String>),
}
#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    User,
    Assistant,
}
#[derive(Serialize)]
pub struct Message {
    pub role: Role,
    pub content: String,
}
pub type ChatStream = Pin<Box<dyn Stream<Item = Result<ChatChunk>> + Send>>;

#[derive(Clone)]
pub struct Http {
    client: Client,
}
impl Http {
    pub fn new() -> std::result::Result<Self, RpcError> {
        let client = Client::builder()
            .connect_timeout(Duration::from_secs(15))
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .build()
            .map_err(|_| RpcError::internal("Could not initialize the provider HTTP client"))?;
        Ok(Self { client })
    }
    fn endpoint(&self, account: &ProviderAccount, parts: &[&str]) -> Result<Url> {
        let mut url = Url::parse(&account.base_url)
            .map_err(|_| ProviderError::protocol("Invalid provider URL"))?;
        {
            let mut path = url
                .path_segments_mut()
                .map_err(|_| ProviderError::protocol("Invalid provider URL path"))?;
            path.pop_if_empty().extend(parts);
        }
        Ok(url)
    }
    fn authorized(
        &self,
        req: RequestBuilder,
        p: Provider,
        key: Option<&Secret>,
    ) -> Result<RequestBuilder> {
        use header::HeaderValue;
        let header = |value: &str| {
            let mut value = HeaderValue::from_str(value).map_err(|_| {
                ProviderError::auth("Credential contains invalid HTTP header characters")
            })?;
            value.set_sensitive(true);
            Ok::<_, ProviderError>(value)
        };
        let request = if p == Provider::Anthropic {
            req.header("anthropic-version", "2023-06-01")
        } else {
            req
        };
        Ok(match (p, key) {
            (Provider::Anthropic, Some(key)) => request.header("x-api-key", header(key.expose())?),
            (Provider::Gemini, Some(key)) => {
                request.header("x-goog-api-key", header(key.expose())?)
            }
            (_, Some(key)) => request.header(
                header::AUTHORIZATION,
                header(&format!("Bearer {}", key.expose()))?,
            ),
            (_, None) => request,
        })
    }
    async fn send(&self, req: RequestBuilder, key: Option<&Secret>) -> Result<Response> {
        let mut response = req.send().await.map_err(transport)?;
        let status = response.status();
        if status.is_success() {
            return Ok(response);
        }
        let retry = response
            .headers()
            .get(header::RETRY_AFTER)
            .and_then(|s| s.to_str().ok())
            .and_then(|s| {
                s.parse().ok().or_else(|| {
                    httpdate::parse_http_date(s).ok().map(|at| {
                        at.duration_since(SystemTime::now())
                            .unwrap_or_default()
                            .as_secs()
                    })
                })
            });
        let body = tokio::time::timeout(Duration::from_secs(15), async {
            let mut body = Vec::new();
            while body.len() < 65536 {
                let Some(chunk) = response.chunk().await.ok().flatten() else {
                    break;
                };
                body.extend_from_slice(&chunk[..chunk.len().min(65536 - body.len())]);
            }
            body
        })
        .await
        .unwrap_or_default();
        let parsed = serde_json::from_slice::<Value>(&body).ok();
        let body = String::from_utf8_lossy(&body);
        let text = parsed.as_ref().and_then(vendor_message).unwrap_or(&body);
        let fallback = format!("Provider returned HTTP {}", status.as_u16());
        let mut error = ProviderError::new(
            http_kind(status.as_u16()),
            if text.trim().is_empty() {
                &fallback
            } else {
                text
            },
            key,
        );
        error.status = Some(status.as_u16());
        error.retry_after_secs = retry;
        Err(error)
    }

    pub async fn models(
        &self,
        a: &ProviderAccount,
        key: Option<&Secret>,
    ) -> Result<Vec<AccountModel>> {
        tokio::time::timeout(Duration::from_secs(15), self.list(a, key))
            .await
            .map_err(|_| {
                ProviderError::new(
                    ErrorKind::Unreachable,
                    "Model discovery exceeded 15 seconds",
                    None,
                )
            })?
    }
    async fn list(&self, a: &ProviderAccount, key: Option<&Secret>) -> Result<Vec<AccountModel>> {
        let p = provider(&a.provider).map_err(|_| ProviderError::protocol("Unknown provider"))?;
        let mut url = self.endpoint(a, p.models_path())?;
        let mut models = Vec::new();
        let mut tokens = std::collections::HashSet::new();
        loop {
            let request = self.authorized(self.client.get(url.clone()), p, key)?;
            let response = self.send(request, key).await?;
            let payload: Value = response.json().await.map_err(|e| {
                if e.is_decode() {
                    ProviderError::protocol("Invalid model list JSON")
                } else {
                    transport(e)
                }
            })?;
            let items = if p == Provider::Gemini {
                &payload["models"]
            } else {
                &payload["data"]
            };
            for item in items
                .as_array()
                .or_else(|| {
                    (p == Provider::Gemini && items.is_null() && payload.is_object())
                        .then_some(&EMPTY_MODELS)
                })
                .ok_or_else(|| ProviderError::protocol("Provider did not return a model list"))?
            {
                if p == Provider::Gemini
                    && let Some(methods) = item["supportedGenerationMethods"].as_array()
                    && !methods.iter().any(|method| method == "generateContent")
                {
                    continue;
                }
                models.push(model(p, item, key)?);
            }
            let next = match p {
                Provider::Anthropic if payload["has_more"] == true => Some((
                    "after_id",
                    payload["last_id"].as_str().ok_or_else(|| {
                        ProviderError::protocol("Missing Anthropic pagination cursor")
                    })?,
                )),
                Provider::Gemini => payload["nextPageToken"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .map(|s| ("pageToken", s)),
                _ => None,
            };
            let Some((param, next)) = next else { break };
            if !tokens.insert(next.to_owned()) || tokens.len() > 100 {
                return Err(ProviderError::protocol(
                    "Provider model pagination did not terminate",
                ));
            }
            url.set_query(None);
            url.query_pairs_mut().append_pair(param, next);
        }
        Ok(models)
    }

    pub async fn chat(
        &self,
        a: &ProviderAccount,
        key: Option<Secret>,
        model: &str,
        messages: &[Message],
        system: Option<&str>,
    ) -> Result<ChatStream> {
        let p = provider(&a.provider).map_err(|_| ProviderError::protocol("Unknown provider"))?;
        let (mut url, body) = match p {
            Provider::Anthropic => {
                let mut body =
                    json!({"model":model,"messages":messages,"max_tokens":4096,"stream":true});
                if let Some(system) = system {
                    body["system"] = json!(system);
                }
                (self.endpoint(a, &["v1", "messages"])?, body)
            }
            Provider::Gemini => {
                let id = model.strip_prefix("models/").unwrap_or(model);
                if id.is_empty() || id.contains('/') {
                    return Err(ProviderError::new(
                        ErrorKind::InvalidRequest,
                        "Invalid Gemini model name",
                        None,
                    ));
                }
                let path = format!("{id}:streamGenerateContent");
                let mut body = json!({"contents":messages.iter().map(|message|json!({"role":match message.role{Role::User=>"user",Role::Assistant=>"model"},"parts":[{"text":message.content}]})).collect::<Vec<_>>()});
                if let Some(system) = system {
                    body["systemInstruction"] = json!({"parts":[{"text":system}]});
                }
                (self.endpoint(a, &["v1beta", "models", &path])?, body)
            }
            _ => {
                let mut messages = messages.iter().map(|m| json!(m)).collect::<Vec<_>>();
                if let Some(system) = system {
                    messages.insert(0, json!({"role":"system","content":system}));
                }
                let mut body = json!({"model":model,"messages":messages,"stream":true});
                if matches!(p, Provider::OpenAi | Provider::Ollama) {
                    body["stream_options"] = json!({"include_usage":true});
                }
                if p == Provider::OpenRouter {
                    body["usage"] = json!({"include":true});
                }
                (self.endpoint(a, p.chat_path())?, body)
            }
        };
        if p == Provider::Gemini {
            url.query_pairs_mut().append_pair("alt", "sse");
        }
        let request = self.authorized(
            self.client
                .post(url)
                .header(header::ACCEPT, "text/event-stream")
                .json(&body),
            p,
            key.as_ref(),
        )?;
        let response =
            tokio::time::timeout(Duration::from_secs(120), self.send(request, key.as_ref()))
                .await
                .map_err(|_| {
                    ProviderError::new(
                        ErrorKind::Unreachable,
                        "Provider did not start the stream",
                        None,
                    )
                })??;
        Ok(stream::read(response, p, key))
    }
}

static EMPTY_MODELS: Vec<Value> = Vec::new();
fn model(p: Provider, item: &Value, key: Option<&Secret>) -> Result<AccountModel> {
    let id = item[if p == Provider::Gemini { "name" } else { "id" }]
        .as_str()
        .filter(|id| !id.is_empty())
        .ok_or_else(|| ProviderError::protocol("Model identifier is missing"))?;
    let sanitize =
        |value: &str| key.map_or_else(|| value.to_owned(), |key| redact(value, &[key.expose()]));
    let display = item[match p {
        Provider::Anthropic => "display_name",
        Provider::Gemini => "displayName",
        _ => "name",
    }]
    .as_str()
    .map(sanitize);
    let context = item[match p {
        Provider::Anthropic => "max_input_tokens",
        Provider::Gemini => "inputTokenLimit",
        _ => "context_length",
    }]
    .as_u64();
    let price = |field: &str| {
        if !matches!(p, Provider::OpenRouter | Provider::Compatible) {
            return None;
        }
        let raw = &item["pricing"][field];
        raw.as_f64()
            .or_else(|| raw.as_str()?.parse().ok())
            .map(|price| price * 1_000_000.0)
            .filter(|p| p.is_finite() && *p >= 0.0)
    };
    let (input, output) = (price("prompt"), price("completion"));
    Ok(AccountModel {
        model_id: sanitize(id),
        display_name: display,
        context_window: context,
        input_price_per_mtok: input,
        output_price_per_mtok: output,
        price_source: (input.is_some() || output.is_some()).then(|| "provider".into()),
        fetched_at: chrono::Utc::now().to_rfc3339(),
    })
}

#[cfg(test)]
mod tests;
