//! Win32 process lifecycle and console inspection. All handles opened here are owned.
use std::{
    collections::HashSet,
    io,
    mem::size_of,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::{HANDLE, HWND, INVALID_HANDLE_VALUE, LPARAM},
    System::{
        Console::{AttachConsole, FreeConsole, GetConsoleWindow},
        Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
            TH32CS_SNAPPROCESS, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
        },
        JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
            SetInformationJobObject,
        },
        Threading::{OpenThread, ResumeThread, THREAD_SUSPEND_RESUME},
    },
    UI::WindowsAndMessaging::{
        EnumWindows, GetClassNameW, GetWindowThreadProcessId, IsWindowVisible,
    },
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

pub fn visible_consoles(owners: &HashSet<u32>, handles: &HashSet<usize>) -> io::Result<usize> {
    struct Query<'a> {
        owners: &'a HashSet<u32>,
        handles: &'a HashSet<usize>,
        count: usize,
    }
    unsafe extern "system" fn inspect(window: HWND, state: LPARAM) -> i32 {
        let query = unsafe { &mut *(state as *mut Query<'_>) };
        let mut pid = 0;
        let mut name = [0u16; 128];
        unsafe { GetWindowThreadProcessId(window, &mut pid) };
        let len = unsafe { GetClassNameW(window, name.as_mut_ptr(), name.len() as i32) };
        if len > 0
            && unsafe { IsWindowVisible(window) } != 0
            && (query.owners.contains(&pid) || query.handles.contains(&(window as usize)))
            && String::from_utf16_lossy(&name[..len as usize]) == "ConsoleWindowClass"
        {
            query.count += 1;
        }
        1
    }
    let mut query = Query {
        owners,
        handles,
        count: 0,
    };
    if unsafe { EnumWindows(Some(inspect), (&raw mut query) as LPARAM) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(query.count)
}

/// Inspect classic console hWnds associated with the application and its
/// descendants, including windows owned by a separate conhost process.
/// Call from a separate diagnostic process as it detaches its own console.
pub fn tree_console_count(root: u32) -> io::Result<usize> {
    let owners = process_tree(root)?;
    let mut windows = HashSet::new();
    unsafe { FreeConsole() };
    for &pid in &owners {
        if unsafe { AttachConsole(pid) } != 0 {
            let window = unsafe { GetConsoleWindow() };
            if !window.is_null() {
                windows.insert(window as usize);
            }
            unsafe { FreeConsole() };
        }
    }
    visible_consoles(&owners, &windows)
}

fn process_tree(root: u32) -> io::Result<HashSet<u32>> {
    let snapshot = own(unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) })?;
    let mut entry = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut next = unsafe { Process32FirstW(snapshot.as_raw_handle(), &mut entry) };
    let mut pairs = Vec::new();
    while next != 0 {
        pairs.push((entry.th32ProcessID, entry.th32ParentProcessID));
        next = unsafe { Process32NextW(snapshot.as_raw_handle(), &mut entry) };
    }
    let mut owners = HashSet::from([root]);
    loop {
        let size = owners.len();
        for &(pid, parent) in &pairs {
            if owners.contains(&parent) {
                owners.insert(pid);
            }
        }
        if owners.len() == size {
            return Ok(owners);
        }
    }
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
    use std::{
        io::{BufRead, BufReader},
        os::windows::process::CommandExt,
        process::{Command, Stdio},
        time::{Duration, Instant},
    };
    use windows_sys::Win32::System::Threading::{
        CREATE_NEW_CONSOLE, OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject,
    };

    fn observed(mut read: impl BufRead + Send + 'static, prefix: &'static str) -> String {
        let (send, receive) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut line = String::new();
            while read.read_line(&mut line).is_ok_and(|count| count > 0) {
                if let Some((_, wanted)) = line.trim().split_once(prefix) {
                    let _ = send.send(wanted.to_string());
                    return;
                }
                line.clear();
            }
        });
        receive
            .recv_timeout(Duration::from_secs(15))
            .unwrap_or_else(|_| panic!("Missing {prefix}"))
    }

    #[test]
    fn console_control_child() {
        if std::env::var_os("VC_TEST_CONSOLE_CHILD").is_none() {
            return;
        }
        println!("CONSOLE={}", unsafe { GetConsoleWindow() } as usize);
        let _ = std::io::stdin().read_line(&mut String::new());
    }

    #[test]
    fn console_inspection_child() {
        if let Ok(pid) = std::env::var("VC_TEST_INSPECT_PID") {
            println!(
                "VISIBLE={}",
                tree_console_count(pid.parse().unwrap()).unwrap()
            );
        }
    }

    fn inspect(pid: u32) -> usize {
        let output = crate::raw_command(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "windows_process::tests::console_inspection_child",
                "--nocapture",
            ])
            .env("VC_TEST_INSPECT_PID", pid.to_string())
            .output()
            .unwrap();
        assert!(output.status.success(), "{:?}", output);
        String::from_utf8_lossy(&output.stdout)
            .lines()
            .find_map(|line| line.split_once("VISIBLE=").map(|(_, count)| count.trim()))
            .expect("Missing console inspection result")
            .parse()
            .unwrap()
    }

    #[test]
    fn hidden_cmd_and_npm_shim_have_no_window() {
        let mut control = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "windows_process::tests::console_control_child",
                "--nocapture",
            ])
            .env("VC_TEST_CONSOLE_CHILD", "1")
            .creation_flags(CREATE_NEW_CONSOLE)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let hwnd: usize = observed(BufReader::new(control.stdout.take().unwrap()), "CONSOLE=")
            .parse()
            .unwrap();
        assert_ne!(hwnd, 0, "Control process did not get a console");
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut detected = false;
        while Instant::now() < deadline {
            if inspect(control.id()) > 0 {
                detected = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        drop(control.stdin.take());
        control.wait().unwrap();
        assert!(detected, "CREATE_NEW_CONSOLE control was not visible");

        let dir = tempfile::tempdir().unwrap();
        let shim = dir.path().join("tool.cmd");
        std::fs::write(
            dir.path().join("tool.js"),
            "console.log('hi'); process.stdin.resume();",
        )
        .unwrap();
        std::fs::write(&shim, "@ECHO off\r\nSET dp0=%~dp0\r\nSET \"_prog=node\"\r\n\"%_prog%\" \"%dp0%\\tool.js\" %*\r\n").unwrap();
        for mut command in [
            {
                let mut cmd = crate::raw_command("cmd.exe");
                cmd.args(["/d", "/c", "echo hi & set /p input="]);
                cmd
            },
            crate::command(&shim).unwrap(),
        ] {
            let mut child = command
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .unwrap();
            observed(BufReader::new(child.stdout.take().unwrap()), "hi");
            let count = inspect(child.id());
            drop(child.stdin.take());
            child.wait().unwrap();
            assert_eq!(count, 0);
        }
    }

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
