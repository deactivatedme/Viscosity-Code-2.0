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
            host,
            Sha256::digest(TOKEN).into(),
            vec!["http://localhost:4173".into()],
            async {
                let _ = stopped.await;
                Ok(())
            },
        ));
        Self {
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
    timeout(Duration::from_secs(7), client.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap()
}
async fn receive_json(client: &mut Client) -> Value {
    serde_json::from_str(receive(client).await.to_text().unwrap()).unwrap()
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
        1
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
    let (program, args) = ("/bin/sh", Vec::<&str>::new());
    #[cfg(windows)]
    let (program, args) = ("cmd.exe", vec!["/d", "/q", "/k", "echo ws-42"]);
    let session = rpc(
        &mut client,
        "pty.spawn",
        json!({
            "program":program, "args":args, "cwd":workspace["result"]["rootPath"], "cols":80, "rows":24
        }),
    )
    .await;
    assert_eq!(session["ok"], true);
    let id = &session["result"]["ptyId"];
    #[cfg(unix)]
    send(
        &mut client,
        json!({"id":8,"method":"pty.write","params":{"ptyId":id,"data":"echo ws-$((40+2))\n"}}),
    )
    .await;
    let mut output = Vec::new();
    loop {
        let frame = receive_json(&mut client).await;
        if frame["event"] != "pty.data" {
            assert_ne!(frame["event"], "pty.exit");
            continue;
        }
        assert_eq!(&frame["payload"]["ptyId"], id);
        output.extend(
            STANDARD
                .decode(frame["payload"]["dataBase64"].as_str().unwrap())
                .unwrap(),
        );
        if String::from_utf8_lossy(&output).contains("ws-42") {
            break;
        }
    }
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
    for index in 0..count {
        std::fs::write(
            fixture.workspace.path().join(format!("entry-{index}.txt")),
            "needle",
        )
        .unwrap();
    }
    let mut client = fixture.connect().await;
    auth(&mut client, TOKEN).await;
    assert_eq!(receive_json(&mut client).await["type"], "ready");
    let opened = rpc(
        &mut client,
        "workspace.open",
        json!({"path":fixture.workspace.path()}),
    )
    .await;
    assert_eq!(opened["ok"], true);
    send(&mut client, json!({"id":8,"method":"search.start","params":{
        "root":fixture.workspace.path(),"query":"needle","isRegex":false,"caseSensitive":true,"wholeWord":false,
        "include":[],"exclude":[],"useIgnoreFiles":false
    }})).await;
    let mut matches = 0;
    let done = loop {
        let response = receive_json(&mut client).await;
        if response["id"] == 8 {
            assert_eq!(response["ok"], true);
        }
        if response["event"] == "search.matches" {
            matches += 1;
        }
        if response["event"] == "search.done" {
            break response["payload"].clone();
        }
    };
    assert_eq!(matches, count);
    assert_eq!(done["matchCount"], count);
    fixture.finish().await;
}
