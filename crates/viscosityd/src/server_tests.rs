#[path = "../tests/support/wire.rs"]
mod wire;

use super::*;
use std::path::Path;
use tokio::task::JoinHandle;
use tokio_tungstenite::{
    MaybeTlsStream, connect_async,
    tungstenite::{Error, client::IntoClientRequest},
};
use vc_host::HostConfig;

const TOKEN: &str = "test-only-012345678901234567890123456789";
type Client = WebSocketStream<MaybeTlsStream<TcpStream>>;

struct Fixture {
    host: Arc<Host>,
    _data: tempfile::TempDir,
    workspace: tempfile::TempDir,
    endpoint: String,
    stop: tokio::sync::oneshot::Sender<()>,
    server: JoinHandle<io::Result<()>>,
}

impl Fixture {
    async fn start() -> Self {
        let data = tempfile::tempdir().unwrap();
        let workspace = tempfile::tempdir().unwrap();
        let host = Host::new(HostConfig {
            launch_path: None,
            data_dir: data.path().into(),
            allowed_roots: Some(vec![workspace.path().into()]),
            remote: Default::default(),
            host_version: "test".into(),
        })
        .unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("ws://{}/rpc", listener.local_addr().unwrap());
        let (stop, stopped) = tokio::sync::oneshot::channel();
        let server = tokio::spawn(serve(
            listener,
            host.clone(),
            Sha256::digest(TOKEN).into(),
            vec!["http://localhost:4173".into()],
            async {
                let _ = stopped.await;
                Ok(())
            },
        ));
        Self {
            host,
            _data: data,
            workspace,
            endpoint,
            stop,
            server,
        }
    }

    async fn connect(&self) -> Client {
        connect_async(&self.endpoint).await.unwrap().0
    }
    async fn finish(self) {
        self.stop.send(()).unwrap();
        timeout(Duration::from_secs(5), self.server)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
    }
}

async fn send(client: &mut Client, value: Value) {
    client
        .send(Message::Text(value.to_string().into()))
        .await
        .unwrap();
}
async fn receive(client: &mut Client) -> Message {
    timeout(Duration::from_secs(7), wire::frame(client))
        .await
        .unwrap()
        .unwrap()
}
async fn receive_json(client: &mut Client) -> Value {
    timeout(Duration::from_secs(7), wire::json(client))
        .await
        .expect("RPC text frame timed out")
        .unwrap()
}
async fn auth(client: &mut Client, token: &str) {
    send(client, json!({"type":"auth","token":token})).await;
}
async fn rpc(client: &mut Client, method: &str, params: Value) -> Value {
    send(client, json!({"id": 7,"method":method,"params":params})).await;
    loop {
        let reply = receive_json(client).await;
        if reply["id"] == 7 {
            return reply;
        }
    }
}

#[tokio::test]
async fn wrong_token_closes_4401() {
    let fixture = Fixture::start().await;
    let mut client = fixture.connect().await;
    auth(&mut client, "wrong").await;
    let Message::Close(Some(frame)) = receive(&mut client).await else {
        panic!("expected close");
    };
    assert_eq!(u16::from(frame.code), 4401);
    fixture.finish().await;
}

#[tokio::test]
async fn unauthenticated_client_times_out() {
    let fixture = Fixture::start().await;
    let mut client = fixture.connect().await;
    assert!(matches!(receive(&mut client).await, Message::Close(_)));
    fixture.finish().await;
}

#[tokio::test]
async fn responds_to_ping_and_reports_the_close_reason() {
    let fixture = Fixture::start().await;
    let mut client = fixture.connect().await;
    auth(&mut client, TOKEN).await;
    assert_eq!(receive_json(&mut client).await["type"], "ready");
    client
        .send(Message::Ping(b"keepalive".as_slice().into()))
        .await
        .unwrap();
    assert_eq!(
        receive(&mut client).await,
        Message::Pong(b"keepalive".as_slice().into())
    );
    client
        .send(Message::Binary(vec![1, 2, 3].into()))
        .await
        .unwrap();
    let error = timeout(Duration::from_secs(7), wire::json(&mut client))
        .await
        .unwrap()
        .unwrap_err();
    assert_eq!(
        error.to_string(),
        "Unexpected WebSocket close 4400: Expected an RPC text frame"
    );
    fixture.finish().await;
}

