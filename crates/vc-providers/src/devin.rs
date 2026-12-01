//! Devin REST API v3 (integration kind `cloud-api`). Paths and field names are the ones in
//! `docs/INTEGRATIONS.md`; every session path rests on the vendor's beta SDK, and the live API
//! was not contacted when this was written.
use crate::{ErrorKind, Http, Provider, ProviderError, Result, transport};
use reqwest::{Method, Url};
use serde_json::{Value, json};
use std::time::Duration;
use vc_protocol::*;
use vc_secrets::{Secret, redact};

pub const BASE: &str = "https://api.devin.ai";
/// The largest successful answer read; the largest is a page of 200 messages.
const MAX_BODY: usize = 8 * 1024 * 1024;

/// An id that is one path segment. `url` drops `.` and `..` segments instead of encoding
/// them, which would send the request to a different path.
pub fn segment(id: &str) -> bool {
    !id.is_empty() && id != "." && id != ".."
}

/// Who a key belongs to, from `GET /v3/self`.
#[derive(Debug)]
pub struct DevinSelf {
    pub principal_type: String,
    /// Optional and nullable on the vendor's side.
    pub org_id: Option<String>,
}

/// One account's access to its organisation's sessions.
pub struct DevinClient {
    pub(crate) http: Http,
    pub(crate) base: String,
    pub(crate) org: String,
    pub(crate) key: Secret,
    pub(crate) account: String,
}

/// The RPC error a failed vendor call becomes. The closed `ErrorCode` has no code of its own
/// for a rejected credential: it is `permission_denied` with `details.kind` `auth`.
pub fn rpc(error: ProviderError) -> RpcError {
    let kind = match error.kind {
        ErrorKind::Auth => "auth",
        ErrorKind::RateLimit => "rate_limit",
        ErrorKind::NotFound => "not_found",
        ErrorKind::InvalidRequest => "invalid_request",
        ErrorKind::Overloaded => "overloaded",
        ErrorKind::Unreachable => "unreachable",
        ErrorKind::Protocol => "protocol",
        ErrorKind::Other => "other",
    };
    let message = error.message.clone();
    match error.kind {
        ErrorKind::Auth => RpcError::permission_denied(message),
        ErrorKind::NotFound => RpcError::not_found(message),
        ErrorKind::InvalidRequest => RpcError::invalid_params(message),
        ErrorKind::Protocol => RpcError::internal(message),
        _ => RpcError::unavailable(message),
    }
    .with_details(json!({
        "vendor": DEVIN_PROVIDER, "kind": kind, "status": error.status,
        "retryAfterSecs": error.retry_after_secs,
    }))
}

async fn request(
    http: &Http,
    base: &str,
    key: &Secret,
    method: Method,
    parts: &[&str],
    query: &[(&str, String)],
    body: Option<Value>,
) -> Result<Value> {
    let mut url = Url::parse(base).map_err(|_| ProviderError::protocol("Invalid Devin URL"))?;
    url.path_segments_mut()
        .map_err(|_| ProviderError::protocol("Invalid Devin URL"))?
        .pop_if_empty()
        .extend(parts);
    if !query.is_empty() {
        url.query_pairs_mut().extend_pairs(query);
    }
    let mut call = http
        .client
        .request(method, url)
        .timeout(Duration::from_secs(30));
    if let Some(body) = body {
        call = call.json(&body);
    }
    let call = http.authorized(call, Provider::Devin, Some(key))?;
    let mut response = http.send(call, Some(key)).await?;
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(transport)? {
        if body.len() + chunk.len() > MAX_BODY {
            return Err(ProviderError::protocol(
                "Devin returned a response larger than 8 MiB",
            ));
        }
        body.extend_from_slice(&chunk);
    }
    // Nothing the vendor echoes may carry the key into a result.
    serde_json::from_str(&redact(&String::from_utf8_lossy(&body), &[key.expose()]))
        .map_err(|_| ProviderError::protocol("Devin returned a response that is not JSON"))
}

pub async fn whoami(http: &Http, base: &str, key: &Secret) -> Result<DevinSelf> {
    let me = request(http, base, key, Method::GET, &["v3", "self"], &[], None).await?;
    Ok(DevinSelf {
        principal_type: me["principal_type"]
            .as_str()
            .ok_or_else(|| ProviderError::protocol("Devin did not report a principal type"))?
            .into(),
        org_id: me["org_id"].as_str().map(str::to_owned),
    })
}

/// `created_at` and `updated_at` are numbers whose unit the vendor's SDK does not state. A
/// value below 1e11 is read as seconds since the epoch and anything larger as milliseconds:
/// the two ranges do not meet for any date between 1973 and 5138.
fn time(value: &Value) -> Option<String> {
    let n = value.as_f64().filter(|n| n.is_finite() && *n > 0.0)?;
    let millis = if n < 1e11 { n * 1000.0 } else { n };
    chrono::DateTime::from_timestamp_millis(millis as i64).map(|at| at.to_rfc3339())
}
/// Items, `end_cursor`, `has_next_page`, `total`.
type Page<T> = (Vec<T>, Option<String>, bool, Option<u64>);
fn page<T>(value: &Value, item: impl Fn(&Value) -> Result<T>) -> Result<Page<T>> {
    let items = value["items"]
        .as_array()
        .ok_or_else(|| ProviderError::protocol("Devin did not return a list"))?
        .iter()
        .map(item)
        .collect::<Result<_>>()?;
    Ok((
        items,
        value["end_cursor"].as_str().map(str::to_owned),
        value["has_next_page"].as_bool().unwrap_or(false),
        value["total"].as_u64(),
    ))
}
fn paging(prefix: bool, after: Option<&str>, first: Option<u32>) -> Vec<(&'static str, String)> {
    // The organisation's session list takes its filters under one bracketed key (`qs[first]`),
    // as the vendor's SDK sends them; the message list takes them flat.
    let (after_key, first_key) = if prefix {
        ("qs[after]", "qs[first]")
    } else {
        ("after", "first")
    };
    after
        .map(|after| (after_key, after.to_owned()))
        .into_iter()
        .chain(first.map(|first| (first_key, first.to_string())))
        .collect()
}

