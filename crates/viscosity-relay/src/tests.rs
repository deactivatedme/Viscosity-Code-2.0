use super::*;
use std::sync::Mutex as StdMutex;
use vc_share::{Message, RateLimit, Ticket, TicketKind, Tickets, accept, relay, secure, unix_now};
use zeroize::Zeroizing;

struct Running {
    url: String,
    stop: Option<tokio::sync::oneshot::Sender<()>>,
    done: tokio::task::JoinHandle<Arc<Stats>>,
}

async fn start(config: Config) -> Running {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}", listener.local_addr().unwrap());
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let done = tokio::spawn(serve(listener, config, async move {
        let _ = stopped.await;
    }));
    Running {
        url,
        stop: Some(stop),
        done,
    }
}

fn parse(url: &str) -> url::Url {
    vc_share::wire::relay_url(url).unwrap()
}

const ROOM: &str = "room-0123456789abcdef";

async fn pair(
    url: &str,
    room: &str,
    psk: [u8; 32],
) -> (vc_share::Channel, vc_share::Channel, relay::HostLink) {
    let mut link = relay::host(&parse(url), room).await.unwrap();
    let tickets = Tickets::default();
    let ticket = vc_share::random_bytes();
    tickets.insert(
        ticket,
        Ticket {
            psk: Zeroizing::new(psk),
            expires_at: unix_now() + 60,
            kind: TicketKind::Invite {
                invite_id: "i".into(),
            },
        },
    );
    let carrier = relay::guest(&parse(url), room).await.unwrap();
    let guest = tokio::spawn(async move { secure::initiate(carrier, ticket, &psk).await });
    let host_carrier = link.carriers.recv().await.unwrap();
    let limit = StdMutex::new(RateLimit::default());
    let host = accept(host_carrier, &tickets, &limit)
        .await
        .unwrap()
        .channel;
    (guest.await.unwrap().unwrap(), host, link)
}

#[tokio::test]
async fn the_relay_forwards_frames_without_ever_seeing_plaintext() {
    let (tap, mut tapped) = mpsc::unbounded_channel();
    let relay = start(Config {
        tap: Some(tap),
        ..Config::default()
    })
    .await;
    let (mut guest, mut host, _link) = pair(&relay.url, ROOM, [8; 32]).await;
    let marker = "MARKER-codeshare-plaintext-4f1c";
    guest
        .outgoing
        .send(Message::Rpc(format!("{{\"secret\":\"{marker}\"}}")))
        .await
        .unwrap();
    assert!(
        matches!(host.incoming.recv().await, Some(Message::Rpc(text)) if text.contains(marker))
    );
    host.outgoing
        .send(Message::Rpc(marker.repeat(40_000)))
        .await
        .unwrap();
    assert!(
        matches!(guest.incoming.recv().await, Some(Message::Rpc(text)) if text.contains(marker))
    );
    let mut seen = Vec::new();
    while let Ok(frame) = tapped.try_recv() {
        seen.extend_from_slice(&frame);
    }
    assert!(seen.len() > 1_000_000);
    assert!(
        !seen
            .windows(marker.len())
            .any(|window| window == marker.as_bytes()),
        "the relay saw plaintext"
    );
}

#[tokio::test]
async fn two_guests_in_one_room_are_isolated() {
    let relay = start(Config::default()).await;
    let url = parse(&relay.url);
    let mut link = relay::host(&url, ROOM).await.unwrap();
    let mut first = relay::guest(&url, ROOM).await.unwrap();
    let mut second = relay::guest(&url, ROOM).await.unwrap();
    let mut a = link.carriers.recv().await.unwrap();
    let b = link.carriers.recv().await.unwrap();
    first.tx.send(b"from-first".to_vec()).await.unwrap();
    assert_eq!(a.rx.recv().await.unwrap(), b"from-first");
    a.tx.send(b"to-first".to_vec()).await.unwrap();
    assert_eq!(first.rx.recv().await.unwrap(), b"to-first");
    assert!(
        tokio::time::timeout(Duration::from_millis(300), second.rx.recv())
            .await
            .is_err()
    );
    drop(b);
}

async fn refused(url: &str, hello: relay::Control) -> String {
    use futures_util::{SinkExt, StreamExt};
    let (mut socket, _) = tokio_tungstenite::connect_async(url).await.unwrap();
    socket.send(Ws::Text(hello.text().into())).await.unwrap();
    match socket.next().await {
        Some(Ok(Ws::Text(text))) => match serde_json::from_str(&text).unwrap() {
            relay::Control::Error { reason } => reason,
            other => panic!("expected refusal, got {other:?}"),
        },
        other => panic!("expected refusal, got {other:?}"),
    }
}

#[tokio::test]
async fn limits_are_enforced() {
    let relay = start(Config {
        max_rooms: 1,
        max_connections_per_ip: 6,
        ..Config::default()
    })
    .await;
    let url = parse(&relay.url);
    let _link = relay::host(&url, ROOM).await.unwrap();
    assert!(
        refused(&relay.url, relay::Control::Host { room: ROOM.into() })
            .await
            .contains("already")
    );
    assert!(
        refused(
            &relay.url,
            relay::Control::Host {
                room: "another-room-0123456789".into()
            }
        )
        .await
        .contains("full")
    );
    assert!(
        refused(
            &relay.url,
            relay::Control::Guest {
                room: "missing-room-0123456789".into()
            }
        )
        .await
        .contains("No host")
    );
    let mut guests = Vec::new();
    for _ in 0..4 {
        guests.push(relay::guest(&url, ROOM).await.unwrap());
    }
    assert!(
        refused(&relay.url, relay::Control::Guest { room: ROOM.into() })
            .await
            .contains("full")
    );
    // One host and four guests are open; the per-IP limit of 6 admits one more socket.
    tokio::time::sleep(Duration::from_millis(300)).await;
    let (_extra, _) = tokio_tungstenite::connect_async(relay.url.as_str())
        .await
        .unwrap();
    assert!(
        tokio_tungstenite::connect_async(relay.url.as_str())
            .await
            .is_err()
    );
    // Oversized frames close the sender's connection.
    let mut big = guests.pop().unwrap();
    big.tx.send(vec![0; 2 * 1024 * 1024]).await.unwrap();
    assert!(
        tokio::time::timeout(Duration::from_secs(5), big.rx.recv())
            .await
            .unwrap()
            .is_none()
    );
}

#[tokio::test]
async fn idle_rooms_close_and_shutdown_is_graceful() {
    let mut relay = start(Config {
        idle_timeout: Duration::from_millis(400),
        ..Config::default()
    })
    .await;
    let url = parse(&relay.url);
    let mut link = relay::host(&url, ROOM).await.unwrap();
    let mut guest = relay::guest(&url, ROOM).await.unwrap();
    let _carrier = link.carriers.recv().await.unwrap();
    assert!(
        tokio::time::timeout(Duration::from_secs(5), guest.rx.recv())
            .await
            .unwrap()
            .is_none()
    );
    link.connected.wait_for(|up| !*up).await.unwrap();
    let mut link = relay::host(&url, "second-room-0123456789").await.unwrap();
    relay.stop.take().unwrap().send(()).unwrap();
    link.connected.wait_for(|up| !*up).await.unwrap();
    let stats = tokio::time::timeout(Duration::from_secs(10), &mut relay.done)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(stats.rooms_opened.load(Ordering::Relaxed), 2);
    assert_eq!(stats.rooms_closed.load(Ordering::Relaxed), 2);
}
