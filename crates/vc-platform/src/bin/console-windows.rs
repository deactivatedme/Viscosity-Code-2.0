#[cfg(windows)]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let pid = std::env::args()
        .nth(1)
        .ok_or("Expected an application PID")?
        .parse()?;
    println!("{}", vc_platform::windows_process::tree_console_count(pid)?);
    Ok(())
}

#[cfg(not(windows))]
fn main() {
    eprintln!("Console window inspection requires Windows");
    std::process::exit(1);
}
