use super::*;
use std::{
    sync::mpsc::{Receiver, channel},
    time::{Duration, Instant},
};

struct Fixture {
    manager: PtyManager,
    events: Receiver<PtyEvent>,
    temp: tempfile::TempDir,
}

impl Fixture {
    fn new() -> Self {
        let (send, events) = channel();
        Self {
            manager: PtyManager::new(move |event| {
                let _ = send.send(event);
            }),
            events,
            temp: tempfile::tempdir().unwrap(),
        }
    }
    fn spawn(&self, script: &str) -> PtyInfo {
        self.spawn_with_env(script, BTreeMap::new())
    }
    fn spawn_with_env(&self, script: &str, env: BTreeMap<String, String>) -> PtyInfo {
        self.manager
            .spawn(SpawnOptions {
                program: "/bin/sh".into(),
                args: vec!["-c".into(), script.into()],
                cwd: self.temp.path().canonicalize().unwrap(),
                env,
                cols: 80,
                rows: 24,
                name: "sh".into(),
            })
            .unwrap()
    }
    fn finish(&self, id: &str) -> (Vec<u8>, Option<u32>, Option<String>) {
        let start = Instant::now();
        let mut output = Vec::new();
        loop {
            let event = self
                .events
                .recv_timeout(Duration::from_secs(5).saturating_sub(start.elapsed()))
                .unwrap();
            match event {
                PtyEvent::Data {
                    pty_id,
                    offset,
                    bytes,
                } => {
                    assert_eq!(pty_id, id);
                    assert_eq!(offset, output.len() as u64);
                    assert!(bytes.len() <= 64 * 1024);
                    output.extend(bytes);
                }
                PtyEvent::Exit {
                    pty_id,
                    exit_code,
                    signal,
                } => {
                    assert_eq!(pty_id, id);
                    return (output, exit_code, signal);
                }
            }
        }
    }
}

#[test]
fn streams_output_before_exit_and_keeps_exited_scrollback() {
    let fixture = Fixture::new();
    let session = fixture.spawn("printf hello");
    let (output, code, signal) = fixture.finish(&session.pty_id);
    assert_eq!(output, b"hello");
    assert_eq!((code, signal), (Some(0), None));
    let snapshot = fixture.manager.attach(&session.pty_id).unwrap();
    assert_eq!(snapshot.bytes, output);
    assert_eq!((snapshot.offset, snapshot.next_offset), (0, 5));
    let record = fixture.manager.list().pop().unwrap();
    assert!(record.exited);
    assert_eq!(record.exit_code, Some(0));
    fixture.manager.kill(&session.pty_id).unwrap();
    fixture.manager.close(&session.pty_id).unwrap();
    assert!(fixture.manager.list().is_empty());
    assert_eq!(
        fixture.manager.attach(&session.pty_id).err().unwrap().code,
        vc_protocol::ErrorCode::NotFound
    );
    assert!(fixture.events.try_recv().is_err());
}

#[test]
fn reports_nonzero_exit_code() {
    let fixture = Fixture::new();
    let session = fixture.spawn("exit 7");
    assert_eq!(fixture.finish(&session.pty_id).1, Some(7));
}

#[test]
fn writes_to_cat() {
    let fixture = Fixture::new();
    let session = fixture.spawn("stty -echo; printf ready; exec cat");
    let mut output = Vec::new();
    let mut collect = |length| {
        while output.len() < length {
            let event = fixture.events.recv_timeout(Duration::from_secs(2)).unwrap();
            let PtyEvent::Data { offset, bytes, .. } = event else {
                panic!("Terminal exited before writing the expected output");
            };
            assert_eq!(offset, output.len() as u64);
            output.extend(bytes);
        }
    };
    collect(b"ready".len());
    let payload = (0..2000)
        .map(|i| b'a' + ((i * i + 19 * i) % 23) as u8)
        .collect::<Vec<_>>();
    for byte in &payload {
        fixture
            .manager
            .write(&session.pty_id, std::slice::from_ref(byte))
            .unwrap();
    }
    fixture.manager.write(&session.pty_id, b"\n").unwrap();
    collect(b"ready".len() + payload.len() + 2);
    fixture.manager.kill(&session.pty_id).unwrap();
    assert_eq!(output, [b"ready".as_slice(), &payload, b"\r\n"].concat());
}

