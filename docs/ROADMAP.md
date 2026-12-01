# Viscosity Code 2.0 — Roadmap and status

This file is the record of what exists. A feature is listed as **Done** only after its checks ran and
passed in this repository; the "Verified by" column says how. Anything else is **In progress**,
**Planned**, or **Blocked** with the reason. Target platform order: Windows first, then macOS and
Linux. Development and automated verification currently happen on Linux; Windows-specific behaviour
that has not been run on Windows is called out as unverified.

## Milestones

### Phase 0 — Audit and foundations

| Item | State | Verified by |
| --- | --- | --- |
| Audit of starting point (greenfield by owner decision) | Done | `docs/ARCHITECTURE.md` §0 |
| Integration research and boundaries | Done for CLI surfaces present on the dev machine and for the Anthropic policy text; HTTP APIs and tools not installed locally are marked "to verify at implementation time" | `docs/INTEGRATIONS.md` |
| Architecture, protocol, persistence schema, security model | Done (design) | `docs/ARCHITECTURE.md` |
| Design tokens and two built-in themes | Done (design) | `src/design/` |

### Phase 1 — IDE foundation

Acceptance: open a repository, modify files, save, run terminal commands, restart without losing
workspace configuration.

| Milestone | Scope | State | Verified by |
| --- | --- | --- | --- |
| M1 | Workspace scaffold; `vc-protocol`, `vc-store`, `vc-fs`, `vc-host`; `viscosityd` (token auth, origin check, localhost only); Tauri shell; UI shell, open folder, live explorer tree, settings persistence, e2e harness | Done | Rust unit/integration tests, Vitest, Playwright `open-folder.spec.ts` |
| M2a | Monaco editor: tabs, split groups, dirty tracking, atomic save with on-disk conflict handling (compare / overwrite / reload), external-change detection, encodings and line endings, unsaved-change recovery, auto save, command palette, typed settings registry | Done | Playwright `editor.spec.ts` (save, external change, conflict, split, recovery, binary) |
| M3 | `vc-pty` (real PTY) and terminal panel: shell detection, tabs, splits, resize, exit status, interrupt, reattach with scrollback after UI reload, key routing between app and shell | Done on Linux | `vc-pty` tests against `/bin/sh`, Playwright `terminal.spec.ts`. Windows shell detection and ConPTY path are written but have not been run |
| M4a | Explorer create / rename / move / copy / delete-to-trash, context menu, drag and drop; breadcrumbs; Markdown preview; image preview; launch-folder argument | Done | Playwright `explorer-ops.spec.ts`, `preview.spec.ts` |
| Phase 1 acceptance | Open a repository, edit, save, run a terminal command, restart without losing the workspace | Done on Linux desktop | `npm run e2e:desktop`: WebDriver against the real Tauri binary (tauri-driver + WebKitWebDriver) |
| M4b | Quick open, project search and replace (encoding-preserving), settings UI with user/workspace scopes, live appearance settings, custom JSON themes (import/export), customisable keybindings | Done | Rust search/replace tests, Playwright `search.spec.ts`, `settings.spec.ts`; measured: literal search over this repo, 248 files, 57 matches, 20 ms on the host |
| M4c | Animated backgrounds (petals, stars), wallpapers and slideshow, translucent surfaces, UI voice packs, Femboy Mode preset (pink themes, petals, owner wallpapers, cute wording, default chat persona) | Done | Playwright `femboy.spec.ts`, `background.spec.ts` (also on a checkout without `personal-assets/`); measured petals at 140 particles: mean 0.25 ms, p95 0.30 ms per frame |
| M5 | Git basics (branch, status, diff view, stage/commit), Problems and Output panels, language-server client | Done | Delivered later as P5a (Git) and Phase 6 (language servers, Problems, Output); see those rows |

### Phase 2 — Agent runtime

Acceptance: one real agent runs a task, streams activity, produces a verifiable change.

