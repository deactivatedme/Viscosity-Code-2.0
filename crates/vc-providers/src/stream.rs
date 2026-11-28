use super::{
    ChatChunk, ChatStream, ErrorKind, Provider, ProviderError, Usage, http_kind, transport,
    vendor_message,
};
use reqwest::Response;
use serde_json::Value;
use std::time::Duration;
use vc_secrets::{Secret, redact};

const MAX_FRAME: usize = 2 * 1024 * 1024;

#[derive(Default)]
struct Parser {
    data: Vec<u8>,
    reason: Option<String>,
    usage: Usage,
    unknown: u64,
    terminal: bool,
}
impl Parser {
    fn line(
        &mut self,
        p: Provider,
        line: &[u8],
        secret: Option<&Secret>,
    ) -> super::Result<Vec<ChatChunk>> {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        if let Some(data) = line.strip_prefix(b"data:") {
            if self.data.len() + data.len() > MAX_FRAME {
                return Err(ProviderError::protocol("SSE frame exceeds the limit"));
            }
            if !self.data.is_empty() {
                self.data.push(b'\n');
            }
            self.data
                .extend_from_slice(data.strip_prefix(b" ").unwrap_or(data));
            return Ok(Vec::new());
        }
        if !line.is_empty() || self.data.is_empty() {
            return Ok(Vec::new());
        }
        let data = std::mem::take(&mut self.data);
        if data == b"[DONE]" {
            self.terminal = true;
            return Ok(Vec::new());
        }
        let value: Value = serde_json::from_slice(&data)
            .map_err(|_| ProviderError::protocol("Malformed JSON in provider SSE"))?;
        if !value.is_object() {
            return Err(ProviderError::protocol(
                "Expected a JSON object in provider SSE",
            ));
        }
        if !value["error"].is_null() {
            let error = &value["error"];
            let kind = match error["type"]
                .as_str()
                .or_else(|| error["status"].as_str())
                .unwrap_or_default()
            {
                "overloaded_error" | "UNAVAILABLE" => ErrorKind::Overloaded,
                "authentication_error"
                | "permission_error"
                | "UNAUTHENTICATED"
                | "PERMISSION_DENIED" => ErrorKind::Auth,
                "rate_limit_error" | "RESOURCE_EXHAUSTED" => ErrorKind::RateLimit,
                "not_found_error" | "NOT_FOUND" => ErrorKind::NotFound,
                "invalid_request_error" | "INVALID_ARGUMENT" => ErrorKind::InvalidRequest,
                _ => error["code"]
                    .as_u64()
                    .and_then(|s| u16::try_from(s).ok())
                    .map_or(ErrorKind::Other, http_kind),
            };
            return Err(ProviderError::new(
                kind,
                vendor_message(&value).unwrap_or("Provider returned a stream error"),
                secret,
            ));
        }
        let mut chunks = Vec::new();
        let mut text = |item: &Value| -> super::Result<()> {
            if let Some(value) = item.as_str() {
                chunks.push(ChatChunk::Text(value.into()));
            } else if !item.is_null() {
                return Err(ProviderError::protocol(
                    "Invalid text delta in provider SSE",
                ));
            }
            Ok(())
        };
        match p {
            Provider::Anthropic => match value["type"].as_str().unwrap_or_default() {
                "message_start" => self.anthropic_usage(&value["message"]["usage"]),
                "content_block_start" if value["content_block"]["type"] == "text" => {
                    text(&value["content_block"]["text"])?
                }
                "content_block_delta" if value["delta"]["type"] == "text_delta" => {
                    if value["delta"]["text"].is_null() {
                        return Err(ProviderError::protocol("Missing Anthropic text delta"));
                    }
                    text(&value["delta"]["text"])?;
                }
                "message_delta" => {
                    self.anthropic_usage(&value["usage"]);
                    self.reason = value["delta"]["stop_reason"]
                        .as_str()
                        .map(str::to_owned)
                        .or(self.reason.take());
                }
                "message_stop" => self.terminal = true,
                "ping" | "content_block_stop" => {}
                _ => self.unknown += 1,
            },
            Provider::Gemini => {
                if let Some(candidates) = value["candidates"].as_array() {
                    if let Some(candidate) = candidates.first() {
                        if let Some(parts) = candidate["content"]["parts"].as_array() {
                            for part in parts {
                                if part["thought"] != true {
                                    text(&part["text"])?;
                                }
                            }
                        }
                        if let Some(reason) = candidate["finishReason"].as_str() {
                            self.reason = Some(reason.into());
                        }
                    }
                } else if !value["candidates"].is_null() {
                    return Err(ProviderError::protocol("Invalid Gemini candidates"));
                } else if let Some(block) = value["promptFeedback"]["blockReason"].as_str() {
                    self.reason = Some(block.into());
                } else if value["usageMetadata"].is_null() {
                    self.unknown += 1;
                }
                let u = &value["usageMetadata"];
                if u.is_object() {
                    self.usage = Usage {
                        input: u["promptTokenCount"].as_u64(),
                        output: u["candidatesTokenCount"].as_u64(),
                        cache_read: u["cachedContentTokenCount"].as_u64(),
                        cache_write: None,
                    };
                }
            }
            _ => {
                if let Some(choices) = value["choices"].as_array() {
                    if let Some(choice) = choices.first() {
                        text(&choice["delta"]["content"])?;
                        if let Some(reason) = choice["finish_reason"].as_str() {
                            self.reason = Some(reason.into());
                        }
                    }
                } else if !value["choices"].is_null() {
                    return Err(ProviderError::protocol("Invalid chat completion choices"));
                } else if value["usage"].is_null() {
                    self.unknown += 1;
                }
                let u = &value["usage"];
                if u.is_object() {
                    self.usage = Usage {
                        input: u["prompt_tokens"].as_u64(),
                        output: u["completion_tokens"].as_u64(),
                        cache_read: u["prompt_tokens_details"]["cached_tokens"]
                            .as_u64()
                            .or(u["cache_read_input_tokens"].as_u64()),
                        cache_write: u["prompt_tokens_details"]["cache_write_tokens"]
                            .as_u64()
                            .or(u["cache_creation_input_tokens"].as_u64()),
                    };
                }
            }
        }
        Ok(chunks)
    }
    fn anthropic_usage(&mut self, u: &Value) {
        self.usage.input = u["input_tokens"].as_u64().or(self.usage.input);
        self.usage.output = u["output_tokens"].as_u64().or(self.usage.output);
        self.usage.cache_read = u["cache_read_input_tokens"]
            .as_u64()
            .or(self.usage.cache_read);
        self.usage.cache_write = u["cache_creation_input_tokens"]
            .as_u64()
            .or(self.usage.cache_write);
    }
}

