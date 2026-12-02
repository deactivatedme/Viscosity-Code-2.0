# Security

## Desktop and RPC

The main window has the following Tauri capabilities ([manifest](../src-tauri/capabilities/main.json)):

- `core:event:default`, `core:window:default`, and `core:window:allow-set-focus`.
- `dialog:allow-open`.
- `notification:allow-is-permission-granted`, `notification:allow-request-permission`,
  `notification:allow-notify`, `notification:allow-register-listener`, and
  `notification:allow-remove-listener`.
- `core:window:allow-start-dragging`, `core:window:allow-minimize`, `core:window:allow-toggle-maximize`,
  `core:window:allow-close`, and `core:window:allow-is-maximized` for the custom title bar on the
  frameless window. Double-click maximize on the drag region uses
  `core:window:allow-internal-toggle-maximize` and resize events use `core:event:default`, both
  already granted by the default sets above.
- `core:webview:allow-set-webview-background-color` keeps the pre-paint background in step with the
  theme. Native caption theming (`core:window:allow-set-theme`) was removed with the native title bar.
- `opener:allow-open-url`, scoped to `http://*` and `https://*`.

The [configured CSP](../src-tauri/tauri.conf.json) limits scripts to the app origin, allows inline
styles, allows data and blob images, permits data fonts and blob workers, and limits connections
to the app origin, Tauri IPC, and localhost WebSocket URLs. The shell has one custom `rpc` command
that calls the [host dispatcher](../crates/vc-host/src/lib.rs) ([desktop entry point](../src-tauri/src/main.rs)).
The dispatcher has an explicit method table and typed parameter validation. Workspace, account,
and confirmation checks run in the relevant host handlers. An authenticated daemon client can
use the whole method table. The daemon token is a full-access credential.
The style directive keeps its explicit inline-style allowance because Monaco and
xterm generate styles at runtime. Tauri continues to inject script protections.
Desktop smoke diagnostics are enabled only in debug builds and write to a path
supplied by the smoke process.

## Files and processes

[PathPolicy](../crates/vc-fs/src/lib.rs) canonicalizes existing path ancestors and checks the result
against registered roots. `workspace.open` registers eligible roots and may enforce host-configured
allowed roots. The host also registers managed Git worktrees
([host Git integration](../crates/vc-host/src/git.rs)). Writes use an atomic temporary file and
rename. Editor saves support hash checks to detect changes. Workspace-root deletion and rename are
blocked. File deletion uses the trash unless a caller explicitly requests permanent removal.

Windows executable discovery respects `PATHEXT`. For recognized npm `.cmd` and `.bat` shims,
the host resolves the underlying native executable or starts Node with the package script and
an argument vector. Arbitrary batch wrappers and shims with custom interpreter flags are refused.
Configure the underlying executable or interpreter and script for those programs. No user
arguments are interpolated into a `cmd.exe` command line.
See [Windows executable resolution](../crates/vc-platform/src/lib.rs).

There is a time-of-check/time-of-use window between path validation and filesystem operations.
PathPolicy is not a subprocess sandbox. Terminal shells and agents can use the host account's
permissions, subject to their own settings and controls. The PTY host launches a program with
arguments, and input to a terminal is interpreted by its shell. Agent adapters and mission
validation commands spawn executables with argument vectors
([PTY](../crates/vc-pty/src/lib.rs), [agent process](../crates/vc-agents/src/process.rs),
[mission validation](../crates/vc-orchestrator/src/worker.rs)). Git runs with
`protocol.allow=never` and specific environment overrides and removals enumerated in
[Git command construction](../crates/vc-git/src/command.rs). That config blocks Git transport
protocols. User-configured hooks and signing programs are still local executables.

The exception is the deliberate network surface: `git.fetch`, `git.push` and the `ls-remote`
default-branch check ([network Git](../crates/vc-git/src/network.rs)). These run with only
`protocol.ext.allow=never`; an inherited `GIT_ALLOW_PROTOCOL` is kept without `ext`. They use
the user's own Git configuration as plain `git` would, so the repository's `core.sshCommand`,
`credential.helper`, `remote.*.uploadpack` / `receivepack` and `pre-push` hooks run when the
user presses Fetch or Push. Pressing them in an untrusted repository trusts it as running
`git fetch` there does. They never prompt (`GIT_TERMINAL_PROMPT=0`; ssh in batch mode) and stop
after 120 seconds. Inherited `GIT_TRACE*` variables are removed, and their error text has URL
credentials and secret-shaped values redacted. `gh` (`github.*`) is found on PATH relative to
the host's directory, never the repository's, or at the absolute path in the user setting
`github.executable`. It runs without the variables that would point Git at another
repository.

