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
| 1c Server manager facts and diagnostics | In progress (interrupted once by a container restart; partial work was in the tree) | |
| 1d Server packaging, setup script, password auth test | Not started | |
| 2a OpenCode and Grok Build over ACP, capability manifest, lifecycle | Not started | |
| 2b Devin REST v3 cloud adapter | Not started | |
| 2c Codex account and limit reads, usage corrections | Not started | |
| 3a Handoff package v2, rate-limit classification, fallback offer | Not started | |
| 3b Orchestrator: cancelled turn, timeouts, reassignment, retry in place | Not started | |
| 3c Agents dashboard | Not started | |
| 4a Audit log, approvals, environment filtering | Not started | |
| 4b GitHub operations through the user's `gh` | Not started | |
| 4c Tests for the brief's categories, documentation set | Not started | |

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

## Next executable check

Finish package 1c, then: `cargo clippy --workspace --all-targets -- -D warnings`,
`cargo test --workspace --no-fail-fast`, `npm run typecheck && npm run lint && npm test`, full
Playwright run.