impl DevinClient {
    async fn call(
        &self,
        method: Method,
        tail: &[&str],
        query: &[(&str, String)],
        body: Option<Value>,
    ) -> Result<Value> {
        if !segment(&self.org) || !tail.iter().all(|part| segment(part)) {
            return Err(ProviderError::new(
                ErrorKind::InvalidRequest,
                "Enter a Devin session or organisation ID",
                None,
            ));
        }
        let parts = [&["v3", "organizations", &self.org, "sessions"], tail].concat();
        request(
            &self.http, &self.base, &self.key, method, &parts, query, body,
        )
        .await
    }
    fn session(&self, value: &Value) -> Result<DevinSession> {
        let text = |name: &str| value[name].as_str().map(str::to_owned);
        let need = |name: &str| {
            text(name).filter(|text| !text.is_empty()).ok_or_else(|| {
                ProviderError::protocol(&format!("Devin returned a session without {name}"))
            })
        };
        let status = devin_status(&need("status")?);
        let status_detail = text("status_detail").map(|detail| devin_status_detail(&detail));
        let acus_consumed = value["acus_consumed"].as_f64().filter(|n| n.is_finite());
        Ok(DevinSession {
            id: None,
            account_id: self.account.clone(),
            session_id: need("session_id")?,
            url: need("url")?,
            title: text("title"),
            prompt: None,
            lifecycle: devin_lifecycle(&status, status_detail.as_deref()),
            status,
            status_detail,
            environment: DEVIN_ENVIRONMENT.into(),
            acus_provenance: acus_consumed.map(|_| Provenance::Reported),
            acus_consumed,
            created_at: time(&value["created_at"]),
            updated_at: time(&value["updated_at"]),
            pull_requests: value["pull_requests"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|pr| {
                    Some(DevinPullRequest {
                        url: pr["pr_url"].as_str()?.into(),
                        state: pr["pr_state"].as_str().map(str::to_owned),
                    })
                })
                .collect(),
            structured_output: Some(value["structured_output"].clone()).filter(|v| !v.is_null()),
            polled_at: None,
            poll_error: None,
        })
    }

    /// `POST .../sessions`. Only fields read in the vendor's SDK are sent.
    pub async fn create(&self, req: &DevinCreate) -> Result<DevinSession> {
        let mut body = json!({ "prompt": req.prompt });
        if let Some(title) = &req.title {
            body["title"] = json!(title);
        }
        if let Some(limit) = req.max_acu_limit {
            body["max_acu_limit"] = json!(limit);
        }
        self.session(&self.call(Method::POST, &[], &[], Some(body)).await?)
    }
    pub async fn list(&self, after: Option<&str>, first: Option<u32>) -> Result<DevinSessionPage> {
        let query = paging(true, after, first);
        let value = self.call(Method::GET, &[], &query, None).await?;
        let (items, end_cursor, has_next_page, total) = page(&value, |item| self.session(item))?;
        Ok(DevinSessionPage {
            items,
            end_cursor,
            has_next_page,
            total,
        })
    }
    pub async fn get(&self, id: &str) -> Result<DevinSession> {
        self.session(&self.call(Method::GET, &[id], &[], None).await?)
    }
    pub async fn messages(
        &self,
        id: &str,
        after: Option<&str>,
        first: Option<u32>,
    ) -> Result<DevinMessagePage> {
        let query = paging(false, after, first);
        let value = self
            .call(Method::GET, &[id, "messages"], &query, None)
            .await?;
        let (items, end_cursor, has_next_page, total) = page(&value, |item| {
            let text = |name: &str| {
                item[name].as_str().map(str::to_owned).ok_or_else(|| {
                    ProviderError::protocol(&format!("Devin returned a message without {name}"))
                })
            };
            Ok(DevinMessage {
                event_id: text("event_id")?,
                source: text("source")?,
                message: text("message")?,
                created_at: time(&item["created_at"]),
            })
        })?;
        Ok(DevinMessagePage {
            items,
            end_cursor,
            has_next_page,
            total,
        })
    }
    /// `POST .../messages`; the vendor resumes a suspended session by itself.
    pub async fn send(&self, id: &str, message: &str) -> Result<DevinSession> {
        let body = json!({ "message": message });
        self.session(
            &self
                .call(Method::POST, &[id, "messages"], &[], Some(body))
                .await?,
        )
    }
    /// `DELETE .../sessions/{devin_id}`: the only way the API ends a session.
    pub async fn terminate(&self, id: &str) -> Result<DevinSession> {
        self.session(&self.call(Method::DELETE, &[id], &[], None).await?)
    }
}