#[test]
fn adjusts_kernel_size() {
    let fixture = Fixture::new();
    let session = fixture.spawn("read ready; stty size");
    fixture.manager.resize(&session.pty_id, 100, 30).unwrap();
    fixture.manager.write(&session.pty_id, b"go\n").unwrap();
    let (output, code, _) = fixture.finish(&session.pty_id);
    assert!(String::from_utf8_lossy(&output).contains("30 100"));
    assert_eq!(code, Some(0));
    let record = fixture.manager.list().pop().unwrap();
    assert_eq!((record.cols, record.rows), (100, 30));
}

#[test]
fn kills_a_running_command_and_emits_exit() {
    let fixture = Fixture::new();
    let session = fixture.spawn("read release");
    fixture.manager.kill(&session.pty_id).unwrap();
    fixture.manager.kill(&session.pty_id).unwrap();
    let event = fixture.events.recv_timeout(Duration::from_secs(2)).unwrap();
    assert!(
        matches!(event, PtyEvent::Exit { ref pty_id, signal: Some(_), .. } if pty_id == &session.pty_id)
    );
}

#[test]
fn sets_working_directory_and_terminal_environment() {
    let fixture = Fixture::new();
    let session = fixture.spawn_with_env(
        "pwd; printf '%s:%s:%s:%s' \"$VC_TEST\" \"$TERM\" \"$COLORTERM\" \"$TERM_PROGRAM\"",
        BTreeMap::from([
            ("VC_TEST".into(), "custom".into()),
            ("TERM".into(), "override".into()),
        ]),
    );
    let (output, code, _) = fixture.finish(&session.pty_id);
    let output = String::from_utf8(output).unwrap();
    assert!(
        output.starts_with(
            fixture
                .temp
                .path()
                .canonicalize()
                .unwrap()
                .to_str()
                .unwrap()
        )
    );
    assert!(output.ends_with("custom:override:truecolor:ViscosityCode"));
    assert_eq!(code, Some(0));
}

#[test]
fn caps_scrollback_and_preserves_contiguous_offsets_for_fast_output() {
    let fixture = Fixture::new();
    let session = fixture.spawn("head -c 3145728 /dev/zero");
    let (output, code, _) = fixture.finish(&session.pty_id);
    assert_eq!(output.len(), 3 * 1024 * 1024);
    assert_eq!(code, Some(0));
    let snapshot = fixture.manager.attach(&session.pty_id).unwrap();
    assert_eq!(snapshot.bytes.len(), stream::SCROLLBACK_CAP);
    assert_eq!(snapshot.offset, 1024 * 1024);
    assert_eq!(snapshot.next_offset, 3 * 1024 * 1024);
    assert_eq!(snapshot.bytes, output[snapshot.offset as usize..]);
}

#[test]
fn drop_reaps_a_running_child() {
    use rustix::process::{Pid, test_kill_process};
    let fixture = Fixture::new();
    let session = fixture.spawn("read release");
    let pid = Pid::from_raw(session.pid.unwrap() as i32).unwrap();
    drop(fixture.manager);
    assert!(matches!(
        fixture.events.recv_timeout(Duration::from_secs(2)).unwrap(),
        PtyEvent::Exit { .. }
    ));
    assert_eq!(test_kill_process(pid), Err(rustix::io::Errno::SRCH));
}

#[test]
fn unix_shells_are_canonical_path_unique() {
    let shells = detect_shells();
    assert!(!shells.is_empty());
    let mut seen = std::collections::HashSet::new();
    assert!(shells[0].is_default);
    for shell in shells {
        assert!(seen.insert(std::fs::canonicalize(shell.path).unwrap()));
        if matches!(shell.name.as_str(), "bash" | "zsh" | "fish") {
            assert_eq!(shell.args, ["-l"]);
        }
    }
}

