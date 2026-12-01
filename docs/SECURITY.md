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
those tools. The app does not read CLI credential files. CLI output redaction is pattern-based.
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
  share's in-memory audit log (`share.audit`).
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

## Known gaps

- Windows installers and Windows-specific behavior are unverified. The macOS installer is also
  unverified. Builds are unsigned. The Linux native Secret Service key storage path has not
  been exercised end to end.
- The provider HTTP adapters have passed local conformance tests. Live API providers remain
  untested.
- Share codes can carry crew instructions that reach agents after user review.
  [Share review](../src/features/share/ShareHost.tsx) displays those instructions.
- [Replay exports](../src/features/replay/generator.ts) may contain user messages, tool output,
  paths, and diffs. Redaction recognizes patterns and can miss secrets. Review the HTML
  before sharing it.


## Reporting

Open a private report to the repository owner. Include the affected version, relevant platform,
and steps to reproduce. Remove secrets and private project data from the report.

## Dependency audit, 2026-11-28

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
