use anyhow::{Context, Result, ensure};
use std::{
    fs,
    net::TcpListener,
    os::unix::process::CommandExt,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::Duration,
};
use vc_protocol::{ServerOptions, ServerProfile, SshAuth};

pub struct Fixture {
    pub dir: tempfile::TempDir,
    pub home: PathBuf,
    pub data: PathBuf,
    pub key: PathBuf,
    pub encrypted: PathBuf,
    pub port: u16,
    pub username: String,
    /// Extra `sshd_config` lines for the next `start`. They come first, so they win over the
    /// fixture's own settings.
    #[allow(dead_code)]
    pub sshd_options: String,
    /// A shadow file the next `start` gives sshd in place of the machine's (see
    /// `password_login`).
    shadow: Option<PathBuf>,
    server: Option<Child>,
}

/// A login profile that adds `~/tools/bin` to the PATH and leaves a job running, as one that
/// starts a service would. With `hang` the profile itself never returns. The jobs are killed
/// when the guard is dropped.
#[allow(dead_code)]
pub struct Background(PathBuf);
#[allow(dead_code)]
impl Background {
    pub fn profile(home: &Path, hang: bool) -> Result<Self> {
        let pids = home.join("background.pids");
        fs::write(
            home.join(".profile"),
            format!(
                "PATH=\"$HOME/tools/bin:$PATH\"\nexport PATH\nsleep 300 &\necho $! >> \"$HOME/background.pids\"\n{}",
                if hang { "wait\n" } else { "" }
            ),
        )?;
        Ok(Self(pids))
    }
    /// The jobs the profile started that are still running.
    pub fn running(&self) -> Vec<u32> {
        fs::read_to_string(&self.0)
            .unwrap_or_default()
            .lines()
            .filter_map(|pid| pid.trim().parse().ok())
            // A killed job stays listed as a zombie until its new parent collects it.
            .filter(|pid| {
                fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|stat| {
                    !stat
                        .rsplit(')')
                        .next()
                        .is_some_and(|state| state.trim_start().starts_with('Z'))
                })
            })
            .collect()
    }
}
impl Drop for Background {
    fn drop(&mut self) {
        for pid in self.running() {
            Fixture::signal("-KILL", &pid.to_string());
        }
    }
}

