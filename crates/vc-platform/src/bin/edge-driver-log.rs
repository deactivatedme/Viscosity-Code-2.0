//! Native executable shim for tauri-driver, which accepts a binary path but no native arguments.
#[cfg(windows)]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let executable = std::env::var_os("VC_EDGE_DRIVER").ok_or("Missing VC_EDGE_DRIVER")?;
    let log = std::env::var_os("VC_EDGE_LOG").ok_or("Missing VC_EDGE_LOG")?;
    let mut log_argument = std::ffi::OsString::from("--log-path=");
    log_argument.push(log);
    let status = vc_platform::raw_command(executable)
        .args(std::env::args_os().skip(1))
        .arg("--verbose")
        .arg(log_argument)
        .status()?;
    std::process::exit(status.code().unwrap_or(1));
}

#[cfg(not(windows))]
fn main() {
    eprintln!("This EdgeDriver shim is for Windows");
    std::process::exit(1);
}