/// Collects output until it contains `marker`, failing after five seconds.
fn read_until(fixture: &Fixture, output: &mut Vec<u8>, marker: &str) {
    let start = Instant::now();
    while !String::from_utf8_lossy(output).contains(marker) {
        let event = fixture
            .events
            .recv_timeout(Duration::from_secs(5).saturating_sub(start.elapsed()))
            .unwrap_or_else(|_| {
                panic!(
                    "No {marker:?} in terminal output: {:?}",
                    String::from_utf8_lossy(output)
                )
            });
        match event {
            PtyEvent::Data { bytes, .. } => output.extend(bytes),
            PtyEvent::Exit { .. } => panic!(
                "Terminal exited before {marker:?}: {:?}",
                String::from_utf8_lossy(output)
            ),
        }
    }
}

/// Collects the output of terminal `id` until it exits; other terminals' events are skipped.
fn until_exit(
    fixture: &Fixture,
    id: &str,
    output: &mut Vec<Vec<u8>>,
) -> (Option<u32>, Option<String>) {
    let start = Instant::now();
    loop {
        match fixture
            .events
            .recv_timeout(Duration::from_secs(5).saturating_sub(start.elapsed()))
            .unwrap()
        {
            PtyEvent::Data { pty_id, bytes, .. } if pty_id == id => output.push(bytes),
            PtyEvent::Exit {
                pty_id,
                exit_code,
                signal,
            } if pty_id == id => return (exit_code, signal),
            _ => {}
        }
    }
}

#[test]
fn interrupt_reaches_the_foreground_job_and_the_shell_survives() {
    let fixture = Fixture::new();
    let session = fixture
        .manager
        .spawn(SpawnOptions {
            program: "/bin/sh".into(),
            args: vec!["-i".into()],
            cwd: fixture.temp.path().canonicalize().unwrap(),
            env: BTreeMap::from([("PS1".into(), "vc> ".into()), ("ENV".into(), "".into())]),
            cols: 80,
            rows: 24,
            name: "sh".into(),
        })
        .unwrap();
    let mut output = Vec::new();
    read_until(&fixture, &mut output, "vc> ");
    fixture
        .manager
        .write(&session.pty_id, b"sleep 30\n")
        .unwrap();
    // Wait until the job, not the shell, is the terminal's foreground process group.
    let shell = session.pid.unwrap() as i32;
    let handle = fixture.manager.session(&session.pty_id).unwrap();
    let start = Instant::now();
    while lock(&handle.master)
        .unwrap()
        .as_ref()
        .and_then(|master| master.process_group_leader())
        .is_none_or(|group| group == shell)
    {
        assert!(start.elapsed() < Duration::from_secs(5), "sleep never ran");
        std::thread::sleep(Duration::from_millis(10));
    }
    output.clear();
    fixture
        .manager
        .signal(&session.pty_id, PtySignal::Interrupt)
        .unwrap();
    // The prompt returns long before the 30 seconds: the job ended, the shell did not.
    read_until(&fixture, &mut output, "vc> ");
    assert!(start.elapsed() < Duration::from_secs(10));
    fixture
        .manager
        .write(&session.pty_id, b"echo alive-$((40+2))\n")
        .unwrap();
    read_until(&fixture, &mut output, "alive-42");
    fixture.manager.close(&session.pty_id).unwrap();
}

#[test]
fn terminate_hangup_and_kill_reach_the_process_group() {
    for (signal, name) in [(PtySignal::Terminate, "TERM"), (PtySignal::Hangup, "HUP")] {
        let fixture = Fixture::new();
        let session = fixture.spawn(&format!(
            "trap 'printf trapped-{name}; exit 0' {name}; printf ready; while :; do sleep 0.05; done"
        ));
        let mut output = Vec::new();
        read_until(&fixture, &mut output, "ready");
        fixture.manager.signal(&session.pty_id, signal).unwrap();
        let mut rest = Vec::new();
        let (code, _) = until_exit(&fixture, &session.pty_id, &mut rest);
        output.extend(rest.concat());
        assert!(
            String::from_utf8_lossy(&output).contains(&format!("trapped-{name}")),
            "{name}: {:?}",
            String::from_utf8_lossy(&output)
        );
        assert_eq!(code, Some(0));
        assert_eq!(
            fixture
                .manager
                .signal(&session.pty_id, signal)
                .unwrap_err()
                .code,
            vc_protocol::ErrorCode::Unavailable
        );
    }
    let fixture = Fixture::new();
    let session = fixture.spawn("trap '' TERM HUP INT; printf ready; while :; do sleep 0.05; done");
    let mut output = Vec::new();
    read_until(&fixture, &mut output, "ready");
    fixture
        .manager
        .signal(&session.pty_id, PtySignal::Kill)
        .unwrap();
    let (code, signal) = until_exit(&fixture, &session.pty_id, &mut Vec::new());
    assert_eq!((code, signal.is_some()), (None, true));
}