pub fn high_port() -> Result<u16> {
    Ok(TcpListener::bind(("127.0.0.1", 0))?.local_addr()?.port())
}
pub fn key(path: &Path, pass: &str) -> Result<()> {
    let output = Command::new("ssh-keygen")
        .args(["-q", "-t", "ed25519", "-N", pass, "-f"])
        .arg(path)
        .output()?;
    ensure!(
        output.status.success(),
        "ssh-keygen: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(())
}

impl Fixture {
    pub async fn new() -> Result<Self> {
        let dir = tempfile::Builder::new()
            .prefix("vc-private-sshd-")
            .tempdir()?;
        let root = dir.path();
        let home = root.join("home");
        let data = root.join("data");
        fs::create_dir_all(home.join(".ssh"))?;
        fs::create_dir(&data)?;
        // What remote commands create as temporary files stays inside the fixture.
        fs::create_dir(root.join("tmp"))?;
        let key_path = root.join("client");
        let encrypted = root.join("encrypted");
        key(&root.join("host"), "")?;
        key(&root.join("host-next"), "")?;
        key(&key_path, "")?;
        key(&encrypted, "fixture passphrase")?;
        let authorized = fs::read_to_string(key_path.with_extension("pub"))?
            + &fs::read_to_string(encrypted.with_extension("pub"))?;
        fs::write(root.join("authorized"), authorized)?;
        let name = Command::new("id").arg("-un").output()?;
        let username = String::from_utf8(name.stdout)?.trim().to_owned();
        ensure!(!username.is_empty(), "Could not identify test user");
        let port = high_port()?;
        ensure!(port > 1024, "Fixture requires a high loopback port");
        let mut fixture = Self {
            dir,
            home,
            data,
            key: key_path,
            encrypted,
            port,
            username,
            sshd_options: String::new(),
            shadow: None,
            server: None,
        };
        fixture.start(false).await?;
        Ok(fixture)
    }
    pub fn profile(&self, name: &str) -> ServerProfile {
        ServerProfile {
            id: name.into(),
            options: ServerOptions {
                name: name.into(),
                host: "127.0.0.1".into(),
                port: self.port,
                username: self.username.clone(),
                auth_method: SshAuth::Key,
                key_path: Some(self.key.to_string_lossy().into_owned()),
                jump_server_id: None,
                default_dir: Some(self.home.to_string_lossy().into_owned()),
                connect_timeout_secs: 3,
                keepalive_secs: 1,
                auto_reconnect: false,
                helper_mode: None,
            },
            created_at: String::new(),
            updated_at: String::new(),
        }
    }
    /// Makes the next `start` accept `password` for the fixture user, next to its keys.
    /// sshd checks passwords against `/etc/shadow`, so the fixture's sshd is started in a
    /// private mount namespace where that file is one written here; the machine's accounts
    /// are not touched. Returns `false` where that cannot be done (it needs root, `unshare`
    /// and `openssl`).
    #[allow(dead_code)]
    pub fn password_login(&mut self, password: &str) -> Result<bool> {
        use std::io::Write;
        let namespace = Command::new("unshare")
            .args(["--mount", "--propagation", "private", "true"])
            .stderr(Stdio::null())
            .status();
        if self.username != "root" || !namespace.is_ok_and(|status| status.success()) {
            return Ok(false);
        }
        let Ok(mut hasher) = Command::new("openssl")
            .args(["passwd", "-6", "-stdin"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
        else {
            return Ok(false);
        };
        hasher
            .stdin
            .take()
            .context("openssl stdin")?
            .write_all(format!("{password}\n").as_bytes())?;
        let hash = hasher.wait_with_output()?;
        ensure!(hash.status.success(), "openssl passwd failed");
        let shadow = self.dir.path().join("shadow");
        fs::write(
            &shadow,
            format!(
                "{}:{}:19000:0:99999:7:::\n",
                self.username,
                String::from_utf8(hash.stdout)?.trim()
            ),
        )?;
        self.shadow = Some(shadow);
        self.sshd_options = "PasswordAuthentication yes\nPermitRootLogin yes\n".into();
        Ok(true)
    }
    /// The sshd processes serving accepted connections. Some create their own session, so
    /// the listener's process group does not cover them.
    fn transports(pid: u32, found: &mut Vec<u32>) {
        let path = format!("/proc/{pid}/task/{pid}/children");
        if let Ok(processes) = fs::read_to_string(path) {
            for child in processes
                .split_whitespace()
                .filter_map(|pid| pid.parse::<u32>().ok())
            {
                Self::transports(child, found);
                if fs::read_to_string(format!("/proc/{child}/comm"))
                    .is_ok_and(|name| name.starts_with("sshd"))
                {
                    found.push(child);
                }
            }
        }
    }
    fn signal(name: &str, target: &str) {
        let _ = Command::new("kill")
            .args([name, "--", target])
            .stderr(Stdio::null())
            .status();
    }
    /// Freezes the server side of every open connection: it neither answers nor notices that
    /// its client is gone, as when a client vanishes behind NAT. New connections still work.
    #[allow(dead_code)]
    pub fn freeze(&self) {
        let mut transports = Vec::new();
        if let Some(child) = &self.server {
            Self::transports(child.id(), &mut transports);
        }
        for pid in transports {
            Self::signal("-STOP", &pid.to_string());
        }
    }
    pub fn stop(&mut self) {
        if let Some(mut child) = self.server.take() {
            // Stop the isolated SSH transports before the listener so their command channels
            // close. A frozen one acts on the signal only once it continues.
            let mut transports = Vec::new();
            Self::transports(child.id(), &mut transports);
            for pid in transports {
                Self::signal("-TERM", &pid.to_string());
                Self::signal("-CONT", &pid.to_string());
            }
            // Terminate only the isolated process group created for this fixture.
            Self::signal("-TERM", &format!("-{}", child.id()));
            let _ = child.wait();
        }
    }
    pub async fn start(&mut self, rotate: bool) -> Result<()> {
        self.stop();
        let path = self.dir.path();
        let config = path.join("sshd_config");
        let log = path.join("sshd.log");
        fs::write(
            &config,
            format!(
                "{}Port {}\nListenAddress 127.0.0.1\nHostKey {}\nAuthorizedKeysFile {}\nAllowUsers {}\nPidFile {}\nPubkeyAuthentication yes\nPasswordAuthentication no\nKbdInteractiveAuthentication no\nUsePAM no\nStrictModes no\nPermitUserRC no\nPermitUserEnvironment no\nAllowTcpForwarding local\nAllowAgentForwarding no\nX11Forwarding no\nSetEnv HOME={} TMPDIR={} PATH={}:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin\nSubsystem sftp internal-sftp\n",
                self.sshd_options,
                self.port,
                path.join(if rotate { "host-next" } else { "host" })
                    .display(),
                path.join("authorized").display(),
                self.username,
                path.join("pid").display(),
                self.home.display(),
                path.join("tmp").display(),
                // Leads the remote PATH so a test can place a stand-in tool there.
                path.join("bin").display()
            ),
        )?;
        let sshd = ["/usr/sbin/sshd", "/usr/bin/sshd"]
            .into_iter()
            .find(|name| Path::new(name).is_file())
            .context("Install OpenSSH server for the isolated integration fixture")?;
        let mut command = match &self.shadow {
            None => Command::new(sshd),
            Some(shadow) => {
                let mut command = Command::new("unshare");
                command
                    .args(["--mount", "--propagation", "private", "sh", "-c"])
                    .arg(r#"mount --bind "$1" /etc/shadow && shift && exec "$@""#)
                    .arg("sh")
                    .arg(shadow)
                    .arg(sshd);
                command
            }
        };
        let mut child = command
            .args(["-D", "-e", "-f"])
            .arg(&config)
            .env("HOME", &self.home)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(fs::File::create(&log)?)
            .process_group(0)
            .spawn()?;
        for _ in 0..100 {
            if tokio::net::TcpStream::connect(("127.0.0.1", self.port))
                .await
                .is_ok()
            {
                self.server = Some(child);
                return Ok(());
            }
            if child.try_wait()?.is_some() {
                anyhow::bail!("Isolated sshd exited: {}", fs::read_to_string(&log)?);
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        self.server = Some(child);
        anyhow::bail!(
            "Isolated sshd did not listen: {}",
            fs::read_to_string(&log)?
        )
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        self.stop();
    }
}
