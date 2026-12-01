# Remote probe samples

Output of the probe scripts in `crates/vc-ssh/src/transport.rs`, used by that file's parser tests.

- `facts-linux.txt`: the facts probe run on an Ubuntu 24.04 x86_64 machine.
- `facts-darwin.txt`: the same script run on that machine with stand-in `uname` and `hostname`
  programs reporting Darwin / arm64, so it took its non-Linux branch. Not captured on macOS.
- `tools-linux.txt`: the tool probe run on the same Ubuntu machine. One PATH entry specific to
  the capturing session was removed from the `path=` line; nothing else was edited.
- `proc-stat.txt`, `proc-status.txt`: `/proc/<pid>/stat` and `/proc/<pid>/status` of a process
  on the same machine that ran a shell busy loop and then `sleep`. `proc-stat-boot.txt`: the
  `cpu`, `ctxt`, `btime` and `processes` lines of `/proc/stat`. Read by the owned-process
  parser test in `crates/vc-host/src/processes.rs`.
