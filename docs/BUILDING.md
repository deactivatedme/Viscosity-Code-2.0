# Build Viscosity Code

This page covers development setup and building. Running the tests is in [Testing](TESTING.md),
configuration in [Configuration](CONFIGURATION.md).

## Development setup

Install Rust with `rustup` (the toolchain in `rust-toolchain.toml` is picked up automatically),
Node 26 with npm, Git and Python 3 (stand-in agents in tests), then the platform prerequisites in
the table below.

```sh
# Ubuntu
sudo bash scripts/ci-linux-deps.sh test     # build and test packages, including openssh-server
git clone <repository> && cd viscosity-code-2.0
npm ci
npm run dev                                 # UI on http://localhost:1420 (needs a host, below)
npm run tauri dev                           # the desktop app with its own host
```

```sh
# macOS
xcode-select --install
npm ci
npm run tauri dev
```

```powershell
# Windows (PowerShell), after Visual Studio Build Tools and WebView2
npm ci
npm run tauri dev
```

To drive the UI in a browser against a separate host, build and start `viscosityd` with the
browser origin allowed and open the URL with the host fragment (see the README, "Loopback host"):

```sh
cargo build -p viscosityd
target/debug/viscosityd --allow-origin http://localhost:1420 --root "$PWD"
```

In non-login shells on the development machine run `. ~/.cargo/env` first. Use
`CARGO_INCREMENTAL=0` when disk space is short: the incremental cache under
`target/debug/incremental` grows by gigabytes. Before handing work over, run the checks listed in
[AGENTS.md](../AGENTS.md#commands).

## Build installers

Run `npm ci` at the repository root with Node 26. Use the Rust toolchain pinned in
[`rust-toolchain.toml`](../rust-toolchain.toml). The [Tauri prerequisites](https://v2.tauri.app/start/prerequisites/)
document native build tools.

| Platform | Prerequisites and artifacts |
| --- | --- |
| Linux | Rust, a C compiler, pkg-config, WebKitGTK 4.1, libxdo, OpenSSL, D-Bus, Ayatana AppIndicator, and librsvg development headers. For Debian/Ubuntu install `build-essential pkg-config libwebkit2gtk-4.1-dev libxdo-dev libssl-dev libdbus-1-dev libayatana-appindicator3-dev librsvg2-dev`. AppImage assembly also uses `patchelf` and may need the FUSE 2 runtime (`libfuse2` on Ubuntu 22.04, `libfuse2t64` on Ubuntu 24.04). |
| Windows | Rust MSVC toolchain, Visual Studio Build Tools with Desktop development with C++, Node 26, and the WebView2 runtime. Enable the Windows VBSCRIPT feature if the WiX MSI build requires it. The NSIS installer is configured for per-user installation and a Start Menu shortcut. The installers are unsigned and may trigger SmartScreen. |
| macOS | Xcode Command Line Tools (`xcode-select --install`), Rust, and Node 26. The workflow is configured for an unsigned DMG. |

Run `npm run dist` to build the frontend and the Tauri release bundles for the current OS.
Look in `target/release/bundle/deb` and `appimage` on Linux, `nsis` and `msi` on Windows, or `dmg`
on macOS. The build downloads platform packaging tools when needed.
`npm run dist -- --bundles deb` builds only the Debian package on Linux.

What has run on Windows: `cargo test --workspace` (ConPTY terminal, path policy, worktree
matching, npm shim launching), the type check and Vitest on a GitHub-hosted Windows runner (CI job
`windows`), a desktop self-smoke on a hosted runner (job `windows-ui`), and one installation and
launch of the NSIS installer by the owner on 2026-11-28 ([Roadmap](ROADMAP.md), Phase 7). What has
not: the scripted agent, mission, arena and review tests (Unix-only), real agent CLIs, Credential
Manager, notifications and the installers' own behaviour beyond that one launch. The macOS DMG is
built and has never been launched; the CI job `macos` added for tests has never been observed
running ([Known limitations](KNOWN_LIMITATIONS.md)).
The installer workflow uploads unsigned workflow artifacts.
It does not create or publish a GitHub Release. If signing is added later, configure it in a
protected GitHub Actions environment and map the secret values to the signing steps in
[`.github/workflows/release.yml`](../.github/workflows/release.yml). See
[Tauri signing for Windows](https://v2.tauri.app/distribute/sign/windows/) and
[Tauri signing for macOS](https://v2.tauri.app/distribute/sign/macos/).

Release builds exclude personal wallpapers by default. To make a separate Linux Debian build
with them, run `VITE_BUNDLE_PERSONAL_WALLPAPERS=1 npm run dist -- --bundles deb`. Tauri writes
to the same Debian output directory. Keep the personal artifact separately, then run the standard
build again without the flag. These are third-party images. Distribute the personal build only
when you have the rights to distribute the artwork.

## Test without installing

On Linux, install `tauri-driver`, WebKitWebDriver (Ubuntu package `webkit2gtk-driver`), Xvfb,
and D-Bus session tools. Run `npm run e2e:desktop` for a debug build, or:

```sh
dpkg-deb --info "target/release/bundle/deb/Viscosity Code_2.0.0-alpha.1_amd64.deb"
dpkg-deb --contents "target/release/bundle/deb/Viscosity Code_2.0.0-alpha.1_amd64.deb"
scratch=$(mktemp -d)
dpkg-deb -x "target/release/bundle/deb/Viscosity Code_2.0.0-alpha.1_amd64.deb" "$scratch"
VISCOSITY_DESKTOP_BINARY="$scratch/usr/bin/viscosity-code" bash e2e-desktop/run.sh
bash scripts/desktop-smoke.sh "$scratch/usr/bin/viscosity-code"
rm -r -- "$scratch"
```

For a separate loopback host, run `cargo build --release -p viscosityd`. The executable is
`target/release/viscosityd` (add `.exe` on Windows). The desktop app uploads the Linux x86-64
build to a server only after the user confirms **Install Helper**, so installers for every
platform carry that build as a helper resource: `npm run dist` builds it on Linux x86-64, and
elsewhere bundles the prebuilt file named by `VISCOSITY_HELPER_LINUX_X64`. It refuses a file
that is not a Linux x86-64 program or whose SHA-256 differs from
`VISCOSITY_HELPER_LINUX_X64_SHA256` when that is set. Without a helper the build still works
and says in the server view that it cannot install one. The release workflow builds the helper
in a Linux job and passes it to all three installer jobs; that workflow change has not been
run. [Remote server setup](REMOTE_SETUP.md) covers the server side.

The Linux SSH integration tests and browser suite require OpenSSH server and client tools
(`openssh-server`, `openssh-client`) and an existing `/run/sshd` directory. Fixtures start their own
unprivileged listener on a high IPv4 loopback port with temporary keys, config and home.


Linux Playwright uses Python 3 and local Git for its stand-in agent and repository fixtures.
Claude Code is only required for the opt-in live agent test. The real TypeScript LSP test needs
`typescript-language-server` and TypeScript 6 (`npm install -g typescript-language-server typescript@6`).
Without the server, Playwright reports that test as skipped. The remote tests likewise report
a skip when optional OpenSSH binaries are absent. CI installs both to exercise those paths.

### Desktop UI smoke

Set `VISCOSITY_DATA_DIR` to override the desktop host's storage directory. This
does not change where WebView2 stores its browser profile.

The display-driven smoke uses a debug build and an isolated desktop. On Linux,
install the UI dependencies with `sudo bash scripts/ci-linux-deps.sh ui`, build
with `npm run build` and `cargo build -p viscosity-code-desktop --features custom-protocol`,
then run:

```sh
VC_SMOKE_ARTIFACTS=tmp/ci-desktop xvfb-run -a -s '-screen 0 1280x800x24' \
  dbus-run-session -- node e2e-desktop/self-smoke.mjs
```

Windows CI invokes the same scenario with native window capture. The test-only
`VISCOSITY_UI_SMOKE` environment variable points to its JSON plan. A debug
desktop build reads that file at startup and exposes it in the hello response.
Each state captures a diagnostic `.ready` file before interaction and pauses
until the harness writes its corresponding `.done` file. Editor, terminal and
chat interactions also produce an `-after` capture. A failed state is recorded
in the diagnostics and the plan continues. The harness returns a failure after
collecting the remaining states. Set `VC_SMOKE_INJECT_FAILURE=1` to exercise
this behaviour with an intentional editor-state timeout. Release builds ignore
this switch. The test runner uses a fresh host data directory and the launcher
supports the Windows fixture agent through an npm-format command shim.

Windows CI separately checks EdgeDriver attachment and retains the driver logs
and diagnostic results for the default and explicit WebView2 profile attempts.
The screenshot scenario completes independently of this optional check.
