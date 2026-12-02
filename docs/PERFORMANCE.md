# Linux release measurements

Both runs used the Viscosity Code 2.0.0-alpha.1 amd64 Debian package on Ubuntu 24.04.5 LTS,
x86-64, Intel Xeon Gold 6418H, 8 visible CPUs and 32,865,064 KiB of RAM. The desktop ran
under Xvfb with a 1280 × 800 screen.

| Build measured | Cold start to `host.hello` | Cold start to visible welcome | Welcome process-tree RSS | One editor tab process-tree RSS | Debian installed size |
| --- | ---: | ---: | ---: | ---: | ---: |
| 2026-11-28, earlier package | 872 ms | 1,030 ms | 584,832 KiB | 689,196 KiB | 32,572 KiB |
| 2026-11-28, final standard package | 899 ms | 1,059 ms | 604,892 KiB | 723,240 KiB | 78,642 KiB |

The five `host.hello` / welcome samples in milliseconds were 1272/1437, 851/1027, 853/1029,
872/1030, and 873/1074 for the earlier package. The final samples were 1287/1447, 899/1059, 901/1097, 889/1053, 895/1057.

The [desktop WebDriver runner](../e2e-desktop/desktop.mjs) took a wall-clock timestamp before
each new session request. It read a browser performance mark immediately after the RPC resolved
and recorded when WebDriver confirmed the welcome heading was visible. Each run used a new
process and cleared profile data. The OS filesystem cache remained in place. The timings include
WebDriver session creation and visibility polling.

RSS is the sum of Linux `/proc/<pid>/status` `VmRSS` over the desktop binary and its descendants.
Shared pages may be counted in more than one process. The welcome sample was taken 10 seconds
after the launch request. The editor sample was taken 10 seconds after one Markdown file became
visible in the workbench. Installed size is the Debian `Installed-Size` field and excludes
external dependencies.

To repeat, extract the package as in [Building](BUILDING.md) and run:

```sh
VISCOSITY_DESKTOP_BINARY="$scratch/usr/bin/viscosity-code" VISCOSITY_DESKTOP_PERFORMANCE=1 bash e2e-desktop/run.sh
```

## Index

Measured on 2026-11-28 during Phase 6c. The [repository benchmark](../crates/vc-index/src/tests.rs)
timed an ignore-aware index against a fresh temporary SQLite database with Rust `Instant`. It then
forced a stale hash for `EditorSession.ts` in the database and timed one incremental reparse.
The incremental timing excludes watcher debounce and includes the ignore-aware file walk.

| Cold index | One-file incremental update | Files | Symbols | Imports | Resolved imports |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 727.614 ms | 48.155 ms | 886 | 3,726 | 3,021 | 2,008 |

## Petals

Measured on 2026-11-28 during M4c in headless Chromium 159.0.8154.6 at 1280 × 800 and device
pixel ratio 1. The benchmark used 140 particles, a fixed random seed, and a 30 Hz animation
schedule. It discarded the first 30 frames and measured 300 samples with `performance.now()`
around simulation and Canvas drawing calls. This measures the JavaScript and Canvas calls,
excluding canvas clearing and whole-frame presentation.

| Mean | p95 | Maximum |
| ---: | ---: | ---: |
| 0.250 ms | 0.300 ms | 0.500 ms |

## Host measurements (event transport, session store, active agents)

Measured on 2026-12-02 with [`scripts/measure-performance.mjs`](../scripts/measure-performance.mjs)
against `target/release/viscosityd` built from the tree of this change (commit `a71a745` plus the
tests-docs package). Machine: Linux 6.18.44 x86-64 development container, Intel Xeon Processor
@ 2.10 GHz, 4 logical CPUs, 15.7 GiB RAM, Node v22.23.5 as the client. Nothing else heavy was
running. The clients and the daemon ran on the same machine and talked over loopback. Agents are
stand-in shell scripts that print Claude Code's stream-json lines; no vendor was contacted. The
script prints its raw output as JSON. The tables give the first of two consecutive runs (about
60 s each); the second run is given in brackets where it differs by more than 10 %.

Every wait in the script has a deadline; on a failure it stops the daemon with SIGTERM (SIGKILL
after 10 s) and kills any stand-in process group still alive. A run with a failure injected
after the 50 stand-ins had started exited with an error and left no `viscosityd` or `sleep`
process behind; a run with a failure injected right after a stalled second client had started
left no second-client process either.

