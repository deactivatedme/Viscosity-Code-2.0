use anyhow::{Context, Result, bail};
use futures_util::StreamExt;
use serde_json::Value;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio_tungstenite::{WebSocketStream, tungstenite::Message};

pub async fn frame<S: AsyncRead + AsyncWrite + Unpin>(
    socket: &mut WebSocketStream<S>,
) -> Result<Message> {
    socket
        .next()
        .await
        .context("WebSocket ended without a close frame")?
        .context("WebSocket receive failed")
}

pub async fn json<S: AsyncRead + AsyncWrite + Unpin>(
    socket: &mut WebSocketStream<S>,
) -> Result<Value> {
    loop {
        match frame(socket).await? {
            Message::Text(text) => {
                return serde_json::from_str(&text).context("Invalid JSON text frame");
            }
            Message::Ping(_) | Message::Pong(_) => continue,
            Message::Close(Some(close)) => {
                bail!(
                    "Unexpected WebSocket close {}: {}",
                    u16::from(close.code),
                    close.reason
                )
            }
            Message::Close(None) => bail!("Unexpected WebSocket close without code or reason"),
            Message::Binary(bytes) => {
                bail!("Unexpected WebSocket binary frame ({} bytes)", bytes.len())
            }
            Message::Frame(_) => bail!("Unexpected raw WebSocket frame"),
        }
    }
}
