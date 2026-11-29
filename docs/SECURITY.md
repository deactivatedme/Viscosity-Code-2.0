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
with Unix mode 0600 unless a sufficiently long token is supplied in the environment.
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
credentials. Each attach passes a new in-memory token to the helper on stdin and returns it
only through the authenticated attach RPC. Both the remote listener and the local forward bind
to loopback. The helper exits when its SSH stdin closes.
