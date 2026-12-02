# Implementation checklist — owner brief of 2026-11-30

One row per requirement of the owner brief (sections §2 to §18, acceptance scenarios A to H of §20),
with a status that the evidence supports. Design and contracts: `docs/ARCHITECTURE.md` §12. Work
state and package order: `AERO_STATE.md`. Provider interfaces: `docs/INTEGRATIONS.md`. Update a row
when the package that addresses it lands: change the status, name the test, keep the note short.

## Status words

| Word | Exact meaning |
| --- | --- |
| **Implemented** | Code and tests exist and the named checks passed here (Linux x86_64 development container). |
| **Partial** | Some of the requirement works; the row says which part. |
| **Blocked** | Cannot proceed without something the row names. |
| **Unverified** | Written but not exercised in the stated environment. |
| **Planned** | Work not started; the row names the package. |

A row can be Implemented and still carry an "unverified on" note for a platform or a live service.
When the evidence was uncertain the weaker word was used. No percentages are given anywhere.

## How to read the evidence

- Baseline, commit `76d3dce`: `cargo test --workspace` 572 passed, 0 failed, 1 ignored; typecheck
  and lint clean; Vitest 126 / 126; Playwright 12 / 12 on five specs.
- After packages 1a and 1b, commit `bf2b72d` (package reports): `cargo test` per touched crate all
  passed (`viscosityd` 10 + 12 + 2 + 6, `vc-host` 56, `vc-store` 12, `vc-protocol` 406, `vc-ssh`
  2 + 5); Vitest 58 files, 150 tests; full Playwright suite 86 passed, 2 skipped (real agents,
  LSP).
- The audit behind most rows read code and test sources and ran nothing. "Implemented" for a
  requirement that predates this work means the audit found it satisfied and its tests are part of
  the baseline run above.
- Line numbers are the ones the audit recorded at `76d3dce`. Files changed since (1a, 1b, 1c) may
  have moved them; the file and the test name are the stable part of each reference.
- Packages 1c and 1d are in the tree with their tests. Where a row names a `systemd` behaviour,
  it was exercised against stand-in `systemctl` and `loginctl` scripts only: no real
  `systemd --user` session, no reboot and no second machine were available.
- All SSH tests run against a private OpenSSH server on the same machine. All agent turns in tests
  use stand-in executables that speak the vendor's wire format; they are not live integrations.
- After the tests-docs package and its repair (working tree on `a71a745`, 2026-12-02, Linux x86-64 container,
  4 CPUs): `cargo fmt --all --check` clean; `cargo clippy --workspace --all-targets -- -D warnings`
  clean; `cargo test --workspace --no-fail-fast` **808 passed, 0 failed, 13 ignored** (the 13 are
  the opt-in tests listed in `docs/TESTING.md`: nine real-agent, two real language server, the OS
  credential store, the index measurement); `npm run typecheck` and `npm run lint` clean; Vitest
  **76 files, 322 tests passed** (99 of them check the settings defaults in `docs/CONFIGURATION.md` against the registry); full Playwright suite with the container's local config
  104 passed, 2 skipped (real agents, LSP). Reproduce with the commands in `docs/TESTING.md`; the counts are the sums of
  the `test result:` lines and the runners' own totals.

## Packages

| Id | Package (name as in `AERO_STATE.md`) | State |
| --- | --- | --- |
| 1a | Persistent remote daemon, instance identity | Done, reviewed, repaired (`bf2b72d`) |
| 1b | UI reconnection, `host.eventsLost`, cursor paging | Done, reviewed, repaired (`bf2b72d`) |
| 1c | Server manager facts and diagnostics | Done, reviewed, repaired (`ca46df4`); the five minor items left open by its verification are fixed in 1d |
| 1d | Server packaging, setup script, password auth test | Done, reviewed, repaired (not yet committed) |
| 2a | OpenCode and Grok Build over ACP, capability manifest, lifecycle | Implemented, not yet reviewed (not yet committed). OpenCode and Grok Build are verified against scripted stand-ins only: no vendor binary or account exists here |
| 2b | Devin REST v3 cloud adapter | Implemented, not yet reviewed (not yet committed). Verified only against a local conformance server written from the research; the live Devin API was not contacted and field names rest on the vendor's beta SDK |
| 2c | Codex account and limit reads, usage corrections | Implemented, not yet reviewed (not yet committed). Codex app-server reads verified only against a scripted stand-in: no Codex binary or account exists here |
| 3a | Handoff package v2, rate-limit classification, fallback offer | Done (see §7, §10, scenario C) |
| 3b | Orchestrator: cancelled turn, timeouts, reassignment, retry in place | Implemented, not yet reviewed (see §8). Agents are stand-ins: the mission stand-in as Claude Code and, renamed, as Codex |
| 3c | Agents dashboard | Implemented (stand-in agents) |
| 4a | Audit log, approvals, environment filtering | Implemented, not yet reviewed (not yet committed). Agents in its tests are stand-ins (the ACP stand-in and shell scripts as Claude Code) |
| 4b | GitHub operations through the user's `gh` | Implemented, not yet reviewed (not yet committed). `gh` is verified only against a stand-in executable (`crates/vc-host/tests/fixtures/gh`); no request reached GitHub. History, merge-preview and worktree list UI were added in the repair pass; rollback, repository discovery and per-branch test status from the package brief are not done |
| 4c | Bounded history, event retention, layouts, terminal signals, remote roots (package report "ui-retention") | Done, committed as `a71a745` ("Package 4c"); right panel, Logs tab and virtualising the conversation not done |
| tests-docs | Tests for the brief's categories, measurements, CI macOS job, documentation set | Implemented, reviewed, repaired (not committed). See §16, §18, the defects table and `docs/KNOWN_LIMITATIONS.md` |

"None" in a Package column means the audit found the gap and no package in `AERO_STATE.md` names it.

## Acceptance scenarios (§20)

| Scenario | Status | What works today | What is missing | How it was verified |
| --- | --- | --- | --- | --- |
| A Remote coding: connect to an Ubuntu server, open a project, start Codex remotely, live output, inspect changes | Partial | SSH connect with host-key check, helper install from a Linux x86_64 desktop, persistent remote daemon, remote workspace (explorer, editor, terminal), a stand-in agent turn on the remote daemon with live output that continues through an SSH drop | A real Codex turn on a server (no CLI or credentials here); helper install from macOS and Windows desktops (1d: the desktop looks for the helper on every platform and the release workflow bundles it, but no such installer was built or run here); any run against a separate machine | `cargo test -p viscosityd` (`tests/remote.rs`); Playwright `e2e/remote.spec.ts`; loopback sshd only |
| B Parallel development: three tasks, three agents, one worktree each; progress and test results in the dashboard | Implemented (stand-ins) | A mission plans, runs implementers in parallel in managed worktrees, validates and reviews; the mission board shows status, changed files and validation results | Three live vendor agents were not run; the dashboard (3c) is exercised with stand-ins (`e2e/dashboard.spec.ts`: three rows, own worktrees, milestones advance, a test result, a diff, cancel). Since 3b tasks can be written and assigned to chosen agents without a planner turn (`direct_assignment_runs_without_a_planner_in_priority_order`) | `crates/vc-host/src/mission_tests.rs:170`, `:320`; Playwright `e2e/missions.spec.ts`; stand-in agents |
| C Agent handoff: provider hits its limit, transfer to another authorized provider with a structured handoff | Implemented | Claude Code limit (refused report or HTTP 429) and Codex/ACP failures during a reported used-up limit become `rate_limit`; the offer lists eligible agents with reasons; the handoff package v2 continues in the same worktree; metered targets need consent at the host | Vendor limit messages are known only from fixtures (Claude) or the agent's own limit report (Codex, Claude ACP, Codex ACP); other ACP agents report no limit, so their failures stay vendor errors. A mission task is moved with `missions.reassignTask` (3b, `a_failed_task_is_reassigned_to_another_agent_in_the_same_worktree_and_merges`); a rate-limited mission task gets no automatic offer, the board's Reassign… is the way | `crates/vc-host/src/handoff_tests.rs`; `crates/vc-agents/src/tests.rs` `limit_failures_are_rate_limit_errors_and_others_stay_vendor_errors`; Playwright `e2e/routing.spec.ts` |
| D Connection failure: desktop stays responsive, local sessions available, remote sessions recover known state | Implemented | Remote daemon outlives the connection; the UI follows the host's SSH reconnect with backoff, shows the last diagnostic, offers Work Locally; same `instanceId` continues the turn, a new one shows it interrupted | Text streamed during the gap is not replayed until the final message; `host.eventsLost` is not handled by every view. Unverified on: desktop webview, `systemd --user`, a separate machine | Playwright `e2e/remote.spec.ts` (SSH cut twice, remote service ended once), `e2e/reconnect.spec.ts`; `cargo test -p viscosityd`; Vitest `reconnect.test.ts`, `eventLog.test.ts`, `AgentUI.test.ts` |
| E Devin: delegate a GitHub issue, inspect real cloud-session status and artifacts | Partial | Devin API account (key in the credential store, organisation id), issue URL validated, prompt shown and spend confirmed against the named account, cloud session created, polled, listed with status as reported, pull requests, structured output, ACUs, messages, send, terminate | Live verification is Blocked without a Devin `cog_` key; GitHub issue title and body are read through `gh` (4b, stand-in only); audit record (4a) | `e2e/devin.spec.ts` and `crates/vc-host/src/devin_tests.rs` against a local conformance server only |
| F Security: sensitive action is displayed, user approves or rejects, decision is recorded | Implemented (stand-in agent) | Permission requests are shown and answered for Claude Code (MCP bridge) and ACP agents; every answer is an `audit_log` row with actor `user` or, when the host closed the request (cancel, timeout, restart), `host`; the Audit view and each conversation list them; destructive Git methods need `confirm` | Native Codex never asks. The chosen ACP option id is not in the audit row (its allow/deny is) | Playwright `e2e/audit.spec.ts` (deny, approve, cancel with actor host); `audit_tests.rs` `permission_answers_are_audited_with_the_user_or_the_host_as_actor`; `crates/viscosityd/tests/agents.rs:519-614` |
| G Honest usage: no remaining usage exposed, dashboard shows unavailable | Implemented | Every named provider, each Devin account and each API account has a dashboard row; a metric nobody reported reads "Unavailable", an integration without usage reporting reads "Unsupported"; limit reports read "Unavailable" after their reset; Codex totals count cached input once | Live provider data for Codex limits (stand-in only), OpenCode and Grok Build | `usage.test.tsx` ("every named provider gets a row…"); `usage_provenance_migration_keeps_v16_snapshots_and_expires_limits_after_reset`; `codex_cached_input_is_counted_once_in_the_stored_total`; Playwright `e2e/routing.spec.ts` (usage row) |
| H Restart recovery: projects, task history, provider configs, resumable sessions | Partial | Workspaces, settings, accounts, servers, sessions and missions persist; turns left running are marked interrupted and resume where the vendor supports it; unsaved editor buffers are restored | A permission request pending at a crash is closed by the host at the next start and audited with actor `host` (4a). Since 3b a mission interrupted while planning plans again and an interrupted task continues in place (`a_mission_interrupted_while_planning_plans_again`, `retry_in_place_keeps_the_worktree_and_its_commits`) | `restarting_an_agent_host_interrupts_running_sessions` (`crates/vc-host/src/tests.rs:427`); `mission_tests.rs:454`; Playwright `e2e/editor.spec.ts` |

## §2 Providers

| Requirement | Status | Evidence | Package | Notes |
| --- | --- | --- | --- | --- |
| Claude Code as primary development agent | Implemented | `crates/vc-agents/src/adapters/claude_code.rs`; `viscosityd/tests/agents.rs:338` | — | Live turns last run 2026-11-28 (`docs/ROADMAP.md` P2a); unverified in this container (no credentials) |
| OpenAI Codex | Implemented | `crates/vc-agents/src/adapters/codex.rs`; ACP built-in `codex-acp` | 2c | Live on 2026-11-28. File edits under `workspace-write` are Blocked on a host where the Codex sandbox starts |
| OpenCode | Partial | Built-in `opencode-acp` (`acp/mod.rs`); `scripted_opencode_and_grok_follow_the_researched_wire` (`viscosityd/tests/agents.rs`) | 2a | Scripted stand-in only (no vendor binary here); no live turn |
| Grok Build | Partial | Built-in `grok-acp` (`acp/mod.rs`); `scripted_opencode_and_grok_follow_the_researched_wire` (`viscosityd/tests/agents.rs`) | 2a | Scripted stand-in only (no vendor binary here); no live turn |
| Devin | Partial | Local CLI: `crates/vc-agents/src/adapters/acp/mod.rs:60-69`. Cloud: `crates/vc-providers/src/devin.rs`, `crates/vc-host/src/devin.rs` | 2b | Local CLI over ACP, handshake verified. Cloud sessions over REST v3 (`cloud-api`): conformance server only, no live call |
| Cursor optional, must not be required | Implemented | `e2e/workspace-fixture.ts` (ACP built-ins overridden to absent paths) | — | Built-in `cursor-agent acp`; turn stops at the vendor's payment gate |
| Additional providers through a plugin architecture | Partial | `crates/vc-agents/src/adapters/acp/mod.rs:149-204`; extension `acpAgents` | 2a | ACP agents and OpenAI-compatible endpoints are data; other kinds need code |
| Actual supported integration, no simulated chat | Implemented | Audit: nothing simulated outside tests | — | Stand-ins exist only in tests; see the defect on env-gated real-agent tests |
| Distinguish native CLI, Agent SDK, ACP, provider API, cloud agent, subscription, metered API | Partial | Kinds `native-cli`, `acp`, `http-api` (`claude_code.rs:49`, `acp/mod.rs:214`, `http_api.rs:34`); `cloud-api` (`devin.info`, `vc-protocol/src/devin.rs`) | 2a, 2b | `cloud-api` is Devin only; Agent SDK is not used |
| Never assume a subscription grants API access | Implemented | `crates/vc-agents/src/sessions.rs:302-329` (metered consent) | — | Ground rules in `docs/INTEGRATIONS.md` |
| Never scrape credentials, bypass limits, or pretend authentication succeeded | Implemented | `claude_code.rs:16-39`, `codex.rs:15-39` (unknown output maps to Unknown) | — | No account pooling: `crates/vc-store/src/accounts.rs:52` |

