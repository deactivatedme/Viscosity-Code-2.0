#[cfg(windows)]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use vc_platform::windows_process::{default_console_child, own_console_probe};
    if std::env::args().nth(1).as_deref() == Some("--detached-parent") {
        let own = own_console_probe();
        if !own.contains(r#""consoleWindow":false"#) {
            return Err("Detached probe parent received a console".into());
        }
        let child = default_console_child()?;
        if !child.status.success() {
            return Err(format!(
                "Default-flags probe failed: {}",
                String::from_utf8_lossy(&child.stderr)
            )
            .into());
        }
        std::io::Write::write_all(&mut std::io::stdout().lock(), &child.stdout)?;
    } else {
        println!("{}", own_console_probe());
    }
    Ok(())
}

#[cfg(not(windows))]
fn main() {
    eprintln!("The console attachment probe requires Windows");
    std::process::exit(1);
}
