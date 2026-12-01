use std::{
    ffi::OsStr,
    io,
    ops::{Deref, DerefMut},
    process::{Command, ExitStatus},
};
use tokio::process::Child;

/// Base constructor for all non-PTY processes. Conversion with
/// `tokio::process::Command::from` preserves the Windows creation flags.
pub fn raw_command(program: impl AsRef<OsStr>) -> Command {
    #[allow(unused_mut)]
    let mut command = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

pub struct TreeChild {
    child: Child,
    #[cfg(windows)]
    job: Option<crate::windows_process::Job>,
    /// Unix: the child leads its own process group; this is its id while the group is owned.
    #[cfg(unix)]
    group: Option<i32>,
}

/// Process groups of every live `TreeChild` (Unix), so the host can end them all on shutdown.
#[cfg(unix)]
static GROUPS: std::sync::Mutex<Vec<i32>> = std::sync::Mutex::new(Vec::new());

#[cfg(unix)]
fn groups() -> std::sync::MutexGuard<'static, Vec<i32>> {
    GROUPS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[cfg(unix)]
fn kill_group(group: i32) {
    if let Some(pid) = rustix::process::Pid::from_raw(group) {
        // ESRCH: the group is already empty.
        let _ = rustix::process::kill_process_group(pid, rustix::process::Signal::KILL);
    }
}

/// Kills the process group of every child spawned through `spawn_tree` that is still owned:
/// the host calls this when it shuts down. On Windows the kill-on-close job objects end the
/// trees when the host process exits.
pub fn terminate_owned() -> usize {
    #[cfg(unix)]
    {
        let owned = std::mem::take(&mut *groups());
        owned.iter().copied().for_each(kill_group);
        owned.len()
    }
    #[cfg(not(unix))]
    0
}

/// Linux: caps the child's address space (`setrlimit(RLIMIT_AS)` before exec; inherited by
/// every process it starts, each counted on its own). Elsewhere this does nothing.
pub fn limit_memory(command: &mut tokio::process::Command, bytes: u64) {
    #[cfg(target_os = "linux")]
    crate::limits::address_space(command, bytes);
    #[cfg(not(target_os = "linux"))]
    let _ = (command, bytes);
}

/// Spawns a child that leads its own process group (Unix) or job (Windows). The whole tree is
/// killed when the child is killed, after the child exits, and when the `TreeChild` is
/// dropped, so no descendant outlives its owner.
pub fn spawn_tree(command: &mut tokio::process::Command) -> io::Result<TreeChild> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Threading::{CREATE_NO_WINDOW, CREATE_SUSPENDED};
        let job = crate::windows_process::Job::new()?;
        command.creation_flags(CREATE_NO_WINDOW | CREATE_SUSPENDED);
        let mut child = command.spawn()?;
        command.creation_flags(CREATE_NO_WINDOW);
        if let Err(error) = job.assign_and_resume(&child) {
            let _ = child.start_kill();
            return Err(error);
        }
        Ok(TreeChild {
            child,
            job: Some(job),
        })
    }
    #[cfg(unix)]
    {
        command.process_group(0);
        let child = command.spawn()?;
        let group = child.id().and_then(|pid| i32::try_from(pid).ok());
        groups().extend(group);
        Ok(TreeChild { child, group })
    }
    #[cfg(not(any(unix, windows)))]
    Ok(TreeChild {
        child: command.spawn()?,
    })
}

impl TreeChild {
    /// Unix: kills what is left of the group and stops owning it.
    #[cfg(unix)]
    fn end_group(&mut self) {
        if let Some(group) = self.group.take() {
            groups().retain(|owned| *owned != group);
            kill_group(group);
        }
    }

    pub fn start_kill(&mut self) -> io::Result<()> {
        #[cfg(windows)]
        if let Some(job) = self.job.take() {
            drop(job); // KILL_ON_JOB_CLOSE terminates all descendants.
            return Ok(());
        }
        #[cfg(unix)]
        if let Some(group) = self.group {
            kill_group(group);
        }
        self.child.start_kill()
    }

    pub async fn kill(&mut self) -> io::Result<()> {
        self.start_kill()?;
        self.wait().await?;
        Ok(())
    }

    pub async fn wait(&mut self) -> io::Result<ExitStatus> {
        let status = self.child.wait().await?;
        #[cfg(windows)]
        drop(self.job.take()); // Release inherited pipe handles even after a normal exit.
        // Descendants left behind by an exit or a crash go with it.
        #[cfg(unix)]
        self.end_group();
        Ok(status)
    }
}

impl Drop for TreeChild {
    fn drop(&mut self) {
        #[cfg(unix)]
        self.end_group();
    }
}

impl Deref for TreeChild {
    type Target = Child;
    fn deref(&self) -> &Child {
        &self.child
    }
}

impl DerefMut for TreeChild {
    fn deref_mut(&mut self) -> &mut Child {
        &mut self.child
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use tokio::io::AsyncBufReadExt;

    /// Running, not a zombie or gone.
    fn running(pid: u32) -> bool {
        std::fs::read_to_string(format!("/proc/{pid}/stat"))
            .ok()
            .and_then(|stat| {
                stat.rsplit_once(')')
                    .map(|(_, rest)| !rest.trim_start().starts_with('Z'))
            })
            .unwrap_or(false)
    }

    /// The desktop app exits without running destructors: only `terminate_owned` ends the
    /// trees then. A forgotten handle stands in for that exit.
    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn terminate_owned_ends_trees_whose_handles_never_drop() {
        let mut command = tokio::process::Command::new("sh");
        command
            .args([
                "-c",
                "(trap '' INT TERM; exec sleep 300) & echo $!; exec sleep 300",
            ])
            .stdout(std::process::Stdio::piped());
        let mut child = spawn_tree(&mut command).unwrap();
        let stdout = child.stdout.take().unwrap();
        let line = tokio::io::BufReader::new(stdout)
            .lines()
            .next_line()
            .await
            .unwrap()
            .unwrap();
        let grandchild: u32 = line.trim().parse().unwrap();
        let leader = child.id().unwrap();
        assert!(running(grandchild));
        std::mem::forget(child);
        assert!(terminate_owned() >= 1);
        for _ in 0..200 {
            if !running(grandchild) && !running(leader) {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
        panic!("the tree of a forgotten handle outlived terminate_owned");
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn the_memory_ceiling_is_set_before_exec() {
        let mut command = tokio::process::Command::new("sh");
        command.args(["-c", "ulimit -v"]);
        limit_memory(&mut command, 512 * 1024 * 1024);
        let output = command.output().await.unwrap();
        assert!(output.status.success());
        // `ulimit -v` reports KiB.
        assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "524288");
    }
}