## Credentials and network

Stored provider keys use the platform keyring (Linux Secret Service, Windows Credential Manager,
or macOS Keychain), identified by `com.viscosity.code`. The headless
daemon's explicit `--insecure-memory-secrets` flag selects a process-memory backend.
[Secret storage](../crates/vc-secrets/src/lib.rs),
[account handling](../crates/vc-providers/src/accounts.rs), and the
[protocol secret type](../crates/vc-protocol/src/secret.rs) keep keys out of account metadata and
redact known secret values in provider errors. Providers using an environment variable store
only its name. [HTTP adapters](../crates/vc-providers/src/lib.rs) disable redirects.
[Base URL validation](../crates/vc-providers/src/catalogue.rs) requires HTTPS or loopback HTTP
unless the OpenAI-compatible account explicitly allows plaintext HTTP.

Claude Code and Codex authenticate through their own tools, and vendor credentials stay with
those tools. The app does not read CLI credential files. CLI output is redacted by the one
redactor described under [Log and output redaction](#log-and-output-redaction).
See [Integrations](INTEGRATIONS.md) and [agent process handling](../crates/vc-agents/src/process.rs).

[The daemon](../crates/viscosityd/src/main.rs) binds to IPv4 loopback. It generates a token file
with Unix mode 0600 unless a sufficiently long token is supplied in the environment. It holds an
exclusive lock on its data directory, so a second daemon on the same directory refuses to start.
[The WebSocket server](../crates/viscosityd/src/server.rs) checks `/rpc`, rejects unapproved
browser Origins when present, and requires the token before dispatch. It compares token hashes
in constant time. There is no transport encryption at the daemon boundary. Keep it on loopback.

## Extensions

[API v1](EXTENSIONS.md) accepts data-only manifests from registered workspace folders. Inspection
checks file containment, contribution schemas, declared permissions, and a 2 MiB / 200-file limit,
with a 64 KiB limit per theme or voice. The UI shows exact contributed commands and requires each
declared permission to be checked. Installation copies the reviewed snapshot; fingerprint changes
require a new review. A permitted task or ACP agent can launch an external process when invoked,
and a permitted URL command can open HTTPS links. There is no extension code runtime or process
sandbox. See [validation](../crates/vc-host/src/extension_format.rs) and
[installation and grants](../crates/vc-host/src/extensions.rs).

## Project context

The index stays in the host's profile. Relevant-context suggestions contain paths and reasons.
Checking a result adds a visible, removable file attachment to a draft. The project-memory
setting offers a separate previewable and removable attachment, off by default. The host checks
that the reviewed memory still matches enabled records before sending. Saving a suggested memory
item requires a user confirmation. See [attachment composition](../src/features/agents/AgentPanel.tsx)
and [host verification](../crates/vc-host/src/agents.rs).

## Codeshare

Codeshare lets other people work in a workspace on this host ([design](CODESHARE.md)).

What is enforced, and where:

- **Policy before handlers.** Every request carries a principal. Owner requests (desktop shell,
  daemon token) are unchanged. Guest requests go through
  [the guest policy](../crates/vc-host/src/guest_policy.rs), which applies
  [`guest-policy.json`](../crates/vc-protocol/guest-policy.json): each method is `denied`,
  `allowed`, or `allowed_with:<permission>`, with named argument constraints. Unknown methods are
  denied. A test fails if a method is unclassified or a guest-allowed method takes a path,
  workspace, session, or terminal argument without a constraint
  ([tests](../crates/vc-host/src/share_tests.rs)).
- **Scope.** Guest paths must resolve (symlinks followed) inside the one shared root; the handler
  then applies the owner's `PathPolicy` again. Workspace, session, and terminal ids must be the
  shared workspace or ones the owner marked shared. Watches and searches belong to the guest
  connection that started them. Permissions are read on every request, so changes apply at once.
- **Events.** A guest connection receives only allow-listed events within scope
  ([dispatch and filter](../crates/vc-host/src/share/mod.rs),
  [connection loop](../crates/vc-host/src/share/serve.rs)). `host.hello` omits the data directory,
  launch path, version, and machine name.
- **Files hidden from guests.** Each share has a list of glob patterns, fixed while it runs (the
  owner edits it when starting; default from the `share.hiddenFromGuests` setting: `.env` files,
  keys and certificates, SSH and cloud credentials, `.npmrc`, `.netrc`, `secrets.*`). `.git` is
  always hidden, at any depth, whatever the list says. A pattern without `/` matches a name at any
  depth; matching is case-insensitive on Windows and macOS. For a guest these paths do not exist:
  requests naming them (directly, through `..`, or through a symbolic link) fail with `not_found`,
  and they are removed from directory listings, file lists, text search results, index queries,
  LSP definition and reference targets and rename edits, Git status, `fs.changed` and diagnostics
  events, collaboration, and other participants' open-file presence. In `git.diffRefs` the patch
  of a hidden file is replaced by a marker ([filter](../crates/vc-host/src/share/hidden.rs)).
- **Result filtering.** Every guest-allowed method's result is checked by a test that calls it in
  scope while the owner has private sessions, terminals, other workspaces, and another guest
  ([tests](../crates/vc-host/src/share_hidden_tests.rs)). `pty.list` and `agents.listSessions`
  return shared items only; terminal PIDs, session vendor ids, working directories outside the
  share, the owner's window state, language-server command paths, and Git upstreams that look like
  URLs are removed; `share.participants` shows other guests' names, colours, and open files only.
- **Agents.** A guest request never reaches an agent session that is not an `http-api` adapter,
  under any permission combination; a guest's prompt for such a session is a proposal that runs
  only when the owner sends it (`agents.resolveProposal`, owner-only). Proposals are limited to 20
  pending per guest and 16 KiB each, and are audited. A guest sends directly only on a metered API
  account the owner funded in this share, with `metered_direct`, while the reported spend is below
  the budget, and only when the account reports a price for the model; usage rows record the share
  and guest ([proposals](../crates/vc-host/src/share/proposals.rs)). Tool-permission answers,
  session creation, cancellation, and spending-limit overrides are owner-only.
- **Co-editing.** Shared documents live on the owner's host; guests without `edit` cannot apply
  updates or save. Saves go through the same atomic, conflict-checked write as the editor.
- **Audit.** Guest requests that need a permission, and refused requests, are recorded in the
  share's in-memory audit log (`share.audit`). A guest's `git.commit`, `git.commitAll`,
  `fs.delete` and `agents.send` are also written to the owner's durable audit log with actor
  `guest:<id>`. Guests cannot amend a commit (`amend` must be absent or false in the guest policy)
  or read the audit log.
- **Relay TLS.** The relay client verifies certificates against the system roots. Tests add a
  self-signed CA through a `test-roots` feature that only test builds enable; there is no switch
  that skips verification.
- **Transport.** `Noise_NNpsk0_25519_ChaChaPoly_BLAKE2s` (`snow`), keyed by the invite's 32 random
  bytes; ChaCha20-Poly1305 with implicit nonces, so tampered, truncated, replayed, or reordered
  frames fail authentication and close the channel ([channel](../crates/vc-share/src/secure.rs)).
  Frames are at most 1 MiB; larger messages are chunked. Idle channels close after 60 s.
- **Invites and admission.** An invite admits one guest: it is consumed by the first successful
  handshake and void after expiry (default 30 minutes) or revocation. Invite keys live only in
  host memory in zeroizing buffers and are returned once by `share.createInvite`. After the
  handshake the owner sees the guest's name and a fingerprint of the handshake transcript (the
  guest sees the same fingerprint) and must accept within two minutes. Five failed handshakes in a
  minute pause admission for that share ([acceptor](../crates/vc-share/src/acceptor.rs)).
  Accepted guests receive a resumption key inside the channel; it is valid for five minutes after
  a disconnect.
