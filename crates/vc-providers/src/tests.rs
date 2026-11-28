use super::*;
use futures_util::StreamExt;
use std::io;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
};
use vc_protocol::{AccountAuth, ErrorCode};

const FIXTURE: &str = "local-conformance-secret";
struct Captured {
    head: String,
    body: Value,
}
async fn capture(socket: &mut TcpStream) -> io::Result<Captured> {
    let mut bytes = Vec::new();
    while !bytes.ends_with(b"\r\n\r\n") {
        bytes.push(socket.read_u8().await?);
        assert!(bytes.len() < 32768);
    }
    let head = String::from_utf8(bytes).unwrap();
    let size = head
        .lines()
        .find_map(|line| {
            line.to_ascii_lowercase()
                .strip_prefix("content-length:")
                .and_then(|n| n.trim().parse::<usize>().ok())
        })
        .unwrap_or_default();
    let mut body = vec![0; size];
    socket.read_exact(&mut body).await?;
    Ok(Captured {
        head,
        body: serde_json::from_slice(&body).unwrap_or(Value::Null),
    })
}
async fn server(responses: Vec<String>) -> (String, tokio::task::JoinHandle<Vec<Captured>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let requests = tokio::spawn(async move {
        let mut requests = Vec::new();
        for response in responses {
            let (mut client, _) = listener.accept().await.unwrap();
            requests.push(capture(&mut client).await.unwrap());
            client.write_all(response.as_bytes()).await.unwrap();
        }
        requests
    });
    (base, requests)
}
fn response(status: u16, headers: &str, body: &str) -> String {
    format!(
        "HTTP/1.1 {status} Fixture\r\nContent-Length: {}\r\nConnection: close\r\n{headers}\r\n{body}",
        body.len()
    )
}
fn sse(frames: &[&str]) -> String {
    frames
        .iter()
        .map(|f| format!("data: {f}\r\n\r\n"))
        .collect()
}
fn account(provider: &str, base: String) -> ProviderAccount {
    ProviderAccount {
        id: "fixture".into(),
        provider: provider.into(),
        alias: "fixture".into(),
        auth_method: AccountAuth::ApiKey,
        env_var: None,
        base_url: base,
        metered: true,
        enabled: true,
        priority: 0,
        status: None,
        created_at: String::new(),
        updated_at: String::new(),
        allow_plain_http: false,
        has_secret: true,
    }
}
fn message() -> Vec<Message> {
    vec![Message {
        role: Role::User,
        content: "Test message".into(),
    }]
}

#[tokio::test]
async fn documented_models_and_stream_families() {
    let cases = [
        (
            "openai",
            "/v1/models",
            "/v1/chat/completions",
            "authorization: bearer",
            r#"{"data":[{"id":"fixture-model"}]}"#,
            sse(&[
                r#"{"choices":[{"delta":{"content":"hello "},"finish_reason":null}]}"#,
                r#"{"choices":[{"delta":{"content":"world"},"finish_reason":"stop"}]}"#,
                r#"{"choices":[],"usage":{"prompt_tokens":15,"completion_tokens":2,"prompt_tokens_details":{"cached_tokens":3}}}"#,
                "[DONE]",
            ]),
        ),
        (
            "anthropic",
            "/v1/models",
            "/v1/messages",
            "x-api-key:",
            r#"{"data":[{"id":"fixture-model","display_name":"Fixture","max_input_tokens":10000}],"has_more":false}"#,
            sse(&[
                r#"{"type":"message_start","message":{"usage":{"input_tokens":15,"output_tokens":1,"cache_read_input_tokens":3,"cache_creation_input_tokens":1}}}"#,
                r#"{"type":"content_block_delta","delta":{"type":"text_delta","text":"hello "}}"#,
                r#"{"type":"content_block_delta","delta":{"type":"text_delta","text":"world"}}"#,
                r#"{"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":2}}"#,
                r#"{"type":"message_stop"}"#,
            ]),
        ),
        (
            "gemini",
            "/v1beta/models",
            "/v1beta/models/fixture-model:streamGenerateContent?alt=sse",
            "x-goog-api-key:",
            r#"{"models":[{"name":"models/fixture-model","displayName":"Fixture","inputTokenLimit":10000,"supportedGenerationMethods":["generateContent"]}]}"#,
            sse(&[
                r#"{"candidates":[{"content":{"parts":[{"text":"hello "}]}}]}"#,
                r#"{"candidates":[{"content":{"parts":[{"text":"world"}]},"finishReason":"STOP"}],"usageMetadata":{"promptTokenCount":15,"candidatesTokenCount":2,"cachedContentTokenCount":3}}"#,
            ]),
        ),
    ];
    for (family, models, chat, credential, list, events) in cases {
        let (base, requests) = server(vec![
            response(200, "Content-Type: application/json\r\n", list),
            response(200, "Content-Type: text/event-stream\r\n", &events),
        ])
        .await;
        let a = account(
            family,
            if family == "openai" {
                format!("{base}/v1")
            } else {
                base
            },
        );
        let client = Http::new().unwrap();
        let key = Secret::new(FIXTURE.into());
        let discovered = client.models(&a, Some(&key)).await.unwrap();
        assert_eq!(discovered.len(), 1);
        if family != "openai" {
            assert_eq!(discovered[0].context_window, Some(10000));
        }
        let chunks = client
            .chat(
                &a,
                Some(key),
                &discovered[0].model_id,
                &message(),
                Some("System prompt"),
            )
            .await
            .unwrap()
            .collect::<Vec<_>>()
            .await
            .into_iter()
            .collect::<std::result::Result<Vec<_>, _>>()
            .unwrap();
        assert_eq!(
            &chunks[..2],
            &[
                ChatChunk::Text("hello ".into()),
                ChatChunk::Text("world".into())
            ]
        );
        assert_eq!(
            chunks[2],
            ChatChunk::Usage(Usage {
                input: Some(15),
                output: Some(2),
                cache_read: Some(3),
                cache_write: (family == "anthropic").then_some(1)
            })
        );
        assert!(matches!(chunks.last(), Some(ChatChunk::Finish(Some(_)))));
        let captured = requests.await.unwrap();
        assert!(captured[0].head.starts_with(&format!("GET {models} HTTP/")));
        assert!(captured[1].head.starts_with(&format!("POST {chat} HTTP/")));
        for req in &captured {
            assert!(
                req.head
                    .lines()
                    .any(|line| line.to_ascii_lowercase().starts_with(credential)
                        && line.ends_with(FIXTURE))
            );
            assert!(!req.head.lines().next().unwrap().contains(FIXTURE));
        }
        let body = &captured[1].body;
        assert_eq!(body["tools"], Value::Null);
        match family {
            "anthropic" => {
                assert!(captured[1].head.contains("anthropic-version: 2023-06-01"));
                assert_eq!(body["system"], "System prompt");
                assert_eq!(body["stream"], true);
                assert_eq!(body["max_tokens"], 4096);
            }
            "gemini" => {
                assert_eq!(body["contents"][0]["parts"][0]["text"], "Test message");
                assert_eq!(
                    body["systemInstruction"]["parts"][0]["text"],
                    "System prompt"
                );
            }
            _ => {
                assert_eq!(body["stream_options"]["include_usage"], true);
                assert_eq!(body["messages"][0]["role"], "system");
            }
        }
    }
}