## §3 Hybrid, remote-first architecture

| Requirement | Status | Evidence | Package | Notes |
| --- | --- | --- | --- | --- |
| Local: agent execution | Implemented | `crates/vc-agents/src/sessions.rs` | — | |
| Local: terminals | Implemented | `crates/vc-pty/src/tests.rs`; `e2e/terminal.spec.ts` | — | |
| Local: filesystem access with user approval | Implemented | `crates/vc-fs/src/lib.rs` (`PathPolicy`, registered roots) | — | |
| Local: Git | Implemented | `crates/vc-git/src/tests.rs`; `e2e/git.spec.ts` | — | |
| Local: build and test | Implemented | `crates/vc-host/src/tasks.rs`; `vc-host/src/tests.rs:691` | — | |
| Local: session persistence | Implemented | `crates/vc-store/src/agents.rs` | — | |
| Local: offline access to projects and history | Implemented | `crates/vc-store/src/lib.rs` (local `state.db`) | — | The local host runs in the desktop process |
| Remote: persistent agent sessions | Implemented | `viscosityd/tests/remote.rs` (persistent test); `e2e/remote.spec.ts` | 1a | Unverified on `systemd --user` and on a separate machine |
| Remote: command execution | Implemented | `crates/vc-ssh/src/transport.rs`; `vc-ssh/tests/openssh.rs` | — | |
| Remote: background task queues | Implemented | `crates/viscosityd/tests/remote.rs` (`remote_mission_progresses_through_a_dropped_connection`) | 4c | Two-task mission with stand-in agents through the persistent daemon over the SSH fixture, connection dropped mid-mission |
| Remote: parallel agent execution | Implemented | as above (both tasks run at once, `maxParallel` 2) | 4c | Stand-in agents only |
| Remote: Git worktrees | Implemented | as above (worktrees intact with the agents' commits after the reconnect) | 4c | |
| Remote: isolated dev environments | Partial | `crates/vc-orchestrator/src/services.rs:97-171` | None | One worktree per task; no containers (see §14) |
| Remote: compile and test | Unverified | as above | None | Tasks and validation run on the remote host by construction; untested there |
| Remote: process monitoring | Implemented | `host.processes`, `servers.processes`; `owned_processes_are_listed_and_only_they_can_be_stopped` (vc-host), `owned_agent_turn_is_listed_restarted_and_stopped` (viscosityd `tests/agents.rs`) | 1c | Memory and CPU time on Linux only; "Unavailable" elsewhere |
| Remote: session recovery | Implemented | `viscosityd/tests/remote.rs`; `e2e/remote.spec.ts` | 1a, 1b | A restarted daemon shows turns as interrupted, never completed |
| Remote: centralized event streaming | Implemented | `a_lagging_client_is_told_events_were_lost_and_keeps_its_connection` | 1b | Per-stream cursors; loss is explicit as `host.eventsLost` |
| Desktop is the control interface; remote is primary when connected | Partial | `src/main.tsx` | 3c | Local plus one remote workspace (on screen or in the background); no combined view |
| Remote-first, not remote-dependent | Implemented | `e2e/remote.spec.ts` (Work Locally), `e2e/reconnect.spec.ts` | 1b | |
| Remote sessions reconnect and recover without pretending work completed | Implemented | `e2e/remote.spec.ts`; `src/host/reconnect.test.ts` | 1a, 1b | Unverified on the desktop webview |
| Transport-independent backend abstraction, shared contracts | Implemented | `crates/vc-protocol/src/lib.rs:35-148`; `src/host/connection.ts` | — | |
| Private SSH tunnel first | Implemented | `crates/vc-ssh/src/tunnel.rs`; `viscosityd/tests/remote.rs` | — | |
| Authenticated HTTPS/WSS later if justified | Planned | — | None | Nothing in the contracts blocks it; no TLS listener exists |
| No unauthenticated control interface on the public internet | Implemented | `crates/viscosityd/src/server.rs`; `wrong_token_closes_4401`, `disallowed_origin_is_403` | — | Loopback bind, token frame, origin allow-list |

## §4 Remote server manager

| Requirement | Status | Evidence | Package | Notes |
| --- | --- | --- | --- | --- |
| Add multiple servers | Implemented | `crates/vc-store/migrations/0007_servers.sql`; `crates/vc-store/src/servers.rs` | — | |
| SSH key authentication | Implemented | `vc-ssh/tests/openssh.rs` | — | Windows SSH agent pipe untested |
| Supported password-based SSH setup | Implemented | `password_authentication_connects_and_a_wrong_password_names_authentication` (`vc-ssh/tests/openssh.rs`); `ssh_password_is_used_for_the_connection_and_is_neither_stored_nor_logged` (`viscosityd/tests/remote.rs`); Vitest "an SSH password is asked for each connection and is not kept once submitted" | 1d | Against the private sshd with `PasswordAuthentication yes` and its own accounts file in a private mount namespace; both tests print SKIPPED and pass without exercising anything where that needs root, `unshare` or `openssl` and they are missing. Asked per connection, never stored; no automatic reconnect for a password profile |
| Save profiles securely | Implemented | `0007_servers.sql` (profiles hold no secrets) | — | Passwords and passphrases are asked each time, never stored |
| Connect and disconnect | Implemented | `vc-ssh/tests/openssh.rs`; `e2e/remote.spec.ts` | — | |
| Test connections | Implemented | `servers.probe`, `tunnels.check` (`crates/vc-host/src/remote.rs`) | — | |
| Display latency | Implemented | `servers.latency`; `facts_latency_tools_directories_and_terminal_list_come_from_the_server` (`vc-ssh/tests/openssh.rs`); `persistent_daemon_path_log_processes_and_pairing_causes` (30 s publication, `viscosityd/tests/remote.rs`); `ServerView.test.tsx` | 1c | SSH round trip always; `host.hello` round trip only with a remote workspace attached |
| Show server resource usage | Implemented | `ServerFacts` (CPU count, load, memory, uptime, disk of project and data directories); `facts_latency_tools_directories_and_terminal_list_come_from_the_server`; `ServerView.test.tsx` (15 s refresh) | 1c | Linux servers only; other systems show "Unavailable" |
| Detect installed agent CLIs | Implemented | `servers.tools`; `facts_latency_tools_directories_and_terminal_list_come_from_the_server`, `tool_probe_is_not_held_by_what_the_login_profile_leaves_running`, `tool_probe_interrupted_by_a_closed_connection_leaves_no_temporary_file` (`vc-ssh/tests/openssh.rs`) | 1c, 1d | Stand-in CLIs in the tests; eight agent CLIs and ACP adapters searched |
| Detect installed runtime dependencies | Implemented | `servers.tools` (git, node, npm, bun, gh, systemctl with user session, sshd); same tests as the row above | 1c | |
| Configure project directories | Implemented | `0014_server_projects.sql`; `project_migration_keeps_v13_profiles_and_stores_directories_per_server` (vc-store); `facts_latency_tools_directories_and_terminal_list_come_from_the_server`; Playwright `remote.spec.ts` "server view shows measured facts, tools, owned processes and the cause of each failure" | 1c | The 50 most recent per profile, validated on the server |
| Configure remote agent installations | Unverified | `src/shell/AppShell.tsx:447-462` | — | Available in the Agents panel of an attached remote window; no test drives it there |
| Create and manage persistent sessions | Implemented | `viscosityd/tests/remote.rs`; `servers.daemonStatus`, `servers.daemonStop` | 1a, 1b | Stop needs confirmation; a hung daemon cannot be stopped from the app by design |
| View remote process status | Implemented | `servers.processes`; `persistent_daemon_path_log_processes_and_pairing_causes`; `owned_agent_turn_is_listed_restarted_and_stopped`; Playwright `remote.spec.ts` (server view test) | 1c | Needs an attached remote workspace; otherwise the view says why |
| Stop and restart owned agent processes | Implemented | `servers.processStop`, `servers.processRestart`; `owned_agent_turn_is_listed_restarted_and_stopped`; `owned_processes_are_listed_and_only_they_can_be_stopped`; `ServerView.test.tsx` | 1c, 1d | Restart is for standalone agent turns; a mission or arena turn is refused. A language server stopped on request reports state `stopped` (1d, `vc-lsp/tests/servers.rs`) |
| View logs | Implemented | `servers.log`, `servers.daemonLog`; `rotates_at_the_limit_keeps_one_generation_and_redacts` (`viscosityd/src/log.rs`); `persistent_daemon_path_log_processes_and_pairing_causes` | 1c | Connection log and the end of the remote daemon's rotated log |
| Reconnect automatically | Implemented | `crates/vc-ssh/src/manager.rs` (`recover`); `e2e/remote.spec.ts` | 1b | Host gives up after 10 attempts; not for password or passphrase profiles (secrets are not kept) |
| Recover after server restarts | Partial | `viscosityd/tests/remote.rs` (daemon killed, new one attached on the health tick); `packaging/server/viscosityd.service` (`WantedBy=default.target`, `Restart=on-failure`); `persistent_daemon_uses_the_user_unit_when_one_exists` | 1d | Works after sshd or daemon restarts. After a reboot the enabled unit starts the service when lingering is on; the installer enables it only then. No reboot and no real systemd were available: the boot start is unverified |
| Multiple simultaneous sessions | Partial | `crates/vc-ssh/src/manager.rs:130-138` | 3c | Many connections, terminals and agent sessions; the UI shows one remote workspace at a time |
| Diagnostic: SSH authentication failure | Implemented | `vc-ssh/tests/openssh.rs` (`auth_failed`, `passphrase_required`) | — | |
| Diagnostic: host unreachable | Implemented | `openssh.rs:200` (`dns`, `timeout`); `network_unreachable` | — | |
| Diagnostic: remote service not running | Implemented | `helper_not_installed`, `helper_not_running`, `helper_unresponsive`, `helper_not_attached`; `each_owner_cause_has_its_own_kind_summary_and_fix` (`vc-ssh/src/diagnostic.rs`); `viscosityd/tests/remote.rs` | 1a, 1c | |
| Diagnostic: connection refused | Implemented | `openssh.rs:200` (`connection_refused`) | — | Also shown per reconnect attempt (1b) |
| Diagnostic: incorrect port forwarding | Implemented | `forwarding_prohibited`, `forward_target_closed`, `port_in_use`; `forwarding_refused_by_sshd_and_a_closed_destination_have_their_own_causes` (`vc-ssh/tests/openssh.rs`); `attach_to_a_server_that_forbids_forwarding_names_port_forwarding`, `daemon_behind_forbidden_forwarding_is_still_reported_stopped_and_uninstalled`, `restricted_account_forwarding_rule_still_reaches_the_remote_service` (`viscosityd/tests/remote.rs`) | 1c, 1d | A daemon already running behind forbidden forwarding can be reported, stopped and uninstalled (1d) |
| Diagnostic: invalid pairing state | Implemented | `pairing_invalid`; `persistent_daemon_path_log_processes_and_pairing_causes` (rejected token and another instance) | 1c | Reported, never signalled |
| Diagnostic: expired authentication | Implemented | `auth_expired`: `a_key_rejected_after_it_worked_is_reported_as_expired_authentication` (`vc-ssh/tests/openssh.rs`); `agent_signed_out`: stand-in signed-out `codex` in `persistent_daemon_path_log_processes_and_pairing_causes` (`viscosityd/tests/remote.rs`) | 1c | The signed-out case uses a stand-in CLI, not a vendor's |
| Diagnostic: missing agent CLI | Implemented | `agent_cli_missing`; `tools_parser_reads_paths_versions_and_marks_missing_agents` (`vc-ssh/src/transport.rs`); `facts_latency_tools_directories_and_terminal_list_come_from_the_server` | 1c | |
| Diagnostic: incorrect remote working directory | Implemented | `workdir_invalid`; `classifies_directory_checks_and_command_errors`; `facts_latency_tools_directories_and_terminal_list_come_from_the_server` | 1c | |
| Diagnostic: insufficient permissions | Implemented | `permission_denied`; `classifies_directory_checks_and_command_errors`; `facts_latency_tools_directories_and_terminal_list_come_from_the_server` (unwritable directory) | 1c | |
| Never a generic "connection failed" when a cause is identifiable | Implemented | `src/features/remote/RemoteUI.ts` (`guard`, `asDiagnostic`), `src/shell/toasts.tsx` (`diagnosticText`); `remote.test.ts` "a failed remote action shows its cause, detail and fix, and a success clears them"; Playwright `remote.spec.ts` (server view test) | 1c | Every remote action shows cause, detail and fix in the server view; error toasts carry the same three |
| Restricted service account where practical | Partial | `docs/REMOTE_SETUP.md` ("A restricted service account"); `restricted_account_forwarding_rule_still_reaches_the_remote_service`; `NoNewPrivileges`, memory and task ceilings in `packaging/server/viscosityd.service` | 1d | A documented procedure the administrator carries out; the app creates no account and the daemon runs as the SSH user. The documented `PermitOpen 127.0.0.1:*` rule is tested against the private sshd; the unit's directives were never run under systemd |
| Linux service lifecycle via systemd or equivalent | Partial | `packaging/server/viscosityd.service`; `unit_starts_the_daemon_the_way_attach_looks_for_it` (`vc-ssh/src/helper.rs`); `persistent_daemon_uses_the_user_unit_when_one_exists` (`viscosityd/tests/remote.rs`); `viscosityd/tests/setup.rs` | 1d | The helper installer writes and enables the unit when a user session and lingering exist, and says why when it falls back to a detached process; attach starts it through the unit only with lingering and detached otherwise; a unit-run daemon without lingering is reported (`DaemonStatus.serviceNote`) and warned about in the server view (`ServerView.test.tsx`); a failed enable puts an earlier unit back; stop and uninstall go through `systemctl`. `OOMPolicy=continue` keeps the service when one process is killed at the memory ceiling. All against stand-in `systemctl`/`loginctl` scripts that run the unit's own `ExecStart`; the file is parsed by `systemd-analyze verify` (`shipped_unit_has_no_directive_systemd_rejects`) but never run against real systemd: ceilings, OOM handling, `KillMode`, lingering and the boot start are unverified |
| Explicit server setup procedure | Implemented | `docs/REMOTE_SETUP.md`; `packaging/server/setup.sh`; `setup_installs_idempotently_and_check_reports_each_fault`, `setup_refuses_a_binary_that_does_not_run_and_a_missing_user_session` (`viscosityd/tests/setup.rs`) | 1d | `setup.sh` runs in a temporary HOME with the real `viscosityd` and stand-in `systemctl`/`loginctl`; `shellcheck` was not available where it was written, only `bash -n`. The guide, `setup.sh` and the unit are built into the UI (Show Manual Server Setup; `ServerView.test.tsx`) |
| Configuration validation | Implemented | `setup.sh check` (binary, directories, unit, session, enabled, linger, record, token mode); `setup_installs_idempotently_and_check_reports_each_fault` | 1d | One line per check, exit status 1 when one fails. The recorded pid is believed only when it holds the lock on `daemon.lock`; a stale record is reported and never acted on |
| Health checks | Implemented | `crates/vc-ssh/src/manager.rs` (30 s helper health check, `host.hello`); `setup.sh check` (unit active, loopback-only listener from `/proc`, `host.hello` through the local port); `setup_installs_idempotently_and_check_reports_each_fault`, `check_fails_a_service_that_listens_beyond_loopback` | 1d | The server-side `host.hello` needs `python3` and is skipped without it |
| No hardcoded IP, password or credentials | Implemented | `0007_servers.sql`; `crates/vc-ssh/tests/support/fixture.rs` (temporary keys) | — | |

## §5 Universal agent adapter system

### Capability manifest

`AdapterCapabilities.manifest` (`CapabilityManifest`, `crates/vc-protocol/src/agents.rs`) holds the fifteen
capabilities, each `supported`, `unsupported` or `per-session`; the five older flags stay for older clients. A session's settled values are in `AgentSessionOptions.capabilities`.

| Capability in the manifest | Status | Evidence | Package | Notes |
| --- | --- | --- | --- | --- |
| Authentication | Implemented | `vc-host/src/adapter_contract_tests.rs` | 2a | Probe for the CLIs and for ACP agents with a status command; otherwise settled when a session starts |
| Model discovery | Implemented | `vc-host/src/adapter_contract_tests.rs` | 2a | ACP: the list `session/new` carries; API accounts: the provider's list; the native CLIs: unsupported (their names are suggestions) |
| Session creation | Implemented | `vc-host/src/adapter_contract_tests.rs` | 2a |  |
| Session resumption | Implemented | `vc-host/src/adapter_contract_tests.rs` | 2a | ACP: `loadSession` of `initialize` |
| Streaming responses | Implemented | `vc-host/src/adapter_contract_tests.rs` | 2a | Unsupported for the Codex CLI |
| Tool execution events | Implemented | `vc-host/src/adapter_contract_tests.rs` | 2a | Unsupported for API chats |
| Filesystem operations | Implemented | `vc-host/src/adapter_contract_tests.rs` | 2a | The agent's own tools; unsupported for API chats. The contract test requires a reported file change from each stand-in. Declared for user-defined ACP agents too, which cannot be checked |
| Terminal commands | Implemented | `vc-host/src/adapter_contract_tests.rs` | 2a | The agent's own tools; unsupported for API chats. Value only: no stand-in runs a command tool |
| Approval requests | Implemented | `vc-host/src/adapter_contract_tests.rs` | 2a | Unsupported for the Codex CLI and API chats. Claude Code: the contract test checks only that the CLI is handed the approval tool |
| Cancellation | Implemented | `vc-host/src/adapter_contract_tests.rs` | 2a |  |
| Conversation history | Implemented | `vc-host/src/adapter_contract_tests.rs` | 2a | The host's own event log |
| Usage reporting | Implemented | `vc-host/src/adapter_contract_tests.rs` | 2a | ACP: only OpenCode (`usage`) and Grok Build (`_meta.usage`); every other ACP agent is unsupported |
| Remote execution | Implemented | `vc-host/src/adapter_contract_tests.rs` | 2a | Declared supported for all (the same host runs on a server); value only, no remote turn of the new agents was run |
| Subagents | Implemented | `vc-host/src/adapter_contract_tests.rs` | 2a | Unsupported for all: vendor subagents are not driven or told apart |
| MCP support | Implemented | `vc-host/src/adapter_contract_tests.rs` | 2a | Unsupported for all: the host hands no MCP servers to any agent |
| Orchestrator does not assume every capability | Implemented | `role_gap` (`vc-orchestrator/src/lib.rs`); `a_role_is_refused_to_an_adapter_that_cannot_fill_it` | 2a | Checked when a mission is created and when a shadow review starts; implementer needs filesystem operations, reviewer must be read-only or ask. An ACP reviewer in `agent-managed` mode is accepted on trust (the UI says so): that it asks before each change cannot be checked |
| Unsupported capabilities marked unavailable | Implemented | `src/features/agents/SessionDetails.tsx`; `sessionFacts.test.tsx`; `e2e/capabilities.spec.ts` | 2a | Session header and agent picker |

### Claude Code

| Requirement | Status | Evidence | Package | Notes |
| --- | --- | --- | --- | --- |
| Unmodified CLI with ordinary user authentication | Implemented | `claude_code.rs:104-145` | — | |
| No extracting or relaying subscription tokens | Implemented | `docs/INTEGRATIONS.md` (Anthropic boundary) | — | |
| CLI install detection | Implemented | `crates/vc-agents/src/sessions.rs:336-373` | — | |
| Authentication status | Implemented | `claude_code.rs:16-39` | 4c | Parser has no test on captured output; the ACP variant reports sign-in as unknown |
| Session discovery where supported | Partial | — | None | Only sessions created by this app are known; the manifest has no entry for it |
| Prompt submission | Implemented | `viscosityd/tests/agents.rs:338-482` | — | |
| Event streaming | Implemented | `crates/vc-agents/src/tests.rs:18-131` (captured real streams) | — | |
| Tool-call display | Implemented | `src/features/agents/conversation.test.ts` | — | |
| Permission requests | Implemented | `crates/vc-agents/src/permission_mcp.rs`; `agents.rs:166` | — | |
| Cancellation | Implemented | `agents.rs:420-480` | — | |
| Session recovery | Implemented | `vc-host/src/tests.rs:427`; `agents.rs:338-418` (resume argv) | — | |
| Model selection where supported | Implemented | `AgentPicker.tsx` ("Suggested models"); `e2e/capabilities.spec.ts` | 2a | Free text with suggested names; `modelDiscovery` is `unsupported` for the CLI |

### OpenAI Codex

| Requirement | Status | Evidence | Package | Notes |
| --- | --- | --- | --- | --- |
| Prefer Codex App Server (or SDK) | Partial | ACP built-in `codex-acp` (`acp/mod.rs:82-93`) | 2c | codex-acp drives `codex app-server`; the decision is recorded in `docs/INTEGRATIONS.md`; no native app-server client yet |
| Official authentication | Implemented | `codex.rs:15-39` (`codex login status`) | — | Sign-in stays with the CLI |
| Threads and turns | Implemented | `codex.rs:98-132`; ACP sessions | — | |
| Streamed events | Partial | `crates/vc-agents/src/tests.rs:86` | — | Deltas only through codex-acp; the native adapter has none |
| Tool activity | Implemented | `crates/vc-agents/src/tests.rs:86` (captured stream) | — | |
| Model discovery | Partial | `crates/vc-agents/src/adapters/acp/config.rs:92-141` | 2c | Real list over ACP; native list is hard-coded (`codex.rs:66`) |
| Approval requests | Partial | ACP `session/request_permission` | — | Through codex-acp only; `codex exec` rejects approvals |
| Session history | Implemented | `crates/vc-store/src/agents.rs` | — | |
| Resumption | Implemented | `codex.rs:98-132` (`resume`); ACP `session/load` | — | Live on 2026-11-28 through codex-acp |
| Cancellation | Partial | `crates/vc-agents/src/tests.rs:158` (shared process runner, stand-in) | 4c | ACP cancel is tested (`agents.rs:576-614`); native Codex has no cancel or crash test of its own |
| Code review | Partial | `crates/vc-host/src/review.rs`; `review_tests.rs:14` | None | Shadow Review can use Codex as reviewer (stand-in tests); Codex's own review mode is not driven |
| Local and remote execution | Partial | local as above | — | Remote Codex is unverified: no CLI on a server here |
| Documented protocols only | Implemented | `docs/INTEGRATIONS.md` | — | |

### OpenCode

Interface: `opencode acp`, OpenCode 2 only (`docs/INTEGRATIONS.md`). Today it can only be added by
hand as a custom ACP agent.

| Requirement | Status | Evidence | Package | Notes |
| --- | --- | --- | --- | --- |
| Current official SDK or client/server architecture | Implemented | `scripted_opencode_and_grok_follow_the_researched_wire` (`viscosityd/tests/agents.rs`) | 2a | `opencode acp`; V2 HTTP API not used. Scripted stand-in only (no vendor binary here) |
| Go Plus entitlements where officially available | Planned | — | 2a | ACP exposes no allowance: nothing is stored and the views read "Unavailable". Scripted stand-in only (no vendor binary here) |
| Model discovery | Implemented | `scripted_opencode_and_grok_follow_the_researched_wire` (`viscosityd/tests/agents.rs`) | 2a | Config option `model`. Scripted stand-in only (no vendor binary here) |
| Sessions | Implemented | `scripted_opencode_and_grok_follow_the_researched_wire` (`viscosityd/tests/agents.rs`) | 2a | Scripted stand-in only (no vendor binary here) |
| Streaming | Implemented | `scripted_opencode_and_grok_follow_the_researched_wire` (`viscosityd/tests/agents.rs`) | 2a | Scripted stand-in only (no vendor binary here) |
| Tool events | Implemented | `scripted_opencode_and_grok_follow_the_researched_wire` (`viscosityd/tests/agents.rs`) | 2a | Scripted stand-in only (no vendor binary here) |
| Project context | Implemented | `scripted_opencode_and_grok_follow_the_researched_wire` (`viscosityd/tests/agents.rs`) | 2a | Absolute `cwd`. Scripted stand-in only (no vendor binary here) |
| Resumption | Implemented | `scripted_opencode_and_grok_follow_the_researched_wire` (`viscosityd/tests/agents.rs`) | 2a | `session/load`. Scripted stand-in only (no vendor binary here) |
| Model switching | Implemented | `scripted_opencode_and_grok_follow_the_researched_wire` (`viscosityd/tests/agents.rs`) | 2a | `session/set_config_option`, also effort and agent (mode). Scripted stand-in only (no vendor binary here) |
| Supported plugins | Planned | — | None | V1 plugins do not load in V2; not in any package |
| Local and remote | Partial | `scripted_opencode_and_grok_follow_the_researched_wire` (`viscosityd/tests/agents.rs`) | 2a | Local path only; no remote run. Scripted stand-in only (no vendor binary here) |
| Verify SDK versions; do not mix legacy and current | Implemented | `min_major` (`acp/mod.rs`); `scripted_opencode_and_grok_follow_the_researched_wire` (`viscosityd/tests/agents.rs`) | 2a | `agentInfo.version` below 2 is refused with a specific error. Scripted stand-in only (no vendor binary here) |

### Grok Build

| Requirement | Status | Evidence | Package | Notes |
| --- | --- | --- | --- | --- |
| Integration through the Agent Client Protocol | Implemented | `scripted_opencode_and_grok_follow_the_researched_wire` (`viscosityd/tests/agents.rs`) | 2a | Scripted stand-in only (no vendor binary here) |
| Real sessions | Implemented | `scripted_opencode_and_grok_follow_the_researched_wire` (`viscosityd/tests/agents.rs`) | 2a | Scripted stand-in only (no vendor binary here) |
| Supported authentication | Implemented | `scripted_opencode_and_grok_follow_the_researched_wire` (`viscosityd/tests/agents.rs`) | 2a | Scripted stand-in only (no vendor binary here) |
| Prompt submission | Implemented | `scripted_opencode_and_grok_follow_the_researched_wire` (`viscosityd/tests/agents.rs`) | 2a | Scripted stand-in only (no vendor binary here) |
| Streaming | Implemented | `scripted_opencode_and_grok_follow_the_researched_wire` (`viscosityd/tests/agents.rs`) | 2a | Scripted stand-in only (no vendor binary here) |
| Tool calls | Implemented | `scripted_opencode_and_grok_follow_the_researched_wire` (`viscosityd/tests/agents.rs`) | 2a | Scripted stand-in only (no vendor binary here) |
| Approvals | Implemented | `scripted_opencode_and_grok_follow_the_researched_wire` (`viscosityd/tests/agents.rs`) | 2a | Scripted stand-in only (no vendor binary here) |
| Cancellation | Implemented | `scripted_opencode_and_grok_follow_the_researched_wire` (`viscosityd/tests/agents.rs`) | 2a | Scripted stand-in only (no vendor binary here) |
| Session state | Implemented | `scripted_opencode_and_grok_follow_the_researched_wire` (`viscosityd/tests/agents.rs`) | 2a | Scripted stand-in only (no vendor binary here) |
| Remote execution where supported | Implemented | `scripted_opencode_and_grok_follow_the_researched_wire` (`viscosityd/tests/agents.rs`) | 2a | Scripted stand-in only (no vendor binary here); no remote run |
| Grok Build, Grok API models and Grok Bot are separate integrations | Partial | `docs/INTEGRATIONS.md` ("xAI: three separate products") | 2a | Grok Build is the built-in `grok-acp`; no xAI entry in the API catalogue; nothing for Grok Bot |
| No Grok Bot claim without an official control interface | Implemented | `docs/INTEGRATIONS.md` | — | None was found; nothing is claimed or built |

### Devin

| Requirement | Status | Evidence | Package | Notes |
| --- | --- | --- | --- | --- |
| Integration through the documented API | Implemented | `crates/vc-providers/src/devin.rs`; `crates/vc-host/src/devin_tests.rs` | 2b | REST v3; field names rest on the vendor's beta SDK. Conformance server only |
| Authentication | Implemented | `crates/vc-providers/src/accounts.rs` (`check`, `devin`); `crates/vc-host/src/devin_tests.rs` `account_check_uses_the_self_endpoint_and_reports_the_vendors_refusal` | 2b | `cog_` key in the OS credential store only; `/v3/self` reports the principal type; organisation id from the user, filled from `/v3/self` when it reports one |
| Create cloud tasks | Implemented | `devin.createSession`; `e2e/devin.spec.ts` | 2b | Sends only `prompt`, `title`, `max_acu_limit`; explicit spend confirmation naming the account |
| View active sessions | Implemented | `devin.listSessions` (vendor cursor, `qs[...]`), `devin.tracked`; Devin view and unified session list | 2b | |
| Task status | Implemented | `devin.getSession`; `vc-protocol/src/devin.rs` (`devin_status`, `devin_lifecycle`) | 2b | Unknown values shown as `unknown (<value>)` |
| Stream or poll progress | Implemented | `Host::watch_devin`; `crates/vc-host/src/devin_tests.rs` `polling_reports_changes_backs_off_and_stops_at_a_settled_session`, `tracked_sessions_are_polled_again_after_a_restart`, `a_rate_limit_pauses_only_the_account_it_was_sent_to` | 2b | Polling only (15 s, backoff, Retry-After per account); stops at exit, error, suspended and running+finished; a message wakes a settled session; stale answers are not kept; tracked sessions persist (migration 0016) |
| View outputs | Implemented | Devin view: pull requests, structured output, messages | 2b | Attachments are not shown |
| Repository and pull-request references | Partial | `pull_requests[]` shown as links; GitHub issue URL validated; Fill Prompt from Issue (`github.issue` through `gh`) | 2b, 4b | `repos` is not sent (format unconfirmed); the issue is read with the user's `gh` (stand-in only here) |
| Cancel where supported | Implemented | `devin.terminate` (`DELETE .../sessions/{id}`) with confirmation | 2b | No cancel-turn endpoint exists |
| Errors and usage where available | Implemented | `devin_sessions.acus_consumed` with provenance `reported`; vendor messages on 401/404/422/429 | 2b | No plan or remaining quota endpoint: "Unavailable" |
| Devin runs in its own cloud; no local runtime | Implemented | Execution environment "Devin cloud"; nothing runs locally | 2b | `cloud-api` kind |

### Cursor

| Requirement | Status | Evidence | Package | Notes |
| --- | --- | --- | --- | --- |
| Optional; never relied on for core execution | Implemented | `e2e/workspace-fixture.ts` | — | The suites pass with every ACP built-in absent |
| Supported integrations only; no bypass | Implemented | `acp/mod.rs:38-95` (`cursor-agent acp`) | — | Live turn Blocked by the account's payment gate |

## §6 Unified session management

| Requirement | Status | Evidence | Package | Notes |
| --- | --- | --- | --- | --- |
| One session interface for every provider | Implemented | `crates/vc-agents/src/lib.rs:65-79` (`AgentAdapter`) | — | |
| Field: unique ID | Implemented | `crates/vc-protocol/src/agents.rs:342-353` | — | |
| Field: provider | Implemented | same (`adapter`) | — | |
| Field: model | Implemented | same | — | |
| Field: project | Implemented | same (`workspace`) | — | |
| Field: execution environment | Implemented | `AgentSession.environment`; `sessions_report_where_they_run_and_what_is_checked_out` | 2a | The host's name; the UI shows "Local" or the server profile's name beside it |
| Field: creation timestamp | Implemented | same | — | |
| Field: current status | Implemented | `AgentSession.lifecycle`; `session_facts_migration_keeps_v14_sessions_and_derives_every_lifecycle` (`vc-store`) | 2a | `AgentStatus` unchanged; `lifecycle` is derived when a session is read or written |
| Field: associated Git branch or worktree | Implemented | `AgentSession.branch`, `.worktree`; same host test | 2a | Observed when a session is read, only for a checkout inside the registered roots (`checkout_is_reported_only_inside_the_registered_roots`); change events keep the last value. Codeshare guests get the branch but not the worktree path or the host name |
| Field: task description | Implemented | `AgentSession.task` | 2a | The mission task's title, otherwise the first prompt (300 characters) |
| Field: streamed events | Implemented | `crates/vc-store/src/agents.rs:203-235` | — | Deltas are live only, by design |
| Field: tool activity | Implemented | `src/features/agents/conversation.test.ts` | — | |
| Field: artifacts | Partial | file changes on tool events | 3c | No separate artifact list; the audit did not assess this field |
| Field: checkpoints | Implemented | `crates/vc-checkpoints/src/tests.rs`; table `checkpoint_turns` | — | |
| Field: approval state | Implemented | status `AwaitingPermission`; permission events | — | |
| Field: error information | Implemented | `AgentSession.lastError` | 2a | The error of the newest turn |
| Field: usage where available | Partial | `crates/vc-store/src/usage.rs` | 2c | Claude Code, Codex CLI, API accounts, and OpenCode and Grok Build where they report it; nothing for other ACP agents |
| State: Created | Implemented | `vc-store` lifecycle test; `sessionFacts.test.tsx` | 2a | No turn yet |
| State: Connecting | Implemented | `vc-store` lifecycle test; `sessionFacts.test.tsx` | 2a | Turn started, vendor session not confirmed |
| State: Running | Implemented | `agents.rs:46-52` | — | |
| State: Waiting for approval | Implemented | `AwaitingPermission` | — | |
| State: Paused | Implemented | `vc-store` lifecycle test; `sessionFacts.test.tsx` | 2a | The session's mission is paused and its task is not finished; the mission's task sessions are published again on pause and resume (`pausing_and_resuming_a_mission_publishes_its_task_sessions`) |
| State: Interrupted | Implemented | `vc-host/src/tests.rs:427` | — | |
| State: Recovering | Implemented | `vc-store` lifecycle test; `sessionFacts.test.tsx` | 2a | Client only: shown while the view reads the events it missed (`AgentUI.test.ts`) |
| State: Completed | Implemented | `vc-store` lifecycle test; `sessionFacts.test.tsx` | 2a |  |
| State: Failed | Implemented | `Error` | — | |
| State: Cancelled | Implemented | `vc-store` lifecycle test; `sessionFacts.test.tsx` | 2a | Stop reason `cancelled` |
| Persist metadata locally and remotely | Implemented | `crates/vc-store/src/lib.rs`; `viscosityd/tests/remote.rs` | 1a | Each host keeps its own store; the remote one is authoritative for remote sessions |
| SQLite with reliable migrations | Implemented | `crates/vc-store/src/tests.rs` (`newer_schema_is_untouched`, upgrade tests) | 4c | Upgrade tests exist from v1, v2, v3, v5, v6, v7 and v12; none from v8 to v11 |
| Crashes must not corrupt history | Implemented | `crates/vc-store/src/agents.rs:146-183` (IMMEDIATE transaction, WAL) | — | |
| Session event replay after reconnecting | Partial | `src/features/agents/AgentUI.test.ts`; `agents.getSession {afterSeq, beforeSeq}` | 1b | Persisted events replay from the last `seq`; text streaming during the gap is not replayed |
| Idempotent event processing and sequence numbers | Implemented | `src/features/agents/eventLog.test.ts` | 1b | Merge by `seq`; applying an entry twice is a no-op |

## §7 Intelligent agent handoff

One handoff package (version 2, `HandoffPackage` in `crates/vc-protocol/src/handoff.rs`) for
standalone handoffs and mission passports, built in `crates/vc-agents/src/handoff.rs` from stored
events and what the host observes in the source's working directory
(`Host::handoff_source`, `crates/vc-host/src/agents.rs`). Stored in `handoffs` (migration 0018).

| Requirement | Status | Evidence | Package | Notes |
| --- | --- | --- | --- | --- |
| Move work between agents without losing progress | Implemented | `crates/vc-host/src/handoff_tests.rs` `the_receiving_agent_continues_in_the_source_worktree_branch_and_arena` | 3a | The receiving session runs in the source's directory, worktree and branch; a stand-in writes a file there. It is not linked to the mission or arena (no driver adopts it until 3b): the link is read through the handoff record, and mission retry/discard and arena cleanup refuse while it works in their worktree (`mission_tests.rs` `missions_conflict_retry_cancel_and_restart`). A chained handoff keeps the first package's user fields. A review continues in a read-only mode (`a_review_is_handed_off_to_an_agent_that_cannot_write`). A directory that no longer exists is refused (`not_found`, `cwd_missing`) |
| Package: current objective | Implemented | `crates/vc-host/src/handoff_tests.rs` `the_package_holds_a_field_exactly_when_its_source_exists` | 3a | Latest prompt, or the mission goal; editable in the dialog |
| Package: original task requirements | Implemented | `handoff.rs` `fields_are_present_exactly_when_their_source_is` | 3a | First prompt when it differs from the latest; the mission task's title and description; editable |
| Package: acceptance criteria | Implemented | same; `routing.spec.ts` | 3a | Written by the user in the dialog; for a mission, its validation command |
| Package: relevant source files | Implemented | `crates/vc-host/src/handoff_tests.rs` | 3a | Files the session's tool calls touched plus the files of the Git diff |
| Package: Git diff | Implemented | `crates/vc-host/src/handoff_tests.rs` | 3a | Working tree against HEAD (untracked files listed as `?`), patch capped at 16 KiB with a note |
| Package: worktree and branch | Implemented | `crates/vc-host/src/handoff_tests.rs` | 3a | Directory, linked worktree, branch and HEAD |
| Package: completed steps | Implemented | `crates/vc-host/src/handoff_tests.rs` | 3a | Latest agent plan, completed entries; merged dependencies for a mission |
| Package: remaining work | Implemented | `crates/vc-host/src/handoff_tests.rs` | 3a | Latest agent plan, unfinished entries |
| Package: tests already executed | Implemented | `crates/vc-host/src/handoff_tests.rs` | 3a | Shell tool calls with status, exit code where the agent reports one (Codex), output tail; the mission's validation run. Claude Code and ACP agents report no exit code: shown as "exit code not reported" |
| Package: known failures | Implemented | `crates/vc-host/src/handoff_tests.rs` | 3a | Turn errors and failed commands; for a mission, the task error and review findings |
| Package: architecture decisions | Implemented | `handoff.rs` test | 3a | Written by the user in the dialog only; no source is invented, so missions leave it empty and unrendered |
| Package: explicit next actions | Implemented | `handoff.rs` test; `routing.spec.ts` | 3a | Written by the user; the mission's hard-coded next-action and constraint strings are gone (orchestrator instructions are sent outside the package). Never cut by the size budget, which shrinks only the patch and output tails (`the_limit_cuts_only_the_patch_and_output_tails`) |
| No hidden model reasoning; observable state only | Implemented | `handoff.rs` tests; `crates/vc-host/src/handoff_tests.rs` | — | Thinking events are never read |
| Handoff persisted and viewable from both sessions | Implemented | `0018_handoffs.sql`; `handoff_migration_keeps_v17_handoffs_and_lists_new_ones_from_both_sessions`; `agents.handoffs` | 3a | Source shows "Handed off to …" with the package; target shows the handoff card; both timelines list it |
| Manual handoffs | Implemented | command `agents.handoff.manual` (in the palette) | 3a | Any session that is not running a turn, errored ones included; same dialog with the package preview and editable fields |
| Automatic suggestions | Implemented | Playwright `routing.spec.ts` (both tests) | 3a | After `rate_limit`, `auth` or `unreachable`: installed agents that are not signed out and whose manifest supports what the session did, each excluded one with its reason; agents whose sign-in is unknown are listed after signed-in ones and never preselected; never switches by itself; not for mission tasks (3b) |
| Never auto-switch to a separately charged provider without authorization | Implemented | `sessions.rs` `check_metered`; `crates/vc-host/src/handoff_tests.rs` `a_metered_target_needs_consent_at_the_host_and_one_without_file_access_is_not_offered` | — | A metered account is never preselected (`handoffOffer.test.ts`) |

## §8 Multi-agent orchestration

| Requirement | Status | Evidence | Package | Notes |
| --- | --- | --- | --- | --- |
| Genuine scheduler distributing independent work across agents | Implemented | `crates/vc-orchestrator/src/actor.rs`; `mission_tests.rs:170` | — | |
| Each agent receives a distinct task | Implemented | `mission_tests.rs` `direct_assignment_runs_without_a_planner_in_priority_order` | 3b | From the planner or written by the user; a task may name its adapter, model and permission mode, otherwise the crew's implementers take turns |
| Each agent receives explicit scope | Implemented | `out_of_scope_changes_block_the_merge_until_accepted_and_the_queue_lists_them`, `renames_and_type_changes_outside_the_scope_block_the_merge` | 3b | Paths outside `spec.scope` (every side of a change, renames and type changes included) are found in the diff after each turn and block the merge until the user accepts them |
| Each agent receives required interfaces | Implemented | `direct_assignment_runs_without_a_planner_in_priority_order` | 3b | Stored per task, rendered in the package's requirements, shown on the board |
| Each agent receives acceptance criteria | Implemented | same | 3b | Per task plus the completion check, in the package's acceptance criteria |
| Each agent receives relevant documentation | Implemented | same | 3b | Repository-relative paths, in the package's requirements and relevant files |
| Each agent receives an isolated workspace | Implemented | `crates/vc-orchestrator/src/services.rs:97-171`; `mission_tests.rs` (main worktree untouched) | — | |
| Each agent receives allowed tool permissions | Implemented | `direct_assignment_runs_without_a_planner_in_priority_order` (a read-only implementer is refused) | 3b | Permission mode per crew role, or per task with its assignee |
| Each agent receives a clear completion definition | Implemented | `direct_assignment_runs_without_a_planner_in_priority_order` | 3b | The task's validation command or review approval (the reviewer's; without one, the user's merge approval); otherwise the mission's validation |
| Separate worktrees or containers; never a shared directory | Implemented | `crates/vc-git/src/tests.rs:327`; `arena_tests.rs:156` | — | |
| Dependency-aware scheduling | Implemented | `crates/vc-orchestrator/src/contracts.rs:168`; `mission_tests.rs:170` | — | |
| Task queues | Implemented | `actor.rs:371-421` | — | |
| Dependency graphs | Implemented | `contracts.rs` (acyclic, validated) | — | |
| Concurrency limits | Implemented | `mission_tests.rs` `missions_max_parallel_one_waits_for_the_first_implementer`, `the_host_wide_ceiling_holds_across_missions`, `a_freed_host_slot_goes_to_the_mission_that_waited_first`, `missions_and_arenas_share_the_host_wide_ceiling`; `slots.rs` unit tests | 3b | Per mission `maxParallel` and the host-wide `orchestrator.maxConcurrentProcesses` (default 4) across missions and arenas, served first come, first served |
| Agent priorities | Implemented | `direct_assignment_runs_without_a_planner_in_priority_order` | 3b | Per-task priority, then plan order |
| Retry policies | Implemented | `automatic_retries_are_bounded_and_never_follow_a_failed_validation`, `a_process_exit_is_retried_automatically_within_the_bound` | 3b | `maxAutoRetries` 0–3 per mission for process exit, timeout, unreachable; each logged; never for validation or review |
| Timeouts | Implemented | `a_timed_out_turn_fails_its_step_and_releases_its_slot` | 3b | Per-role turn limits with defaults; the turn is cancelled and the slot freed |
| Cancellation | Implemented | `a_cancelled_turn_is_not_committed_and_retry_continues_in_place`, `a_reviewer_turn_that_times_out_or_is_cancelled_stops_the_task`; `mission_tests.rs` mission cancel; `arena_tests.rs:252` | 3b | A user-cancelled turn (from its conversation or the board's Stop Turn) stops its task as cancelled, nothing committed or merged |
| Failure recovery | Implemented | `retry_in_place_keeps_the_worktree_and_its_commits`; `a_mission_interrupted_while_planning_plans_again` | 3b | Retry in place keeps worktree, commits and session; rebuild is a separate confirmed action; interrupted planning can plan again |
| Task reassignment | Implemented | `a_failed_task_is_reassigned_to_another_agent_in_the_same_worktree_and_merges`; Playwright `missions.spec.ts` | 3b | Failed, interrupted or cancelled tasks; same worktree and branch, handoff package v2, logged with its reason. Metered (`api:`) adapters cannot implement at all, so their consent path is not reached |
| User approvals | Implemented | mission log entries and `audit_log` rows `mission.plan`, `mission.merge`, `mission.scope` (`crates/vc-orchestrator/src/actor.rs`) | 4a | Verified by `missions_parallel_dependencies_passport_gates_and_finish` |
| Automatic test execution | Implemented | `worker.rs:177-232`; `mission_tests.rs:349` | — | |
| Review queues | Implemented | `missions.queue`; `out_of_scope_changes_block_the_merge_until_accepted_and_the_queue_lists_them`; Playwright `missions.spec.ts` | 3b | "Waiting on you" in the Missions view: plan and merge approvals, out-of-scope changes, mission permission requests, across workspaces (others listed, not openable). Standalone sessions' permission requests are not listed |
| No uncontrolled recursive spawning | Implemented | `contracts.rs:55` (1 to 12 tasks); crew limits | — | |
| Explicit concurrency and resource budgets | Implemented | `the_host_wide_ceiling_holds_across_missions` | 3b | Per mission, per arena, and the host-wide ceiling; no token budget |

## §9 Orchestration dashboard

| Requirement | Status | Evidence | Package | Notes |
| --- | --- | --- | --- | --- |
| Dedicated visual workspace of all active agents | Implemented | `agents.overview`; `src/features/dashboard/Dashboard.tsx`; `three_agents_in_three_worktrees_report_their_own_files_milestones_and_validation` (`vc-host/src/overview_tests.rs`); Playwright `e2e/dashboard.spec.ts` | 3c | Standalone sessions, mission planners/implementers/reviewers, arena contestants, shadow reviews and tracked Devin sessions, active or updated in the last 24 hours, every workspace of the host; paged, refreshed by `agents.overviewChanged` |
| Per agent: provider | Implemented | adapter name and integration kind on each row; `three_agents_in_three_worktrees_report_their_own_files_milestones_and_validation` (`vc-host/src/overview_tests.rs`); Playwright `e2e/dashboard.spec.ts` | 3c | |
| Per agent: model | Implemented | session model, else the vendor's `sessionStarted` model, else "Unavailable" | 3c | |
| Per agent: current task | Implemented | mission task title or the session's first prompt | 3c | |
| Per agent: execution environment | Implemented | host machine name (the server's when the dashboard runs on a remote workspace), "Devin cloud"; worktree and branch | 3c | |
| Per agent: session state | Implemented | session lifecycle; Devin's own status | 3c | |
| Per agent: recent actions | Implemented | last three tool calls, commands and file edits from the event log; `overview_migration_keeps_v19_sessions_and_pages_active_and_recent_agents` | 3c | Stand-ins that write files without tool events show "None recorded" |
| Per agent: files changed | Implemented | `vc_git::Git::diff_stat` (one `git diff --raw --numstat` and one `git ls-files --others` per directory on the page); `diff_stat_lists_commits_working_changes_and_untracked_files_against_a_base` | 3c | Sessions sharing the workspace checkout show the same directory's changes; a workspace below the repository top reads "Unavailable" |
| Per agent: progress based on actual milestones | Implemented | `milestoneText` (`src/features/dashboard/model.test.ts`); mission tasks (`a_task_completed_by_review_approval_has_no_validation_step`) and arena contestants including their merge (`arena_isolates_worktrees_and_records_outcomes_pick_merge_cleanup`) | 3c | "N of M steps: …"; agents without a pipeline show their state only |
| Per agent: elapsed time | Implemented | time since the newest turn's prompt; finished turns show its duration | 3c | |
| Per agent: errors | Implemented | the newest turn's error, else the task's or contestant's error | 3c | |
| Per agent: available usage | Implemented | reported tokens and cost summed per session (migration 0020 index), Devin ACUs; otherwise "Unavailable" | 3c | Remaining allowance stays in Subscription Stack |
| Select an agent for its detailed session | Implemented | `dashboard.openAgent` (conversation, mission task detail, Devin view) | 3c | Agents of another workspace are shown but open in their workspace |
| Task-dependency visualization | Implemented | `MissionGraph.tsx`; `e2e/missions.spec.ts` | — | |
| One-click navigation to changed files and diffs | Implemented | `MissionTaskDetail.tsx:85-98` | — | |
| Unified activity timeline | Implemented | `crates/vc-store/src/timeline.rs` (test); `Timeline.tsx`; dashboard Activity panel | 3c | `timeline.query` without `workspaceId` reads every workspace |
| Intervene, approve, pause, cancel | Implemented | dashboard commands `dashboard.allow`/`deny`/`pauseMission`/`resumeMission`/`cancelMission`/`cancelTurn`/`handOff`/`openTerminal`; Playwright `e2e/dashboard.spec.ts` (each one, against an ACP stand-in and mission stand-ins) | 3c | |
| No arbitrary progress percentages | Implemented | `MissionBoard.tsx` | — | Audit search for percentages in missions, arena, workflows found none |

## §10 Usage and subscription manager

| Requirement | Status | Evidence | Package | Notes |
| --- | --- | --- | --- | --- |
| Unified dashboard: Claude | Implemented | `src/features/stack/UsagePanel.tsx`; `e2e/routing.spec.ts` | — | |
| Unified dashboard: Codex | Implemented | `codex_cached_input_is_counted_once_in_the_stored_total` (`vc-agents/src/tests.rs`); `usage_tests.rs` | 2c | Reported tokens per turn; plan and limit windows through `codex app-server` (scripted stand-in only) |
| Unified dashboard: OpenCode | Partial | `scripted_opencode_and_grok_follow_the_researched_wire` (`viscosityd/tests/agents.rs`) | 2a | Reported tokens per turn; no cost, plan or allowance over ACP. Scripted stand-in only (no vendor binary here) |
| Unified dashboard: Grok Build | Partial | `scripted_opencode_and_grok_follow_the_researched_wire` (`viscosityd/tests/agents.rs`) | 2a | Reported tokens and cost per turn; no plan or allowance. Scripted stand-in only (no vendor binary here) |
| Unified dashboard: Devin | Implemented | `UsageSummary.cloud`; `usage_provenance_migration_keeps_v16_snapshots_and_expires_limits_after_reset` (`vc-store`); `usage.test.tsx` | 2b, 2c | One row per Devin account with reported ACUs of followed sessions; remaining quota Unavailable |
| Unified dashboard: future providers | Implemented | `providerUsage` (`src/features/stack/usageModel.ts`); `usage.test.tsx` | 2c | Any agent with recorded turns gets a row; the quota card reads stored reports for any adapter |
| Authenticated account | Partial | `sign_in_status_parsers_report_state_method_and_plan`; Tools card "Sign-in · Method · Plan" | 2c | Sign-in state and method from each documented status command, shown for the ACP variant too; account identity (e-mail) is deliberately not read. OpenCode reads Unavailable: `opencode auth list --format json` is documented but its output schema is not, and no binary was available to capture it |
| Plan or entitlement | Partial | `claude auth status`; Codex `account/read` | 2c | Claude and Codex (ChatGPT sign-in); others Unavailable |
| Model availability | Partial | ACP model selector; API model discovery | 2c | Native CLI lists are hard-coded |
| Remaining usage | Partial | Claude `rate_limit_event`; Codex `account/rateLimits/read` | 2c | Claude and Codex only; Codex against a stand-in |
| Reset information | Implemented | `UsageLimit.current`; `usage.test.tsx` | 2c | A report past its reset reads Unavailable with the time it was last reported |
| Rate-limit status | Implemented | `usage.availability`; `an_exhausted_codex_report_is_stored_shown_and_keeps_codex_out_of_routing` | 2c | CLI and ACP limit errors are still not classified as rate limits (3a) |
| API costs | Partial | `crates/vc-providers/src/tests.rs`; `claude_rate_limit_snapshot_window_reset_and_utilisation` | 2c | Estimated only where the provider lists prices; Claude Code's `total_cost_usd` is an estimate column, never reported |
| Session usage | Partial | per-turn usage in the conversation | 2c | No per-session summary |
| Provider availability | Implemented | `usage.availability` (`crates/vc-host/src/usage.rs`) | 2c | Installed, signed in, rate limited until the reported reset, last rate-limit refusal, last successful turn |
| Distinguish reported / measured / estimated / unsupported | Implemented | `docs/INTEGRATIONS.md` ("Quota and usage data"); `usage_provenance_migration_keeps_v16_snapshots_and_expires_limits_after_reset`; `usage.test.tsx` | 2c | Turns without a report are `observed`; "Unsupported" from the manifest |
| Never fabricate remaining percentages or reset times | Implemented | `claude_rate_limit_snapshot_window_reset_and_utilisation`; `windows_resets_and_utilisation_are_read_as_reported`; `usage.test.tsx` | 2c | |
| Multiple account profiles only where permitted | Implemented | `crates/vc-providers/src/accounts.rs` | — | API-key profiles only; subscription profiles are not implemented |
| No pooling or bypassing limits | Implemented | `crates/vc-store/src/accounts.rs:52` | — | Priority only orders the list |
| Automatic failover to another authorized provider | Partial | `e2e/routing.spec.ts` | 3a | An explicit offer after a classified limit, auth or unreachable error, by design; no automatic switch |
| Paid API fallback opt-in | Implemented | `sessions.rs:302-329`; `e2e/routing.spec.ts` | — | |
| Configurable spending limits | Partial | `a_metered_send_over_its_limit_is_refused_unless_overridden_and_the_override_is_kept` | 2c | Enforced by the host; overrides recorded (`spending_overrides`). A limit never triggers for models without a provider price |

## §11 UI and design system

The audit read structure and behaviour and made no aesthetic judgement. Rows that are a matter of
taste are Unverified until the owner reviews the application.

| Requirement | Status | Evidence | Package | Notes |
| --- | --- | --- | --- | --- |
| Serious professional developer tool | Unverified | — | — | Owner review |
| Black and white | Implemented | `src/design/themes/mono-dark.json`; `docs/ROADMAP.md` (monochrome redesign) | — | |
| Dark default | Implemented | `src/features/settings/registry.ts` (`appearance.theme` default `mono-dark`); migration 0022; `crates/vc-store/src/tests.rs` (`dark_default_migration_keeps_the_appearance_of_profiles_in_use`); `automaticTheme.test.ts` | 4c | New profiles start on Mono Dark; a profile in use without a stored theme gets `auto` written (it followed the OS before); stored choices, `auto` included, are kept. No token or theme value changed |
| Minimal | Unverified | — | — | Owner review |
| Subtle gray gradients | Unverified | — | — | Owner review |
| Careful typography | Unverified | — | — | Owner review |
| Smooth transitions | Unverified | — | — | Owner review; a motion-off switch exists |
| Precise spacing | Unverified | `src/design/tokens.css` | — | Token-only styling; owner review |
| Clean icons | Unverified | — | — | Owner review |
| Custom components | Implemented | `src/design/primitives/*` (with tests) | — | No third-party UI kit |
| Avoid: generic AI dashboard look | Unverified | — | — | Owner review |
| Avoid: excessive gradients | Unverified | — | — | Owner review |
| Avoid: glowing borders | Unverified | — | — | Owner review |
| Avoid: oversized rounded cards | Unverified | — | — | Owner review |
| Avoid: unnecessary animation | Unverified | — | — | Owner review |
| Avoid: clutter | Unverified | — | — | Owner review |
| Avoid: fake statistics | Implemented | Audit search for simulated or placeholder data found none outside tests | — | Unknown values render "Unavailable" |
| Avoid: unnecessary scrollbars | Unverified | — | — | Owner review |
| Avoid: repetitive layouts | Unverified | — | — | Owner review |
| Sidebar: Projects | Implemented | IDE rail button Projects (`workspace.switch`); chat footer | 4c | Routes to the existing workspace switcher; `e2e/layout-history.spec.ts` |
| Sidebar: Sessions | Implemented | rail button Agents opens the session list (`AgentSidebar`, virtualised in the IDE layout) | 4c | Already reachable; no separate destination was added |
| Sidebar: Agents | Implemented | `src/shell/AppShell.tsx:1133-1271` | — | |
| Sidebar: Workflows | Implemented | rail button and chat nav entry Workflows (`workflows.open`) | 4c | Routes to the existing Workflows view; `e2e/layout-history.spec.ts` |
| Sidebar: Remote servers | Implemented | `AppShell.tsx:1133-1271` | — | Hidden while attached to a remote |
| Sidebar: Git | Implemented | same (Source Control) | — | |
| Sidebar: Usage | Implemented | same (Subscription Stack) | — | A section inside Subscription Stack |
| Sidebar: Settings | Implemented | IDE rail button Settings (`settings.open`); chat footer | 4c | `e2e/layout-history.spec.ts` |
| Main: code editor | Implemented | `e2e/editor.spec.ts` | — | |
| Main: AI conversation | Implemented | `e2e/agents.spec.ts` | — | |
| Main: agent activity | Implemented | `e2e/timeline.spec.ts` | — | |
| Main: terminal | Implemented | `e2e/terminal.spec.ts` | — | |
| Main: Git changes | Implemented | `e2e/git.spec.ts` | — | |
| Main: task board | Implemented | `e2e/missions.spec.ts` | — | Per mission |
| Right panel: file context | Partial | composer chips | None | The right panel shows the agent conversation only |
| Right panel: agent details | Planned | — | None | |
| Right panel: current tasks | Partial | plan entries inline | None | |
| Right panel: diagnostics | Partial | bottom Problems panel | None | Not in the right panel |
| Right panel: diffs | Partial | editor tabs | None | Not in the right panel |
| Bottom panel: terminal | Implemented | `src/features/terminal/TerminalPanel.tsx` | — | |
| Bottom panel: output | Partial | `src/features/lsp/components.tsx` | None | Shown only when the host reports the LSP capability |
| Bottom panel: problems | Partial | same | None | Same condition |
| Bottom panel: logs | Planned | — | None | Not done in 4c: the local host has no log-tail method (`servers.daemonLog` reads a remote daemon's log and is shown in the server view); no empty tab was added |
| Bottom panel: test results | Implemented | `src/features/dashboard/PanelTestResults.tsx` (+ `PanelTestResults.test.tsx`); `e2e/layout-history.spec.ts` | 4c | Test results tab of the bottom panel: recorded validation runs of this workspace's active and recent agents (`agents.overview` with `workspaceId`, first 200 rows); a failed read is reported once and the next change reads again; shown with the other tabs when the host reports the LSP capability |
| Reuse existing editor and terminal | Implemented | `docs/ARCHITECTURE.md` §12.1 | — | |
| Resizable panes | Partial | settings `layout.*` | None | The agent-panel splitter is pointer-only |
| Keyboard shortcuts | Implemented | `src/shell/keybindings.ts` (tests) | — | |
| Saved layouts | Implemented | `src/features/workspace/layouts.ts` (+ test); commands `layout.save`, `layout.apply`, `layout.delete`; `e2e/layout-history.spec.ts` | 4c | Named per workspace in workspace state `layouts`: sidebar width and collapse, agent panel width and visibility, sidebar view, terminal and bottom panel |
| Persistent workspace state | Partial | `src/features/workspace/workspaceState.ts`; `groups.test.ts` | None | The active sidebar view and the bottom-panel choice are not persisted |
| Virtualized lists for large histories | Partial | `VirtualList` in `Timeline.tsx`, `AuditLog.tsx`, `TestResults.tsx`, and now the IDE session list (`AgentSidebar.tsx`; tracked Devin rows below it, `e2e/devin.spec.ts`) | 4c | The conversation is not virtualised (variable-height items; `VirtualList` has fixed rows): it renders a 300-item window of a store bounded at 5,000 events (10,000 while reading back) and pages back on scroll. The chat-layout session list is not virtualised. The mission log is not virtualised; the host returns at most its newest 200 entries (`vc-store` `missions.rs`) |
| Never block the UI on backend work | Unverified | `crates/vc-host/src/lib.rs` (`spawn_blocking`) | 4c | No measurement of rendering under a long event stream |

## §12 Remote terminal and filesystem

| Requirement | Status | Evidence | Package | Notes |
| --- | --- | --- | --- | --- |
| PTY: interactive shell | Implemented | `crates/vc-pty/src/tests.rs`; `e2e/terminal.spec.ts` | — | Windows ConPTY verified on CI only |
| PTY: resize | Implemented | same | — | |
| PTY: Unicode | Implemented | `crates/vc-pty/src/tests.rs` (`unicode_round_trips_byte_for_byte_when_split_across_writes_and_reads`) | 4c | Multi-byte, wide and combining characters, split across writes and across reads |
| PTY: signals | Implemented | `pty.signal`; `crates/vc-pty/src/tests.rs` (interrupt to the foreground job, terminate, hangup, kill); terminal commands `terminal.signal.*` | 4c | Unix. Windows: interrupt types Ctrl+C, the others end the process tree; written, not run |
| PTY: exit codes | Implemented | `crates/vc-pty/src/tests.rs` (exit code 7) | — | |
| PTY: reconnection | Partial | `e2e/terminal.spec.ts` (reattach after reload) | 1a, 1c | Local: tested. Remote PTYs live in the persistent daemon, but no test reattaches one after a drop. Direct SSH terminals are listed again after a reload (`servers.terminal.list`, 1c) |
| PTY: output buffering | Implemented | `crates/vc-pty/src/stream.rs`; scrollback cap test | — | |
| PTY: bounded memory | Implemented | 2 MiB per terminal; at most 32 terminals per host (`vc_pty::MAX_TERMINALS`), local PTYs and direct SSH terminals (`servers.terminal.*`) together, error kind `terminal_limit`; `refuses_terminals_beyond_the_host_limit_until_one_is_closed`, `crates/viscosityd/tests/remote.rs` (`host_writes_the_daemons_roots_from_the_profiles_projects`) | 4c | The shared count is checked before each spawn; concurrent spawns can pass it together |
| PTY: secure execution | Partial | `vc-host/src/tests.rs:155` (cwd outside workspace refused) | 4a | User terminals keep the user's environment by design (4a); no PTY is started for agents |
| PTY: local and remote | Implemented | `vc-ssh/tests/openssh.rs:243`; `e2e/remote.spec.ts` | — | |
| Remote filesystem: browse | Implemented | `e2e/remote.spec.ts` | — | Same `fs.*` surface on the remote host |
| Remote filesystem: open | Implemented | `e2e/remote.spec.ts` | — | |
| Remote filesystem: edit | Implemented | `e2e/remote.spec.ts` | — | |
| Remote filesystem: save | Implemented | `viscosityd/tests/remote.rs` (`fs.writeFile` through the tunnel) | — | |
| Remote filesystem: diffs | Unverified | `crates/vc-git` on the remote host | None | By construction; no remote test |
| Remote filesystem: search | Unverified | `crates/vc-search` on the remote host | None | By construction; no remote test |
| Remote filesystem: detect changes | Unverified | `fs.watch` on the remote host | None | By construction; no remote test |
| Remote filesystem: conflicting edits | Unverified | `crates/vc-fs` (`atomic_write_conflict_and_force`) | None | Tested locally; no remote test |
| Remote filesystem: prevent path traversal | Implemented | `crates/vc-fs/src/tests.rs` (`path_scope_and_traversal`) | — | The same code runs on the server |
| Remote filesystem: enforce access restrictions | Implemented | `<data_dir>/daemon.roots` written on attach, project add and project remove; `crates/viscosityd/tests/remote.rs` (`remote_daemon_opens_only_the_profiles_project_directories`, `host_writes_the_daemons_roots_from_the_profiles_projects`, `roots_set_while_reconnecting_are_written_on_reattach`) | 4c | `workspace.open` outside the profile's project directories is `path_outside_workspace`. Removing a project does not close a workspace the daemon already has open: that root stays in its path policy until the workspace is closed or the daemon restarts. Profiles that reach the same remote account overwrite each other's list (the other profile's projects are refused until it attaches again) |
| No silent copying of whole repositories | Implemented | `src/main.tsx` (second `HostConnection`) | — | Nothing is copied |

## §13 Git and GitHub

| Requirement | Status | Evidence | Package | Notes |
| --- | --- | --- | --- | --- |
| Repository discovery | Partial | `crates/vc-git/src/lib.rs:31-49` | None | Single root only; no nested repositories |
| Branches | Implemented | `branches_checkout_log_and_ref_diff` | — | |
| Status | Implemented | `crates/vc-git/src/tests.rs`; `e2e/git.spec.ts` | — | |
| History | Implemented | `crates/vc-git/src/history.rs:60` (tested); `src/features/git/GitHistory.tsx`; `e2e/git-history.spec.ts` | 4b | Git History tab (`git.history`, `git.fileHistory`, Source Control header button): virtualised commit list in pages of 100, commit detail with changed files against the first parent opening the ref diff tab, per-file history. A root commit's files are shown as Unavailable |
| Working-tree diffs | Implemented | `crates/vc-git/src/diff.rs`; `e2e/git.spec.ts` | — | |
| Worktrees | Implemented | `independent_worktree_merge_check_merge_and_abort`; `src/features/git/GitHistory.tsx` | 4b | Managed worktrees for missions and arena; the Git History tab lists every worktree with its branch and removes app-managed ones after confirmation. Not shown: the agent using a worktree; no "open as workspace" |
| Agent-specific branches | Implemented | `crates/vc-host/src/git.rs` (`viscosity/<name>`); `vc-host/src/tests.rs:468` | — | |
| Conflict detection | Implemented | `crates/vc-git/src/worktrees.rs` (`merge-tree`) | — | |
| Merge previews | Implemented | `git.mergeCheck`; `src/features/git/GitHistory.tsx`; `e2e/git-history.spec.ts` | 4b | Any two refs in the Git History tab; conflicting files are listed before anything is touched |
| Review workflows | Implemented | `review_tests.rs:14`; `mission_tests.rs:349` | — | Stand-in agents |
| Pull request creation where authenticated | Implemented | `crates/vc-host/src/github.rs`; `github_tests.rs` `github_cli_absent_signed_out_and_signed_in`; `e2e/github.spec.ts` | 4b | Through the user's installed and signed-in `gh` (`github.status` from `gh auth status --json hosts`, never the token); `github.prCreate` needs `confirm` and is audited; list, view and checks of the current branch's pull requests in Source Control; a mission offers Push Branch and Open Pull Request with a prefilled, editable description. Stand-in `gh` only |
| Automated test status | Partial | `MissionTaskDetail.tsx:206-224`; `health_runs` | None | Per task and per workspace; not per branch or commit |
| Rollback | Partial | `crates/vc-checkpoints` | None | Working files through checkpoints; no Git revert |
| Never auto-merge destructive or unreviewed changes into main | Implemented | `crates/vc-orchestrator/src/actor.rs` (`finish`) | 4a | Automatic merges reach only the integration branch; the merge into base needs `confirm` after a dialog and is audited. The dialog does not count unreviewed tasks |
| A completed agent task produces an inspectable result | Implemented | `MissionTaskDetail.tsx`; `e2e/missions.spec.ts` | — | |
| Approval for destructive Git operations | Implemented | `crates/vc-host/src/git.rs` (`confirmed`); `audit_tests.rs` `destructive_git_needs_confirm_and_is_recorded`; `github_tests.rs` `push_needs_confirm_names_the_default_branch_never_forces_and_is_audited`; `tests.rs` worktree removal | 4a, 4b | `git.discard`, amend, `git.worktreeRemove`, `git.merge` and `git.push` need `confirm` and are audited; a push to the remote's default branch (or to a remote without one) also needs `confirmDefaultBranch` naming it; pushes are never forced (a rejected push is `conflict`, kind `rejected`); there is no branch-delete method |

## §14 Security

| Requirement | Status | Evidence | Package | Notes |
| --- | --- | --- | --- | --- |
| OS keychain | Unverified | `crates/vc-secrets/src/lib.rs` (`KeyringStore`) | — | The keyring test skips without a Secret Service session; never exercised on any OS |
| Secure credential storage | Implemented | `crates/vc-protocol/src/secret.rs`; `e2e/stack.spec.ts` | — | No plaintext fallback |
| SSH host-key verification | Implemented | `crates/vc-ssh/src/host_keys.rs`; `openssh.rs:44` | — | |
| Restricted remote permissions | Partial | `crates/vc-ssh/src/helper.rs` (0700 directories, 0600 token); `packaging/server/viscosityd.service` (`NoNewPrivileges`, `MemoryMax`, `TasksMax`); `docs/REMOTE_SETUP.md` | 1d | Loopback-only daemon; service-account procedure documented; `setup.sh` warns when run as root but does not refuse; the unit's limits apply only under systemd and were not run there |
| Encrypted transport | Implemented | `crates/vc-ssh` (SSH tunnel) | — | |
| Explicit tool approval boundaries | Partial | `agents.rs:166`, `:519-614` | 4a | Claude Code and ACP agents; native Codex never asks |
| Secret redaction in logs | Partial | `crates/vc-secrets/src/redaction.rs`; `viscosityd/src/log.rs` `tracing_output_is_redacted` | 4a | Agent output, validation output, audit details and daemon and desktop tracing output are redacted (known values and patterns); task and health output and the connection log are not |
| Safe path handling | Implemented | `crates/vc-fs/src/tests.rs` | — | |
| Protected environment variables | Implemented | `crates/vc-secrets/src/environment.rs`; `scripted_agent_persists_sessions_but_not_deltas` (stand-in prints its environment) | 4a | Agents and validation commands are filtered, the active environment profile is applied on top; each agent gets only its own vendor CLI's documented variables, validation commands none (`allowlist_vendor_names_and_known_values`); user terminals, user tasks and language servers keep the user's environment |
| Process ownership tracking | Implemented | `crates/vc-platform/src/process.rs` (process groups registered until they end); `windows_process.rs:174` | 1c, 4a | Unix process groups are killed on exit, cancel, drop and host shutdown (`terminate_owned_ends_trees_whose_handles_never_drop` covers an exit that runs no destructors); a descendant that starts its own session escapes |
| Command cancellation | Implemented | `agents.rs:454-479`; `vc-search/src/tests.rs:153` | — | |
| Resource limits | Partial | `orchestrator.maxConcurrentProcesses` host-wide (4a); `agents.memoryLimitMiB` (`crates/vc-platform/src/limits.rs`) | 3b, 4a | Concurrent agent processes host-wide, a restart keeps its turn's slot (`a_restarted_turn_keeps_its_slot_while_a_mission_waits_for_one`); Linux-only address-space ceiling per agent process (`the_memory_ceiling_is_set_before_exec`, and the stand-in agent reads it in `scripted_agent_persists_sessions_but_not_deltas`); no CPU limit |
| Audit logs | Implemented | `audit_log` (migration 0021), `audit.query`/`audit.export`/`audit.retention`, Audit view | 4a | `audit_migration_keeps_v20_sessions_and_records_permission_answers_past_deletion`; `e2e/audit.spec.ts` (including the export download); exports carry at most 50,000 rows and are downloaded, never written into a workspace |
| Dependency vulnerability checks | Implemented | `scripts/audit-deps.mjs` in `npm run check` and CI | 4a | cargo-audit is not installed here and cannot be fetched (github.com, which also serves its advisory database, is blocked from this machine), so only `npm audit` ran (it found and the lockfile now fixes cross-spawn 7.0.6). npm runs through Node and `npm-cli.js`, so the step also starts on Windows |
| Safe defaults for autonomous tasks | Partial | `crates/vc-protocol/src/missions.rs:81` (`approve_merges` default true) | None | Not otherwise assessed by the audit |
| Containers or equivalent isolation where feasible | Not provided | — | 4a | Documented as not provided, with what the user can do (`docs/SECURITY.md`) |
| No credentials in the renderer | Implemented | `e2e/stack.spec.ts` (key absent from page and RPC frames) | — | |
| No silent privilege escalation | Partial | `crates/vc-secrets/src/environment.rs`; guest policy `git.commit` `amend: absent_or_false` | 4a | Agents no longer inherit the daemon's full-access `VISCOSITYD_TOKEN` or other secret variables, and guests cannot amend; not otherwise assessed |
| Authorization for external-service, credential, production and destructive commands | Partial | host `confirm` on destructive Git methods and the merge into base (4a) and the earlier ones | 4a | Still absent on `fs.delete {permanent}`, `accounts.delete`, `servers.delete`, `memory.clear`, `checkpoints.delete`, `agents.deleteSession` |

## §15 Persistence

| Requirement | Status | Evidence | Package | Notes |
| --- | --- | --- | --- | --- |
| Persist projects | Implemented | table `workspaces` | — | |
| Persist servers | Implemented | table `servers`; `checkpoint_migration_preserves_v7_server_profiles` | — | |
| Persist provider configurations | Implemented | `provider_accounts`; `usage_migration_preserves_v5_accounts` | — | |
| Persist sessions | Implemented | `agent_sessions` | — | |
| Persist session events | Implemented | `agent_events`, primary key `(session_id, seq)` | — | |
| Persist tasks | Implemented | `mission_tasks`; `mission_tests.rs:454` | — | |
| Persist dependencies | Implemented | `mission_tasks.depends_on_json` | — | |
| Persist execution environments | Unverified | settings key `environments.profiles` | None | Stored; the audit did not find a recovery test |
| Persist Git worktrees | Unverified | path columns; re-registered on `workspace.open` | None | Same |
| Persist agent handoffs | Implemented | `0006_usage.sql:13-14`; `e2e/routing.spec.ts` | 3a | |
| Persist approvals | Implemented | `audit_log` | 4a | Permission answers, plan, merge and scope decisions, metered consent |
| Persist settings | Implemented | table `settings` | — | |
| Persist audit records | Implemented | `crates/vc-store/src/audit.rs` | 4a | |
| Schema migrations, safe upgrades | Partial | `crates/vc-store/src/tests.rs` | 4c | No backup before migrating; no rollback test; no upgrade tests from v8 to v11 |
| No high-frequency streams in inefficient frontend state | Implemented | `EVENT_WINDOW` in `src/features/agents/AgentUI.ts`, applied to every load (stream, select, catch-up, earlier pages); `AgentUI.test.ts` (50,000 streamed events, catch-up after a 50,000-event gap, a 30,000-event selection, reading back and returning) | 4c | Deltas are still not persisted |
| Event pagination | Implemented | `vc-store` test (`beforeSeq` paging); `AgentUI.test.ts` | 1b | |
| Bounded retention | Implemented | `crates/vc-host/src/retention.rs`; `retention_tests.rs` (incl. a handoff package built after retention); `crates/vc-store/src/retention.rs` (+ tests) | 4c | Settings `agents.eventRetentionDays`, `agents.eventsPerSession` (both off by default). Tool calls and the newest plan, options and session start are kept |
| Archival | Implemented | per-session compressed archive under the data directory, `agents.archive` (at most 50,000 events and 32 MiB per reply), Open Archive in the conversation | 4c | Archive written and synced before the delete transaction; each pass streams the existing archive into the new file (one read of it per pass). No e2e test drives the download |
| Recovery for partially completed operations | Partial | `vc-host/src/tests.rs:427`; `mission_tests.rs:454` | 3b | Interrupted work is marked; Retry discards the worktree |

## §16 Performance

| Requirement | Status | Evidence | Package | Notes |
| --- | --- | --- | --- | --- |
| Nonblocking UI | Unverified | — | tests-docs | Not measured: no UI frame-time figure under load |
| Bounded event buffers | Implemented | backend as before; UI event store bounded (`EVENT_WINDOW`) on every load path | 4c | A WebSocket client that reads nothing for over 2 s is disconnected rather than sent `host.eventsLost`; one stalling 1.5 s at a time was disconnected in one of two measured runs (`docs/PERFORMANCE.md`) |
| Incremental rendering | Partial | `src/features/agents/AgentConversation.tsx` | None | The conversation refolds the whole array on each event |
| Streaming transport | Implemented | `terminal_data_round_trip_over_websocket` | — | |
| Efficient session indexing | Partial | `docs/PERFORMANCE.md` "Session store at scale" (`scripts/measure-performance.mjs`) | tests-docs | Paging a session of 100,000 events: newest 1,000 in 4.3 ms, 5,000 in 24.2 ms; but `agents.listSessions` is unpaged: 373 ms and 4.5 MB for 10,000 sessions |
| Controlled concurrency | Partial | `MAX_IN_FLIGHT = 64` (`crates/vc-host/src/ordering.rs`); `max_parallel` | None | No host-wide agent limit |
| Resource monitoring | Implemented | `host.processes` (memory and CPU time per owned process, Linux); `ServerFacts`; `owned_processes_are_listed_and_only_they_can_be_stopped` | 1c | Linux only |
| Process cleanup | Implemented | `no_child_of_the_agent_tree_survives_cancel_or_crash`; `daemon_shutdown_ends_agent_trees` | 4a | |
| Proper cancellation | Implemented | `agents.rs:454-479` | — | |
| Reconnection backoff | Implemented | `src/host/reconnect.test.ts`; `crates/vc-ssh/src/manager.rs` `reconnect_backoff_doubles_from_one_second_and_caps_at_thirty` | 1b, tests-docs | |
| No leaks | Unverified | Daemon RSS 23,120 / 26,944 / 28,256 KiB at 0 / 10 / 50 active stand-in turns (`docs/PERFORMANCE.md`) | tests-docs | No long-run measurement; memory taken during a 200,000-event burst was not returned to the OS (77 MB RSS afterwards) |
| No subprocess accumulation | Partial | e2e teardown fails on unkillable processes; process groups end with their owner (4a); 0 of 50 cancelled stand-in process groups (shell and its `sleep`) have a process 2 s later, 50 of 50 before cancel (`scripts/measure-performance.mjs`) | 4a, tests-docs | A daemon that is SIGKILLed still leaves its agent processes running |
| Measure; no unmeasured performance claims | Implemented | `docs/PERFORMANCE.md`; `scripts/measure-performance.mjs` | tests-docs | Event throughput (about 16,000 events/s to one reader), `host.eventsLost` under a slow client in its own process, session store at scale, overview with 50 agents, RSS; one machine (Linux container), release build |

## §18 Tests

| Category | Status | Evidence | Package | Notes |
| --- | --- | --- | --- | --- |
| Adapter contracts | Implemented | `vc-host/src/adapter_contract_tests.rs` | 2a | Every registered adapter against a stand-in; `remoteExecution`, `subagents`, `mcpSupport`, `terminalCommands` by value only |
| Local and remote session creation | Implemented | `agents.rs` `scripted_agent_persists_sessions_but_not_deltas`; `crates/viscosityd/tests/remote.rs`; `e2e/remote.spec.ts` | 1b | Remote: a stand-in turn on the remote daemon, loopback only |
| SSH connection failures | Implemented | `openssh.rs:200`, `:44`; `e2e/remote.spec.ts:196` | — | |
| Connection recovery | Implemented | `viscosityd/tests/remote.rs`; `reconnect.test.ts`; `e2e/remote.spec.ts`; `manager.rs` backoff unit test | 1a, 1b, tests-docs | |
| Process lifecycle | Implemented | `crates/vc-agents/src/tests.rs:158`; `agents.rs:338` | — | Scripted agent tests are Unix-only |
| Cancellation | Implemented | `agents.rs` (Claude and ACP cancel); `arena_tests.rs`; `mission_tests.rs` `a_cancelled_turn_is_not_committed_and_retry_continues_in_place` | 3b | |
| Event ordering | Implemented | `crates/vc-host/src/ordering.rs:211`; `eventLog.test.ts` | — | |
| Session persistence | Implemented | `agents.rs:388-400`; `vc-host/src/tests.rs:427` | — | |
| Database migrations | Implemented | `crates/vc-store/src/tests.rs`: an upgrade test per step; 0009 to 0012 in `migrations_nine_to_twelve_keep_rows_written_at_each_earlier_version` | tests-docs | |
| Worktree isolation | Implemented | `crates/vc-git/src/tests.rs:327`; `mission_tests.rs:170` | — | |
| Handoff generation | Implemented | `crates/vc-host/src/handoff_tests.rs` (host-level, git worktree); `mission_tests.rs` `a_handed_off_planner_stays_read_only_and_keeps_the_integration_worktree`; `e2e/routing.spec.ts` | 3a | Stand-in agents |
| Task scheduling | Implemented | `mission_tests.rs`: priority order, timeouts, bounded automatic retries, reassignment, host-wide ceiling, first-waiting mission gets the freed slot | 3b | Stand-in agents |
| Authentication failures | Implemented | `server_tests.rs`; `openssh.rs`; `vc-providers/src/tests.rs`; `crates/vc-agents/src/tests.rs` `cli_sign_in_failures_are_auth_errors` | tests-docs | The Claude and Codex sign-in failure lines are scripted from the fixtures, not vendor captures |
| Permission handling | Implemented | `agents.rs:166`, `:519-556`; `e2e/agents.spec.ts:206`; `e2e/audit.spec.ts` | 4a | The stored decision and its actor are asserted |
| Terminal streaming | Implemented | `crates/vc-pty/src/tests.rs`; `server_tests.rs:234` | — | |
| Provider rate limits | Implemented | `vc-providers/src/tests.rs`; `crates/vc-agents/src/tests.rs` `limit_failures_are_rate_limit_errors_and_others_stay_vendor_errors`; `handoff_tests.rs` `failed_turns_are_rate_limits_while_the_agent_reports_its_limit_used_up`; `e2e/routing.spec.ts` | 3a | Vendor limit messages from scripted fixtures; ACP agents other than Claude and Codex ACP report no limit |
| Resource cleanup | Implemented | `audit_tests.rs` `no_child_of_the_agent_tree_survives_cancel_or_crash`; `agents.rs` `daemon_shutdown_ends_agent_trees`; `vc-pty/src/tests.rs`; `windows_process.rs` | 4a | A SIGKILLed daemon leaves its agents running |
| Mocks never presented as real integrations | Implemented | real-agent, real-LSP and credential-store tests are `#[ignore]` with their opt-in command and fail when opted in without the precondition; `e2e/agents-real.spec.ts` (`test.skip`); `docs/TESTING.md` | tests-docs | Seven run-time checks (five whole tests: two password SSH, two in setup.rs, the vc-host task test; two parts of tests: the vc-host language-server part, the unwritable-directory check) still pass when the machine lacks root, `unshare`, `openssl`, `python3`, `node` or `systemd-analyze`; they print `SKIPPED`, visible only with `-- --nocapture` (listed in `docs/TESTING.md`) |

## Defects found by the audit

State is "Fixed in" a package, or "Open" with the package that will address it.

| Defect | Location | State |
| --- | --- | --- |
| Remote daemon lifetime tied to the SSH channel: a drop killed every remote turn and terminal | `crates/viscosityd/src/main.rs`, `crates/vc-ssh/src/helper.rs` | Fixed in 1a (persistent mode; session mode keeps the old lifetime by choice) |
| Interrupted remote turns said "The app closed while this turn was running." | `crates/vc-agents/src/sessions.rs:173` | Fixed in 1a |
| Desktop forwarder dropped lagged events with only a log line | `src-tauri/src/main.rs:206-208` | Fixed in 1b (`host.eventsLost`; unit-tested, webview not driven) |
| Local WebSocket host close left a dead UI | `src/main.tsx:367-370` | Fixed in 1b (`e2e/reconnect.spec.ts`) |
| UI did not follow the host's SSH reconnect; manual click required | `src/main.tsx:269-274` | Fixed in 1b |
| Re-selecting the displayed session duplicated streamed text | `src/features/agents/AgentUI.ts:205-210` | Fixed in 1b (`AgentUI.test.ts`) |
| "Show earlier" unreachable past 20,000 stored events | `src/features/agents/AgentConversation.tsx:306-311` | Fixed in 1b (`beforeSeq`) |
| Remote terminals killed on any connection drop | `crates/vc-pty/src/lib.rs:277-289` | Fixed in 1a for persistent mode; no test reattaches a remote terminal after a drop |
| `docs/ROADMAP.md` claimed agents run on the server; no test ran one | `crates/viscosityd/tests/remote.rs` | Fixed in 1b for a stand-in turn (`e2e/remote.spec.ts`); a real agent on a server is unverified |
| Remote daemon log discarded after startup | `crates/vc-ssh/src/helper.rs:445-462` | Fixed in 1a and 1c (rotated `daemon.log`, `servers.daemonLog`, view section) |
| Remote failures other than connect shown as a summary-only toast | `src/shell/toasts.ts:20-22` | Fixed in 1c (`remote.test.ts`) |
| Direct SSH terminals not rediscoverable after a UI reload | `crates/vc-host/src/remote.rs:145-171` | Fixed in 1c (`servers.terminal.list`; `remote.test.ts`) |
| Helper install impossible from macOS and Windows desktops | `src-tauri/src/main.rs:123-137`, `scripts/dist.mjs:11-20` | Addressed in 1d, unverified: the desktop looks for the helper resource on every platform, `scripts/dist.mjs` bundles a supplied Linux x86_64 build (`scripts/dist.test.mjs`), `release.yml` builds it in a Linux job for all installers. The workflow and a macOS or Windows installer were not run. A build without the helper says so in the server view (`ServerView.test.tsx`) |
| Password authentication has no test | `crates/vc-ssh/src/transport.rs:369-386` | Fixed in 1d (`vc-ssh/tests/openssh.rs`, `viscosityd/tests/remote.rs`) |
| Attach from the real desktop shell is unverified | `e2e-desktop` | Open (no package; see Known limitations) |
| ACP manifest hard-codes `resume: false`, `model_selection: false` | `crates/vc-agents/src/adapters/acp/mod.rs` | Fixed in 2a (per-session in the manifest, settled on the session) |
| Native CLI model lists are hard-coded strings | `codex.rs`, `claude_code.rs` | Fixed in 2a: shown as "Suggested models" with free entry; `modelDiscovery` is `unsupported` |
| Unknown ACP session updates stored as diagnostic rows; agent-initiated mode changes dropped | `acp/updates.rs`, `acp/transport.rs` | Fixed in 2a (`scripted_acp_turns_permissions_cancel_and_failures`) |
| "Devin" built-in is the local CLI; Devin, Cursor and Antigravity are handshake-only | `acp/mod.rs:60-69` | Cloud API added in 2b (conformance server only); live turns still Blocked by account state |
| Permission request pending at a host crash is never closed | `sessions.rs` | Fixed in 2a: closed on start with `resolvedBy: host` (`restarting_an_agent_host_interrupts_running_sessions`) |
| Cancelled turn records a denial indistinguishable from the user's | `crates/vc-agents/src/permission_mcp.rs:103-116` | Fixed (2a `resolvedBy`; 4a audit actor `host`) |
| No owner-side audit log; the only one is Codeshare's, in memory | `crates/vc-host/src/share/mod.rs` | Fixed (4a `audit_log`) |
| User-cancelled implementer turn is committed as if finished | `crates/vc-orchestrator/src/worker.rs:98-113` | Fixed in 3b (`a_cancelled_turn_is_not_committed_and_retry_continues_in_place`) |
| Retry of an interrupted task force-removes its worktree | `actor.rs:837-840` | Fixed in 3b (`retry_in_place_keeps_the_worktree_and_its_commits`) |
| Mission interrupted during planning becomes Failed and cannot be re-planned | `crates/vc-orchestrator/src/lib.rs:122-124` | Fixed in 3b (`a_mission_interrupted_while_planning_plans_again`) |
| Agent turns in missions wait without a deadline | `worker.rs:48-114` | Fixed in 3b (`a_timed_out_turn_fails_its_step_and_releases_its_slot`) |
| `agents.handoff` drops the source session's working directory | `crates/vc-host/src/agents.rs:26-33` | Fixed in 3a |
| `ContextPassport.decisions` is always empty but rendered and documented | `actor.rs:493` | Fixed in 3a: the mission passport is the handoff package; empty fields are not rendered |
| Passport `constraints` and `next_action` are static strings | `actor.rs:501`, `:472-476` | Fixed in 3a: removed from the package; the orchestrator's instructions follow it as their own prompt section |
| `docs/ROADMAP.md` P3b says "Context Passport handoff"; the standalone handoff is a thinner structure | `docs/ROADMAP.md` | Fixed in 3a: both use the handoff package v2 |
| Fallback offer never appears for subscription agents (no rate-limit code from CLI or ACP) | `claude_code.rs:373-377`, `codex.rs:176-182`, `acp/transport.rs:523-535` | Fixed in 3a: Claude Code maps a refused limit report or HTTP 429; Codex and ACP failures are rate limits while the agent's own current limit report says the limit is used up (`sessions.rs` `limit_reached`) |
| `RoutingFallback.offer` and `allow_metered` have no backend consumer | `crates/vc-protocol/src/routing.rs:35-40` | Fixed in 2c: `agents.handoff` with `fallback: true` applies both. A handoff without the flag is a manual handoff and is not governed by the offer policy; a metered target still needs metered consent (ARCHITECTURE §7) |
| Codex totals double-count cached input | `codex.rs:156`, `crates/vc-store/src/usage.rs:219-226` | Fixed in 2c, including rows stored earlier (migration 0017; `usage_provenance_migration_corrects_v16_codex_tokens_and_claude_costs`) |
| Quota display wired to adapter id `claude-code` | `src/features/stack/StackPanel.tsx:106-109` | Fixed in 2c |
| Limit snapshots never expire; stale figures shown as current | `usage.rs:318-324` | Fixed in 2c (shown as Unavailable after the reset; rows are kept as the last report; a completed Codex read replaces every earlier Codex report) |
| `Provenance::Observed` is never produced; a non-estimated cost is always labelled "reported" | `usage.rs:9`, `:50-53` | Fixed in 2c; Claude Code costs stored earlier become estimates (migration 0017); a cancelled turn records no observed row |
| `docs/INTEGRATIONS.md` says stream token counts are "observed"; the code tags them "reported" | `docs/INTEGRATIONS.md` ("Quota and usage data") | Fixed in 2c |
| `docs/INTEGRATIONS.md` describes multiple subscription logins per CLI; nothing implements it | `docs/INTEGRATIONS.md` ("Multiple accounts") | Fixed in 2c (the text now says it is not implemented) |
| `docs/INTEGRATIONS.md` Claude row lists `--input-format stream-json`; the adapter does not pass it | `claude_code.rs:105-114` | Fixed in tests-docs (the row now says the prompt goes on stdin) |
| `AgentAuth.method` is captured and never displayed | `claude_code.rs:36` | Fixed in 2c |
| Sign-in parsers have no test on captured output; the rate-limit fixture test asserts kinds only | `crates/vc-agents/src/tests.rs:19-36` | Partly fixed in 2c: window, reset and utilisation asserted on the captured stream; sign-in parsers tested on written examples, not captures |
| OS keyring path never exercised | `crates/vc-secrets/src/lib.rs:170-185` | Open (Blocked: needs a desktop session on each OS). The round trip is now the opt-in `native_keyring_round_trip`, which fails without a store |
| `docs/ARCHITECTURE.md` describes an adapter trait, a `terminal` kind and a `sessions.*` namespace that do not exist | `docs/ARCHITECTURE.md:256-279`, `:169` | Fixed in tests-docs (§2, §6) |
| `docs/ARCHITECTURE.md` lists tables that do not exist (`known_remote_workspaces`, `routing_policies`, `tasks`, `handoffs`, `approvals`) | `docs/ARCHITECTURE.md:235-237`, `:171` | Fixed in tests-docs (§4 lists the tables by migration) |
| `docs/ARCHITECTURE.md` claims log output passes through a redactor; none exists | `docs/ARCHITECTURE.md:187-188` | Fixed in 4a (`vc_secrets::scrub` on daemon and desktop logs); §3 states what it covers and what it does not |
| `docs/ROADMAP.md` "Migrations: Done" covers v1 to v7; migrations 0009 to 0012 have no upgrade test | `crates/vc-store/src/tests.rs` | Fixed in tests-docs (`migrations_nine_to_twelve_keep_rows_written_at_each_earlier_version`) |
| Dependency audit is a one-off manual run | `scripts/check.mjs`, `.github/workflows` | Fixed (4a `scripts/audit-deps.mjs`) |
| Nine real-agent tests report success when `VISCOSITY_REAL_AGENTS` is unset | `crates/viscosityd/tests/agents.rs:234-237`, `:661-664`, `:715-719`, `:929-933`, `:1027-1030`, `:1162-1165` | Fixed in tests-docs (`#[ignore]` with the opt-in command; opted in without the variable they fail) |
| Two LSP tests and the keyring test pass after printing that they skipped | `crates/vc-lsp/tests/servers.rs`, `crates/vc-secrets/src/lib.rs:170-175` | Fixed in tests-docs (`#[ignore]`; CI runs the TypeScript one where it installs the server) |
| `docs/ROADMAP.md` test counts cannot be reproduced from source | `docs/ROADMAP.md` | Partly fixed in tests-docs: the new ROADMAP row and "How to read the evidence" give counts from a `cargo test --workspace --no-fail-fast` run with the command; earlier rows keep their historical counts, marked as such |
| `docs/BUILDING.md` says Windows was never run; `docs/ROADMAP.md` Phase 7 says CI is green on Windows | `docs/BUILDING.md:18-20` | Fixed in tests-docs: BUILDING.md states what ran on Windows (hosted-runner tests and smoke, one owner install) and what did not |
| Windows CI runs no scripted agent tests (they are Unix-only) | `crates/viscosityd/tests/agents.rs:336` | Open (limitation) |
| macOS has no automated test of any kind | `.github/workflows/ci.yml` | Open: a `macos` CI job (Rust tests, type check, Vitest, dependency audit, four existing Playwright specs) was added by tests-docs, allowed to fail, and has never been observed running |
| `git.log`, `git.worktrees`, `git.mergeCheck` and commit `amend` have no UI caller | `src/protocol/methods.ts` | Open (no package) |
| Sidebar landmark mislabelled for the Project Intelligence view | `src/shell/AppShell.tsx:1276-1290` | Open (no package) |
| Agent-panel splitter is pointer-only | `src/shell/AppShell.tsx:1594-1628` | Open (no package) |

Found while delivering 1b, outside the audit: the checkpoint startup cleanup blocked forever after
any restart with existing checkpoints. Fixed in 1b
(`checkpoints_answer_after_a_restart_ran_their_startup_cleanup`).

Audit entries that were observations rather than defects (no `dispatcher` or `events` module in
`vc-host`; "nothing simulated was found"; `vc-git` forbids network protocols by design) are not
listed.

## Known limitations

Moved to [`docs/KNOWN_LIMITATIONS.md`](KNOWN_LIMITATIONS.md), which also lists every open item left
by earlier package reviews with its state (fixed with the named test, or open with what happens).