- **Guest side.** The guest's own host exposes the channel on a loopback WebSocket that requires a
  per-join random token and the same Origin allow-list as the daemon
  ([guest side](../crates/vc-host/src/share/guest_side.rs)).
- **Direct mode** listens on loopback unless the owner passes `allowNonLoopback`.

What a relay can and cannot see: it forwards ciphertext. It cannot read or alter requests, files,
or invite keys. It sees room ids, the ticket id at the start of each handshake, connection times,
frame sizes and timing, and peer IP addresses. TLS (`wss://`) hides these from the network but not
from the relay operator.

Residual risks:

- A guest with `edit` can change files that the host's tools later run: scripts, Git hooks, build
  and editor configuration, package manifests. Review changes before running them.
- Hiding is by name. A secret in a file that no pattern matches is visible; agent transcripts in
  shared sessions show whatever the agent read or printed, including hidden files.
- A guest with `terminal` can type into shared terminals with the host user's privileges.
- An invite is a bearer secret until a join is accepted. Anyone holding it can request to join;
  the owner's approval and the fingerprint comparison are the remaining safeguards.
- Path checks have the same time-of-check/time-of-use window as other file access.
- Relays see metadata, as listed above.

## Audit log

The host keeps an append-only `audit_log` table in `state.db` (migration
[0021](../crates/vc-store/migrations/0021_audit_log.sql)): time, actor (`user`, `host` or
`guest:<id>`), action, subject, decision and a JSON detail. A trigger refuses every `UPDATE`;
rows are removed only by retention. There is no foreign key to sessions, servers or accounts, so a
decision stays when what it was about is deleted. Every detail and subject passes through the
redactor on the way in ([store](../crates/vc-store/src/audit.rs)); secret values are never written,
credential rows record whether a secret was stored or replaced, not the secret; their alias, variable
name and URL come from the account the provider layer accepted, so a refused attempt (for example a key
pasted into the alias) records only the provider.