#[test]
fn refuses_terminals_beyond_the_host_limit_until_one_is_closed() {
    let mut fixture = Fixture::new();
    fixture.manager.max_terminals = 2;
    let first = fixture.spawn("read release");
    fixture.spawn("read release");
    let spawn = || {
        fixture.manager.spawn(SpawnOptions {
            program: "/bin/sh".into(),
            args: vec!["-c".into(), "read release".into()],
            cwd: fixture.temp.path().canonicalize().unwrap(),
            env: BTreeMap::new(),
            cols: 80,
            rows: 24,
            name: "sh".into(),
        })
    };
    let refused = spawn().unwrap_err();
    assert_eq!(refused.code, vc_protocol::ErrorCode::Unavailable);
    let details = refused.details.unwrap();
    assert_eq!(details["kind"], "terminal_limit");
    assert_eq!(details["limit"], 2);
    assert_eq!(details["scrollbackLimitBytes"], 2 * stream::SCROLLBACK_CAP);
    assert_eq!(fixture.manager.list().len(), 2);
    // An exited terminal still holds its scrollback: only closing it frees the place.
    fixture.manager.kill(&first.pty_id).unwrap();
    assert!(spawn().is_err());
    fixture.manager.close(&first.pty_id).unwrap();
    spawn().unwrap();
    assert_eq!(MAX_TERMINALS, 32);
}

#[test]
fn unicode_round_trips_byte_for_byte_when_split_across_writes_and_reads() {
    let fixture = Fixture::new();
    let session = fixture.spawn("stty -echo; printf ready; exec cat");
    let mut output = Vec::new();
    read_until(&fixture, &mut output, "ready");
    // Multi-byte (é, €), wide (世界, 🎉) and combining (e + U+0301) characters.
    let text = "h\u{e9}llo \u{20ac} \u{4e16}\u{754c} e\u{301} \u{1f389}";
    let bytes = text.as_bytes();
    // Every write ends inside a character, so no write is valid UTF-8 on its own.
    let mut cut = 0;
    for end in [2, 9, 13, 21, bytes.len()] {
        fixture
            .manager
            .write(&session.pty_id, &bytes[cut..end])
            .unwrap();
        cut = end;
        std::thread::sleep(Duration::from_millis(20));
    }
    fixture.manager.write(&session.pty_id, b"\n").unwrap();
    output.clear();
    read_until(&fixture, &mut output, "\u{1f389}\r\n");
    assert_eq!(output, [bytes, b"\r\n"].concat());
    assert_eq!(String::from_utf8(output).unwrap(), format!("{text}\r\n"));
    fixture.manager.close(&session.pty_id).unwrap();

    // Output that a program writes in halves reaches the sink as separate reads, unaltered.
    let session = fixture.spawn(
        "printf '\\342\\202'; sleep 0.3; printf '\\254 \\344\\270'; sleep 0.3; printf '\\226\\n'",
    );
    let mut reads = Vec::new();
    until_exit(&fixture, &session.pty_id, &mut reads);
    assert!(reads.len() >= 3, "{reads:?}");
    assert!(std::str::from_utf8(&reads[0]).is_err());
    assert_eq!(
        String::from_utf8(reads.concat()).unwrap(),
        "\u{20ac} \u{4e16}\r\n"
    );
}
