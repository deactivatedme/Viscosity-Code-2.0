# Viscosity Code 2.0 — rules for contributors and agents

A Tauri 2 desktop IDE: Rust host (`crates/`), thin Tauri shell (`src-tauri/`), React + TypeScript UI
(`src/`). Read `docs/ARCHITECTURE.md` before changing structure; `docs/ROADMAP.md` records what
exists and what was verified; `docs/INTEGRATIONS.md` holds provider boundaries.

This is a greenfield codebase. Do not copy code, assets, schemas, or UI from any earlier Viscosity
Code / Poracode build, including the one installed on this machine under `~/.local/share` and the
data in `~/.viscositycode*`. Never read, modify, or stop those; they are unrelated and in use.

## Commands

- Toolchain: Rust (pinned in `rust-toolchain.toml`), Node 26 LTS with npm. Run `. ~/.cargo/env` and
  put `~/.local/node/bin` on `PATH` in non-login shells.
- Rust: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`,
  `cargo test --workspace`.
- UI: `npm run typecheck`, `npm run lint`, `npm test` (Vitest), `npm run build`.
- End to end: `npm run e2e` (Playwright; starts `viscosityd` and the UI itself).
- Everything: `npm run check` (all of the above except e2e).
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
- **Persisted formats are versioned.** A schema change is a new numbered migration; never edit an
  applied migration. A wire change that breaks old clients bumps `PROTOCOL_VERSION`.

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
