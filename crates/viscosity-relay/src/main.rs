#![forbid(unsafe_code)]

use std::{net::SocketAddr, path::PathBuf, sync::Arc, time::Duration};

use anyhow::{Context, Result};
use clap::Parser;
use rustls_pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject};
use tokio::net::TcpListener;

/// Codeshare relay: forwards end-to-end encrypted frames between a host and up to four guests.
#[derive(Parser)]
#[command(version, about)]
struct Args {
    /// Address and port to listen on.
    #[arg(long, default_value = "127.0.0.1:8787")]
    listen: SocketAddr,
    /// PEM certificate chain; with --tls-key, serves wss:// directly.
    #[arg(long, requires = "tls_key")]
    tls_cert: Option<PathBuf>,
    /// PEM private key for --tls-cert.
    #[arg(long, requires = "tls_cert")]
    tls_key: Option<PathBuf>,
    /// Maximum number of open rooms.
    #[arg(long, default_value_t = 256)]
    max_rooms: usize,
    /// Maximum frame size in bytes.
    #[arg(long, default_value_t = 1024 * 1024 + 4)]
    max_frame: usize,
    /// Close rooms without traffic for this many seconds.
    #[arg(long, default_value_t = 600)]
    idle_timeout: u64,
    /// Maximum simultaneous connections from one IP address.
    #[arg(long, default_value_t = 16)]
    max_connections_per_ip: usize,
}

fn tls(cert: &PathBuf, key: &PathBuf) -> Result<tokio_rustls::TlsAcceptor> {
    let chain = CertificateDer::pem_file_iter(cert)
        .context("Cannot read the TLS certificate")?
        .collect::<Result<Vec<_>, _>>()
        .context("Invalid TLS certificate")?;
    let key = PrivateKeyDer::from_pem_file(key).context("Cannot read the TLS private key")?;
    let config = rustls::ServerConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()?
    .with_no_client_auth()
    .with_single_cert(chain, key)
    .context("The TLS certificate and key do not match")?;
    Ok(tokio_rustls::TlsAcceptor::from(Arc::new(config)))
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .init();
    let args = Args::parse();
    let tls = match (&args.tls_cert, &args.tls_key) {
        (Some(cert), Some(key)) => Some(Arc::new(tls(cert, key)?)),
        _ => None,
    };
    let config = viscosity_relay::Config {
        max_rooms: args.max_rooms,
        max_frame: args.max_frame.max(1024),
        idle_timeout: Duration::from_secs(args.idle_timeout.max(10)),
        max_connections_per_ip: args.max_connections_per_ip.max(1),
        tls,
        tap: None,
    };
    let listener = TcpListener::bind(args.listen)
        .await
        .with_context(|| format!("Cannot listen on {}", args.listen))?;
    let scheme = if config.tls.is_some() { "wss" } else { "ws" };
    println!(
        "{}",
        serde_json::json!({ "type": "listening", "url": format!("{scheme}://{}", listener.local_addr()?) })
    );
    viscosity_relay::serve(listener, config, shutdown()).await;
    Ok(())
}

async fn shutdown() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        match (
            signal(SignalKind::terminate()),
            signal(SignalKind::interrupt()),
        ) {
            (Ok(mut terminate), Ok(mut interrupt)) => {
                tokio::select! {
                    _ = terminate.recv() => {}
                    _ = interrupt.recv() => {}
                }
            }
            _ => std::future::pending().await,
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}
