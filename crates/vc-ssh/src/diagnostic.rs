use std::{fmt, io};
use vc_protocol::{RpcError, SshDiagnostic};

#[derive(Debug)]
pub struct Failure(pub Box<SshDiagnostic>);
pub type Result<T> = std::result::Result<T, Failure>;

pub fn failure(kind: &str, detail: impl Into<String>) -> Failure {
    let (summary, suggestion) = match kind {
        "dns" => (
            "Could not resolve the server",
            "Check the hostname and DNS configuration.",
        ),
        "connection_refused" => (
            "SSH connection refused",
            "Check the SSH port and whether sshd is listening.",
        ),
        "timeout" => (
            "SSH operation timed out",
            "Check the network and the connection timeout.",
        ),
        "network_unreachable" => (
            "SSH server is unreachable",
            "Check the network route to the server.",
        ),
        "host_key_unknown" => (
            "Unknown SSH host key",
            "Compare the fingerprint with one obtained directly from the server.",
        ),
        "host_key_mismatch" => (
            "SSH host key changed",
            "Verify the server identity before removing the old key.",
        ),
        "auth_failed" => (
            "SSH authentication failed",
            "Verify the username and configured authentication method.",
        ),
        "passphrase_required" => (
            "Private key passphrase required",
            "Enter the passphrase for this key.",
        ),
        "agent_unavailable" => (
            "SSH agent unavailable",
            "Start the agent and load an authorized key.",
        ),
        "key_file" => (
            "Cannot load SSH private key",
            "Check the key path, file permissions and key format.",
        ),
        "jump_host" => (
            "Connection through the jump server failed",
            "Check the jump server's SSH settings and network reachability.",
        ),
        "channel_open_failed" => (
            "SSH channel could not be opened",
            "Check the sshd channel and forwarding policy.",
        ),
        "port_in_use" => (
            "Local port is already in use",
            "Choose a different local port or use 0.",
        ),
        "helper_not_running" => (
            "Remote helper did not start",
            "Check that the installed helper can run on this server.",
        ),
        "helper_version_mismatch" => (
            "Remote helper protocol version differs",
            "Install the helper for this version of Viscosity Code.",
        ),
        "helper_outdated" => (
            "Remote daemon was started by another version",
            "Stop the remote daemon and attach again to start this version. Stopping ends the work it is running.",
        ),
        "helper_unresponsive" => (
            "Remote daemon did not answer",
            "Try again. If it stays unresponsive, end its process on the server.",
        ),
        "disconnected" => ("SSH connection lost", "Reconnect to the server."),
        _ => (
            "SSH protocol operation failed",
            "Check the server log and SSH configuration.",
        ),
    };
    Failure(Box::new(SshDiagnostic {
        kind: kind.into(),
        summary: summary.into(),
        detail: detail.into(),
        suggestion: suggestion.into(),
        extra: Default::default(),
    }))
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.0.summary, self.0.detail)
    }
}
impl std::error::Error for Failure {}

impl From<Failure> for RpcError {
    fn from(error: Failure) -> Self {
        let code = match error.0.kind.as_str() {
            "timeout" => RpcError::timeout(&error.0.summary),
            "port_in_use" => RpcError::conflict(&error.0.summary),
            "auth_failed" | "passphrase_required" | "host_key_unknown" | "host_key_mismatch" => {
                RpcError::permission_denied(&error.0.summary)
            }
            _ => RpcError::unavailable(&error.0.summary),
        };
        code.with_details(serde_json::json!(*error.0))
    }
}

impl From<io::Error> for Failure {
    fn from(error: io::Error) -> Self {
        let kind = match error.kind() {
            io::ErrorKind::ConnectionRefused => "connection_refused",
            io::ErrorKind::TimedOut => "timeout",
            io::ErrorKind::NetworkUnreachable | io::ErrorKind::HostUnreachable => {
                "network_unreachable"
            }
            io::ErrorKind::AddrInUse => "port_in_use",
            io::ErrorKind::ConnectionReset
            | io::ErrorKind::BrokenPipe
            | io::ErrorKind::ConnectionAborted => "disconnected",
            _ => "protocol",
        };
        failure(kind, error.to_string())
    }
}

impl From<russh::Error> for Failure {
    fn from(error: russh::Error) -> Self {
        use russh::Error;
        let kind = match error {
            Error::IO(error) => return error.into(),
            Error::ChannelOpenFailure(_) | Error::WrongChannel => "channel_open_failed",
            Error::KeepaliveTimeout | Error::ConnectionTimeout | Error::InactivityTimeout => {
                "timeout"
            }
            Error::HUP | Error::Disconnect => "disconnected",
            _ => "protocol",
        };
        failure(kind, error.to_string())
    }
}

pub async fn timed<T>(
    duration: std::time::Duration,
    work: impl Future<Output = Result<T>>,
) -> Result<T> {
    tokio::time::timeout(duration, work)
        .await
        .map_err(|_| failure("timeout", "Configured timeout elapsed"))?
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn classifies_io_and_ssh_errors() {
        for (error, kind) in [
            (io::ErrorKind::ConnectionRefused, "connection_refused"),
            (io::ErrorKind::TimedOut, "timeout"),
            (io::ErrorKind::AddrInUse, "port_in_use"),
            (io::ErrorKind::NetworkUnreachable, "network_unreachable"),
        ] {
            assert_eq!(Failure::from(io::Error::from(error)).0.kind, kind);
        }
        assert_eq!(
            Failure::from(russh::Error::ChannelOpenFailure(
                russh::ChannelOpenFailure::AdministrativelyProhibited
            ))
            .0
            .kind,
            "channel_open_failed"
        );
    }
}
