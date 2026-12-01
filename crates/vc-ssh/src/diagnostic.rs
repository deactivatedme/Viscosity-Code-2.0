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
        "helper_not_installed" => (
            "Remote helper is not installed",
            "Install the helper on this server, then open the remote workspace again.",
        ),
        "helper_not_attached" => (
            "No remote workspace is attached",
            "Open a remote workspace on this server first.",
        ),
        "pairing_invalid" => (
            "Remote service pairing is invalid",
            "The token or instance recorded on the server does not belong to the service that answered. End that service's process on the server, then open the remote workspace again so a new one is paired.",
        ),
        "auth_expired" => (
            "SSH authentication expired",
            "The key or certificate that worked earlier is now rejected. Renew the certificate or restore the key in the server's authorized_keys, then reconnect.",
        ),
        "agent_signed_out" => (
            "Agent CLI is signed out",
            "Sign in on the server: open a remote workspace and use Sign In in Terminal in the Agents panel.",
        ),
        "agent_cli_missing" => (
            "Agent CLI is not installed on the server",
            "Install it for this user on the server, then refresh. In a remote workspace the Agents panel offers Install in Terminal for agents that have an installer.",
        ),
        "workdir_invalid" => (
            "Remote directory is not usable",
            "Enter the path of a directory that exists on the server.",
        ),
        "permission_denied" => (
            "Insufficient permissions on the server",
            "Check the owner and mode of the path for the SSH user, or choose another location.",
        ),
        "forwarding_prohibited" => (
            "The server refuses port forwarding",
            "Allow local TCP forwarding for this user in the server's sshd_config (AllowTcpForwarding, PermitOpen).",
        ),
        "forward_target_closed" => (
            "Nothing accepts connections at the forwarded destination",
            "Check the destination host and port, and that the service is listening there.",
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
            "auth_failed"
            | "passphrase_required"
            | "host_key_unknown"
            | "host_key_mismatch"
            | "auth_expired"
            | "permission_denied" => RpcError::permission_denied(&error.0.summary),
            "workdir_invalid" => RpcError::not_found(&error.0.summary),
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

/// A refused `direct-tcpip` channel: the server forbids forwarding, or nothing listens at the
/// destination. Any other error keeps its own classification.
pub(crate) fn forward_failure(error: russh::Error, host: &str, port: u16) -> Failure {
    use russh::ChannelOpenFailure::{AdministrativelyProhibited, ConnectFailed};
    match error {
        russh::Error::ChannelOpenFailure(AdministrativelyProhibited) => failure(
            "forwarding_prohibited",
            format!("sshd refused to open a forwarding channel to {host}:{port} ({error})"),
        ),
        russh::Error::ChannelOpenFailure(ConnectFailed) => failure(
            "forward_target_closed",
            format!("The server could not connect to {host}:{port} ({error})"),
        ),
        other => other.into(),
    }
}

/// The result of the directory check script: `ok` and the resolved path, or what is wrong.
pub(crate) fn directory(output: &str, requested: &str) -> Result<String> {
    let (status, rest) = output.split_once('\n').unwrap_or((output, ""));
    let (kind, problem) = match status {
        "ok" if rest.starts_with('/') => return Ok(rest.to_owned()),
        "missing" => ("workdir_invalid", "does not exist"),
        "not_directory" => ("workdir_invalid", "is not a directory"),
        "denied" => ("permission_denied", "cannot be entered by the SSH user"),
        "unreadable" => ("permission_denied", "is not readable by the SSH user"),
        "unwritable" => ("permission_denied", "is not writable by the SSH user"),
        _ => ("protocol", "could not be checked"),
    };
    Err(failure(kind, format!("{requested} {problem}")))
}

/// Why a remote command failed, from what it wrote to stderr.
pub(crate) fn command_failure(program: &str, stderr: &str) -> Failure {
    let kind = if stderr.contains("Permission denied") || stderr.contains("Operation not permitted")
    {
        "permission_denied"
    } else {
        "protocol"
    };
    failure(kind, format!("Remote {program} failed: {}", stderr.trim()))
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

    /// Every cause in the owner's list maps to a kind with its own summary and suggested fix.
    #[test]
    fn each_owner_cause_has_its_own_kind_summary_and_fix() {
        let causes = [
            ("SSH authentication failure", "auth_failed"),
            ("host unreachable", "network_unreachable"),
            ("remote service not running", "helper_not_running"),
            ("connection refused", "connection_refused"),
            ("incorrect port forwarding", "forwarding_prohibited"),
            ("incorrect port forwarding", "forward_target_closed"),
            ("invalid pairing state", "pairing_invalid"),
            ("expired authentication", "auth_expired"),
            ("expired authentication", "agent_signed_out"),
            ("missing agent CLI", "agent_cli_missing"),
            ("incorrect remote working directory", "workdir_invalid"),
            ("insufficient permissions", "permission_denied"),
        ];
        let generic = failure("protocol", "");
        let mut summaries = std::collections::BTreeSet::new();
        for (cause, kind) in causes {
            let found = failure(kind, "detail");
            assert_ne!(found.0.summary, generic.0.summary, "{cause}");
            assert_ne!(found.0.suggestion, generic.0.suggestion, "{cause}");
            assert!(summaries.insert(found.0.summary.clone()), "{cause}");
        }
        assert_eq!(
            RpcError::from(failure("permission_denied", "")).code,
            vc_protocol::ErrorCode::PermissionDenied
        );
        assert_eq!(
            RpcError::from(failure("workdir_invalid", "")).code,
            vc_protocol::ErrorCode::NotFound
        );
    }

    #[test]
    fn classifies_forwarding_refusals() {
        use russh::{ChannelOpenFailure, Error};
        let kind = |reason| {
            forward_failure(Error::ChannelOpenFailure(reason), "127.0.0.1", 80)
                .0
                .kind
        };
        assert_eq!(
            kind(ChannelOpenFailure::AdministrativelyProhibited),
            "forwarding_prohibited"
        );
        assert_eq!(
            kind(ChannelOpenFailure::ConnectFailed),
            "forward_target_closed"
        );
        assert_eq!(
            kind(ChannelOpenFailure::ResourceShortage),
            "channel_open_failed"
        );
    }

    #[test]
    fn classifies_directory_checks_and_command_errors() {
        assert_eq!(directory("ok\n/srv/app", "app").unwrap(), "/srv/app");
        for (output, kind) in [
            ("missing", "workdir_invalid"),
            ("not_directory", "workdir_invalid"),
            ("denied", "permission_denied"),
            ("unreadable", "permission_denied"),
            ("unwritable", "permission_denied"),
            ("", "protocol"),
        ] {
            let error = directory(output, "/srv/app").unwrap_err();
            assert_eq!(error.0.kind, kind, "{output}");
            assert!(error.0.detail.starts_with("/srv/app "));
        }
        // GNU coreutils and BusyBox wording, captured from `mkdir` as an unprivileged user.
        for stderr in [
            "mkdir: cannot create directory '/opt/app': Permission denied\n",
            "mkdir: can't create directory '/opt/app': Permission denied\n",
        ] {
            assert_eq!(command_failure("mkdir", stderr).0.kind, "permission_denied");
        }
        assert_eq!(
            command_failure("mkdir", "mkdir: missing operand\n").0.kind,
            "protocol"
        );
    }
}
