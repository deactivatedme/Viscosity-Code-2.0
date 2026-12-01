<p align="center"><img src="docs/assets/logo.svg" width="96" alt="Viscosity Code"></p>

# Viscosity Code

Viscosity Code is a local desktop code editor with a terminal, Git tools, and a common interface for supported coding agents. The desktop app runs its host in-process. The separate `viscosityd` executable offers the same RPC interface on loopback.

## Features and verification

The [roadmap](docs/ROADMAP.md) is the project status record. Linux is the platform used for development and verification.

| Area | Features | Verification |
| --- | --- | --- |
| Workspace | Folder explorer, editing, split tabs, recovery, search and replace, Markdown and image previews | Verified on Linux with automated tests. Opening, editing, saving, terminal use, and restore also verified in the Linux desktop app. |
| Terminal | Local shells, splits, resize, interrupt, and reattach after UI reload | Verified on Linux. Windows shell detection and ConPTY untested. |
| Git | Status, diffs, staging, commits, branches, and managed worktrees | Verified on Linux using temporary repositories and browser tests. |
| Agents | ACP first: Claude Code, Codex, Cursor, Devin, Antigravity, and your own ACP agents, each listed once by product name | Claude Code and Codex over ACP verified live on Linux for text, file creation, and session resume. A missing npm adapter shows "Adapter not installed" with an Install action that runs `npm install -g …` in a visible terminal; it never falls back to the CLI integration. |
| Agents | Optional direct CLI integrations, "Claude Code (CLI)" and "Codex (CLI)" (Settings → Agents → Show CLI integrations, off by default) | These report token usage (Claude Code also its rate limits). Codex plan limits are read separately through `codex app-server` for a ChatGPT sign-in, tested only against a scripted stand-in. Over ACP only OpenCode and Grok Build report usage. Claude Code file creation, resume, and permission handling passed on Linux. Codex text turns passed. Codex file creation was verified with full access because the workspace-write sandbox did not start on this host. |
| Agents | Devin over ACP | ACP initialization and session creation verified on Linux. Devin required sign-in when prompted. File creation and resume remain unverified. |
| Agents | OpenCode and Grok Build over ACP (`opencode acp`, `grok agent --no-leader stdio`) | Written from the vendors' repositories and tested against scripted stand-ins only. No OpenCode or Grok binary has been run with this app, so a live turn is unverified. Sign-in stays with each tool's own CLI. |
| Agents | Cursor and Antigravity over ACP | The real Cursor CLI initialized and created a session, then required a payment method. The real Antigravity CLI initialized and returned an authentication-required error. Full turns are unverified. Scripted ACP integration tests passed. |
| Provider accounts | Chat adapters, usage history, routing, and handoffs | Verified with local conformance servers. Live providers and the OS credential-store path are unverified. |
| Missions | Saved crews, managed worktrees, validation, review, and merge approvals | Verified on Linux, including a live Claude Code and Codex run in a disposable repository. |
| Appearance | Monochrome default: Mono Light and Mono Dark follow the system colour scheme (Clay, Clay Dark, Ink, Paper, and Femboy remain available); chat-first layout with an optional IDE layout; one shared popover, menu, and select design; keybindings, wallpapers, Femboy Mode and voice packs | Verified on Linux in Playwright. The Linux desktop acceptance test uses the default chat layout. Standard distribution builds exclude personal wallpapers. |
| Window | Custom title bar: sidebar toggle, search-or-command button, and our own Minimize / Maximize / Close on a frameless window (Windows, Linux); macOS keeps its native traffic lights over an overlay title bar | Maximize, restore, and close through the title bar verified in the Linux desktop app under a window manager. Windows edge resizing, Snap, and rounded corners are unverified on real Windows; macOS is unverified. |
| Language servers | Diagnostics, completion, hover, signature help, navigation, references, rename, formatting, document symbols, Problems and Output | Fake-server protocol tests passed. rust-analyzer 1.100.1 and TypeScript Language Server 6.1.0 were tested live on Linux, with a TypeScript Playwright test. pyright, gopls, and clangd are unverified. |
| Environment tools | Profiles, task execution, project health and shareable mission workflows | Verified on Linux with validation tests and Playwright. Workflow browser tests use stand-in agents. |
| Checkpoints and timeline | Independent shadow repositories, selective restore, and filterable recorded activity | Verified on Linux with Rust and Playwright. Checkpoints exclude symbolic links and nested Git repositories. |
| Shadow Review and Model Arena | Independent review, isolated contestants and counts-only scoreboard | Shadow Review verified with stand-ins. Arena passed stand-in and browser tests. The roadmap records a partial live Arena run in which Codex passed validation and Claude did not complete. |
| Remote Development Hub | SSH, terminal and port forwarding, remote editing and terminal via helper | Verified on Linux x86-64 over loopback OpenSSH and in Playwright. A separate remote machine, WebKit attachment, password authentication, and the Windows SSH agent pipe remain unverified. |
| Project Intelligence | Local symbol index, static dependency map, relevant-file suggestions, and optional project memory | Verified on Linux with index and memory tests and a TypeScript fixture in Playwright. |
| Extensions | Declarative manifests for themes, voices, workflows, shortcuts, and commands | Verified on Linux with manifest validation and Playwright installation, invocation, and disable coverage. API v1 has no code runtime. |
| Codeshare | Live sessions in your workspace for up to three guests: end-to-end encrypted direct or relay transport, invites with owner approval, co-editing with cursors and presence, shared agent sessions with owner-approved proposals, funded API budgets, shared terminals, chat, and files hidden from guests | Verified on Linux with Rust tests (policy, hidden files, result filtering, transport, real `viscosityd` and `viscosity-relay` processes, `wss://` with a test CA, CRDT convergence, proposals and budgets) and two-browser Playwright tests through the real relay. Windows and macOS, a relay on another machine, and live API providers are unverified. |
| Sharing and extras | Share codes, custom voices, Theme Studio, HTML replay, stats cards, and notifications | Verified with Linux unit and browser tests. Native notification clicks remain unverified. |