| Milestone | Scope | State | Verified by |
| --- | --- | --- | --- |
| P2a | `vc-agents`: normalised event model, adapter trait, durable sessions and event log (migration 0003), cancellation, crash recovery; Claude Code adapter with the documented permission-prompt MCP bridge; Codex adapter; agent sidebar, conversation panel, tool cards with diffs, permission cards, usage and rate-limit lines with provenance, export, search; persona instructions | Done | Parser tests on captured real streams; process-lifecycle tests with a stand-in executable; real-CLI tests (`VISCOSITY_REAL_AGENTS=1`): Claude Code (Haiku) file creation, resume, permission allow and deny; real browser run creating a file through the UI |
| Phase 2 acceptance | A real agent executes a task, streams activity, produces a verifiable change | Done with Claude Code | as above |
| Codex file edits | `codex exec -s workspace-write` | Blocked on this host | Codex reports "The sandbox failed to start on both attempts" here; text turns pass; file creation verified only with full access. Needs a host where the Codex sandbox works |
| P2b | ACP v1 client (direct stdio JSON-RPC): Cursor, Antigravity, Devin, Claude Code (ACP adapter), Codex (ACP adapter), user-defined ACP agents; plans, permission options, session modes, model selector, `session/load` resume; ACP variants preferred for new chats when installed (setting) | Done. Live: Claude Code (ACP 0.113.0) and Codex (ACP 2.12.1) completed text, file-creation and resume turns. Cursor, Antigravity, Devin: handshake verified, turns blocked by vendor account state (payment method / not signed in) | Scripted ACP agent tests cover negotiation, replay, tool diffs, permissions, cancel, crash. Real Cursor 2026.11.22 completed `initialize` and `session/new` (advertised modes and 49 models) but answered the prompt with "Add a payment method to continue". Real Antigravity 1.5.18 answered `-32000` (not signed in). A full live ACP turn is therefore unverified |
| Package 2a (owner brief of 2026-11-30) | OpenCode (`opencode acp`) and Grok Build (`grok agent --no-leader stdio`) as built-in ACP agents with config-option model, effort and mode selection and reported usage; capability manifest of fifteen entries per adapter with per-session values settled on the session; role refusal in the orchestrator; derived session `lifecycle` and the fields environment, branch, worktree, task, last error, effort (migration 0015); ACP client ignores updates and notifications it does not know, follows agent-initiated mode and model changes only to a choice the session advertised, takes the pre-turn checkpoint whatever an ACP mode is called, never sends `authenticate` with a key; a permission request open at a host stop is closed by the host; Cursor is never a default | Implemented, repaired after review | 2026-12-01, Linux: scripted stand-ins only, **no OpenCode or Grok binary and no account**. `cargo test --workspace`; Vitest; the whole Playwright suite with the local browser config. The wire shapes come from the vendors' repositories (`docs/INTEGRATIONS.md`) and are unverified against a running agent |

### Phase 3 — Subscription Stack

Acceptance: multiple provider connections can be managed and selected without mixing credentials or
misrepresenting subscription capabilities.

| Milestone | Scope | State | Verified by |
| --- | --- | --- | --- |
| P3a | `vc-secrets` (OS credential store, no plaintext fallback, self-redacting secret type); account profiles for OpenAI, Anthropic, Gemini, OpenRouter, Ollama, LM Studio, OpenAI-compatible endpoints (API key in the OS store or the name of an environment variable); connection check and model discovery; streaming chat adapters; API accounts as chat-only agents with explicit metered consent; Subscription Stack view | Done against local conformance servers. **Not verified against any live provider** (no API keys were available). OS keyring path not exercised: the dev machine has no Secret Service session | Rust tests on request shape, streaming, error mapping, redaction; Playwright `stack.spec.ts` (asserts the key never appears in the page or in any RPC frame) |
| P3b | Usage ledger with provenance (reported / estimated, null kept distinct from zero), usage dashboard and 30-day history, reported limits, routing policy (manual, ordered, cost, local first; per-task overrides; user and workspace scope) with explained recommendations, fallback as an explicit offer with a Context Passport handoff, spending limits for metered accounts with explicit override | Done (hermetic) | 307 Rust tests, Playwright `routing.spec.ts` (429 → offer → handoff; spending dialog with real numbers). Live provider behaviour unverified for the same reason as P3a |
| Phase 3 acceptance | Manage and select multiple provider connections without mixing credentials or misrepresenting capabilities | Met for CLI agents (Claude Code, Codex live) and for API accounts against local conformance servers | as above |

### Phase 4 — Remote Development Hub

