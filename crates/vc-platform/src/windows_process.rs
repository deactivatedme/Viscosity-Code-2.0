//! Win32 process lifecycle and console inspection. All handles opened here are owned.
use std::{
    io,
    mem::size_of,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::{HANDLE, INVALID_HANDLE_VALUE},
    System::{
        Console::{
            GetConsoleMode, GetConsoleWindow, GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE,
            STD_OUTPUT_HANDLE,
        },
        Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
        },
        JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
            SetInformationJobObject,
        },
        Threading::{OpenThread, ResumeThread, THREAD_SUSPEND_RESUME},
    },
    UI::WindowsAndMessaging::IsWindowVisible,
};

fn own(handle: HANDLE) -> io::Result<OwnedHandle> {
    if handle.is_null() || handle == INVALID_HANDLE_VALUE {
        Err(io::Error::last_os_error())
    } else {
        // The caller provides a fresh, valid kernel handle.
        Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
    }
}

pub(crate) struct Job(OwnedHandle);

impl Job {
    pub(crate) fn new() -> io::Result<Self> {
        let handle = own(unsafe { CreateJobObjectW(null(), null()) })?;
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let success = unsafe {
            SetInformationJobObject(
                handle.as_raw_handle(),
                JobObjectExtendedLimitInformation,
                (&raw const limits).cast(),
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        };
        if success == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(handle))
    }

    pub(crate) fn assign_and_resume(&self, child: &tokio::process::Child) -> io::Result<()> {
        let missing = || io::Error::other("Suspended child has no process handle");
        let pid = child.id().ok_or_else(missing)?;
        let process = child.raw_handle().ok_or_else(missing)?;
        if unsafe { AssignProcessToJobObject(self.0.as_raw_handle(), process) } == 0 {
            return Err(io::Error::last_os_error());
        }
        // CREATE_SUSPENDED prevents the primary thread from starting descendants
        // until the job owns the process. Rust's Child exposes the PID, not the thread.
        let snapshot = own(unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) })?;
        let mut entry = THREADENTRY32 {
            dwSize: size_of::<THREADENTRY32>() as u32,
            ..Default::default()
        };
        let mut next = unsafe { Thread32First(snapshot.as_raw_handle(), &mut entry) };
        while next != 0 {
            if entry.th32OwnerProcessID == pid {
                let thread =
                    own(unsafe { OpenThread(THREAD_SUSPEND_RESUME, 0, entry.th32ThreadID) })?;
                if unsafe { ResumeThread(thread.as_raw_handle()) } == u32::MAX {
                    return Err(io::Error::last_os_error());
                }
                return Ok(());
            }
            entry.dwSize = size_of::<THREADENTRY32>() as u32;
            next = unsafe { Thread32Next(snapshot.as_raw_handle(), &mut entry) };
        }
        Err(io::Error::other(
            "Could not find suspended child's primary thread",
        ))
    }
}

/// Inspect this process's console directly. Window visibility is diagnostic
/// only: an attached console can be invisible on a hosted runner.
pub fn own_console_probe() -> String {
    let window = unsafe { GetConsoleWindow() };
    let visible = if window.is_null() {
        "null"
    } else if unsafe { IsWindowVisible(window) } != 0 {
        "true"
    } else {
        "false"
    };
    let has_mode = |id| {
        let mut mode = 0;
        unsafe { GetConsoleMode(GetStdHandle(id), &mut mode) != 0 }
    };
    format!(
        r#"{{"consoleWindow":{},"visible":{visible},"stdinConsole":{},"stdoutConsole":{},"stderrConsole":{}}}"#,
        !window.is_null(),
        has_mode(STD_INPUT_HANDLE),
        has_mode(STD_OUTPUT_HANDLE),
        has_mode(STD_ERROR_HANDLE),
    )
}

/// Used by the probe's detached-parent control. Deliberately leave creation
/// flags at their default value and capture the child output through pipes.
pub fn default_console_child() -> io::Result<std::process::Output> {
    let executable = std::env::current_exe()?;
    std::process::Command::new(executable).output()
}

/// The system app theme is available before creating a WebView.
pub fn apps_use_light_theme() -> Option<bool> {
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
    let key = "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize\0"
        .encode_utf16()
        .collect::<Vec<_>>();
    let name = "AppsUseLightTheme\0".encode_utf16().collect::<Vec<_>>();
    let mut value = 0u32;
    let mut bytes = size_of::<u32>() as u32;
    let result = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_DWORD,
            null_mut(),
            (&raw mut value).cast(),
            &mut bytes,
        )
    };
    (result == 0).then_some(value != 0)
}

/// Keep an app-owned standard error handle live for the process lifetime,
/// including when WebDriver launches a GUI-subsystem executable.
pub fn redirect_stderr(file: &std::fs::File) -> io::Result<()> {
    use std::sync::OnceLock;
    use windows_sys::Win32::System::Console::{STD_ERROR_HANDLE, SetStdHandle};
    static HANDLE: OnceLock<std::fs::File> = OnceLock::new();
    let copy = file.try_clone()?;
    HANDLE
        .set(copy)
        .map_err(|_| io::Error::other("Desktop smoke stderr was already redirected"))?;
    let handle = HANDLE
        .get()
        .ok_or_else(|| io::Error::other("Missing stderr handle"))?;
    if unsafe { SetStdHandle(STD_ERROR_HANDLE, handle.as_raw_handle()) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Stdio;
    use std::time::Duration;
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject,
    };

    #[tokio::test]
    async fn terminating_job_reaps_grandchild() {
        use tokio::io::{AsyncBufReadExt, BufReader};
        let mut cmd = tokio::process::Command::from(crate::raw_command("node.exe"));
        cmd.args(["-e", "const c=require('node:child_process').spawn(process.execPath,['-e','setInterval(()=>{},1000)']); console.log(c.pid);setInterval(()=>{},1000);"])
            .stdout(Stdio::piped()).kill_on_drop(true);
        let mut child = crate::spawn_tree(&mut cmd).unwrap();
        let mut stdout = BufReader::new(child.stdout.take().unwrap()).lines();
        let output = tokio::time::timeout(Duration::from_secs(10), stdout.next_line())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        let pid: u32 = output.parse().unwrap();
        let grandchild = own(unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) }).unwrap();
        child.kill().await.unwrap();
        assert_eq!(
            unsafe { WaitForSingleObject(grandchild.as_raw_handle(), 5_000) },
            0
        );
    }
}