#[tokio::test]
async fn disallowed_origin_is_403() {
    let fixture = Fixture::start().await;
    let mut request = fixture.endpoint.as_str().into_client_request().unwrap();
    request
        .headers_mut()
        .insert(ORIGIN, "https://example.org".parse().unwrap());
    let error = connect_async(request).await.unwrap_err();
    assert!(matches!(error, Error::Http(response) if response.status() == StatusCode::FORBIDDEN));
    fixture.finish().await;
}

#[tokio::test]
async fn authorized_hello_malformed_and_workspace_watch() {
    let fixture = Fixture::start().await;
    let mut client = fixture.connect().await;
    auth(&mut client, TOKEN).await;
    assert_eq!(receive_json(&mut client).await, json!({"type":"ready"}));
    assert_eq!(
        rpc(&mut client, "host.hello", json!({})).await["result"]["protocolVersion"],
        vc_protocol::PROTOCOL_VERSION
    );
    send(&mut client, json!({"id":10,"method":10})).await;
    let invalid = receive_json(&mut client).await;
    assert_eq!(invalid["id"], 10);
    assert_eq!(invalid["ok"], false);
    assert_eq!(invalid["error"]["code"], "invalid_request");

    client
        .send(Message::Text(r#"{"id":11,"method":"host.hello","#.into()))
        .await
        .unwrap();
    let malformed = receive_json(&mut client).await;
    assert_eq!(malformed["id"], 11);
    assert_eq!(malformed["error"]["code"], "invalid_request");

    let result = rpc(
        &mut client,
        "workspace.open",
        json!({"path":fixture.workspace.path()}),
    )
    .await;
    assert_eq!(result["ok"], true);
    let root = result["result"]["rootPath"].as_str().unwrap();
    let watched = rpc(&mut client, "fs.watch", json!({"path":root})).await;
    let watch_id = watched["result"]["watchId"].as_u64().unwrap();
    let path = Path::new(root).join("created.txt");
    std::fs::write(&path, "hi").unwrap();
    let frame = loop {
        let frame = receive_json(&mut client).await;
        if frame["event"] == "fs.changed" {
            break frame;
        }
    };
    assert_eq!(frame["event"], "fs.changed");
    assert_eq!(frame["payload"]["watchId"], watch_id);
    assert!(
        frame["payload"]["changes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|change| change["kind"] == "created" && change["path"] == json!(path))
    );
    fixture.finish().await;
}

#[tokio::test]
async fn accepts_a_frame_larger_than_the_default_frame_limit() {
    let fixture = Fixture::start().await;
    let mut client = fixture.connect().await;
    auth(&mut client, TOKEN).await;
    assert_eq!(receive_json(&mut client).await["type"], "ready");
    let reply = rpc(
        &mut client,
        "host.hello",
        json!({"padding": "x".repeat(17 << 20)}),
    )
    .await;
    assert_eq!(reply["ok"], true);
    fixture.finish().await;
}

#[tokio::test]
async fn terminal_data_round_trip_over_websocket() {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let fixture = Fixture::start().await;
    let mut client = fixture.connect().await;
    auth(&mut client, TOKEN).await;
    assert_eq!(receive_json(&mut client).await["type"], "ready");
    let workspace = rpc(
        &mut client,
        "workspace.open",
        json!({"path":fixture.workspace.path()}),
    )
    .await;
    #[cfg(unix)]
    let (program, args) = (
        "/bin/sh",
        vec!["-c", r#"read value; printf '%s' "$value"; exit 7"#],
    );
    #[cfg(windows)]
    let (program, args) = ("cmd.exe", vec!["/d", "/s", "/c", "echo ws-42 & exit /b 7"]);
    send(&mut client, json!({
        "id": 7, "method": "pty.spawn", "params": {
            "program":program, "args":args, "cwd":workspace["result"]["rootPath"], "cols":80, "rows":24
        }
    })).await;
    let (mut id, mut terminal_id, mut exit_code) = (None, None, None);
    let mut output = Vec::new();
    timeout(Duration::from_secs(20), async {
        while id.is_none() || exit_code.is_none() {
            let frame = wire::json(&mut client).await.unwrap();
            if frame["id"] == 7 {
                assert_eq!(frame["ok"], true, "{frame}");
                id = Some(frame["result"]["ptyId"].clone());
                #[cfg(unix)]
                send(
                    &mut client,
                    json!({"id":8,"method":"pty.write","params":{
                        "ptyId":id,"data":"ws-42\n"
                    }}),
                )
                .await;
            } else if matches!(frame["event"].as_str(), Some("pty.data" | "pty.exit")) {
                let payload = &frame["payload"];
                let expected = terminal_id.get_or_insert_with(|| payload["ptyId"].clone());
                assert_eq!(*expected, payload["ptyId"]);
                if frame["event"] == "pty.data" {
                    assert_eq!(payload["offset"], output.len());
                    output.extend(
                        STANDARD
                            .decode(payload["dataBase64"].as_str().unwrap())
                            .unwrap(),
                    );
                } else {
                    assert!(exit_code.is_none());
                    exit_code = payload["exitCode"].as_u64();
                    assert_eq!(exit_code, Some(7));
                }
            }
        }
    })
    .await
    .expect("PTY did not deliver its spawn response and exit");
    assert_eq!(terminal_id, id);
    assert!(String::from_utf8_lossy(&output).contains("ws-42"));
    assert_eq!(
        rpc(&mut client, "pty.close", json!({"ptyId":id})).await["ok"],
        true
    );
    fixture.finish().await;
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pipelined_pty_writes_are_echoed_in_frame_order() {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let fixture = Fixture::start().await;
    let mut client = fixture.connect().await;
    auth(&mut client, TOKEN).await;
    assert_eq!(receive_json(&mut client).await["type"], "ready");
    let workspace = rpc(
        &mut client,
        "workspace.open",
        json!({"path":fixture.workspace.path()}),
    )
    .await;
    send(
        &mut client,
        json!({"id":1,"method":"pty.spawn","params":{
            "program":"/bin/sh","args":["-c","stty -echo; printf ready; exec cat"],
            "cwd":workspace["result"]["rootPath"],"cols":80,"rows":24
        }}),
    )
    .await;
    let (mut id, mut output) = (None, Vec::new());
    let capture = |frame: &Value, output: &mut Vec<u8>| {
        if frame["event"] == "pty.data" {
            assert_eq!(frame["payload"]["offset"], output.len());
            output.extend(
                STANDARD
                    .decode(frame["payload"]["dataBase64"].as_str().unwrap())
                    .unwrap(),
            );
        }
    };
    while id.is_none() || output.len() < 5 {
        let frame = receive_json(&mut client).await;
        if frame["id"] == 1 {
            assert_eq!(frame["ok"], true, "{frame}");
            id = frame["result"]["ptyId"].as_str().map(str::to_owned);
        }
        capture(&frame, &mut output);
    }
    let id = id.unwrap();
    let expected = (0..2000)
        .map(|i| b'a' + ((i * i + 19 * i) % 23) as u8)
        .collect::<Vec<_>>();
    let bytes = [expected.as_slice(), b"\n"].concat();
    let mut request_id = 10;
    for chunk in bytes.chunks(32) {
        let first = request_id;
        for byte in chunk {
            send(
                &mut client,
                json!({"id":request_id,"method":"pty.write","params":{
                    "ptyId":id,"data":char::from(*byte).to_string()
                }}),
            )
            .await;
            request_id += 1;
        }
        let mut ack = HashSet::new();
        while ack.len() < chunk.len() {
            let frame = receive_json(&mut client).await;
            if let Some(id) = frame["id"].as_u64() {
                assert!((first..request_id).contains(&id));
                assert_eq!(frame["ok"], true, "{frame}");
                assert!(ack.insert(id));
            }
            capture(&frame, &mut output);
        }
    }
    let expected_output = [b"ready".as_slice(), &expected, b"\r\n"].concat();
    while output.len() < expected_output.len() {
        capture(&receive_json(&mut client).await, &mut output);
    }
    assert_eq!(output, expected_output);
    assert_eq!(
        rpc(&mut client, "pty.close", json!({"ptyId":id})).await["ok"],
        true
    );
    fixture.finish().await;
}

#[tokio::test]
async fn search_delivers_a_large_burst_without_dropping_the_rpc_connection() {
    let fixture = Fixture::start().await;
    let count = 2500;
    let nested = fixture.workspace.path().join("nested");
    std::fs::create_dir(&nested).unwrap();
    for index in 0..count {
        std::fs::write(nested.join(format!("entry-{index}.txt")), "needle").unwrap();
    }
    let mut client = fixture.connect().await;
    auth(&mut client, TOKEN).await;
    assert_eq!(receive_json(&mut client).await["type"], "ready");
    // The burst exercises search and the socket, without a second scanner
    // contending for the fixture's files.
    assert_eq!(
        rpc(
            &mut client,
            "settings.set",
            json!({
                "scope": "user", "key": "index.enabled", "value": false,
            })
        )
        .await["ok"],
        true
    );
    let opened = rpc(
        &mut client,
        "workspace.open",
        json!({"path":fixture.workspace.path()}),
    )
    .await;
    assert_eq!(opened["ok"], true, "{opened}");
    send(&mut client, json!({"id":8,"method":"search.start","params":{
        "root":opened["result"]["rootPath"],"query":"needle","isRegex":false,"caseSensitive":true,"wholeWord":false,
        "include":[],"exclude":[],"useIgnoreFiles":false
    }})).await;
    client
        .send(Message::Ping(b"search burst".as_slice().into()))
        .await
        .unwrap();
    let (mut started, mut done) = (false, None);
    let mut matched = HashSet::new();
    timeout(Duration::from_secs(30), async {
        while !started || done.is_none() {
            let frame = wire::json(&mut client).await.unwrap();
            if frame["id"] == 8 {
                assert_eq!(frame["ok"], true, "{frame}");
                started = true;
            }
            if frame["event"] == "search.matches" {
                let relative = frame["payload"]["relativePath"].as_str().unwrap();
                assert!(
                    relative.starts_with("nested/") && !relative.contains('\\'),
                    "{relative}"
                );
                assert!(
                    matched.insert(relative.to_owned()),
                    "duplicate match: {relative}"
                );
            }
            if frame["event"] == "search.done" {
                done = Some(frame["payload"].clone());
            }
        }
    })
    .await
    .unwrap_or_else(|_| {
        panic!(
            "Search burst stalled: started={started}, matches={}, done={done:?}",
            matched.len()
        )
    });
    assert_eq!(matched.len(), count);
    assert_eq!(done.unwrap()["matchCount"], count);
    assert_eq!(rpc(&mut client, "host.hello", json!({})).await["ok"], true);
    fixture.finish().await;
}

#[tokio::test]
async fn a_lagging_client_is_told_events_were_lost_and_keeps_its_connection() {
    let fixture = Fixture::start().await;
    let mut client = fixture.connect().await;
    auth(&mut client, TOKEN).await;
    assert_eq!(receive_json(&mut client).await["type"], "ready");
    // This test's runtime has one thread. While it is blocked in `join`, the connection
    // task cannot forward anything, so more events than the bus holds overflow its receiver.
    let host = fixture.host.clone();
    std::thread::spawn(move || {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async {
                for index in 0..300 {
                    host.dispatch(
                        "settings.set",
                        json!({"scope":"user","key":"test.lag","value":index}),
                    )
                    .await
                    .unwrap();
                }
            });
    })
    .join()
    .unwrap();
    let mut newest = None;
    let lost = loop {
        let frame = receive_json(&mut client).await;
        if frame["event"] == "host.eventsLost" {
            break frame["payload"]["count"].as_u64().unwrap();
        }
        newest = frame["payload"]["value"].as_u64();
    };
    // The loss is reported before the events that survived it, and nothing was closed.
    assert_eq!(newest, None);
    assert_eq!(lost, 300 - 256);
    while newest != Some(299) {
        let frame = receive_json(&mut client).await;
        assert_eq!(frame["event"], "settings.changed", "{frame}");
        newest = frame["payload"]["value"].as_u64();
    }
    assert_eq!(rpc(&mut client, "host.hello", json!({})).await["ok"], true);
    fixture.finish().await;
}
