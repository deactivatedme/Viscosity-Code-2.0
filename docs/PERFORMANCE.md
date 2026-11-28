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