Acceptance: connect to a real Linux server, open a remote workspace, edit a file, run a terminal
command, disconnect safely.

| Item | State | Verified by |
| --- | --- | --- |
| `vc-ssh` (pure Rust, russh): profiles, key and agent authentication, one jump host, host-key verification (unknown key needs explicit acceptance of the shown fingerprint; changed key is refused with no override), typed diagnostics, keepalive and reconnect, safely quoted remote exec, server facts, remote PTY terminals, local port forwarding that is reported active only after a probe channel to the destination opens | Done on Linux | Integration tests against a private OpenSSH server started for the tests (key rotation, wrong key, refused, timeout, DNS, jump host, quoting, forwarding to open and closed ports) |
| Helper tier: explicit install of `viscosityd` to `~/.viscosity-code/bin` (hash verified), started over SSH bound to the server's loopback with a per-attach token on stdin, tunnelled and verified with `host.hello`, lifetime tied to the SSH channel (`session` helper mode; `persistent` mode keeps the daemon running across connections, see ARCHITECTURE §12.2), clean uninstall; UI switches its active host so explorer, editor, search, git, terminal, agents run on the server | Done on Linux x86_64 | Tests: install → attach → edit and terminal through the tunnel → detach kills the helper → uninstall; version-mismatch refusal; reconnect after the SSH server restarts. Playwright `remote.spec.ts` |
| UI follows the backend through disconnects: a lost remote workspace is re-attached without a click once the host has SSH back (capped backoff with jitter, last diagnostic shown), the local host stays usable with the remote kept in the background, a restarted remote service is announced and its turns show as interrupted, a closed local WebSocket host is redialled, and dropped bus events arrive as `host.eventsLost` | Done on Linux (browser path) | Vitest: retry state machine, event merge, agent view re-select / resync / resume from the last `seq` / backward paging, `host.eventsLost` in missions, connection states, SSH terminals and settings. `viscosityd` tests for a lagging client and for the per-attempt reconnect diagnostic. Unit test of the desktop forwarder's lag mapping (the webview itself is not driven). Playwright `remote.spec.ts` (persistent helper, stand-in agent turn, SSH cut twice, remote service ended once, profile switched to session mode while the service runs; session-mode profile through a redial of the window's host, a drop and a changed host key) and `reconnect.spec.ts`. Not exercised: a `systemd --user` supervised service, the desktop webview through a drop, `host.eventsLost` in the explorer, checkpoints, task output, PTY terminals and Codeshare documents (handlers exist, no test drives them) |
| Server manager facts and diagnostics (ARCHITECTURE §12.2): measured SSH and `host.hello` round trips, per server in the list and in the view; load, memory, disk of the project and data directories and uptime, refreshed while the view is open; one tool probe for the agent CLIs and runtime dependencies over the login shell's PATH plus per-user install directories, the same PATH the remote daemon is started with; owned processes of a host (`host.processes`, stop, restart of an agent turn) shown for an attached server; a kind per cause in the owner's list, shown with detail and suggested fix in the server view and in error toasts; the persistent daemon's rotated log and its tail in the view; project directories per profile, validated on the server; direct SSH terminals rediscovered after a reload | Done on Linux | `cargo test -p vc-ssh` (parsers on captured output in `fixtures/remote-probe`; against the private sshd: facts, latency, stand-in tools in `~/.local/bin` and a `~/.profile` directory, directory causes including an unwritable one, forwarding refused by sshd and closed destination, a key rejected after it worked), `cargo test -p viscosityd` (daemon PATH read from `/proc/<pid>/environ`, log file, processes through the tunnel, both pairing mismatches, a stand-in CLI that reports it is signed out, attach refused by an sshd that forbids forwarding in both helper modes before any daemon is started, attach and the tool probe with a login profile that leaves a job running or never returns, the unit-started daemon adopting the recorded PATH against a stand-in `systemctl`, the 30-second latency publication, an owned stand-in agent turn listed, restarted and stopped, a refused restart leaving the turn running), `cargo test -p vc-host` (owned processes including a scripted language server, refusal of foreign pids, restart refused for an arena turn), `cargo test -p vc-lsp` (a stopped server starts again for a document that is still open), `cargo test -p vc-store` (migration 0014), Vitest (`remote.test.ts`, `ServerView.test.tsx`), Playwright `remote.spec.ts`. Not verified: sign-in state of the vendors' real CLIs on a server (the test uses a stand-in), a daemon started by a real `systemd --user` (the test's `systemctl` is a stand-in script), anything on a non-Linux server (the facts parser is tested on a sample produced with stand-in `uname`) |
| Server packaging and setup (ARCHITECTURE §12.2, [REMOTE_SETUP](REMOTE_SETUP.md)): a `systemd` user unit for the persistent daemon (`packaging/server/viscosityd.service`); `packaging/server/setup.sh` to install it by hand and to check configuration and health; the helper installer installs and enables the unit when a user session and lingering exist and otherwise says why the service runs detached; uninstall removes the unit; the Linux x86_64 helper is looked for on every desktop platform, bundled by `scripts/dist.mjs` from a supplied build and built once in the release workflow; a build without it says so and shows the setup guide, `setup.sh` and the unit from inside the app; attach starts the daemon through the unit only with lingering and a unit-run daemon without it is warned about; the unit keeps running when one of its processes is killed at the memory ceiling (`OOMPolicy=continue`); password SSH confirmed and shown not to be stored; a daemon behind forbidden forwarding can still be reported, stopped and uninstalled; the tool probe removes its temporary file and ends a cut-off command's process group; a stopped language server reports `stopped` | Done on Linux against stand-ins | `cargo test -p vc-ssh` (unit file and origin handling; against the private sshd: password login with its own accounts file in a private mount namespace, wrong and missing password, no reconnect; interrupted probe leaves no file; a hung profile's job is ended), `cargo test -p viscosityd` (`tests/setup.rs`: `setup.sh install` and `check` in a temporary HOME with the real daemon and stand-in `systemctl`/`loginctl`, each fault reported; `tests/remote.rs`: unit installed, enabled, started through its own `ExecStart`, stopped and removed against the stand-ins, fallback reason without lingering, daemon behind `AllowTcpForwarding no`, the documented `PermitOpen 127.0.0.1:*` rule, password neither stored nor logged; PATH merge unit test), `cargo test -p vc-lsp`, `node --test scripts/dist.test.mjs`, Vitest (`ServerView.test.tsx`, `remote.test.ts`). Not verified: anything under a real `systemd --user` (unit directives, lingering, start at boot, resource ceilings), the release workflow and macOS or Windows installers carrying the helper, `shellcheck` (not installed here; `bash -n` only; the unit file itself is parsed by `systemd-analyze verify` in `tests/setup.rs`), the password tests where the machine cannot give sshd a private accounts file (they print SKIPPED) |
| Phase 4 acceptance | | Done against an OpenSSH server on the same machine (loopback). Not yet run against a separate remote machine. Attaching from the desktop shell (WebKit) is unverified; the browser path passed |
| Untested | Password authentication, the Windows SSH agent pipe, servers other than Linux x86_64 | |