pub fn read(mut response: Response, p: Provider, secret: Option<Secret>) -> ChatStream {
    Box::pin(async_stream::try_stream! {
        let mut parser=Parser::default();
        let mut pending=Vec::new();
        let mut guarded=String::new();
        loop{
            let received=tokio::time::timeout(Duration::from_secs(120),response.chunk()).await
                .map_err(|_|ProviderError::new(ErrorKind::Unreachable,"Provider stream exceeded 120 seconds of inactivity",None))?
                .map_err(transport)?;
            let Some(bytes)=received else{break};
            let mut previous=0;
            for (offset,byte) in bytes.iter().enumerate(){
                if *byte!=b'\n'{continue}
                if pending.len()+offset-previous>MAX_FRAME {Err(ProviderError::protocol("SSE line exceeds the limit"))?;}
                pending.extend_from_slice(&bytes[previous..offset]);
                previous=offset+1;
                for chunk in parser.line(p,&pending,secret.as_ref())?{
                    if let ChatChunk::Text(text)=chunk{
                        let text=protect(&mut guarded,&text,secret.as_ref());
                        if !text.is_empty(){yield ChatChunk::Text(text);}
                    }
                }
                pending.clear();
                if parser.terminal{break}
            }
            if parser.terminal{break}
            if pending.len()+bytes.len()-previous>MAX_FRAME {Err(ProviderError::protocol("Partial SSE line exceeds the limit"))?;}
            pending.extend_from_slice(&bytes[previous..]);
        }
        if parser.unknown>0 {tracing::debug!(ignored_events=parser.unknown,"Ignored unrecognized provider SSE events");}
        if !parser.terminal && !(p==Provider::Gemini && parser.reason.is_some() && pending.is_empty() && parser.data.is_empty()){
            Err(ProviderError::protocol("Provider stream ended before a terminal event"))?;
        }
        if !guarded.is_empty(){yield ChatChunk::Text(guarded);}
        if parser.usage!=Usage::default(){yield ChatChunk::Usage(parser.usage);}
        let reason=parser.reason.map(|value|secret.as_ref().map_or_else(||value.clone(),|key|redact(&value,&[key.expose()])));
        yield ChatChunk::Finish(reason);
    })
}

fn protect(staged: &mut String, text: &str, secret: Option<&Secret>) -> String {
    let Some(secret) = secret.map(Secret::expose).filter(|value| !value.is_empty()) else {
        return text.into();
    };
    staged.push_str(text);
    // Redact matches from left to right and retain a suffix that can match the next event.
    let end = staged
        .match_indices(secret)
        .last()
        .map_or(0, |(at, matched)| at + matched.len());
    let keep = (1..secret.len().min(staged.len() - end + 1))
        .rev()
        .find(|&len| {
            secret.is_char_boundary(len)
                && staged.is_char_boundary(staged.len() - len)
                && staged.ends_with(&secret[..len])
        })
        .unwrap_or_default();
    let tail = staged.split_off(staged.len() - keep);
    let safe = redact(staged, &[secret]);
    *staged = tail;
    safe
}
