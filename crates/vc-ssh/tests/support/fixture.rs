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
            .filter(|pid| Path::new(&format!("/proc/{pid}")).exists())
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
                "{}Port {}\nListenAddress 127.0.0.1\nHostKey {}\nAuthorizedKeysFile {}\nAllowUsers {}\nPidFile {}\nPubkeyAuthentication yes\nPasswordAuthentication no\nKbdInteractiveAuthentication no\nUsePAM no\nStrictModes no\nPermitUserRC no\nPermitUserEnvironment no\nAllowTcpForwarding local\nAllowAgentForwarding no\nX11Forwarding no\nSetEnv HOME={} PATH={}:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin\nSubsystem sftp internal-sftp\n",
                self.sshd_options,
                self.port,
                path.join(if rotate { "host-next" } else { "host" })
                    .display(),
                path.join("authorized").display(),
                self.username,
                path.join("pid").display(),
                self.home.display(),
                // Leads the remote PATH so a test can place a stand-in tool there.
                path.join("bin").display()
            ),
        )?;
        let sshd = ["/usr/sbin/sshd", "/usr/bin/sshd"]
            .into_iter()
            .find(|name| Path::new(name).is_file())
            .context("Install OpenSSH server for the isolated integration fixture")?;
        let mut child = Command::new(sshd)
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