Written at the point of decision ([host](../crates/vc-host/src/audit.rs)):

- Agent permission answers (`agent.permission`, `allow`/`deny`, with the tool, the request title and
  a bounded summary of its input), in the same transaction that stores the answer. A request the
  host closes because the turn was cancelled, timed out or the host restarted is recorded with
  actor `host`; an answer from the UI with actor `user`. The answer reaches the agent before that
  transaction runs, so if the write fails the agent has the answer and the row is missing.
- Mission plan approval and rejection, merge approval and rejection, acceptance of out-of-scope
  changes, rebuild (worktree and branch removal), discard, delete and the merge into the base
  branch (`mission.*`, `git.worktreeRemove`, `git.merge`), recorded before they take effect; a
  decision that cannot be recorded is not carried out.
- Destructive Git operations (`git.discard`, `git.commitAmend`, `git.worktreeRemove`,
  `git.merge`, and `arena.merge`, recorded as `git.merge` with the arena and contestant), and
  the publishing operations `git.push` (remote, branch, default branch) and `github.prCreate`
  (head, base, title, draft; created through the user's `gh`, whose token the app never reads),
  with `executed` or `failed`. These rows, and the server, credential, metered,
  handoff and owned-process rows below, are written after the operation so they can say how it
  ended. If that write fails the operation has still happened: its own result is returned and the
  missing row is logged as an error.
- Server host-key trust (`trusted_once`, `trusted_and_saved`, with the fingerprint), host-key
  forget, connect and disconnect, remote daemon stop and uninstall, and each daemon's own start
  and stop (`daemon.lifecycle`, actor `host`).
- Credential creation, change and deletion (`credential.*`), metered-account consent
  (`metered.consent`), spending-limit overrides (`metered.limitOverride`), Devin session creation
  after the spend confirmation, handoffs, owned-process stop and restart.
- The agent environment decision (`agent.environment`, actor `host`): the names of the variables
  agent processes did not get and why, and the names an environment profile added. It is written
  when that decision differs from the last one recorded by this host start.

`audit.query` filters by action, actor (`guest` matches every guest), time range, text and session
and pages by id; a time bound that is not RFC 3339 is refused with `invalid_params`. `audit.export`
returns the newest 50,000 matching rows as JSON and says when more matched (`truncated`). The
Audit view downloads the export through the browser (the desktop app saves `blob:` downloads to
the Downloads folder); it is never written into a workspace, because it covers every workspace
and a shared root is readable by Codeshare guests and agents. Retention runs at start and
hourly: rows older than `audit.retentionDays` (default 365, never below 30) and beyond
`audit.maxRows` (default 100,000, never below 10,000) are removed. The host refuses values below
the floors, and the Audit view states them. The Audit view (`audit.open`) is virtualised and
filterable, and each agent conversation lists its own decisions.

Not recorded: the old in-memory Codeshare log is unchanged; edits and other non-destructive
operations; Git checkout (`git switch` without `--discard-changes` refuses to overwrite local
changes, so it never loses work). The app has no force or branch-deletion method other than the
worktree removal and mission cleanup listed above. It publishes only through `git.push` (one
branch, never forced; the remote's default branch, or any branch when the push URL differs
from the URL the default is read from, needs a second confirmation that names it) and
`github.prCreate`. Both are confirmed and recorded.

## Authorisation of destructive operations

`git.discard`, `git.commit` with `amend`, `git.worktreeRemove`, `git.merge`, `arena.merge` and
`missions.finish` with `merge_into_base` need `confirm: true`, which the UI sets only after a dialog
that says what will happen. Without it the host refuses with `invalid_params` and
`details.kind = "confirm_required"` and changes nothing
([Git handlers](../crates/vc-host/src/git.rs), [mission actor](../crates/vc-orchestrator/src/actor.rs)).
This adds to the earlier confirmations (`missions.finish` discard, `missions.delete`,
`missions.rebuildTask`, `arena.cleanup` before a pick, `checkpoints.restore`, `servers.daemonStop`,
`servers.helperUninstall`, `servers.forgetHostKey`, `devin.createSession`, `devin.terminate`,
`agents.deleteAllSessions`). `fs.delete` with `permanent`, `agents.deleteSession`,
`accounts.delete`, `servers.delete`, `memory.clear` and `checkpoints.delete` still take no confirm
parameter: an authenticated daemon client can call them directly.

## Agent environment

Processes started for agents get a filtered environment, defined in one place
([policy](../crates/vc-secrets/src/environment.rs)): agent CLIs and their probes (Claude Code,
Codex, the ACP agents, the Codex account read), mission and arena validation commands, and the
health checks the host runs by itself after an agent turn (`health.runAfterAgentTurn`). A
variable passes when it is on the allowlist (`PATH`, `HOME`, `USER`, `LOGNAME`, `SHELL`, temporary
directories, `LANG`, `LANGUAGE`, `LC_*`, `TZ`, `TERM`, `COLORTERM`, `NO_COLOR`, proxy variables,
CA bundle variables, the XDG base directories and the Windows profile and system variables) or is
one of the variables documented for the CLI being started, and its value contains no secret this
process holds (credentials read from or written to the credential store, the daemon token). Each
adapter carries its own list: Claude Code and claude-agent-acp `ANTHROPIC_*` and `CLAUDE_*`; Codex
and the Codex account read `CODEX_*` and `OPENAI_*`; codex-acp those plus `MODEL_PROVIDER`,
`DEFAULT_AUTH_REQUEST`, `INITIAL_AGENT_MODE`, `NO_BROWSER` and `APP_SERVER_LOGS`; OpenCode
`OPENCODE_*`; Grok Build `GROK_*`, `XAI_API_KEY` and `RUST_LOG`; Devin `WINDSURF_API_KEY`; Cursor
`CURSOR_API_KEY`; Antigravity and custom ACP agents none. So one vendor's key never reaches another
vendor's CLI, and validation commands and automatic health checks, which run agent-written code, get
no vendor variable at all.
Everything else is withheld, including `VISCOSITYD_TOKEN`, `GITHUB_TOKEN`, `SSH_AUTH_SOCK`,
`DBUS_SESSION_BUS_ADDRESS` and AWS variables. The workspace's active environment profile
(`environments.active`) is applied on top as the user wrote it; that is how a user passes, for
example, `SSH_AUTH_SOCK`, or a provider key that OpenCode should read, to agents. A test runs a
stand-in agent that prints its environment and checks that another vendor's key is withheld
([daemon test](../crates/viscosityd/tests/agents.rs)). User terminals, the tasks the user runs
from the Tasks view, health checks the user starts and language servers keep the user's environment. Secrets the host has not
read in this run (a key in the keyring that no request used yet) are not known to the value check;
only their names can withhold them.

## Process ownership and resource limits

Every non-PTY child the host starts through `spawn_tree` (agent turns, ACP agents, validation
commands, tasks, language servers) leads its own process group on Unix and is registered until it
ends ([process](../crates/vc-platform/src/process.rs)). The group is killed with `SIGKILL` when the
child is killed, as soon as the child has exited (so descendants left by a crash or by a cancel
that ended only the leader go with it), and when its handle is dropped. Host shutdown
(`Host::shutdown`: the daemon after its server stops, the desktop app on exit) kills every
registered group and every terminal. Tests start a stand-in agent with a grandchild that ignores
`SIGINT` and `SIGTERM` and check that none survives cancel, a crash of the agent, or the daemon
stopping on `SIGTERM` ([host tests](../crates/vc-host/src/audit_tests.rs),
[daemon test](../crates/viscosityd/tests/agents.rs)). A descendant that starts its own session or
process group escapes this. If the host itself is killed with `SIGKILL`, nothing ends its children
on Unix. On Windows the existing kill-on-close Job object ends each tree when its handle closes or
the host exits.

`orchestrator.maxConcurrentProcesses` (default 4) is now the ceiling on agent processes of the whole
host: turns the user starts take a slot as well as mission and arena turns and validation commands.
A turn the user starts beyond it is refused with `unavailable` and `details.kind = "host_limit"`;
API chats start no process and take none. `host.processRestart` hands the stopped turn's slot to
the new turn, so a mission waiting for a slot cannot take it in between. Reviews started with `review.start` are not counted.

`agents.memoryLimitMiB` (default 0, none) caps each agent process's address space on Linux with
`setrlimit(RLIMIT_AS)` between fork and exec, which needs no privileges. A setting above the hard
limit the host itself runs under (systemd `LimitAS=`, `ulimit -Hv`) is lowered to that limit, since
an unprivileged process cannot raise it. It limits virtual
address space, not resident memory; each descendant inherits the same limit on its own, it is not
a limit on the tree. Node-based CLIs reserve several GiB of address space and fail to start under
a low ceiling. It is not enforced on macOS or Windows, and CPU time is not limited anywhere.

Container isolation is not provided. Agents run with the host account's permissions. What a user
can do today: run the remote daemon under a dedicated restricted account
([REMOTE_SETUP](REMOTE_SETUP.md)), where the `viscosityd.service` user unit adds
`NoNewPrivileges`, `MemoryHigh`/`MemoryMax` and `TasksMax`, and use the agents' own restricted
permission modes.

## Log and output redaction

One redactor ([vc-secrets](../crates/vc-secrets/src/redaction.rs)) removes every secret value the
process holds (see above) and secret-shaped tokens (e-mail addresses, `sk-` keys, JWTs, GitHub,
Slack and AWS access-key formats, `Bearer` values), and in JSON replaces fields whose name says
secret. It is applied to agent output and errors, mission and arena validation output (when older
output was dropped, the cut first line is dropped too, so a secret split there cannot survive), audit details, the
persistent daemon's log file, and every tracing line `viscosityd` writes to stderr. The desktop
app now installs a subscriber in every build that writes to stderr through the same redactor (and
its debug smoke log). Task output, health check output and the SSH connection log are not passed
through it. A secret the process never held and that has no recognised shape is not found.

## Known gaps

- Windows: tests and a desktop self-smoke run on hosted runners and the owner launched the NSIS
  installer once; Credential Manager and the installers' own behaviour are untested. The macOS
  installer was never launched. Builds are unsigned. No OS credential store (Secret Service,
  Keychain, Credential Manager) has been exercised end to end: the round trip is the opt-in test
  `cargo test -p vc-secrets -- --ignored native_keyring`, which fails rather than passes when no
  store is available, and was not run in the development container.
- Agent permission prompts, sandboxing and sign-in of the vendor CLIs were verified live only on
  2026-11-28 (Claude Code and Codex); every later security behaviour that involves an agent was
  verified with stand-in agents ([Known limitations](KNOWN_LIMITATIONS.md)).
- The provider HTTP adapters have passed local conformance tests. Live API providers remain
  untested.
- Share codes can carry crew instructions that reach agents after user review.
  [Share review](../src/features/share/ShareHost.tsx) displays those instructions.
- [Replay exports](../src/features/replay/generator.ts) may contain user messages, tool output,
  paths, and diffs. Redaction recognizes patterns and can miss secrets. Review the HTML
  before sharing it.
- Tokens reach the UI in two places: the browser UI connects to a local daemon with the daemon
  token, and `servers.attach` returns the remote daemon's token so the UI can open its forwarded
  WebSocket. Provider keys and SSH secrets do not.


## Reporting

Open a private report to the repository owner. Include the affected version, relevant platform,
and steps to reproduce. Remove secrets and private project data from the report.

## Dependency audit

`npm run audit:deps` ([script](../scripts/audit-deps.mjs)) runs `npm audit` over every package in
the lockfile and `cargo audit`; it is a step of `npm run check` and of CI, which installs
cargo-audit first. It fails on any reported npm vulnerability and on cargo-audit's exit status,
which counts vulnerabilities, not unmaintained or yanked warnings. When cargo-audit is not
installed it prints that the Rust check did not run; that fails in CI and is reported, not passed,
locally.

On 2026-12-01 `npm audit` reported one critical advisory: cross-spawn 7.0.6 (GHSA-ghv9-86vm-4v8m,
a development dependency through ESLint); the lockfile now pins 7.1.2 and `npm audit` reports none.
cargo-audit was not installed on that machine, so the Rust half did not run.

### Earlier run, 2026-11-28

`npm audit --omit=dev` and `npm audit` each reported zero vulnerabilities.
`cargo audit` reported nine warnings before and after review. It reported no vulnerability
errors. These advisories are maintenance or soundness warnings, without severity scores in
the audit output:

| Advisory | Affected locked crate | Warning |
| --- | --- | --- |
| RUSTSEC-2026-0543 | chrono 0.4.45 | unmaintained |
| RUSTSEC-2024-0370 | proc-macro-error 1.0.4 | unmaintained |
| RUSTSEC-2026-0371 | zbus_names 3.0.0, 4.3.5 | unmaintained |
| RUSTSEC-2026-0370 | zvariant 4.2.0, 5.15.1 | unmaintained |
| RUSTSEC-2026-0372 | zvariant_derive 4.2.0, 5.15.1 | unmaintained |
| RUSTSEC-2024-0429 | glib 0.18.5 | unsound |

The unmaintained entries have no fixed upgrade in the advisory database. The
`glib::VariantStrIter` advisory is fixed in glib 0.20, but the GTK dependency in the Tauri
2 build requires glib 0.18. A dry-run update to 0.20.0 confirmed the dependency conflict.
No lockfile advisory was suppressed. Cargo deny was outside this audit run.

## SSH connections

The [SSH transport](../crates/vc-ssh/src/transport.rs) uses a Rust SSH client, verifies the server
key before authentication, and passes remote command arguments through POSIX quoting. The
[known-hosts handling](../crates/vc-ssh/src/host_keys.rs) reads the user’s OpenSSH known_hosts
file without modifying it. Remember and forget operate on Viscosity Code’s profile file.
Passwords, key passphrases, and private keys remain with the local client.
A helper installation uploads the executable and its version stamp. It does not copy provider
credentials. Both the remote listener and the local forward bind to loopback, and the token is
returned only through the authenticated attach RPC. A server profile selects the helper's
lifetime. In `session` mode each attach passes a new in-memory token to the helper on stdin and
the helper exits when its SSH stdin closes. In `persistent` mode the helper runs detached (under
the `viscosityd.service` user unit when the server has one) and keeps running when the
connection closes; it writes its token and `daemon.json` (port, pid, protocol version, instance
id) with mode 0600 in its data directory, and attach reads both over the SSH session. Only an
explicit stop or an uninstall ends it. A lock on the data directory refuses a second daemon;
the one exception is a session helper replacing an older session helper, whose pid it takes
from the lock file that only the lock holder writes. Stop and uninstall signal the persistent
daemon only after its recorded port answered `host.hello` with the recorded instance id. Where
sshd forbids the forwarded connection that would ask the port, they signal it only when the
kernel's lock table shows the recorded pid holding the data-directory lock and the lock file
names that pid as a persistent daemon; any other process with that pid is left alone.
An SSH password is asked for each connection and handed to that connection attempt only: it is
not written to the profile, the database or a log, the UI drops it once submitted, and a
password profile is therefore never reconnected automatically.
The user unit the helper installer writes (`packaging/server/viscosityd.service`) sets
`NoNewPrivileges` and memory and task ceilings; the installer adds only allowed origins made
of URL characters to its `ExecStart` line and refuses any other. The installer never runs
`sudo`; enabling lingering and creating a restricted account are the administrator's steps in
[REMOTE_SETUP](REMOTE_SETUP.md).
The persistent daemon's log (`daemon.log` in its data directory, mode 0600, at most 1 MiB plus
one previous file) passes through the same pattern redaction as agent output before it is
written. `host.processStop` and `host.processRestart` act only on a pid the host itself started
and still owns, through the subsystem that owns it; any other pid is refused with
`permission_denied` and nothing is signalled. `<data_dir>/daemon.path` (written by the helper
before a unit start, mode 0600 in the 0700 data directory) only ever adds absolute directories
to the end of the daemon's PATH and never an empty entry; it is trusted like the token file
beside it.