#[tokio::test]
async fn http_errors_redirects_and_key_redaction() {
    let client = Http::new().unwrap();
    for (status, kind) in [
        (401, ErrorKind::Auth),
        (403, ErrorKind::Auth),
        (429, ErrorKind::RateLimit),
        (404, ErrorKind::NotFound),
        (400, ErrorKind::InvalidRequest),
        (529, ErrorKind::Overloaded),
        (500, ErrorKind::Other),
        (307, ErrorKind::Other),
    ] {
        let raw = json!({"error":{"message":format!("Denied {FIXTURE}")}}).to_string();
        let (url, seen) = server(vec![response(
            status,
            "Retry-After: 17\r\nLocation: http://unreachable.invalid/\r\n",
            &raw,
        )])
        .await;
        let error = client
            .models(&account("openai", url), Some(&Secret::new(FIXTURE.into())))
            .await
            .unwrap_err();
        assert_eq!(error.kind, kind);
        assert_eq!(error.status, Some(status));
        assert_eq!(error.retry_after_secs, Some(17));
        assert_eq!(error.message, "Denied [redacted]");
        assert!(!format!("{error:?} {error}").contains(FIXTURE));
        assert_eq!(seen.await.unwrap().len(), 1);
    }
    let gone = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", gone.local_addr().unwrap());
    drop(gone);
    assert_eq!(
        client
            .models(&account("openai", endpoint), None)
            .await
            .unwrap_err()
            .kind,
        ErrorKind::Unreachable
    );
}

#[tokio::test]
async fn rejects_malformed_truncated_and_disconnected_streams() {
    let client = Http::new().unwrap();
    for (wire,kind) in [
        (response(200,"Content-Type: text/event-stream\r\n","data: {not-json}\n\n"),ErrorKind::Protocol),
        (response(200,"Content-Type: text/event-stream\r\n","data: {\"choices\":[]}\n\n"),ErrorKind::Protocol),
        ("HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: 8000\r\nConnection: close\r\n\r\ndata: {\"choices\":[]}\n\n".into(),ErrorKind::Unreachable),
    ]{
        let (url,seen)=server(vec![wire]).await;
        let stream=client.chat(&account("openai",url),None,"fixture-model",&message(),None).await.unwrap();
        let error=stream.collect::<Vec<_>>().await.into_iter().find_map(std::result::Result::err).unwrap();
        assert_eq!(error.kind,kind);
        seen.await.unwrap();
    }
}