### Phase 5 — Agent Swarm and Orchestrator

Acceptance: two supported agents work on isolated tasks, and their changes are reviewed and
integrated without corrupting the original workspace.

| Milestone | Scope | State | Verified by |
| --- | --- | --- | --- |
| P5a | `vc-git` (local Git through the user's `git`, argument vectors only, no network protocols): info, status, per-file diffs, stage/unstage/discard, commit, branches, log, ref diffs, managed worktrees, conflict check without touching the tree (`merge-tree`), merge with automatic abort on conflict; Source Control view, diff tabs with a live editable side, branch switcher, explorer decorations | Done | 202 Rust tests including real temporary repositories (main worktree and index proven untouched by worktree operations), Playwright `git.spec.ts` |
| P5b | Orchestrator: crews, missions, planner/reviewer JSON contracts with validation and one retry, parallel implementers in managed worktrees, validation command, review rounds, merge approvals, Context Passport, restart recovery; mission board (graph, task detail, diffs, passport viewer) | Done | 247 Rust tests (scheduling, gates, review rounds, conflicts, recovery, main worktree untouched), Playwright `missions.spec.ts` |
| Phase 5 acceptance | Two agents on isolated tasks, reviewed and integrated without touching the original workspace | Done | Live run (`VISCOSITY_REAL_AGENTS=1`): Claude Code planned; Claude Code implemented a function and test while Codex documented it in a second worktree; Claude Code reviewed both; both merged; `node --test` passed on the integration branch; main worktree byte-identical; 50 s. Codex ran with full access inside the disposable test repository because its sandbox does not start on this host |

### Phase 6 — Differentiators

| Item | State | Verified by |
| --- | --- | --- |
| Checkpoint Engine: private shadow repository per workspace (the user's repository, index, refs, and stash are never touched), manual and automatic (before agent turns) checkpoints, compare, full and selective restore with a safety checkpoint first, removed files go to the trash, unsaved-buffer protection, size guards, clean-up policy | Done | Rust tests asserting the user's repo is byte-identical after every operation; Playwright `checkpoints.spec.ts`. Symbolic links and nested Git repositories are not captured |
| Agent Timeline (searchable, filterable, built only from stored events) | Done | Query tests; Playwright |
| Shadow Review (a different agent reviews a turn's diff; unparsable reviews are reported, never treated as approval) | Done (hermetic) | Stand-in tests; Playwright |
| Model Arena (2–4 agents, one worktree each, measured duration, diff stats, validation, reported usage; user picks; counts-only scoreboard) | Done (hermetic); live run partial | Stand-in tests; Playwright. Live: Codex completed and passed validation; the Claude contestant has not yet completed a live arena turn (test-harness fault, fixed, re-run pending) |
| Smart Task Router | Done | see P3b |
| Session Recovery | Done for editor buffers, agent sessions (interrupted turns are marked and resumable where the vendor supports resume), missions | see earlier phases |
| Language servers (`vc-lsp`: diagnostics, completion, hover, signature help, definition, references, rename with confirmation and hash-guarded writes, formatting, document symbols), Problems and Output panels | Done | Fake-server protocol tests; real servers: rust-analyzer 1.100.1 and TypeScript Language Server 6.1.0 (diagnostics, completion, definition, references, cross-file rename, formatting); Playwright `lsp.spec.ts` with the real TypeScript server. Other servers (pyright, gopls, clangd) are registered but were not installed to test |
| Environment Profiles and tasks | Done | Validation tests; Playwright (terminal inherits profile env and cwd; task output and exit code) |
| Project Health Monitor (results of the user's own checks with history; facts only) | Done | Rust run/history tests; Playwright |
| Workflows (saved mission presets with variables, shareable) | Done | Substitution and share-code tests; Playwright with stand-in agents |
| Project Intelligence: `vc-index` (tree-sitter symbols for Rust, TypeScript/TSX, JavaScript, Python, Go; statically resolved imports; incremental updates; ignore-aware), symbol search, file dependencies, architecture map from real import edges, relevant-file retrieval as explicit attachments, project memory (user-controlled, opt-in for prompts) | Done | 470 Rust tests incl. per-language extraction and resolution; Playwright `intelligence.spec.ts`; measured on this repository: 886 files, 3,726 symbols, 3,021 imports (2,008 resolved), cold index 728 ms, one-file update 48 ms |
| Extension system, API v1: declarative data-only extensions (themes, voices, keybindings, workflows, environment templates, ACP agents, commands) with explicit `process` / `network` permissions, validation, review before install, template and docs | Done | Validation matrix tests (traversal, symlink escape, limits, permission mismatch); Playwright `extensions.spec.ts`. Code-running extensions are intentionally not supported |
| Inline Ask, debugger, Spectate | Planned, not started | |

### Orchestrator and custom features (owner request, 2026-11-28)

These extend Phases 5 and 6. All work locally with no cloud service. None is done until listed in the
Phase tables with its verification.

| Feature | What it is | Builds on |
| --- | --- | --- |
| **Orchestrator** | Conductor mode: one goal in; a lead agent returns a task graph (validated JSON); worker agents on any connected provider run tasks in parallel, each in its own Git worktree; a reviewer agent inspects each diff; the user approves merges. A mission board shows the live graph, per-task agent, status, diff, and test results. The lead only plans and reviews through the same adapters; it gets no hidden channel. | Agent runtime, worktrees, Context Passport |
| **Crews** | Named teams: role → adapter, model, instructions, permission policy. Reusable by the Orchestrator and Arena. | Agent runtime |
| **Share codes** | Any theme, crew, workflow, keybinding set, or environment profile can be exported as a compact text code (versioned, compressed JSON, no secrets, size-capped) that a friend pastes to import after reviewing a summary of what it contains. Packs bundle several items into one code or file. | Settings, themes, crews, workflows |
| **Theme Studio** | Live theme editor: edit every token with colour inputs, see the editor/terminal/UI update immediately, contrast warnings, save as custom theme, share code. | Themes |
| **Session Replay** | Export an agent session as one self-contained HTML file with a timeline scrubber (messages, tool calls, diffs). Built only from the recorded event log; secrets redacted. | Agent event log |
| **Arena scoreboard** | Per-project and global tallies of Arena outcomes: tests passed, time, cost where known, and the user's own picks. Shows counts and evidence, never an invented ranking. | Model Arena |
| **Stats card** | A shareable image/summary of the user's real usage: sessions, tasks completed, files changed, tokens by provenance. Unknown values are omitted, not guessed. | Usage records |
| **Inline Ask** | Select code, press a key, ask the chosen agent; the proposed edit appears as an inline diff to accept or reject. | Agent runtime, diff view |
| **Notifications** | Desktop notification and optional sound when an agent finishes, fails, or needs approval. | Agent runtime |
| **Femboy Mode** | One opt-in switch: pink themes (light and night), falling-petals background, the owner's wallpapers, a cute UI voice pack, and the femboy persona as default agent instructions (a session's own instructions or a project's agent file take precedence). Wallpaper artwork lives in the git-ignored `personal-assets/` folder and is only bundled into builds made from a checkout that has it; it is third-party artwork, so sharing builds that contain it is the owner's call. | Themes, backgrounds, voices, personas |
| **Voice packs** | Alternate wording for UI chrome (welcome, empty states, toasts, dialogs). Never applied to commands, code, file names, or errors from the host. Shareable later through share codes. | Voice registry |
| **Spectate** (later, needs a security review) | Let a friend watch a session read-only through a scoped token over an SSH tunnel. | `viscosityd`, Remote Hub |

Status of this set:

| Feature | State | Verified by |
| --- | --- | --- |
| Orchestrator, Crews | Done | see Phase 5 |
| Femboy Mode, voice packs, animated backgrounds | Done | see M4c |
| Share codes (theme, voice, crew, keybindings, pack), custom voices | Done | Vitest round-trip/tamper/size tests; Playwright `share.spec.ts` (export on one profile, import on a fresh one). Femboy theme code: 844 characters |
| Theme Studio | Done | Playwright: draft applies only inside the preview until Apply; contrast warnings |
| Session Replay (single offline HTML) | Done | Generator tests with hostile input; Playwright opens the file from disk and asserts zero network requests |
| Stats card | Done | Metric-selection tests (absent metrics omitted); PNG written through the host |
| Notifications | Done in the browser path; native click-through on the desktop shell not exercised | Decision-function tests; Playwright with a recorded Notification constructor |
| Arena and counts-only scoreboard | Done | see Phase 6 |
| Chat-first look (owner request, 2026-11-28): Clay and Clay Dark themes with an automatic light/dark default, serif display and reply text (Source Serif 4, OFL), rounded shapes, chat-first layout (sidebar navigation and chats, centred conversation with a large composer, editor and terminal as a side workbench); the earlier IDE layout and Ink/Paper themes remain selectable. Inspired by current AI chat apps; no third-party logos, names, or proprietary fonts are used | Done | Playwright `chat-layout.spec.ts` on a fresh profile (theme follows the OS scheme live, greeting by clock, workbench behaviour); desktop acceptance test runs in this default configuration |
| Monochrome redesign (owner request, 2026-11-29): Mono Light / Mono Dark as the automatic default, black-and-white folded-V logo, frameless window with our own title bar (search or run a command, window buttons), one Popover primitive behind every menu, select, picker and tooltip with motion, no mark above the composer, agents listed once by name over ACP (`agents.showCliIntegrations` off by default) | Done | Playwright on the default profile; Linux desktop WebDriver (maximize, restore, close through our buttons); Windows UI smoke on a hosted runner (commit `6fae71c`, 13 captures reviewed, zero errors). Not verified on Windows: edge resizing, snap layouts (the Windows 11 flyout does not appear on our maximize button), popover motion |
| Codeshare (owner request, 2026-11-29; design in `docs/CODESHARE.md`): guest principals with a default-deny policy over every method, files hidden from guests, end-to-end encrypted channel keyed by one-time invites with owner acceptance, direct and relay carriers, `viscosity-relay`, live co-editing (Yjs) with presence, shared agent sessions where guest prompts on subscription-backed agents are proposals the owner sends, budgeted direct sends on metered API accounts, shared terminals behind an explicit permission, chat, Share UI in the title bar | Implemented; verified on Linux only | 570 Rust tests (policy over all 217 methods incl. result filtering; crypto, replay and tamper cases; relay isolation and limits; convergence under random interleavings), Playwright two-context specs (co-editing through the relay, proposals, funded sends). Not verified: any Windows-to-Windows session, two machines on different networks, a relay on a public server, `wss://` beyond a test certificate |
| Inline Ask, Spectate | Planned | |

### Phase 7 — Hardening and release

| Item | State | Verified by |
| --- | --- | --- |
| Linux packages | Done: `.deb` (15.1 MB) and AppImage (93.4 MB) built by `npm run dist` | `dpkg-deb` inspection; desktop acceptance test and smoke test run against the binary extracted from the `.deb` |
| Windows (NSIS, MSI) and macOS (DMG) installers | Built on GitHub-hosted runners on every `build/**` push. Windows: installed and launched by the owner (2026-11-28), which exposed visible console windows for every child process and blocked inline styles in the packaged app; both fixed. macOS: built, never launched | Windows UI smoke on a hosted runner (commit `3c1746c`): the real app drives itself through greeting, editor (type and save), PowerShell terminal, source control, settings, Femboy Mode, IDE layout, and a stand-in chat; 11 screen captures and diagnostics published to the `ci-screenshots` branch and reviewed; zero uncaught errors and zero CSP violations. Not covered on Windows: real agent CLIs, Credential Manager, notifications, the installer itself. EdgeDriver cannot attach on the hosted runner (`DevToolsActivePort`), so WebDriver is a non-blocking diagnostic there. Unsigned |
| CI workflow | Running on every push; green on Linux and Windows | Linux: full check and browser tests. Windows: `cargo test --workspace` (ConPTY terminal, path policy, worktree matching, npm shim launching pass on a real Windows runner), type check, unit tests. Five rounds were needed; the first hosted runs exposed a case-only file-name collision, a ConPTY exit deadlock, text-based worktree path matching, an event-queue overflow under search bursts, and unordered terminal input, all fixed |
| Migrations | Done | A pre-upgrade test per schema step (v1→v7 as they were added); a database newer than the binary is refused |
| Crash/restart recovery | Done for editor buffers, agent sessions, missions | Recovery tests; restart race fixed (30/30 loop) |
| Dependency audit | Done 2026-11-28 | `npm audit`: 0 vulnerabilities. `cargo audit`: 0 vulnerabilities; 9 warnings (unmaintained/unsound crates pulled in by the GTK stack and others), no compatible fix available |
| Security review | Written against the code | `docs/SECURITY.md` (model, known gaps) |
| Performance measurements | Done on the dev machine | `docs/PERFORMANCE.md`: release build, median of 5: 872 ms to `host.hello`, 1,030 ms to welcome screen; process-tree RSS 585 MB at welcome, 689 MB with one editor tab |
| Documentation | Done | README, BUILDING, SECURITY, PERFORMANCE, RELEASE_CHECKLIST, THEMES |
| Code signing, auto-update | Not started | |

## Known limitations and open decisions

- **Windows builds are not produced on the Linux dev machine.** The code is written to be portable
  (ConPTY via the PTY crate, Windows shells, credential manager), but installer creation and
  Windows behaviour need a Windows runner or CI. Until that runs, Windows support is unverified.
- **Licence.** No licence has been chosen for this repository; that is the owner's decision.
- **Anthropic subscription use through the CLI.** See the open question in `docs/INTEGRATIONS.md`.
- **Credential store on headless Linux.** The dev machine has no Secret Service session; credential
  features are tested there against an in-memory store and must be exercised on a desktop session.

## Change log

Entries are added per milestone: what changed, checks run, what is unsupported or blocked, next task.