To repeat (Linux or macOS; the script refuses Windows):

```sh
cargo build --release -p viscosityd
node scripts/measure-performance.mjs --json tmp/perf/run.json
```

### Event throughput and `host.eventsLost`

A stand-in turn prints 200,000 `content_block_delta` lines (32 characters of text each) as fast
as `cat` writes them. One client reads every frame and counts `assistantDelta` events for that
session until `turnCompleted` (or, if it was sent `host.eventsLost`, until `agents.getSession`
reports the session no longer running). A second client, a separate Node process, is either
absent (**none**), reads nothing until the burst is over (**stall**), or reads in 20 ms gaps
between 1.5 s stalls (**slow**).

| Second client | Deltas emitted | Reader received | Reader `eventsLost` count | Burst wall time | Reader rate | Second client received | Its `eventsLost` notices / count | Second connection answers afterwards |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| none | 200,000 | 200,000 | 0 | 12.35 s | 16,192 events/s | — | — | — |
| stall | 200,000 | 200,000 | 0 | 12.33 s | 16,215 events/s | 14,930 | 0 / 0 | No: closed by the daemon |
| slow | 200,000 | 200,000 | 0 | 12.86 s | 15,549 events/s | 84,491 | 11 / 115,509 | Yes (`host.hello` answered) |

What this shows about the code (`crates/viscosityd/src/server.rs`): each connection has a
128-frame writer queue and a 2 s write timeout on the shared 256-event bus. A client that keeps
reading, however slowly, is sent `host.eventsLost` with the number of events it missed. In the
run above it stayed connected, and received plus reported lost adds up to the burst
(84,491 + 115,509 = 200,000). It is not guaranteed to stay connected: in a third run on the same
machine, after the script's cleanup was repaired, the slow client received 69,055 deltas and 9
notices for 75,700 lost events, then was closed by the daemon and did not answer `host.hello`
(the stall and none rows of that run were within 10 % of the table). A client whose stalls come
close to the write timeout can be disconnected. A
client that reads nothing for longer than the write timeout is disconnected instead of being sent
`host.eventsLost`, so it must reconnect and resynchronise. In both runs the reading client lost
no event whichever second client was attached. (An earlier version of the script ran the slow
client as a thread inside the reader's process; there the reader lost 356 events, 0.18 %, in one
run. With the clients in separate processes that loss did not recur, so it is not attributed to
the daemon.)

### Session store at scale

10,000 sessions in one workspace and 100,000 stored events in one of them, written into
`state.db` with `node:sqlite` while the daemon was stopped (0.58 s). Each figure is the median
of five calls measured at the client, including JSON encoding and the WebSocket round trip.

| Operation | Result size | Median |
| --- | ---: | ---: |
| Daemon restart on that database to first `ready` | — | 14.1 ms [19.2 ms] |
| `agents.listSessions` (unpaged, all 10,000) | 4,507,847 bytes | 372.8 ms |
| `agents.getSession` newest 1,000 events | 1,000 events | 4.3 ms [5.3 ms] |
| `agents.getSession` newest 5,000 events (the UI's window) | 5,000 events | 24.2 ms [27.9 ms] |
| Whole session read backwards with `beforeSeq`, pages of 1,000 | 100 pages | 677.4 ms total |

The session list is not paged: its cost grows with the number of sessions in the workspace.

### Active agents

| Active stand-in turns | Daemon RSS (`ps -o rss`) | `agents.overview` median of 10 | Rows reported `running` |
| ---: | ---: | ---: | ---: |
| 0 | 23,120 KiB | — | — |
| 10 | 26,944 KiB | 2.0 ms | 10 |
| 50 | 28,256 KiB | 5.5 ms [6.2 ms] | 50 |

RSS is the daemon process only, sampled 2 s after the last turn started and before the bursts;
the stand-in processes (one shell and one `sleep` each) are not counted. Memory the daemon takes
during a burst is not returned to the OS: in an earlier run that sampled after the burst, the 10-
and 50-turn samples read 76,972 and 77,528 KiB. `orchestrator.maxConcurrentProcesses` was raised
to 64 for this run (default 4).

Cleanup after cancel: each stand-in records its process group (the daemon starts each agent in
its own group, which the script checks is not the daemon's). Before `agents.cancel`, 50 of the 50
groups had a live process; 2 s after cancelling all 50 sessions, 0 groups had any process left
(`kill(-pgid, 0)`), so neither the shells nor their `sleep` children survived. Same result in
both runs.
