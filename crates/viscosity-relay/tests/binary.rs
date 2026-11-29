//! The relay binary: announces its URL, serves rooms, and stops on a signal.

use std::{
    io::{BufRead, BufReader},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

const RELAY: &str = env!("CARGO_BIN_EXE_viscosity-relay");

#[test]
fn announces_its_url_and_refuses_half_a_tls_configuration() {
    let mut child = Command::new(RELAY)
        .args(["--listen", "127.0.0.1:0"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut line = String::new();
    BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    let announced: serde_json::Value = serde_json::from_str(&line).unwrap();
    assert_eq!(announced["type"], "listening");
    let url = announced["url"].as_str().unwrap();
    assert!(url.starts_with("ws://127.0.0.1:"), "{url}");
    let address = url.trim_start_matches("ws://");
    assert!(std::net::TcpStream::connect(address).is_ok());
    #[cfg(unix)]
    {
        let started = Instant::now();
        Command::new("kill")
            .args(["-TERM", &child.id().to_string()])
            .status()
            .unwrap();
        loop {
            if let Some(status) = child.try_wait().unwrap() {
                assert!(status.success(), "{status}");
                break;
            }
            assert!(
                started.elapsed() < Duration::from_secs(6),
                "relay did not stop"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    #[cfg(not(unix))]
    {
        let _ = (Instant::now(), Duration::ZERO);
        child.kill().unwrap();
        child.wait().unwrap();
    }
    let output = Command::new(RELAY)
        .args(["--listen", "127.0.0.1:0", "--tls-cert", "cert.pem"])
        .output()
        .unwrap();
    assert!(!output.status.success());
}
