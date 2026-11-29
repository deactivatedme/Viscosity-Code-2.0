//! Carriers: length-prefixed frames over TCP (direct mode) and WebSocket helpers.

use std::sync::Arc;

use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
    sync::mpsc,
};
use tokio_tungstenite::{
    Connector, MaybeTlsStream, WebSocketStream, connect_async_tls_with_config,
    tungstenite::protocol::WebSocketConfig,
};

use crate::{
    Error, Result,
    secure::{Carrier, MAX_WIRE_FRAME},
};

const QUEUE: usize = 64;

/// Frames on a TCP stream: a 4-byte big-endian length, then the frame.
pub fn tcp_carrier(stream: TcpStream) -> Carrier {
    let _ = stream.set_nodelay(true);
    let (mut read, mut write) = stream.into_split();
    let (to_channel, rx) = mpsc::channel::<Vec<u8>>(QUEUE);
    let (tx, mut from_channel) = mpsc::channel::<Vec<u8>>(QUEUE);
    tokio::spawn(async move {
        while let Ok(length) = read.read_u32().await {
            let length = length as usize;
            if length == 0 || length > MAX_WIRE_FRAME {
                break;
            }
            let mut frame = vec![0u8; length];
            if read.read_exact(&mut frame).await.is_err() || to_channel.send(frame).await.is_err() {
                break;
            }
        }
    });
    tokio::spawn(async move {
        while let Some(frame) = from_channel.recv().await {
            let Ok(length) = u32::try_from(frame.len()) else {
                break;
            };
            if write.write_u32(length).await.is_err() || write.write_all(&frame).await.is_err() {
                break;
            }
        }
        let _ = write.shutdown().await;
    });
    Carrier { tx, rx }
}

pub type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

pub fn websocket_config() -> WebSocketConfig {
    WebSocketConfig::default()
        .max_message_size(Some(MAX_WIRE_FRAME + 16))
        .max_frame_size(Some(MAX_WIRE_FRAME + 16))
}

fn client_tls() -> Result<rustls::ClientConfig> {
    let mut roots = rustls::RootCertStore::empty();
    for certificate in rustls_native_certs::load_native_certs().certs {
        let _ = roots.add(certificate);
    }
    #[cfg(feature = "test-roots")]
    for certificate in test_roots::all() {
        let _ = roots.add(certificate);
    }
    Ok(rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .map_err(|error| Error::Relay(error.to_string()))?
    .with_root_certificates(roots)
    .with_no_client_auth())
}

/// Extra trust anchors for tests (a self-signed test CA). Compiled only with the
/// `test-roots` feature, which only test builds enable; certificate verification itself is
/// never disabled.
#[cfg(feature = "test-roots")]
pub mod test_roots {
    use rustls::pki_types::CertificateDer;
    use std::sync::Mutex;

    static ROOTS: Mutex<Vec<CertificateDer<'static>>> = Mutex::new(Vec::new());

    pub fn trust(certificate: CertificateDer<'static>) {
        ROOTS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(certificate);
    }

    pub(crate) fn all() -> Vec<CertificateDer<'static>> {
        ROOTS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
}

/// Validates a relay URL: `ws://` or `wss://`, no credentials, query, or fragment.
pub fn relay_url(text: &str) -> Result<url::Url> {
    let url = url::Url::parse(text.trim())
        .map_err(|_| Error::Relay("The relay URL is not valid".into()))?;
    if !matches!(url.scheme(), "ws" | "wss")
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(Error::Relay(
            "The relay URL must be ws:// or wss:// with a host and no credentials".into(),
        ));
    }
    Ok(url)
}

pub async fn connect(url: &url::Url) -> Result<Socket> {
    let connector = if url.scheme() == "wss" {
        Some(Connector::Rustls(Arc::new(client_tls()?)))
    } else {
        None
    };
    let (socket, _) = tokio::time::timeout(
        std::time::Duration::from_secs(15),
        connect_async_tls_with_config(url.as_str(), Some(websocket_config()), false, connector),
    )
    .await
    .map_err(|_| Error::Relay("The relay did not answer".into()))?
    .map_err(|error| Error::Relay(format!("Could not reach the relay: {error}")))?;
    Ok(socket)
}
