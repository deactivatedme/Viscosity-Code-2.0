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
