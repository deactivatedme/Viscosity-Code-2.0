# Testing

Every tier below runs from the repository root. Prerequisites for building are in
[Building](BUILDING.md); this page covers what each test tier needs, how to run it on Ubuntu, macOS
and Windows (PowerShell), what is opt-in, and how a test that cannot run is reported.

## Rule: a test that did not run never reports success

- A Rust test that needs something outside the repository (a signed-in vendor CLI, a real
  language server, an unlocked OS credential store) is marked `#[ignore = "<what it needs>; opt in:
  <command>"]`. `cargo test` lists it as `ignored` with that reason. Run with `-- --ignored`, the
  test fails, instead of passing, when its precondition is missing.
- A Playwright test with a missing precondition calls `test.skip(condition, reason)` and is
  reported as skipped with the reason.
- Agent turns in automated tests use **stand-in executables**: small shell, Python or Node scripts
  that print the vendor's wire format, pointed at through the same settings a user would use
  (`agents.claude.executable`, `agents.codex.executable`, `agents.acp.overrides`,
  `agents.acp.custom`, `github.executable`). A stand-in is never described as a live
  integration; what was verified live is listed per provider in
  [Integrations](INTEGRATIONS.md#verification-summary).

Seven checks still decide at run time, because the precondition can only be discovered by
trying. When the precondition is missing they print a line starting with `SKIPPED` to standard
error and the test **passes** (two of them skip only part of a test):

| Test | Skipped when | What is skipped |
| --- | --- | --- |
| `crates/vc-ssh/tests/openssh.rs` `password_authentication_connects_and_a_wrong_password_names_authentication` | not root, or no `unshare` or `openssl` (needed to give the private sshd its own accounts file) | the whole test |
| `crates/viscosityd/tests/remote.rs` `ssh_password_is_used_for_the_connection_and_is_neither_stored_nor_logged` | the same | the whole test |
| `crates/vc-ssh/tests/openssh.rs` `facts_latency_tools_directories_and_terminal_list_come_from_the_server` | the fixture user is root and there is no `/proc/sys` | the unwritable-directory check |
| `crates/viscosityd/tests/setup.rs` `check_fails_a_service_that_listens_beyond_loopback` | no `python3` | the whole test |
| `crates/viscosityd/tests/setup.rs` `shipped_unit_has_no_directive_systemd_rejects` | no `systemd-analyze` | the whole test |
| `crates/vc-host/src/tests.rs` `tasks_stream_output_and_health_records_the_exit` | no `node` | the whole test |
| `crates/vc-host/src/tests.rs` `owned_processes_are_listed_and_only_they_can_be_stopped` | no `python3` | the language-server part |

The test harness hides the standard error of passing tests, so the `SKIPPED` lines appear only
with `--nocapture`:

```sh
# Ubuntu / macOS
cargo test --workspace --no-fail-fast -- --nocapture 2>&1 | grep SKIPPED
```

```powershell
# Windows
cargo test --workspace --no-fail-fast -- --nocapture 2>&1 | Select-String SKIPPED
```

No output means every one of them ran. On the Linux container used for this work, the seven tests run with `--nocapture` printed no `SKIPPED` line.

## Tiers

| Tier | What it covers | Command |
| --- | --- | --- |
| Rust unit and integration | Every crate; integration suites in `crates/*/tests` start the real `viscosityd` binary, a private OpenSSH server or a stand-in agent | `cargo test --workspace --no-fail-fast` |
| Rust formatting and lints | | `cargo fmt --all --check`; `cargo clippy --workspace --all-targets -- -D warnings` |
| Process-launch lint | No `Command::new` outside `vc-platform` | `node scripts/check-process-launches.mjs` |
| TypeScript | Types, ESLint, Vitest (pure model logic and components in jsdom) | `npm run typecheck`; `npm run lint`; `npm test` |
| Dependency audit | `npm audit` and `cargo audit` (fails if `cargo-audit` is not installed) | `npm run audit:deps` |
| Browser end to end | Playwright drives the built UI in Chromium against a real `target/debug/viscosityd` per test, with an isolated HOME | `npm run e2e` |
| Desktop end to end | The real Tauri app through WebDriver (Linux) or driving itself (`self-smoke.mjs`) | `npm run e2e:desktop`; see [Building](BUILDING.md#desktop-ui-smoke) |
| Measurements | Host throughput, session store at scale, active agents ([Performance](PERFORMANCE.md)) | `cargo build --release -p viscosityd && node scripts/measure-performance.mjs` |
| Everything except end to end | All of the above that is not e2e or measurement | `npm run check` |

### What runs where

- **Ubuntu (and other Linux x86-64)**: everything. The SSH suites
  (`crates/vc-ssh/tests/openssh.rs`, `crates/viscosityd/tests/remote.rs`, `setup.rs`) are compiled
  only on Linux (`#![cfg(target_os = "linux")]`) and fail, not skip, when `sshd` is missing.
- **macOS**: the Unix suites run, the Linux-only SSH suites are not compiled. A CI job was added
  by this package (`.github/workflows/ci.yml`, job `macos`, allowed to fail: Rust tests, type
  check, Vitest, the dependency audit and four existing Playwright specs) and **has never been
  observed running**. No person has run these tests on a Mac for this project.
- **Windows**: `cargo test --workspace`, type check and Vitest run on a hosted runner (job
  `windows`). The scripted agent suites, missions, arena and review tests are `cfg(unix)` and do
  not run there; only the desktop self-smoke drives a stand-in chat on Windows (job `windows-ui`).

## Setup per OS

### Ubuntu

```sh
sudo bash scripts/ci-linux-deps.sh test        # Tauri build deps, openssh-server/client, python3
sudo mkdir -p /run/sshd
npm ci
npx playwright install --with-deps chromium
npm install -g typescript-language-server typescript@6   # optional: real LSP tests
cargo install cargo-audit --locked                       # optional: npm run audit:deps
```

### macOS

```sh
xcode-select --install
npm ci
npx playwright install chromium
cargo test --workspace --no-fail-fast
npm run typecheck && npm test
npm run e2e -- e2e/agents.spec.ts e2e/terminal.spec.ts e2e/editor.spec.ts
```

The SSH-backed specs (`e2e/remote.spec.ts`) skip themselves on macOS.

### Windows (PowerShell)

```powershell
npm ci
cargo test --workspace --no-fail-fast
npm run typecheck
npm test
```

Playwright on Windows is not part of CI and has not been run by this project.

## Opt-in runs

| What | Needs | Command (Ubuntu/macOS) |
| --- | --- | --- |
| Real vendor CLIs over the daemon (Claude Code and Codex CLI, Cursor and Antigravity ACP, Devin/Claude/Codex ACP adapters, a mission and an arena on a Node project, a live shadow review) | the vendor CLIs installed and signed in; each turn may spend subscription usage | `VISCOSITY_REAL_AGENTS=1 cargo test -p viscosityd --test agents -- --ignored --test-threads=1` |
| One of them | as above | `VISCOSITY_REAL_AGENTS=1 cargo test -p viscosityd --test agents -- --ignored real_claude_and_codex_cli` |
| Real Claude Code in the browser | `claude` on PATH and signed in; this spec does not isolate HOME | `VISCOSITY_REAL_AGENTS=1 npx playwright test e2e/agents-real.spec.ts` |
| Real TypeScript language server | `typescript-language-server` and TypeScript 6 on PATH | `cargo test -p vc-lsp --test servers -- --ignored real_typescript` (CI runs this in the `linux` job) |
| Real rust-analyzer | `rustup component add rust-analyzer` | `cargo test -p vc-lsp --test servers -- --ignored real_rust_analyzer` |
| OS credential store | an unlocked Secret Service (Linux desktop session), macOS Keychain or Windows Credential Manager | `cargo test -p vc-secrets -- --ignored native_keyring` |
| Index wall-clock measurement | | `cargo test -p vc-index -- --ignored measure_repository --nocapture` |

On Windows PowerShell set the variable first: `$env:VISCOSITY_REAL_AGENTS = "1"`, then run the
same `cargo test` command; the scripted and real agent suites are Unix-only, so only the LSP and
credential-store runs apply there.

Never run `cargo test --workspace -- --ignored` without the preconditions: every opt-in test
fails when its precondition is missing, which is the point.

## Browser suite in the development container

The container image ships a Chromium build older than the revision the pinned Playwright
downloads, and has no network access for `playwright install`. A local, untracked config
(`tmp/playwright.local.config.ts`, gitignored) points Playwright at that browser
(`/opt/pw-browsers/chromium`, or `VC_CHROMIUM`):

```sh
cargo build -p viscosityd -p viscosity-relay && npm run build
npx playwright test -c tmp/playwright.local.config.ts --trace off
```

Run the browser suite only on an otherwise idle machine: several routing and reconnection specs
wait up to 5 s for UI state and miss those waits when every core is busy. If a run is stopped by
hand, end its fixture processes (the Vite preview on port 4173, `viscosityd`, any private `sshd`
under `tmp/m1-e2e-*`).

## Coverage of the owner brief's test categories (§18)

Each category names the tests that cover it; stand-in means the agent or service is a script.

| Category | Tests |
| --- | --- |
| Adapter contracts | `crates/vc-host/src/adapter_contract_tests.rs` `every_registered_adapter_does_what_its_manifest_says` (every registered adapter against a stand-in), `a_role_is_refused_to_an_adapter_that_cannot_fill_it`; parsers on captured streams in `crates/vc-agents/src/tests.rs`; `crates/viscosityd/tests/agents.rs` `scripted_acp_turns_permissions_cancel_and_failures`, `scripted_opencode_and_grok_follow_the_researched_wire`; Devin REST against a conformance server in `crates/vc-host/src/devin_tests.rs` |
| Local and remote session creation | local: `agents.rs` `scripted_agent_persists_sessions_but_not_deltas`; remote: `crates/viscosityd/tests/remote.rs` (agent turn on the helper over SSH), `e2e/remote.spec.ts` (stand-in turn on the remote daemon with live output) |
| SSH connection failures | `crates/vc-ssh/tests/openssh.rs` (host key unknown/mismatch, refused, timeout, DNS, passphrase, wrong key, jump host), `crates/vc-ssh/src/diagnostic.rs` tests, `e2e/remote.spec.ts` |
| Connection recovery | `crates/vc-ssh/src/manager.rs` `reconnect_backoff_doubles_from_one_second_and_caps_at_thirty` (new); `remote.rs` (reconnecting with each attempt's diagnostic, persistent daemon re-found after a drop, health tick re-attach); `src/host/reconnect.test.ts`; `e2e/remote.spec.ts`, `e2e/reconnect.spec.ts` |
| Process lifecycle | `crates/vc-agents/src/tests.rs` `subprocess_cancellation_crash_and_resume_argv`; `agents.rs` `owned_agent_turn_is_listed_restarted_and_stopped`; `crates/vc-pty/src/tests.rs`; `crates/vc-lsp/tests/servers.rs` |
| Cancellation | `agents.rs` (Claude and ACP cancel); `mission_tests.rs` `a_cancelled_turn_is_not_committed_and_retry_continues_in_place`, `a_reviewer_turn_that_times_out_or_is_cancelled_stops_the_task`; `arena_tests.rs` `arena_cancel_interrupts_contestants_and_preserves_workspace`; `crates/vc-search/src/tests.rs`; `e2e/terminal.spec.ts` (Ctrl+C) |
| Event ordering | `crates/vc-host/src/ordering.rs` (5,000 ordered writes); `crates/viscosityd/src/server_tests.rs` (pipelined writes in frame order, lagging client gets `host.eventsLost`); exact kind sequences in `agents.rs`; `src/features/agents/eventLog.test.ts` |
| Session persistence | `agents.rs` (stored events, no deltas); `crates/vc-host/src/tests.rs` `restarting_an_agent_host_interrupts_running_sessions`; `mission_tests.rs` `missions_conflict_retry_cancel_and_restart`; `e2e/agents.spec.ts` (reload), `e2e/editor.spec.ts` (dirty buffer restore) |
| Database migrations | `crates/vc-store/src/tests.rs`: one upgrade test per step with rows written at the earlier version, including `migrations_nine_to_twelve_keep_rows_written_at_each_earlier_version` (new) for 0009 to 0012 and the named tests for 0013 to 0023; `newer_schema_is_untouched` |
| Worktree isolation | `crates/vc-git/src/tests.rs`; `mission_tests.rs` `missions_parallel_dependencies_passport_gates_and_finish`; `arena_tests.rs`; `crates/vc-checkpoints/src/tests.rs`; `e2e/arena.spec.ts`, `e2e/missions.spec.ts` |
| Handoff generation | `crates/vc-host/src/handoff_tests.rs` (package fields exist exactly when their source does, continues in the source worktree, review handoffs stay read-only, metered consent); `mission_tests.rs` `a_handed_off_planner_stays_read_only_and_keeps_the_integration_worktree`; `crates/vc-agents/src/handoff.rs` tests; `e2e/routing.spec.ts` |
| Task scheduling | `mission_tests.rs`: `missions_max_parallel_one_waits_for_the_first_implementer`, `direct_assignment_runs_without_a_planner_in_priority_order`, `a_timed_out_turn_fails_its_step_and_releases_its_slot`, `automatic_retries_are_bounded_and_never_follow_a_failed_validation`, `a_failed_task_is_reassigned_to_another_agent_in_the_same_worktree_and_merges`, `the_host_wide_ceiling_holds_across_missions`, `a_freed_host_slot_goes_to_the_mission_that_waited_first`; `crates/vc-orchestrator/src/contracts.rs` |
| Authentication failures | `server_tests.rs` (wrong token 4401, unauthenticated timeout, origin 403); `openssh.rs` (passphrase, wrong key, password); `crates/vc-providers/src/tests.rs` (401/403); `crates/vc-agents/src/tests.rs` `cli_sign_in_failures_are_auth_errors` (new; scripted, not vendor captures) and `sign_in_status_parsers_report_state_method_and_plan`; `agents.rs` (ACP not signed in); `crates/vc-share` tests; `e2e/stack.spec.ts` |
| Permission handling | `agents.rs` `permission_bridge_drops_wrong_token_and_answers_spawned_mcp`, ACP allow/deny/always/cancel; `crates/vc-host/src/audit_tests.rs` `permission_answers_are_audited_with_the_user_or_the_host_as_actor`; guest policy in `share_tests.rs`; `e2e/agents.spec.ts`, `e2e/audit.spec.ts`, `e2e/codeshare-agents.spec.ts` |
| Terminal streaming | `crates/vc-pty/src/tests.rs`; `server_tests.rs` `terminal_data_round_trip_over_websocket`; `openssh.rs` (remote PTY); `e2e/terminal.spec.ts`, `e2e/remote.spec.ts` |
| Provider rate limits | `crates/vc-agents/src/tests.rs` `limit_failures_are_rate_limit_errors_and_others_stay_vendor_errors`, `claude_rate_limit_snapshot_window_reset_and_utilisation`; `handoff_tests.rs` `failed_turns_are_rate_limits_while_the_agent_reports_its_limit_used_up`; `crates/vc-providers/src/tests.rs` (429, Retry-After); `devin_tests.rs` `a_rate_limit_pauses_only_the_account_it_was_sent_to`; `e2e/routing.spec.ts` (offer and handoff) |
| Resource cleanup | `crates/vc-host/src/audit_tests.rs` `no_child_of_the_agent_tree_survives_cancel_or_crash`; `agents.rs` `daemon_shutdown_ends_agent_trees`; `crates/vc-pty/src/tests.rs` (drop reaps child); `crates/vc-platform/src/windows_process.rs` (job object); `viscosity-relay` idle rooms; e2e teardown fails on unkillable processes; `scripts/measure-performance.mjs` checks that the process groups of 50 cancelled stand-ins (shell and `sleep`) are empty |
| Mocks never presented as real integrations | the rule above; real-agent, real-LSP and credential-store tests are `#[ignore]` with their opt-in command |
