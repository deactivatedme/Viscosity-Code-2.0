#![cfg(target_os = "linux")]
//! Runs `packaging/server/setup.sh` in a temporary HOME with the real `viscosityd` binary
//! and stand-in `systemctl` and `loginctl` scripts on the PATH. This checks the script's own
//! logic and that the shipped unit's `ExecStart` starts a daemon the checks accept. It is not
//! a test against systemd.

use anyhow::{Context, Result, ensure};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

const SYSTEMCTL: &str = r#"#!/bin/sh
[ "$1" = --user ] || exit 1
shift
printf '%s\n' "$*" >> "$HOME/systemctl.calls"
unit=$HOME/.config/systemd/user/viscosityd.service
case "$1" in
show-environment|daemon-reload) exit 0 ;;
enable) : > "$HOME/unit.enabled" ;;
is-enabled) if [ -e "$HOME/unit.enabled" ]; then echo enabled; else echo disabled; exit 1; fi ;;
is-active)
    # A process that ended and was not collected yet is not active.
    if grep -q '^State:[[:space:]]*[^Z[:space:]]' "/proc/$(cat "$HOME/unit.pid" 2>/dev/null)/status" 2>/dev/null
    then echo active; else echo inactive; exit 3; fi ;;
start)
    # As systemd would: the unit's own ExecStart with %h expanded.
    line=$(sed -n 's/^ExecStart=//p' "$unit" | sed "s|%h|$HOME|g")
    setsid sh -c "exec $line" </dev/null >/dev/null 2>&1 &
    echo $! > "$HOME/unit.pid" ;;
show) cat "$HOME/unit.pid" 2>/dev/null || echo 0 ;;
*) exit 1 ;;
esac
"#;
const LOGINCTL: &str = "#!/bin/sh\nif [ -e \"$HOME/linger\" ]; then echo yes; else echo no; fi\n";

fn packaging() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packaging/server")
}

struct Server {
    dir: tempfile::TempDir,
    home: PathBuf,
    user: String,
}

impl Server {
    fn new() -> Result<Self> {
        let dir = tempfile::Builder::new().prefix("vc-setup-").tempdir()?;
        let home = dir.path().join("home");
        let bin = dir.path().join("bin");
        fs::create_dir(&home)?;
        fs::create_dir(&bin)?;
        for (name, script) in [("systemctl", SYSTEMCTL), ("loginctl", LOGINCTL)] {
            fs::write(bin.join(name), script)?;
            fs::set_permissions(bin.join(name), fs::Permissions::from_mode(0o755))?;
        }
        let user = String::from_utf8(Command::new("id").arg("-un").output()?.stdout)?;
        Ok(Self {
            dir,
            home,
            user: user.trim().to_owned(),
        })
    }
    /// Runs the script with only this environment; returns its exit status and output.
    fn run(&self, args: &[&str]) -> Result<(i32, String)> {
        let output = Command::new("bash")
            .arg(packaging().join("setup.sh"))
            .args(args)
            .env_clear()
            .env("HOME", &self.home)
            .env(
                "PATH",
                format!(
                    "{}:{}",
                    self.dir.path().join("bin").display(),
                    std::env::var("PATH")?
                ),
            )
            .output()?;
        Ok((
            output.status.code().context("setup.sh was killed")?,
            String::from_utf8_lossy(&output.stdout).into_owned()
                + &String::from_utf8_lossy(&output.stderr),
        ))
    }
    fn data(&self) -> PathBuf {
        self.home.join(".viscosity-code/daemon")
    }
    fn pid(&self) -> Option<u32> {
        fs::read_to_string(self.home.join("unit.pid"))
            .ok()?
            .trim()
            .parse()
            .ok()
    }
    fn signal(&self, name: &str) {
        if let Some(pid) = self.pid() {
            let _ = Command::new("kill")
                .args([name, &pid.to_string()])
                .stderr(std::process::Stdio::null())
                .status();
        }
    }
    fn calls(&self) -> String {
        fs::read_to_string(self.home.join("systemctl.calls")).unwrap_or_default()
    }
}
impl Drop for Server {
    fn drop(&mut self) {
        self.signal("-KILL");
    }
}

