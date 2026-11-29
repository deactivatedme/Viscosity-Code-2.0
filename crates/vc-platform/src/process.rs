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
}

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
    #[cfg(not(windows))]
    Ok(TreeChild {
        child: command.spawn()?,
    })
}

impl TreeChild {
    pub fn start_kill(&mut self) -> io::Result<()> {
        #[cfg(windows)]
        if let Some(job) = self.job.take() {
            drop(job); // KILL_ON_JOB_CLOSE terminates all descendants.
            return Ok(());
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
        Ok(status)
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