## Install

- **Linux:** Obtain the `.deb` from the project owner or build it locally. On Debian-based systems, install the file with `sudo apt install "./Viscosity Code_2.0.0-alpha.1_amd64.deb"`, adjusting the filename to match the artifact. The Linux package was checked on Ubuntu 24.04. See [Building](docs/BUILDING.md) for runtime dependencies and [Performance](docs/PERFORMANCE.md) for the measured build.
- **Windows and macOS:** The [installer workflow](.github/workflows/release.yml) is configured to upload NSIS/MSI and DMG artifacts once it runs successfully. These installers and platform-specific behavior are unverified. The workflow only uploads artifacts to its own run.

Git is needed for Source Control and Missions. Terminal features use an installed shell. Agents run over ACP: Claude Code and Codex need their ACP adapters (`npm install -g @agentclientprotocol/claude-agent-acp` or `@agentclientprotocol/codex-acp`, which needs Node.js) and a signed-in vendor CLI. The optional CLI integrations require that tool to be installed and signed in through its own CLI.

## Build from source

Use the Rust toolchain in [rust-toolchain.toml](rust-toolchain.toml) and Node 26. Install the system prerequisites for [Linux, Windows, or macOS](docs/BUILDING.md) on the platform where you want to build.

```sh
npm ci
npm run dist
```

Installers are under `target/release/bundle/`. Use `npm run tauri -- dev` for development. Windows requires the Rust MSVC toolchain and WebView2. macOS requires Xcode Command Line Tools. Linux requires WebKitGTK 4.1 and the packages listed in [Building](docs/BUILDING.md).

## First run

Open a project with **Open Folder** or run `viscosity-code <folder>`. Open the terminal with the terminal toggle in the command palette. In Agents, check the status of the CLI you want to use. Install that CLI and sign in through its own commands if needed. API accounts are configured in the Subscription Stack and may incur metered charges.