/// The lines of a check run by outcome: `(failed, skipped)` check names.
fn outcome(output: &str) -> (Vec<&str>, Vec<&str>) {
    let named = |mark: &str| {
        output
            .lines()
            .filter_map(|line| line.strip_prefix(mark))
            .filter_map(|line| line.trim_start().split(':').next())
            .collect::<Vec<_>>()
    };
    (named("FAIL"), named("skip"))
}

#[test]
fn setup_installs_idempotently_and_check_reports_each_fault() -> Result<()> {
    let server = Server::new()?;
    let version = env!("CARGO_PKG_VERSION");
    let binary = env!("CARGO_BIN_EXE_viscosityd");
    let python = Command::new("python3").arg("--version").output().is_ok();

    let (status, output) = server.run(&["install", binary])?;
    ensure!(status == 0, "install failed: {output}");
    // Lingering is off: the exact command is printed, and nothing ran sudo.
    assert!(
        output.contains(&format!(
            "\n    sudo loginctl enable-linger {}\n",
            server.user
        )),
        "{output}"
    );
    let bin = server.home.join(".viscosity-code/bin");
    assert_eq!(
        fs::read(bin.join(format!("viscosityd-{version}")))?,
        fs::read(binary)?
    );
    assert_eq!(fs::read_to_string(bin.join("version"))?, version);
    assert_eq!(
        fs::read_link(bin.join("viscosityd"))?,
        Path::new(&format!("viscosityd-{version}"))
    );
    let unit = server.home.join(".config/systemd/user/viscosityd.service");
    assert_eq!(
        fs::read(&unit)?,
        fs::read(packaging().join("viscosityd.service"))?
    );
    for private in [
        ".viscosity-code",
        ".viscosity-code/bin",
        ".viscosity-code/daemon",
    ] {
        let mode = fs::metadata(server.home.join(private))?
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o700, "{private}");
    }
    assert!(fs::read_to_string(server.data().join("daemon.path"))?.contains("/usr/bin"));
    assert_eq!(
        server.calls(),
        "show-environment\ndaemon-reload\nenable viscosityd.service\nstart viscosityd.service\n"
    );
    let pid = server.pid().context("the unit was not started")?;
    for _ in 0..200 {
        if server.data().join("daemon.json").exists() {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    ensure!(
        server.data().join("daemon.json").exists(),
        "the unit's ExecStart did not start a daemon"
    );

    // Everything is in order except lingering, and that alone fails the check.
    let (status, output) = server.run(&["check"])?;
    let (failed, skipped) = outcome(&output);
    assert_eq!((status, failed), (1, vec!["linger"]), "{output}");
    assert!(
        output.contains(&format!(
            "fix with: sudo loginctl enable-linger {}",
            server.user
        )),
        "{output}"
    );
    assert_eq!(
        skipped,
        if python { vec![] } else { vec!["hello"] },
        "{output}"
    );
    fs::write(server.home.join("linger"), "")?;
    let (status, output) = server.run(&["check"])?;
    assert_eq!((status, outcome(&output).0), (0, vec![]), "{output}");
    for line in [
        format!(
            "ok    binary: {} runs, version {version}",
            bin.join("viscosityd").display()
        ),
        "ok    enabled: viscosityd.service is enabled".into(),
        "ok    active: viscosityd.service is active".into(),
        format!("ok    daemon: running, PID {pid}, port "),
        format!("ok    listener: PID {pid} listens on 127.0.0.1:"),
    ] {
        assert!(output.contains(&line), "{line}\n{output}");
    }
    if python {
        assert!(
            output.contains(&format!(
                "ok    hello: host.hello answered: version {version},"
            )),
            "{output}"
        );
    }
    // One line per check.
    assert_eq!(output.lines().count(), 12, "{output}");

    // Installing again changes nothing and leaves the running daemon alone.
    let (status, output) = server.run(&["install"])?;
    ensure!(status == 0, "second install failed: {output}");
    assert!(
        output.contains(&format!(
            "already running (PID {pid}) and was not restarted"
        )),
        "{output}"
    );
    assert_eq!(server.pid(), Some(pid));
    assert_eq!(
        server.calls().matches("start viscosityd.service").count(),
        1
    );
    assert!(!output.contains("enable-linger"), "{output}");

    // A token file others can read, then one the daemon does not accept.
    let token = server.data().join("daemon.token");
    fs::set_permissions(&token, fs::Permissions::from_mode(0o644))?;
    let (status, output) = server.run(&["check"])?;
    assert_eq!((status, outcome(&output).0), (1, vec!["token"]), "{output}");
    fs::set_permissions(&token, fs::Permissions::from_mode(0o600))?;
    if python {
        let secret = fs::read_to_string(&token)?;
        fs::write(&token, "0".repeat(64))?;
        let (status, output) = server.run(&["check"])?;
        assert_eq!((status, outcome(&output).0), (1, vec!["hello"]), "{output}");
        assert!(
            output.contains("rejected the token in daemon.token"),
            "{output}"
        );
        assert!(!output.contains(secret.trim()), "the token was printed");
        fs::write(&token, secret)?;
    }
    // A unit that would start something else.
    let shipped = fs::read_to_string(&unit)?;
    fs::write(
        &unit,
        shipped.replace("--data-dir %h/.viscosity-code/daemon", "--token-stdin"),
    )?;
    let (status, output) = server.run(&["check"])?;
    assert_eq!((status, outcome(&output).0), (1, vec!["unit"]), "{output}");
    fs::write(&unit, shipped)?;

    // The daemon is gone: the unit is not active and nothing is recorded.
    server.signal("-TERM");
    for _ in 0..200 {
        if !server.data().join("daemon.json").exists() {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let (status, output) = server.run(&["check"])?;
    let (failed, skipped) = outcome(&output);
    assert_eq!((status, failed), (1, vec!["active", "daemon"]), "{output}");
    assert_eq!(skipped, ["token", "listener", "hello"], "{output}");

    // What a killed daemon leaves behind: a record whose pid now belongs to something else
    // (this test). That process is not taken for the daemon: nobody is told to kill it, and
    // the unit is started.
    let record = server.data().join("daemon.json");
    fs::write(
        &record,
        format!(
            r#"{{"port":1,"pid":{},"protocolVersion":1,"instanceId":"stale"}}"#,
            std::process::id()
        ),
    )?;
    fs::set_permissions(&record, fs::Permissions::from_mode(0o600))?;
    let (status, output) = server.run(&["check"])?;
    assert_eq!(status, 1, "{output}");
    assert!(
        output.contains("FAIL  daemon:") && output.contains("is a stale record"),
        "{output}"
    );
    let (status, output) = server.run(&["install"])?;
    ensure!(status == 0, "install over a stale record failed: {output}");
    assert!(output.contains("Started viscosityd.service."), "{output}");
    assert!(!output.contains("kill"), "{output}");
    assert_eq!(
        server.calls().matches("start viscosityd.service").count(),
        2
    );
    assert_ne!(server.pid(), Some(pid));
    Ok(())
}

/// A stand-in daemon (not viscosityd): it holds the lock on the data directory, records
/// itself in daemon.json and listens on every interface, which the real daemon never does.
const EXPOSED: &str = r#"
import fcntl, json, os, socket, sys, time
data = sys.argv[1]
lock = open(os.path.join(data, "daemon.lock"), "w")
fcntl.flock(lock, fcntl.LOCK_EX)
listener = socket.socket()
listener.bind(("0.0.0.0", 0))
listener.listen()
record = os.path.join(data, "daemon.json")
with open(os.open(record + ".new", os.O_WRONLY | os.O_CREAT, 0o600), "w") as file:
    json.dump({"port": listener.getsockname()[1], "pid": os.getpid(), "protocolVersion": 1,
               "instanceId": "exposed"}, file, separators=(",", ":"))
os.rename(record + ".new", record)
time.sleep(60)
"#;

#[test]
fn check_fails_a_service_that_listens_beyond_loopback() -> Result<()> {
    let server = Server::new()?;
    fs::create_dir_all(server.data())?;
    let Ok(mut exposed) = Command::new("python3")
        .args(["-c", EXPOSED])
        .arg(server.data())
        .spawn()
    else {
        eprintln!("SKIPPED check_fails_a_service_that_listens_beyond_loopback: no python3");
        return Ok(());
    };
    for _ in 0..200 {
        if server.data().join("daemon.json").exists() {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let checked = server.run(&["check"]);
    let _ = exposed.kill();
    let _ = exposed.wait();
    let (status, output) = checked?;
    assert_eq!(status, 1, "{output}");
    assert!(
        output.contains(&format!(
            "FAIL  listener: PID {} listens on an address that is not loopback",
            exposed.id()
        )),
        "{output}"
    );
    Ok(())
}

/// The shipped unit read by systemd's own parser, where `systemd-analyze` is installed: a
/// directive it does not know or cannot parse is reported against the file. This checks the
/// file's syntax only; nothing is started and no service manager is involved.
#[test]
fn shipped_unit_has_no_directive_systemd_rejects() -> Result<()> {
    let server = Server::new()?;
    let bin = server.home.join(".viscosity-code/bin");
    fs::create_dir_all(&bin)?;
    std::os::unix::fs::symlink(env!("CARGO_BIN_EXE_viscosityd"), bin.join("viscosityd"))?;
    let unit = packaging().join("viscosityd.service").canonicalize()?;
    let Ok(verified) = Command::new("systemd-analyze")
        .args(["verify", "--user"])
        .arg(&unit)
        .env("HOME", &server.home)
        .env("XDG_RUNTIME_DIR", server.dir.path())
        .output()
    else {
        eprintln!("SKIPPED shipped_unit_has_no_directive_systemd_rejects: no systemd-analyze");
        return Ok(());
    };
    let said = String::from_utf8_lossy(&verified.stderr).into_owned()
        + &String::from_utf8_lossy(&verified.stdout);
    let about_unit = said
        .lines()
        .filter(|line| line.contains("viscosityd.service"))
        .collect::<Vec<_>>();
    assert!(about_unit.is_empty(), "{said}");
    let text = fs::read_to_string(&unit)?;
    for directive in [
        "Restart=on-failure",
        "NoNewPrivileges=yes",
        "OOMPolicy=continue",
        "KillMode=mixed",
    ] {
        assert!(
            text.lines().any(|line| line == directive),
            "the unit lacks {directive}"
        );
    }
    Ok(())
}

#[test]
fn setup_refuses_a_binary_that_does_not_run_and_a_missing_user_session() -> Result<()> {
    let server = Server::new()?;
    let broken = server.dir.path().join("viscosityd");
    fs::write(&broken, "#!/bin/sh\nexit 1\n")?;
    fs::set_permissions(&broken, fs::Permissions::from_mode(0o755))?;
    let (status, output) = server.run(&["install", &broken.to_string_lossy()])?;
    assert_eq!(status, 1, "{output}");
    assert!(output.contains("--version did not run"), "{output}");
    assert!(!server.home.join(".viscosity-code").exists());
    assert!(!server.home.join(".config").exists());

    // No user session: nothing is installed either, and the check says what is missing.
    fs::write(
        server.dir.path().join("bin/systemctl"),
        "#!/bin/sh\necho 'Failed to connect to bus' >&2\nexit 1\n",
    )?;
    let (status, output) = server.run(&["install", env!("CARGO_BIN_EXE_viscosityd")])?;
    assert_eq!(status, 1, "{output}");
    assert!(output.contains("cannot reach a user session"), "{output}");
    assert!(!server.home.join(".viscosity-code").exists());
    let (status, output) = server.run(&["check"])?;
    let (failed, skipped) = outcome(&output);
    assert_eq!(status, 1, "{output}");
    assert_eq!(
        failed,
        [
            "binary",
            "directory",
            "directory",
            "unit",
            "session",
            "linger",
            "daemon"
        ],
        "{output}"
    );
    assert_eq!(skipped, ["enabled", "active", "token", "listener", "hello"]);
    let (status, _) = server.run(&["bogus"])?;
    assert_eq!(status, 2);
    Ok(())
}
