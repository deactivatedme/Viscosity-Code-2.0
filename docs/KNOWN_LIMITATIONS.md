# Known limitations

What does not work, what was never verified, and what earlier package reviews left open. Each
entry says what the code does today. Status per requirement is in the
[implementation checklist](IMPLEMENTATION_CHECKLIST.md); per provider in
[Integrations](INTEGRATIONS.md#verification-summary).

## Environment the work was verified in

All verification ran on one Linux x86-64 development container (4 CPUs). Consequently:

- **No live provider.** Only `claude` is installed and nothing is signed in. No live turn of Claude
  Code, Codex, OpenCode, Grok Build, Cursor, Antigravity or Devin was run for the 2.0 brief work;
  agents in tests are stand-in scripts speaking the vendor's wire format, and API adapters were
  checked against local conformance servers. The opt-in real-agent tests exist
  ([Testing](TESTING.md#opt-in-runs)) and were not run.
- **No GitHub.** `gh` is exercised only as a stand-in executable; no request reached GitHub.
- **No OS credential store.** Tests use the in-memory store; the native keyring test is opt-in and
  was not run here.
- **macOS:** no test has ever run on a Mac. A CI job (`macos` in `.github/workflows/ci.yml`) was
  added by the tests-docs package and **has never been observed running**; it is allowed to fail
  until it has. The DMG is built by the release workflow and was never launched.
- **Windows:** `cargo test`, type check, Vitest and a desktop self-smoke run on hosted runners; the
  scripted agent, mission, arena and review suites are Unix-only and do not run there. Password
  and agent-pipe SSH paths, Credential Manager and notifications are untested on Windows.
- **No real `systemd --user`.** The unit, lingering, start at boot and resource ceilings were
  exercised against stand-in `systemctl`/`loginctl` scripts only; a user manager could not be
  started in the container. Recovery after a server reboot is not tested.
- **Loopback SSH only.** Every SSH test targets a private OpenSSH server on the same machine; no
  separate machine, no other SSH server implementation. Remote shell builtins (`kill -0`,
  `kill -s`) were verified only against this machine's `/bin/sh`.
- **Desktop webview** was not driven through event loss, remote attach or reconnect; only the
  forwarder's lag mapping is unit-tested.

## Behaviour limits in the code

- **A client that reads nothing for more than 2 s is disconnected**, not sent `host.eventsLost`
  (`crates/viscosityd/src/server.rs`, write timeout); it must reconnect and resynchronise. A slow
  client that keeps reading gets `host.eventsLost`; one that stalls for 1.5 s at a time stayed
  connected in one measured run and was disconnected in another ([Performance](PERFORMANCE.md)).
- **The session list is not paged**: `agents.listSessions` returned 4.5 MB in 373 ms for 10,000
  sessions in one workspace.
- Text streamed during a connection gap is not replayed until the message's final event lands
  (deltas are not persisted).
- `host.eventsLost` is not handled by the arena, health, memory, usage, extensions, notifications,
  LSP, search and intelligence views; task output cannot be refetched after a loss.
- A task whose `tasks.exit` event was lost is not reconciled: the window keeps it as running
  (`src/features/environments/TaskClient.tsx`), shows no exit summary for it, and prints the
  "task output was not delivered" notice again on every later `host.eventsLost`.
- Agent processes of a remote daemon that had to be SIGKILLed are not ended (they run in their own
  process groups).
- The bottom-panel Logs tab and the right panel are not implemented; the conversation and the
  chat-layout session list are not virtualised (they are bounded by the 5,000-event window).
- There is no host-wide queue for turns you start: beyond `orchestrator.maxConcurrentProcesses`
  (default 4) a turn is refused, not queued. Missions and arenas wait for a slot.
- Native Codex never asks for permission; the chosen ACP option id is not in the audit row (its
  allow or deny is).

## Written but not exercised

- The SIGKILL escalation in `servers.daemonStop` and in the session-daemon takeover (only the
  SIGTERM paths are tested); a hung daemon in any state other than a wrong token (stop and
  uninstall return `helper_unresponsive` by design).
- Two desktops attached in session mode to one account and data directory take the helper from
  each other.
- `host.eventsLost` handlers in the explorer, checkpoints, timeline, task output, PTY terminals and
  Codeshare documents have no test.
- Manual **Reconnect Now** with password or host-key prompts; a session-mode profile recovering
  after a drop in the browser; the restarted-host branch after a local redial.
- The e2e check that a turn finished without SSH reads the remote daemon directly on loopback,
  which is possible only because the test runs on the server's machine.
- The macOS CI job, the release workflow's helper job and installers carrying the helper.

## Open items from earlier package reviews

Every `openMinorItems` entry left by the verification of earlier packages, with its state in this
tree. "Fixed" names the test; "Open" says what happens.

| Package | Item | State |
| --- | --- | --- |
| acp-providers | Settings UI could not show or repair a stored custom agent whose id became a built-in id, and dropped the others on save | Fixed: `validCustomAgents(value, allowBuiltinIds)` reads stored lists leniently and writes strictly (`src/features/settings/acpSettings.test.ts`) |
| acp-providers | New Chat waits for an adapter probe in flight, up to the host's 10 s probe bound, when a probed CLI is slow | Open, by design since 4c ("sending waits for an adapter probe in flight"): bounded, no data loss |
| devin-cloud | `WAKE_MINUTES = 10`: if Devin takes longer than 10 minutes to resume after a message that left it suspended, the view shows `suspended` until a manual refresh | Open (`crates/vc-store/src/devin.rs`); the vendor's resume time is unverified |
| devin-cloud | Opening another session could read it with the previous session's timeline cursor | Fixed: `forgetTimeline()` on open and close (`DevinUI.test.ts` "opening another session never reads it with the previous session's cursor") |
| handoff | A handed-off mission planner's integration worktree could be force-removed on Discard or delete | Fixed: `refuse_handed_off` also guards the integration worktree (`mission_tests.rs` `a_handed_off_planner_stays_read_only_and_keeps_the_integration_worktree`) |
| handoff | A handed-off mission reviewer became a write-capable agent | Fixed: read-only is decided by review kind, a read-only source permission mode or the session's mission reader role (`is_mission_reader`; same test, and `handoff_tests.rs` `a_review_is_handed_off_to_an_agent_that_cannot_write`) |
| orchestrator | Retry in Place of a task interrupted while validating, reviewing or merging starts a new implementer turn | Open; documented in the tooltip and ARCHITECTURE §12.2 |
| server-manager-facts | `discover()` returned `forwarding_prohibited` whenever `daemon.json` existed behind forbidden forwarding | Fixed in 1d: the daemon is witnessed over SSH instead (`remote.rs` `daemon_behind_forbidden_forwarding_is_still_reported_stopped_and_uninstalled`) |
| server-manager-facts | Tool probe left its temporary file in `/tmp` when the channel closed | Fixed in 1d: `trap` on EXIT/HUP/INT/TERM/PIPE (`cargo test -p vc-ssh`, interrupted probe leaves no file) |
| server-manager-facts | The 5 s watcher killed only the login shell | Fixed in 1d: the command runs under `setsid` and the watcher kills its process group (`cargo test -p vc-ssh`, a hung profile's job is ended; `remote.rs` `attach_is_not_held_by_what_the_login_profile_leaves_running`) |
| server-manager-facts | A stopped language server reported `starting` | Fixed in 1d: `LspState::Stopped` (`servers.rs` `stopped_server_starts_again_for_a_document_that_is_still_open`) |
| server-manager-facts | `adopt_recorded_path` could put an empty entry first in PATH | Fixed in 1d: `merged_path` drops empty entries (`crates/viscosityd/src/main.rs` `recorded_path_never_adds_an_empty_entry`) |
| server-packaging | Without lingering, the warning named only `loginctl enable-linger`, which needs an administrator | Fixed in tests-docs: where a unit already runs the daemon (server status), the note also says what the user can do alone (Stop Remote Service, reopen, `systemctl --user disable viscosityd.service`); an install without a unit does not suggest it. Both asserted in `remote.rs` `persistent_daemon_uses_the_user_unit_when_one_exists` |
| server-packaging | The install result said the next start runs detached while an enabled unit is still started by systemd at login | Fixed in tests-docs (wording): "when this app starts it, it runs as a detached process. A unit that is already enabled on the server is still started by systemd at the account's next login." (`ServerView.test.tsx`); REMOTE_SETUP updated |
| server-packaging | Nothing ran under a real `systemd --user` | Open (environment; see above) |
| server-packaging | With a unit enabled and lingering off, a detached start racing systemd's login autostart attaches to the unit's daemon without the `helper_outdated` version check (`fresh` stays true) | Open (`crates/vc-ssh/src/helper.rs`, attach); the protocol is still checked. Not reproduced: the stand-in `systemctl` has no autostart |
| server-packaging | Manual setup Copy called `navigator.clipboard` without the guard | Fixed in tests-docs: "Clipboard is unavailable" (`src/features/remote/ManualSetup.test.tsx`) |
| ui-retention | `daemon.roots` belongs to the remote account, not the profile: two profiles reaching one account overwrite each other's list | Open; fails closed (the other profile's projects are refused until it attaches again) |
| ui-retention | Right panel and the Logs tab are not done; the conversation and the chat-layout session list are not virtualised | Open (see above) |