Femboy Mode is an opt-in appearance preset with pink themes, petals, a UI voice, and default agent instructions. You can add personal wallpapers under `personal-assets/backgrounds/…`. That folder is git-ignored. Release builds include that artwork only if you set `VITE_BUNDLE_PERSONAL_WALLPAPERS=1`; only distribute it when you have the rights.

Share codes are compact text exports of themes, voices, crews, keybindings, workflows, or packs of these items. Paste a code in Settings → Share and review the contents before importing. Read any imported crew instructions before using the crew, since its instructions reach agents.

## Loopback host

Build the separate daemon with `cargo build --release -p viscosityd`. Start it with `target/release/viscosityd` (append `.exe` on Windows). Run `viscosityd --help` for its options.

| Flag | Effect |
| --- | --- |
| `--port <PORT>` | Bind a port on IPv4 loopback. The default, 0, lets the OS choose. |
| `--data-dir <PATH>` | Override the platform data directory for the daemon. |
| `--root <PATH>` | Allow workspaces under this directory. Repeat to allow multiple roots. Omitting it allows any directory accessible to the host user. |
| `--allow-origin <ORIGIN>` | Allow this browser origin. Repeat as needed. |
| `--token-stdin` | Read the authentication token from a newline-terminated stdin line and shut down when stdin closes. Used for SSH attachments. |
| `--helper-binary <PATH>` | Supply a matching local helper executable for explicit server installations from a daemon host. |
| `--token-file <PATH>` | Choose the token file path. A `VISCOSITYD_TOKEN` value of at least 32 characters supplies the token instead. |
| `--insecure-memory-secrets` | Development/test option for in-memory API credentials. They disappear when the daemon exits. |

The daemon prints its chosen loopback port and token-file location when it starts. Keep the token private. A browser UI served from an allowed origin connects through a URL fragment of the form `#host=ws://127.0.0.1:PORT/rpc&token=TOKEN`.

## Remote workspaces

Use **Remote Servers** to add a profile, verify the server key, and open a terminal or a loopback
forward. Editing uses the optional Linux x86-64 helper. **Install Helper** places the executable at
`~/.viscosity-code/bin/viscosityd-<version>` and writes `~/.viscosity-code/bin/version`.
**Open Remote Workspace** starts it over SSH and opens its workspace in the same UI.
The helper keeps its profile in `~/.viscosity-code/daemon`.

## Data and privacy

Settings → Privacy shows the actual host data directory. Defaults are:

| Platform | Desktop | Daemon |
| --- | --- | --- |
| Linux | `${XDG_DATA_HOME:-$HOME/.local/share}/com.viscosity.code` | `${XDG_DATA_HOME:-$HOME/.local/share}/viscosity-code/daemon` |
| Windows | `%APPDATA%\com.viscosity.code` | `%APPDATA%\viscosity-code\daemon` |
| macOS | `~/Library/Application Support/com.viscosity.code` | `~/Library/Application Support/viscosity-code/daemon` |

The directory holds SQLite state, workspace recovery buffers, agent sessions, usage and account metadata, imported backgrounds, managed worktrees, derived project indexes, and installed extensions. Stored provider API keys live in the OS credential store. The app's Privacy buttons clear usage, agent sessions, or remembered workspaces. Clearing remembered workspaces also clears their stored settings, layouts, recovery buffers, sessions, and missions.

To remove the whole profile, delete provider accounts in the app first to remove their OS-store entries, quit the desktop app and daemon, and remove the relevant data directory. Review any managed worktrees in that directory first. Exports and project files in your own workspaces remain there.

## Documentation

[Architecture](docs/ARCHITECTURE.md) · [Integrations](docs/INTEGRATIONS.md) · [Roadmap](docs/ROADMAP.md) · [Remote server setup](docs/REMOTE_SETUP.md) · [Security](docs/SECURITY.md) · [Themes](docs/THEMES.md) · [Extensions](docs/EXTENSIONS.md) · [Building](docs/BUILDING.md) · [Performance](docs/PERFORMANCE.md) · [Release checklist](docs/RELEASE_CHECKLIST.md)

## Licence

The owner has not chosen a licence for this repository yet.
