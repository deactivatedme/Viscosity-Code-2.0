# Viscosity Code 2.0 — rules for contributors and agents

A Tauri 2 desktop IDE: Rust host (`crates/`), thin Tauri shell (`src-tauri/`), React + TypeScript UI
(`src/`). Read `docs/ARCHITECTURE.md` before changing structure (§12.2 holds the contracts of the
remote-first, multi-agent work); `docs/IMPLEMENTATION_CHECKLIST.md` records the status of every
requirement with its evidence and `docs/ROADMAP.md` the milestones; `docs/INTEGRATIONS.md` holds
provider boundaries; `docs/KNOWN_LIMITATIONS.md` what does not work or was never verified.
`docs/TESTING.md` explains every test tier and opt-in run; `docs/CONFIGURATION.md` every setting.

This is a greenfield codebase. Do not copy code, assets, schemas, or UI from any earlier Viscosity
Code / Poracode build, including the one installed on this machine under `~/.local/share` and the
data in `~/.viscositycode*`. Never read, modify, or stop those; they are unrelated and in use.

## Commands

- Toolchain: Rust (pinned in `rust-toolchain.toml`), Node 26 LTS with npm. Run `. ~/.cargo/env` and
  put `~/.local/node/bin` on `PATH` in non-login shells.
- Rust: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`,
  `cargo test --workspace`.
- UI: `npm run typecheck`, `npm run lint`, `npm test` (Vitest), `npm run build`.
- End to end: `npm run e2e` (Playwright; starts `viscosityd` and the UI itself). Run it only on an
  otherwise idle machine. In the development container use the local config that points at the
  preinstalled browser (`docs/TESTING.md`).
- Process launches: `node scripts/check-process-launches.mjs`. Dependency audit: `npm run audit:deps`
  (needs `cargo-audit`).
- Everything: `npm run check` (all of the above except e2e).
- Opt-in tests (real vendor CLIs, real language servers, OS credential store) are `#[ignore]`d;
  their commands are in `docs/TESTING.md`. Measurements: `node scripts/measure-performance.mjs`
  against a release `viscosityd`.
- Set `CARGO_INCREMENTAL=0` when disk is short.
- Regenerate TypeScript protocol types after changing `crates/vc-protocol`:
  `cargo test -p vc-protocol` and commit the result in `src/protocol/generated/`.

## Invariants

- **One backend surface.** Every capability is a method on `vc-host::Host`, declared in
  `vc-protocol`, listed in `crates/vc-protocol/methods.json`, and typed in
  `src/protocol/methods.ts`. The UI reaches the system only through `HostConnection`. The Tauri
  shell contains no business logic. Anything that works in the desktop app must work through
  `viscosityd` too.
- **Errors are a contract.** Handlers return `RpcError` with a code from the closed `ErrorCode`
  enum. The UI branches on codes. Never swallow an error; never `unwrap`/`expect` outside tests.
- **Nothing fake.** No placeholder data, no simulated progress, no control without behaviour. If a
  value is not known, show "Unavailable". A view that is not implemented is not shown.
- **Paths go through `PathPolicy`.** No file access outside registered workspace roots.
- **No shell interpolation.** Spawn processes from argument vectors only.
- **No secrets at rest outside the OS credential store**, none in logs, none in the repository.
- **User work is never discarded silently.** Atomic writes, conflict checks, deletes go to trash.
- **Tokens only.** Component CSS uses `--vc-*` tokens from `src/design/tokens.css`; colours come
  from theme JSON. Do not change token or theme values without the lead's sign-off; propose new
  tokens in your report instead.
- **Commands.** Every user action is a registered command; buttons, menus, palette, and
  keybindings invoke commands.
- **Persisted formats are versioned.** A schema change is a new numbered migration with an upgrade
  test that writes rows at the earlier version and reads them back; never edit an applied
  migration. A wire change that breaks old clients bumps `PROTOCOL_VERSION`; prefer additive
  fields (`#[serde(default)]`). A new method is registered in `methods.json`, `ordering.json`,
  `guest-policy.json`, `src/protocol/methods.ts` and the ARCHITECTURE ordering table (tests check).
- **Decisions are audited where they are made.** Permission answers, destructive Git, merges,
  daemon lifecycle, handoffs, metered consent and credentials (by name only) write an
  `audit_log` row at the point of decision, redacted on the way in.
- **Destructive operations need `confirm` at the host**, not only a dialog in the UI. Stopping a
  persistent remote daemon is always an explicit action; nothing replaces a running daemon.
- **Agent processes are contained.** They get their environment from the one policy in
  `vc_secrets::environment`, run in their own process group (killed as a group), and count
  against `orchestrator.maxConcurrentProcesses`. Logs go through `vc_secrets::scrub`.
- **Tests never pass without running.** A test that needs something outside the repository is
  `#[ignore = "<what>; opt in: <command>"]` (Rust) or `test.skip(condition, reason)` (Playwright)
  and fails when opted in without it. Agents in tests are stand-in executables reached through
  the user-facing settings; a stand-in is never described as a live integration.
- **Docs describe only what the code does.** Status words are Implemented, Partial, Blocked,
  Unverified; performance figures come from a script run on a named machine.

## Conventions

- Rust edition 2024; `thiserror` for library errors; `tracing` for logs; async on Tokio; blocking
  file and SQLite work goes through `spawn_blocking`.
- TypeScript strict; no `any`; one `zustand` store per feature; CSS Modules next to components.
- Keep files focused: split a module when it grows a second responsibility.
- Tests ship with the change. Rust tests use temp dirs and never touch the real profile.
- Scratch output (screenshots, logs, dumps) goes in `tmp/` (gitignored).
- Commits are made by the lead only. Do not commit, push, or change git config.

## Done means

The behaviour works, the checks named in the task ran and their real output is reported (including
failures and anything not run), and the report lists changed files and any deviation from the brief.

## How packages are verified

Work arrives in packages. Each one is implemented, then reviewed against the code by someone who
did not write it, repaired, and confirmed; every step writes a JSON report (summary, changed
files, checks with their real output, not done, unverified, open minor items) that the lead keeps
outside the repository. A package is committed by the lead only after its confirmation passes:
`cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`,
`cargo test --workspace --no-fail-fast`, `npm run typecheck`, `npm run lint`, `npm test`, and
the full Playwright suite on an idle machine. The counts of the last full run are recorded in
`docs/IMPLEMENTATION_CHECKLIST.md`. Open items a review leaves are fixed with a test or recorded in
`docs/KNOWN_LIMITATIONS.md`; none is dropped.
