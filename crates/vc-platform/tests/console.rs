#![cfg(windows)]

use serde_json::Value;
use std::{os::windows::process::CommandExt, path::Path, process::Command};
use windows_sys::Win32::System::Threading::{CREATE_NEW_CONSOLE, DETACHED_PROCESS};

fn probe(mut command: Command, expected: bool) {
    let output = command.output().unwrap();
    assert!(output.status.success(), "{output:?}");
    let data: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(data["consoleWindow"], expected, "{data}");
    assert!(
        !data["stdoutConsole"].as_bool().unwrap(),
        "stdout must be piped"
    );
    if expected {
        assert!(data["visible"].is_boolean(), "{data}");
    } else {
        assert!(data["visible"].is_null(), "{data}");
    }
}

#[test]
fn hidden_executable_and_shim_have_no_console() {
    let executable = Path::new(env!("CARGO_BIN_EXE_console-probe"));
    let temporary = tempfile::tempdir().unwrap();
    std::fs::copy(executable, temporary.path().join("probe.exe")).unwrap();
    let shim = temporary.path().join("probe.cmd");
    // The platform launcher resolves this npm-style native executable shim.
    std::fs::write(
        &shim,
        "@ECHO off\r\nSET dp0=%~dp0\r\n\"%dp0%\\probe.exe\" %*\r\n",
    )
    .unwrap();
    probe(vc_platform::command(executable).unwrap(), false);
    probe(vc_platform::command(&shim).unwrap(), false);
}

#[test]
fn detects_new_consoles_even_when_not_visible() {
    let executable = env!("CARGO_BIN_EXE_console-probe");
    let mut control = Command::new(executable);
    control.creation_flags(CREATE_NEW_CONSOLE);
    probe(control, true);

    let mut detached = Command::new(executable);
    detached
        .creation_flags(DETACHED_PROCESS)
        .arg("--detached-parent");
    probe(detached, true);
}