#[tokio::test]
async fn openrouter_pricing_and_cross_chunk_redaction() {
    let cut = FIXTURE.len() / 2;
    let first = json!({"choices":[{"delta":{"content":FIXTURE[..cut]}}]}).to_string();
    let second = json!({"choices":[{"delta":{"content":FIXTURE[cut..]},"finish_reason":"stop"}]})
        .to_string();
    let stream = sse(&[&first, &second, "[DONE]"]);
    let (base,seen)=server(vec![
        response(200,"",r#"{"data":[{"id":"test/id","context_length":1024,"pricing":{"prompt":"0.000002","completion":"0.000003"}}]}"#),
        response(200,"Content-Type: text/event-stream\r\n",&stream),
    ]).await;
    let client = Http::new().unwrap();
    let a = account("openrouter", base);
    let key = Secret::new(FIXTURE.into());
    let models = client.models(&a, Some(&key)).await.unwrap();
    assert_eq!(models[0].input_price_per_mtok, Some(2.0));
    assert_eq!(models[0].output_price_per_mtok, Some(3.0));
    assert_eq!(models[0].price_source.as_deref(), Some("provider"));
    let chunks = client
        .chat(&a, Some(key), "test/id", &message(), None)
        .await
        .unwrap()
        .collect::<Vec<_>>()
        .await;
    assert!(matches!(&chunks[0],Ok(ChatChunk::Text(text)) if text=="[redacted]"));
    assert_eq!(seen.await.unwrap()[1].body["usage"]["include"], true);
}

#[test]
fn account_base_url_and_environment_validation() {
    for base in [
        "http://localhost:1234/v1",
        "http://127.3.2.1/v1",
        "http://[::1]/v1",
        "https://example.com/v1",
    ] {
        assert!(normalize_base(Provider::Compatible, Some(base), false).is_ok());
    }
    for base in [
        "http://example.com",
        "file:///tmp",
        "https://user:secret@example.com",
        "https://example.com?v=secret",
        "http://localhost.example.com",
    ] {
        assert_eq!(
            normalize_base(Provider::Compatible, Some(base), false)
                .unwrap_err()
                .code,
            ErrorCode::InvalidParams
        );
    }
    assert!(normalize_base(Provider::Compatible, Some("http://example.com"), true).is_ok());
    assert!(valid_env_name("_A99"));
    assert!(!valid_env_name("9KEY"));
}

#[tokio::test]
async fn ollama_and_lm_studio_use_loopback_openai_compatible_resources() {
    let client = Http::new().unwrap();
    for family in ["ollama", "lmstudio"] {
        let events = sse(&[
            r#"{"choices":[{"delta":{"content":"local"},"finish_reason":"stop"}]}"#,
            "[DONE]",
        ]);
        let (base, requests) = server(vec![
            response(200, "", r#"{"data":[{"id":"local-model"}]}"#),
            response(200, "Content-Type: text/event-stream\r\n", &events),
        ])
        .await;
        let a = account(
            family,
            if family == "lmstudio" {
                format!("{base}/v1")
            } else {
                base
            },
        );
        let models = client.models(&a, None).await.unwrap();
        assert_eq!(models[0].model_id, "local-model");
        let chunks = client
            .chat(&a, None, "local-model", &message(), None)
            .await
            .unwrap()
            .collect::<Vec<_>>()
            .await;
        assert!(matches!(&chunks[0],Ok(ChatChunk::Text(text)) if text=="local"));
        let captured = requests.await.unwrap();
        assert!(captured[0].head.starts_with("GET /v1/models HTTP/"));
        assert!(
            captured[1]
                .head
                .starts_with("POST /v1/chat/completions HTTP/")
        );
        assert!(
            !captured
                .iter()
                .any(|request| request.head.contains("authorization:"))
        );
        if family == "ollama" {
            assert_eq!(captured[1].body["stream_options"]["include_usage"], true);
        }
    }
}

#[tokio::test]
async fn anthropic_and_gemini_share_redacted_http_and_sse_error_handling() {
    let client = Http::new().unwrap();
    for family in ["anthropic", "gemini"] {
        for (code, kind) in [(401, ErrorKind::Auth), (429, ErrorKind::RateLimit)] {
            let body = json!({"error":{"message":FIXTURE}}).to_string();
            let (url, requests) = server(vec![response(code, "Retry-After: 3\r\n", &body)]).await;
            let result = client
                .models(&account(family, url), Some(&Secret::new(FIXTURE.into())))
                .await
                .unwrap_err();
            assert_eq!(result.kind, kind);
            assert_eq!(result.retry_after_secs, Some(3));
            assert_eq!(result.message, "[redacted]");
            requests.await.unwrap();
        }
        for (body,expected) in [
            (response(200,"","data: malformed\n\n"),ErrorKind::Protocol),
            ("HTTP/1.1 200 OK\r\nContent-Length: 200\r\nConnection: close\r\n\r\ndata: {\"ignored\":true}\n\n".into(),ErrorKind::Unreachable),
        ] {
            let (url,requests)=server(vec![body]).await;
            let chunks=client.chat(&account(family,url),Some(Secret::new(FIXTURE.into())),"model",&message(),None)
                .await.unwrap().collect::<Vec<_>>().await;
            assert_eq!(chunks.into_iter().find_map(std::result::Result::err).unwrap().kind,expected);
            requests.await.unwrap();
        }
    }
}
