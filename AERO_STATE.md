# Work state — remote-first multi-agent extension

Durable progress notes for the long-running task started 2026-11-30. Updated at each package
boundary. Design and contracts: `docs/ARCHITECTURE.md` §12. Verified status per requirement:
`docs/IMPLEMENTATION_CHECKLIST.md`. This file records only where the work stands and how to resume.

## Request

Owner brief of 2026-11-30 (22 sections): turn the existing application into a remote-first,
multi-agent development environment. Preserve and extend; no rewrite; nothing fake; verify before
claiming. Acceptance scenarios A–H. Providers: Claude Code, Codex, OpenCode, Grok Build, Devin,
Cursor (optional). No force-push, no merge into `main`, no pull request without the owner asking.

## Where things are

- Branch `claude/remote-first-multi-agent`, based on `main` at `76d3dce`.
- Baseline at `76d3dce` (Linux x86_64): `cargo test --workspace` 572 passed / 0 failed / 1 ignored
  (shell crate compiled separately), typecheck and lint clean, Vitest 126 / 126, Playwright
  12 / 12 on five specs.

| Package | State | Commit |
| --- | --- | --- |
| Architecture §12 (audit, contracts, order) | Done | `62b13ee` |
| 1a Persistent remote daemon, instance identity | Done, reviewed, repaired | `bf2b72d` |
| 1b UI reconnection, `host.eventsLost`, cursor paging | Done, reviewed, repaired | `bf2b72d` |
| 1c Server manager facts and diagnostics | Done, reviewed, repaired, confirmed | `ca46df4`, `a78e5c4` |
| 1d Server packaging, setup script, password auth test | Done, reviewed, repaired, confirmed | `ea7ae61` |
| 2a OpenCode and Grok Build over ACP, capability manifest, lifecycle | Done, reviewed, repaired, confirmed | `b2fac20`, `c22fcff` |
| 2b Devin REST v3 cloud adapter | Done, reviewed, repaired, confirmed | `a3bf3e2` |
| 2c Codex account and limit reads, usage corrections | Done, reviewed, repaired, confirmed | `2c83e83` |
| 3a Handoff package v2, rate-limit classification, fallback offer | Done, reviewed, repaired, confirmed | `ca1d877` |
| 3b Orchestrator: cancelled turn, timeouts, reassignment, retry in place | Done, reviewed, repaired, confirmed | `acaf215` |
| 3c Agents dashboard (`agents.overview`, Activity, Test Results) | Done, reviewed, repaired, confirmed | `774e9ff` |
| 4a Audit log, approvals, environment filtering | Done, reviewed, repaired, confirmed, second security review fixed | `2c07412` |
| 4b GitHub operations through the user's `gh` | Done, reviewed, repaired, confirmed, security re-review fixed (brief items 5-7 not done) | `2400d4f` |
| 4c Layout, bounded history, retention, terminal signals, remote missions | Done, reviewed, repaired, confirmed, boundary re-review fixed (right panel, Logs tab, conversation virtualisation not done) | `a71a745` |
| 4d Tests for the brief's categories, documentation set | Done, reviewed, repaired, confirmed; two script regressions from the confirm fixed (ARCHITECTURE §12 not folded into the body, no new e2e spec, 7 earlier open items recorded in KNOWN_LIMITATIONS) | this commit |

## Decisions

- Extend the existing `Host` / RPC / `viscosityd` design; no second protocol.
- Session lifecycle is an additive derived field; `AgentStatus` is unchanged.
- Codex stays on the `codex-acp` adapter (it drives `codex app-server` itself); a native
  app-server client is used only for account and rate-limit reads.
- OpenCode (`opencode acp`) and Grok Build (`grok agent --no-leader stdio`) are ACP agents added
  as data. Devin's cloud API is a new `cloud-api` integration kind.
- Rejected: parallel Git worktrees for implementation agents. The machine has 4 cores and a cold
  workspace build per worktree does not fit; packages run one at a time in the main tree.

## Environment notes (container)

- Installed with apt for the test suites: `openssh-server`, `openssh-client`, WebKitGTK 4.1
  development packages (`scripts/ci-linux-deps.sh` lists them).
- Playwright: the preinstalled Chromium is older than the pinned revision. Use a local config
  that sets `launchOptions.executablePath` to `/opt/pw-browsers/chromium` and run
  `npx playwright test -c <that config> --trace off` after
  `cargo build -p viscosityd -p viscosity-relay && npm run build`.
- Vendor documentation hosts are blocked by the network policy; provider research used the
  vendors' official GitHub repositories. No agent CLI other than `claude` is installed and no
  provider credentials exist here, so live provider turns cannot be run from this environment.

## Verified at `ca46df4`

Clean debug build, Linux x86_64: `cargo test --workspace --no-fail-fast` 618 passed, 0 failed,
1 ignored; `cargo clippy --workspace --all-targets -- -D warnings` clean; `cargo fmt --all --check`
clean; typecheck and lint clean; Vitest 156 / 156; `scripts/check-process-launches.mjs` exit 0.
Playwright at this commit as reported by the package engineer: 87 passed, 2 skipped.

## How packages are run

One package at a time in the main tree: implement, adversarial review (runs the package's tests),
repair, confirmation that each finding is fixed. Scopes are written before a package starts; each
stage writes its report to a file, so a package can be restarted at the stage that was cut off.
The container has restarted twice mid-package; the working tree survived both times, and a commit
is made at every package boundary.

## Next executable check

All packages of the brief are committed. Verified at the 4d commit (Linux x86_64 container):
`cargo test --workspace --no-fail-fast` 808 passed, 0 failed, 13 ignored (opt-in: 9 real-agent,
2 real language-server, keyring, index measurement); Vitest 76 files / 322 tests; clippy, fmt,
typecheck, lint, prettier, npm audit and the process-launch check clean; cargo audit not installed;
Playwright 104 passed, 2 skipped (real agents, LSP), 0 failed. What remains open is listed in `docs/KNOWN_LIMITATIONS.md`; the next
work needs the owner: signed-in vendor CLIs for live provider turns, a macOS runner for the CI job,
a server with `systemd --user`, and decisions on the items recorded there.
Before long test runs set `CARGO_INCREMENTAL=0`. Run Playwright on an idle machine (routing tests
miss 5 s waits under full load); after stopping a run by hand, kill its leftover fixture processes
(Vite on 4173, viscosityd, private sshd under `tmp/m1-e2e-*`).
