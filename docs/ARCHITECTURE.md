# Viscosity Code 2.0 — Architecture

Status: living document. It describes the code in this repository. §12.2 holds the contracts of
the remote-first, multi-agent work (owner brief of 2026-11-30) and is the newer text wherever an
older section touches the same subject; the older sections point to it.
`docs/IMPLEMENTATION_CHECKLIST.md` records what exists and how it was verified, `docs/ROADMAP.md`
the milestones, `docs/KNOWN_LIMITATIONS.md` what does not work or was never verified.

## 0. Audit of the starting point

Viscosity Code 2.0 is a greenfield codebase by owner decision (2026-11-28). Nothing from the earlier
2.0.x application or the engine it was derived from is reused: no source, assets, schemas, protocol,
or visual design. There is therefore no inherited technical debt, and no inherited functionality.
Everything listed as working in the roadmap was written and tested in this repository.

## 1. Shape of the system

```
┌────────────────────────── Desktop app (Tauri 2) ──────────────────────────┐
│  WebView: React + TypeScript UI (src/)                                     │
│     └─ HostConnection (typed RPC + events)                                 │
│            │ tauri invoke("rpc") / "host-event"                            │
│  src-tauri (thin shell): window, native dialogs, forwards RPC ─────────┐   │
└────────────────────────────────────────────────────────────────────────┼───┘
                                                                         ▼
                                   ┌───────────── vc-host::Host ─────────────┐
   viscosityd (same Host, exposed  │ dispatcher (method → typed handler)      │
   on a localhost WebSocket; used  │ event bus (broadcast)                    │
   for remote machines and for     │ services: store · fs · search · pty ·    │
   browser-driven end-to-end tests)│ git · secrets · providers · agents ·     │
            ▲                      │ ssh · index · checkpoints …              │
            └──────────────────────┴──────────────────────────────────────────┘
```

One rule shapes everything: **every backend capability is a method on `vc-host::Host`, addressed by a
versioned, transport-independent RPC protocol.** The desktop shell and the `viscosityd` daemon are two
transports over the same dispatcher. Consequences:

- Local and remote workspaces expose the same capabilities by construction (directive §16): a remote
  workspace is a `HostConnection` whose transport is a WebSocket tunnelled through SSH to a
  `viscosityd` running on the server.
- The UI never talks to a provider, process, file, or socket directly. It only issues RPC calls.
- End-to-end tests drive the real UI in a browser against a real `viscosityd`. No mocked backend.

### Repository layout

| Path | Role |
| --- | --- |
| `src/` | React + TypeScript UI. `host/` (connection), `protocol/` (generated types + method map), `design/` (tokens, themes, primitives), `shell/` (layout, rail, status bar, palette, keybindings), `features/*` (explorer, editor, terminal, search, settings, …) |
| `src-tauri/` | Tauri 2 shell. Owns the window, native dialogs, and one `rpc` command. No business logic. |
| `crates/vc-protocol` | Wire types, error contract, protocol version. Source of truth for generated TypeScript. |
| `crates/vc-store` | SQLite persistence and migrations. |
| `crates/vc-fs` | Path policy, atomic writes, encodings, directory listing, watching, text/file search. |
| `crates/vc-pty` | Real PTY sessions (ConPTY on Windows, openpty on Unix). |
| `crates/vc-host` | The `Host`: service composition, dispatcher, event bus. |
| `crates/viscosityd` | Daemon binary: `Host` over an authenticated localhost WebSocket. |
| `crates/vc-git`, `vc-secrets`, `vc-providers`, `vc-agents`, `vc-ssh`, `vc-index` | Implemented services. See §6–§10. |
| `crates/vc-orchestrator`, `vc-checkpoints`, `vc-routing`, `vc-search`, `vc-lsp`, `vc-share`, `vc-platform` | Missions, checkpoints, routing, search, language servers, Codeshare, and the one place processes are launched (`vc-platform`). |
| `crates/viscosity-relay` | Codeshare relay server (`docs/CODESHARE.md`). |
| `packaging/server` | `setup.sh` and the `systemd` user unit for a persistent remote daemon (`docs/REMOTE_SETUP.md`). |
| `extensions/template` | Declarative extension API v1 example. See §11. |
| `e2e/` | Playwright tests (browser UI ↔ `viscosityd`). |
| `docs/` | Architecture, integrations, roadmap. |

## 2. RPC protocol (v1)

JSON messages. The same envelope is used on both transports.

```jsonc
// request (client → host)
{ "id": 7, "method": "fs.readFile", "params": { "path": "/w/src/main.rs" } }
// success / failure (host → client)
{ "id": 7, "ok": true,  "result": { /* method-specific */ } }
{ "id": 7, "ok": false, "error": { "code": "not_found", "message": "…", "details": { } } }
// event (host → client, unsolicited)
{ "event": "fs.changed", "payload": { /* event-specific */ } }
```

- `host.hello` returns `{ protocolVersion, hostVersion, os, arch, hostname, capabilities: string[] }`.
  A client refuses to continue when `protocolVersion` differs from the one it was built for and shows
  the mismatch (directive §8 "compatible version checking").
- **Error contract.** `error.code` is a closed enum; the UI branches on the code, never on message text:
  `invalid_request`, `method_not_found`, `invalid_params`, `not_found`, `already_exists`,
  `permission_denied`, `path_outside_workspace`, `conflict`, `too_large`, `binary_file`, `io`,
  `unsupported`, `unavailable`, `cancelled`, `timeout`, `internal`.
- **Types.** Every params/result/event payload is a Rust struct in `vc-protocol` deriving
  `serde` + `ts_rs::TS`. `cargo test -p vc-protocol` regenerates `src/protocol/generated/`. The method
  and event maps live in `src/protocol/methods.ts`; a test on each side compares its method list
  with `crates/vc-protocol/methods.json`, so the two cannot drift silently.
- **Streaming** results (search hits, PTY output, agent output) are events correlated by an id that
  the initiating call returns. Cancellation is an explicit method (`search.cancel`, `pty.kill`, …).
- **WebSocket transport** (`viscosityd`): binds `127.0.0.1` only; the first client frame must be
  `{ "type": "auth", "token": "…" }` (token generated per daemon start, written to a `0600` file or
  to stdout for the parent process); the daemon answers `{ "type": "ready" }` or closes with code
  4401. Browser `Origin` headers are rejected unless allow-listed, which blocks drive-by connections
  from web pages.

### RPC ordering

Each connection admits up to 64 requests. Ordered requests are registered at receipt and
wait for the preceding request with the same key to finish. Other keys can progress independently.
Key parts below are the named request parameters. Await the result before a dependent call using
a different key, an unordered read, or a multi-resource operation.

WebSocket assigns order as frames are read. The desktop assigns order in the native invoke
handler, before spawning the response task. Tauri's [async IPC resolver](https://docs.rs/tauri/2.12.7/tauri/ipc/struct.InvokeResolver.html#method.respond_async_serialized)
spawns each invocation independently. The webview therefore sends one invocation at a time per
key and pauses new invocations at capacity, preserving its intended order before native delivery.

| Ordering key | Methods |
| --- | --- |
| `pty:{ptyId}` | `pty.write`, `pty.resize`, `pty.kill`, `pty.signal`, `pty.close`, `pty.attach` |
| `remote-pty:{connectionId}:{terminalId}` | `servers.terminal.write`, `servers.terminal.resize`, `servers.terminal.close`, `servers.terminal.attach` |
| `lsp:{workspaceId}:{path}` | `lsp.open`, `lsp.change`, `lsp.save`, `lsp.close` |
| `agent-session:{sessionId}` | `agents.send`, `agents.cancel`, `agents.respondPermission`, `agents.updateSession`, `agents.deleteSession`, `agents.proposePrompt` |
| `task:{taskRunId}` | `tasks.cancel` |
| `setting:{scope}:{key}` | `settings.set`, `settings.remove` |
| `workspace:{id}` | `workspace.saveState`, `workspace.forget` |
| `recovery:{workspaceId}:{path}` | `recovery.put`, `recovery.delete`, `recovery.get` |
| `file:{path}` | `fs.writeFile`, `fs.writeBinary`, `fs.createFile`, `fs.createDir`, `fs.delete` |
| `repository:{root}` | `git.stage`, `git.unstage`, `git.discard`, `git.commit`, `git.checkout`, `git.worktreeAdd`, `git.worktreeRemove`, `git.merge`, `git.commitAll` |
| `git-remote:{root}` | `git.fetch`, `git.push`, `github.prCreate` |
| `mission:{missionId}` | `missions.updatePlan`, `missions.approvePlan`, `missions.pause`, `missions.resume`, `missions.cancel`, `missions.approveMerge`, `missions.rejectTask`, `missions.retryTask`, `missions.rebuildTask`, `missions.reassignTask`, `missions.acceptScope`, `missions.replan`, `missions.finish`, `missions.delete` |
| `arena:{arenaId}` | `arena.cancel`, `arena.pick`, `arena.merge`, `arena.cleanup` |
| `routing-policy:{scope}` | `routing.setPolicy` |
| `server:{serverId}` | `servers.connect`, `servers.update`, `servers.delete` |
| `ssh-connection:{connectionId}` | `servers.disconnect`, `servers.helperInstall`, `servers.helperUninstall`, `servers.daemonStop`, `servers.attach`, `servers.detach`, `servers.processStop`, `servers.processRestart`, `servers.projectAdd` |
| `tunnel:{tunnelId}` | `tunnels.check`, `tunnels.remove` |
| `collab:{path}` | `collab.open`, `collab.update`, `collab.awareness`, `collab.save`, `collab.close` |
| `devin-session:{accountId}:{sessionId}` | `devin.sendMessage`, `devin.terminate`, `devin.track`, `devin.untrack` |
| Unordered (host) | `host.hello`, `host.processes`, `host.processStop`, `host.processRestart` |
| Unordered (workspace) | `workspace.open`, `workspace.recent`, `workspace.forgetAll` |
| Unordered (settings) | `settings.getAll` |
| Unordered (fs) | `fs.readDir`, `fs.stat`, `fs.readFile`, `fs.readBinary`, `fs.rename`, `fs.copy`, `fs.watch`, `fs.unwatch` |
| Unordered (recovery) | `recovery.list` |
| Unordered (pty) | `pty.shells`, `pty.spawn`, `pty.list` |
| Unordered (search) | `search.listFiles`, `search.start`, `search.cancel`, `search.replace` |
| Unordered (backgrounds) | `backgrounds.list`, `backgrounds.add`, `backgrounds.get`, `backgrounds.remove` |
| Unordered (agents) | `agents.adapters`, `agents.createSession`, `agents.listSessions`, `agents.getSession`, `agents.deleteAllSessions`, `agents.exportSession`, `agents.searchSessions`, `agents.handoff`, `agents.handoffPreview`, `agents.handoffs`, `agents.overview`, `agents.archive` |
| Unordered (git) | `git.info`, `git.status`, `git.diffFile`, `git.branches`, `git.log`, `git.diffRefs`, `git.fileAtRef`, `git.worktrees`, `git.mergeCheck`, `git.remotes` |
| Unordered (github) | `github.status`, `github.prList`, `github.prView`, `github.prChecks`, `github.issue` |
| Unordered (crews) | `crews.list`, `crews.save`, `crews.delete` |
| Unordered (missions) | `missions.create`, `missions.list`, `missions.get`, `missions.passport`, `missions.queue` |
| Unordered (accounts) | `accounts.providers`, `accounts.secretStore`, `accounts.list`, `accounts.create`, `accounts.update`, `accounts.delete`, `accounts.check`, `accounts.models`, `accounts.envVarPresent` |
| Unordered (usage) | `usage.summary`, `usage.daily`, `usage.activeSessions`, `usage.limits`, `usage.clear`, `usage.codexAccount`, `usage.availability` |
| Unordered (routing) | `routing.getPolicy`, `routing.recommend` |
| Unordered (servers) | `servers.list`, `servers.create`, `servers.connections`, `servers.probe`, `servers.forgetHostKey`, `servers.log`, `servers.terminal.spawn`, `servers.helperStatus`, `servers.daemonStatus`, `servers.latency`, `servers.tools`, `servers.processes`, `servers.daemonLog`, `servers.projects`, `servers.projectRemove`, `servers.terminal.list` |
| Unordered (tunnels) | `tunnels.add`, `tunnels.list` |
| Unordered (checkpoints) | `checkpoints.create`, `checkpoints.list`, `checkpoints.rename`, `checkpoints.pin`, `checkpoints.delete`, `checkpoints.diff`, `checkpoints.fileContent`, `checkpoints.restore`, `checkpoints.turns` |
| Unordered (health) | `health.run`, `health.history`, `health.latest` |
| Unordered (tasks) | `tasks.run` |
| Unordered (memory) | `memory.list`, `memory.save`, `memory.delete`, `memory.clear`, `memory.import` |
| Unordered (extensions) | `extensions.list`, `extensions.inspect`, `extensions.install`, `extensions.setEnabled`, `extensions.uninstall`, `extensions.contributions` |
| Unordered (index) | `index.status`, `index.rebuild`, `index.symbols`, `index.fileSymbols`, `index.dependencies`, `index.graph`, `index.context` |
| Unordered (lsp) | `lsp.status`, `lsp.stop`, `lsp.completion`, `lsp.resolveCompletion`, `lsp.hover`, `lsp.signatureHelp`, `lsp.definition`, `lsp.references`, `lsp.documentSymbols`, `lsp.prepareRename`, `lsp.rename`, `lsp.format`, `lsp.restart` |
| Unordered (timeline) | `timeline.query` |
| Unordered (review) | `review.start` |
| Unordered (arena) | `arena.create`, `arena.list`, `arena.get`, `arena.scoreboard` |
| Unordered (proposals) | `agents.resolveProposal`, `agents.listProposals` |
| Unordered (devin) | `devin.info`, `devin.createSession`, `devin.listSessions`, `devin.getSession`, `devin.messages`, `devin.tracked` |
| Unordered (audit) | `audit.query`, `audit.export`, `audit.retention` |
| Unordered (share) | `share.start`, `share.stop`, `share.status`, `share.update`, `share.createInvite`, `share.revokeInvite`, `share.participants`, `share.acceptJoin`, `share.rejectJoin`, `share.setPermissions`, `share.kick`, `share.audit`, `share.markSessionShared`, `share.markTerminalShared`, `share.chatSend`, `share.openFile`, `share.join`, `share.leave`, `share.reconnect` |

### Method inventory

Implemented methods are listed in `crates/vc-protocol/methods.json`. Namespaces:

| Namespace | Purpose | Phase |
| --- | --- | --- |
| `host.*` | hello, version, capabilities, owned child processes (list, stop, restart an agent turn) | 1 |
| `workspace.*` | open/close/recent, per-workspace UI state | 1 |
| `settings.*` | scoped key/value settings | 1 |
| `fs.*` | list, read, write (atomic, conflict-checked), create, rename, delete (to trash), watch | 1 |
| `recovery.*` | unsaved-buffer recovery store | 1 |
| `search.*` | file-name and text search, replace | 1 |
| `pty.*` | shells, spawn, write, resize, kill, attach (scrollback) | 1 |
| `git.*` | status, diff, branches, stage/commit, worktrees | 1–5 |
| `lsp.*` | language-server lifecycle and requests | 1+ |
| `accounts.*`, `routing.*`, `usage.*` | Subscription Stack | 2–3 |
| `devin.*` | Devin cloud sessions over Devin's REST API v3 (integration kind `cloud-api`): create, list, get, messages, send, terminate, follow; the host polls followed sessions and emits `devin.sessionChanged` | 2 |
| `agents.*` | agent runtime: adapters, sessions, turns, permissions, handoffs (`agents.handoff`, `agents.handoffPreview`, `agents.handoffs`), the dashboard (`agents.overview`), archives, Codeshare proposals | 2 |
| `servers.*`, `tunnels.*` | Remote Development Hub: profiles, connect, helper and daemon lifecycle, server facts, direct SSH terminals, project directories | 4 |
| `crews.*`, `missions.*`, `review.*` | orchestrator and shadow review | 5 |
| `github.*` | pull requests, issues and checks through the user's `gh` | 4b |
| `audit.*` | audit log query, export, retention | 4a |
| `checkpoints.*`, `index.*`, `memory.*`, `timeline.*`, `health.*`, `tasks.*` (environment tasks), `arena.*`, `extensions.*`, `backgrounds.*` | differentiators | 6 |
| `share.*`, `collab.*` | Codeshare (`docs/CODESHARE.md`) | — |

There is no `sessions.*`, `handoff.*` or `ssh.*` namespace; session and handoff methods are under
`agents.*` and SSH under `servers.*`. Events are listed under `events` in `methods.json`.

## 3. Security model

- **Tauri surface.** The WebView gets the event plugin, window controls, the folder-picker dialog, and
  one custom command (`rpc`). No `fs`, `shell`, or `http` plugins. CSP forbids remote scripts.
  Because one command fronts all methods, authorization lives in the dispatcher, not in Tauri ACLs.
- **Path policy.** File methods accept absolute paths and resolve them through `PathPolicy`: the
  deepest existing ancestor is canonicalised (symlinks resolved) and the result must lie inside a
  registered workspace root, otherwise `path_outside_workspace`. Roots are registered only by
  `workspace.open`, which the desktop UI calls after a native folder dialog or from the recent list.
- **Processes.** Commands are spawned from argument vectors. No string is ever passed through a shell
  for interpolation. Only the host spawns processes; the UI cannot.
- **Secrets.** API keys live in the OS credential store (`keyring`: Windows Credential Manager,
  macOS Keychain, Secret Service). SQLite stores only an opaque reference. If no credential store is
  available the feature reports `unavailable`; there is no plaintext fallback. The daemon's and the
  desktop app's tracing output, agent output and audit details pass through one redactor
  (`vc_secrets::scrub`: secret values the process holds plus secret-shaped patterns); task and
  health output and the SSH connection log do not (`docs/SECURITY.md`).
- **Destructive operations.** Deletes go to the OS trash. Writes are atomic (temp file + fsync +
  rename) and refuse to overwrite a file that changed on disk since it was read (`conflict`) unless
  the caller explicitly forces it after showing the user the conflict.
- **Remote.** SSH host keys are verified against `known_hosts`; unknown keys require explicit user
  acceptance, changed keys are refused. Provider credentials are never copied to remote machines.
- **Providers.** See `docs/INTEGRATIONS.md` for the authentication boundary of each provider.

## 4. Persistence

SQLite (`rusqlite`, bundled), one database per user profile, `<data dir>/state.db` (desktop: Tauri's
app data directory for `com.viscosity.code`; `viscosityd`: `<platform data dir>/viscosity-code/daemon`
or `--data-dir`), WAL mode, `foreign_keys=ON`. Migrations are embedded, numbered SQL files
applied in a transaction and recorded in `schema_migrations`; a database newer than the binary is
refused rather than modified.

Migration 0001 (Phase 1):

```sql
CREATE TABLE settings (
  scope TEXT NOT NULL,              -- 'user' | 'workspace:<id>'
  key TEXT NOT NULL,
  value_json TEXT NOT NULL,
  updated_at TEXT NOT NULL,
  PRIMARY KEY (scope, key)
);
CREATE TABLE workspaces (
  id TEXT PRIMARY KEY,              -- uuid
  root_path TEXT NOT NULL UNIQUE,
  name TEXT NOT NULL,
  last_opened_at TEXT NOT NULL,
  state_json TEXT NOT NULL DEFAULT '{}'   -- open tabs, splits, panel sizes, expanded folders
);
CREATE TABLE recovery_buffers (
  workspace_id TEXT NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
  path TEXT NOT NULL,
  content TEXT NOT NULL,
  base_hash TEXT,                   -- hash of the on-disk file the buffer was edited from
  updated_at TEXT NOT NULL,
  PRIMARY KEY (workspace_id, path)
);
```

Tables by the migration that created them (later migrations add columns and indexes; each step
has an upgrade test in `crates/vc-store/src/tests.rs`; user-facing effects in
`docs/MIGRATION_NOTES.md`):

| Migration | Tables |
| --- | --- |
| 0001 | `settings`, `workspaces`, `recovery_buffers` |
| 0002 | `backgrounds` |
| 0003 | `agent_sessions`, `agent_events` (also the Agent Timeline source) |
| 0004 | `crews`, `missions`, `mission_tasks`, `mission_log` |
| 0005 | `provider_accounts`, `provider_models`, `metered_account_consent` |
| 0006 | `usage_records`, `rate_limit_snapshots` |
| 0007 | `servers`, `connection_log` |
| 0008 | `checkpoints`, `checkpoint_turns` |
| 0009 | `arenas`, `arena_contestants` |
| 0010 | `health_runs` |
| 0011 | `project_memory` |
| 0014 | `server_projects` |
| 0016 | `devin_sessions` |
| 0017 | `spending_overrides` |
| 0018 | `handoffs` |
| 0021 | `audit_log` (append-only; an `UPDATE` trigger aborts) |

Migrations 0012, 0013, 0015, 0019, 0020, 0022 and 0023 change columns, indexes or settings only.
The routing policy is the settings key `routing.policy`; API keys are keyring entries keyed by
account id. There are no `tunnels`, `known_remote_workspaces`, `tasks`, `task_edges`,
`worktrees`, `approvals`, `workflows` or `index_*` tables: tunnels live in memory, mission tasks
are `mission_tasks`, approvals are `audit_log` rows, workflows and environment profiles are
settings, and the index is a separate derived database (§10).

## 5. UI architecture

- React 19 + TypeScript + Vite. State in small `zustand` stores, one per feature; components
  subscribe to slices. Long lists are virtualised. Heavy panels (Monaco, xterm) are lazy-loaded.
- **Design tokens** are CSS custom properties (`src/design/tokens.css`): colour, type scale, spacing,
  radii, borders, elevation, motion, density. Components use tokens only; no literal colours.
  Themes are JSON documents mapping token names to values (plus editor and terminal palettes);
  built-in themes and user themes go through the same loader and validator.
- **Commands** are the unit of behaviour: every action is a registered command with an id, title,
  optional default keybinding, and a `when` predicate. Menus, buttons, the command palette, and
  keybindings all invoke commands, so every visible control maps to real behaviour and is reachable
  from the keyboard.
- The activity rail shows only views that are implemented. Views arrive with their phase.

## 6. Agent runtime **(implemented — Phase 2)**

`vc-agents` defines the adapter trait and owns sessions and persistence; `vc-providers` holds the
HTTP clients the `http-api` adapter uses. The trait (`crates/vc-agents/src/lib.rs`):

```rust
#[async_trait]
pub trait AgentAdapter: Send + Sync {
    fn descriptor(&self) -> AdapterDescriptor;            // id, name, kind, capability manifest
    fn environment(&self) -> &'static [&'static str] { &[] } // vendor variables the policy passes
    async fn probe(&self) -> AdapterStatus;               // installed? version? signed in? (never reads tokens)
    async fn start_turn(&self, req: TurnRequest, sink: EventSink)
        -> Result<Box<dyn TurnHandle>, RpcError>;          // one turn; events go to the sink
}
pub trait TurnHandle: Send + Sync {
    fn cancel(&self);
    fn pid(&self) -> Option<u32> { None }                 // the process running the turn, if local
    fn respond(&self, _: AgentPermissionParams) -> Result<(), RpcError>; // answer a permission prompt
}
```

A session is a sequence of turns; resumption passes the vendor's session id in the next
`TurnRequest`. Models are not listed by the trait: the manifest says whether model discovery is
supported, and native CLIs show suggested models with free entry. Adapters normalise vendor output
into one event stream (`AgentEvent`: session started, options, plan, user message, assistant
delta and message, thinking, tool started and finished, permission requested and resolved, usage,
rate limit, turn completed, error, review completed or failed, diagnostic). Integration kinds,
stated in the UI: `acp` (Agent Client Protocol over stdio), `native-cli` (the vendor's CLI in its
documented machine-readable mode), `http-api` (a documented REST API with the user's API key) and
`cloud-api` (Devin's REST API v3 through `devin.*`, not through this trait; the work runs in the
vendor's cloud). There is no `terminal` kind. Capability manifest, session lifecycle, handoff and
rate-limit rules: §12.2 "Adapters", "Session lifecycle", "Handoff package (version 2)",
"Rate-limit classification".

## 7. Subscription Stack **(implemented — Phase 3)**

Accounts are profiles: provider, alias, auth method, secret reference, priority, last-checked status,
and discovered models. The routing engine is a pure function `(task, policy, accounts, availability)
→ ranked candidates with reasons`; it recommends and never switches silently. Fallback after an
explicit provider error is offered to the user, and moving to a metered API always requires
confirmation. Usage rows carry their provenance (`reported`: officially reported, `observed`:
locally measured, `estimated`: an estimate from a price list; an integration whose manifest has
`usageReporting: unsupported` reads "Unsupported"); a metric a provider does not expose is shown as
"Unavailable". The dashboard has a row for Claude Code, Codex, OpenCode, Grok Build, each Devin
account (reported ACUs of followed sessions), each API account and any other agent with recorded
turns. Limit reports keep their provenance and observed time (migration 0017) and are shown only
while their reset time is in the future. `usage.codexAccount` reads Codex's sign-in, plan and
limit windows through `codex app-server` (reads only; docs/INTEGRATIONS.md); a completed read
replaces every earlier Codex report, so a window Codex no longer names (an API-key or signed-out
read) is not kept as its last report. Migration 0017 also corrects rows stored before it: Codex
input already includes cached input, and Claude Code's cost is an estimate. `usage.availability`
derives a state per adapter and API account (not installed, signed out, rate limited until the
reported reset, available, unknown) with the last rate-limit refusal and the last successful turn;
`routing.recommend` excludes a provider while a current report says it is used up. The host
refuses a send on a metered account past a spending limit (`conflict`, details `kind:
spending_limit`) unless the request carries `overrideSpendingLimit`, and records the override in
`spending_overrides` (migration 0017). A handoff taken from the fallback offer (`fallback: true`)
is refused when the policy turns offers off or forbids metered fallback. The policy governs the
offer, so it is advisory for a handoff the client did not take from the offer: a manual handoff
(any agent, at any time) is the user's own choice, and a metered target still needs the
per-workspace metered consent that every send and handoff to a metered account requires.

## 8. Remote Development Hub **(implemented)**

Persistent daemon, instance identity, reconnection, server manager, packaging and remote roots:
§12.2 is the current contract.

`vc-ssh` (pure-Rust SSH client) provides connect with host-key verification, exec, PTY shells, SFTP,
and port forwarding, plus a diagnostics classifier that maps failures to specific causes
(authentication, host key mismatch, refused, timeout, port in use, …). Two tiers:

1. **Agentless**: diagnostics, remote terminal, and forwarding. SFTP is reserved for helper deployment.
2. **Helper**: the user explicitly installs `viscosityd` on the server; the app tunnels its
   WebSocket through SSH and the full method set works remotely, including remote agents that use
   the tools and credentials already present on that machine. A tunnel is reported connected only
   after `host.hello` succeeds through it.

## 9. Orchestrator, Context Passport, checkpoints **(implemented — Phases 5–6)**

Task contracts, scheduling, timeouts, reassignment, retry in place and the host-wide ceiling:
§12.2 "Mission scheduling" is the current contract.

### 9.1 Orchestrator ("missions")

A mission turns one goal into a reviewed set of changes produced by several agents. The engine
(`vc-orchestrator`) is a deterministic state machine in the host; agents only ever receive a prompt
and return text and file changes through the normal adapter interface. There is no hidden channel
between agents: everything that crosses from one agent to another is a Context Passport the user
can read.

**Crew.** `{ planner, implementers[1..4], reviewer? }`, each `{ adapterId, model?, permissionMode,
instructions? }`. Saved crews are reusable and (later) shareable.

**Mission options.** `maxParallel` (1–4, default 2), `approvePlan` (default true), `approveMerges`
(default true), `validation` (optional argument vector, e.g. `["npm","test"]`, plus timeout),
`maxReviewRounds` (0–2, default 1).

**Branches and worktrees.** Nothing runs in the user's working tree. A mission creates an
integration branch `viscosity/m-<id>` from the chosen base ref, checked out in a managed
integration worktree. Each task gets a managed worktree on branch `viscosity/m-<id>-<key>` created
from the integration branch head at the moment the task starts, so it already contains the merged
work of its dependencies.

**States.**

```
mission: planning → awaiting_plan_approval → running → (paused) → completed | failed | cancelled
task:    pending → ready → implementing → validating → reviewing → awaiting_merge_approval
                 → merging → merged | conflict | failed | cancelled
                              ↑ changes_requested loops back to implementing (≤ maxReviewRounds)
```

**Contracts.** Planner and reviewer must answer with one fenced `json` block; the host validates it
and, on failure, retries once with the validation error, then fails the step and shows the raw
answer.

```jsonc
// planner
{ "tasks": [ { "key": "t1", "title": "…", "description": "…", "dependsOn": [], "files": ["src/…"] } ] }
// rules: 1–12 tasks; keys match [a-z0-9-]{1,24} and are unique; dependsOn refers to existing keys;
// the graph is acyclic
// reviewer
{ "verdict": "approve" | "request_changes",
  "findings": [ { "severity": "blocker"|"major"|"minor", "file": "…", "line": 12, "message": "…" } ] }
```

**Task pipeline.** implement (agent turn in the task worktree, prompt = rendered passport) →
`git.commitAll` (no changes → task fails with "the agent made no changes") → validation command in
the worktree if configured (exit code and output tail recorded; a failing validation is sent back to
the implementer as one more turn, counted against `maxReviewRounds`) → reviewer turn in read-only
mode with the diff → `git.mergeCheck` against the integration branch → approval gate if configured
(the user sees diff, validation output, findings) → merge with `--no-ff` in the integration
worktree. A conflict stops that task in `conflict`; other tasks continue.

**Finishing.** A completed mission offers: merge the integration branch into the base branch (only
when the user's working tree is clean, through the same `git.merge` path, never forced), or keep the
branch. Worktrees are removed after merge or on explicit clean-up; failed tasks keep theirs until
the user discards them, so unfinished work is never lost.

**Recovery.** Mission and task state is persisted on every transition. After a restart, steps that
were mid-flight are marked `interrupted` and can be retried; their worktrees and commits remain.

### 9.2 Context Passport

The mission passport is the handoff package version 2 (§12.2 "Handoff package (version 2)"),
the same structure a standalone handoff uses. It contains only what the host observed (git
state, diffs, command output) and what agents wrote in their visible answers; empty fields are
not rendered. It never claims to carry another provider's hidden reasoning or session. The
orchestrator's own instructions follow it as a separate prompt section.

### 9.3 Checkpoints

Checkpoints snapshot regular tracked and untracked files in a separate bare repository at
`<data_dir>/checkpoints/<workspace id>.git`. Its private index and refs are independent of the
user's index, branch, refs, and stash. Restore creates a safety checkpoint first, then writes
the selected working-tree files. The working-tree status can therefore change after a restore.
Ignored paths and host data nested in the workspace are outside the snapshot.


## 10. Project Intelligence

`vc-index` keeps a derived SQLite database under `<data_dir>/index/<workspace id>.db`. A schema
version change rebuilds it. Worker threads share the search walker's ignore rules. Reconciliation
compares file size and modification time, then hashes candidates before replacing their symbol
and import rows. Tree-sitter provides source ranges and declaration structure. The architecture map
aggregates recorded static imports and retains source locations. Relevant-context queries return
paths and ranking reasons. Project memory lives in the main store. Its prompt representation is
explicit, removable, and capped at 16 KiB.

## 11. Extensions

The host validates snapshots before installing them under `<data_dir>/extensions/<id>/` and
records granted permissions and enabled state in the settings store. The UI consumes enabled
contributions through the same theme, voice, workflow, task, ACP and command mechanisms as local
configuration. Extensions are declarative in API v1. See [Extension API v1](EXTENSIONS.md).

## 12. Remote-first multi-agent extension (owner brief, 2026-11-30)

This section records the audit against the owner brief of 2026-11-30, the contracts new work
followed, and the order of work. Status of each item lives in `docs/IMPLEMENTATION_CHECKLIST.md`.
The stale statements the audits found in §2, §4, §6 and §9.2 (a `sessions.*` and `handoff.*`
namespace, a `terminal` integration kind, an adapter trait with `list_models` and session
handles, planned tables that were never created, a passport with static fields) were corrected by
the tests-docs package; where this section and an older one still disagree, this section is
newer.

### 12.1 Audit result

Baseline before any change (commit `76d3dce`, Linux x86_64): `cargo test --workspace` 572 passed,
0 failed, 1 ignored (desktop shell crate compiled separately); `npm run typecheck`, `npm run
lint` clean; Vitest 126 / 126; Playwright `open-folder`, `agents`, `missions`, `remote`,
`codeshare-agents` 12 / 12.

The architecture already matches the brief's shape and is kept: one backend surface
(`vc-host::Host`) behind a versioned, transport-independent RPC protocol with two transports
(Tauri invoke, `viscosityd` WebSocket); a remote workspace is the same `Host` on the server
reached through an SSH tunnel. Kept without structural change: `vc-protocol` envelope and closed
`ErrorCode`, the method table and keyed request ordering, `viscosityd` authentication and bounded
writer, `vc-ssh` (host keys, diagnostics, reconnect backoff), `vc-agents` session log (`PRIMARY
KEY (session_id, seq)`, `agents.getSession {afterSeq, limit}`), the ACP v1 client, `vc-git`
worktrees and `merge-tree` conflict check, `vc-orchestrator` state machine, checkpoints, usage
ledger with provenance, `PathPolicy`, the secret store, the command and settings registries.

Defects and gaps that block the brief's acceptance scenarios, each confirmed against the code:

| Scenario | Gap |
| --- | --- |
| A, D | The remote daemon's lifetime is tied to the SSH channel (`--token-stdin`, shutdown on stdin EOF). A dropped connection kills every remote agent turn and terminal. The UI does not follow the host's automatic SSH reconnect. The helper binary is bundled only into Linux x86_64 desktops. |
| B | No view lists all active agents across missions, arena and standalone sessions. Tasks can only come from a planner agent. |
| C | The standalone handoff drops the source session's working directory and carries a transcript, not the brief's package. Subscription CLI and ACP agents never emit a rate-limit error code, so the fallback offer never appears for them. A mission task cannot be reassigned to another adapter. |
| E | Devin exists only as the local `devin acp` CLI. There is no integration with Devin's REST API. |
| F | Permission decisions are stored as session events only; there is no durable audit log, and a cancelled turn records a denial indistinguishable from the user's. Agent subprocesses inherit the full environment. |
| G | Codex token totals double-count cached input. Limit snapshots never expire. The quota card is wired to one adapter id. |
| H | Works for editor buffers, sessions and missions; a mission interrupted while planning cannot be re-planned, and retrying an interrupted task discards its worktree. |

Also missing: OpenCode and Grok Build adapters, a capability manifest covering the brief's
fifteen capabilities, GitHub operations (`vc-git` forbids network protocols by design), agent
turn timeouts, a persisted record of destructive Git approvals.

### 12.2 Contracts

**Backend.** A backend is one `Host`. The local backend runs in the desktop process. A remote
backend is a `viscosityd` on the server. Nothing in the UI or the orchestrator distinguishes
them except the connection they call through. No second protocol is introduced.

**Persistent remote daemon.** A server profile selects `helperMode`:

- `session` (existing behaviour): the daemon is started over SSH with its token on stdin and
  exits when the channel closes. A newer session daemon on the same data directory replaces an
  older one, so a re-attach works while the server still holds a half-open old connection.
- `persistent` (default for new profiles): the daemon runs detached on the server, under a
  `systemd --user` unit when one is installed and otherwise as a detached process. After binding
  loopback it writes `<data_dir>/daemon.json` (`port`, `pid`, `protocolVersion`, `instanceId`,
  mode `0600`, atomic) and holds an exclusive lock on the data directory; the token is a `0600`
  file beside it. Attach reads both over the existing SSH session, tunnels to the port, and
  reports connected only after `host.hello` succeeds. Detach and connection loss drop the tunnel
  only. Stopping the daemon is an explicit action. Uninstall stops it first.

  The unit is `packaging/server/viscosityd.service`. It starts `~/.viscosity-code/bin/viscosityd`,
  a link to the installed `viscosityd-<version>`, with the flags of a detached start, so attach
  finds either the same way. `servers.helperInstall` moves the link and, for a persistent
  profile, installs and enables the unit when `systemctl --user` reaches a user session and
  lingering is on for the account; otherwise it installs none and its result says why
  (`service`, `serviceNote`): without lingering systemd would stop the unit with the last
  session, which a detached process survives. Attach applies the same rule: it starts the
  daemon through the unit only when one is installed and lingering is on, and detached
  otherwise, so a start by the app never yields a daemon that ends at logout. A unit that
  is already installed is never lost: without lingering it is left as it is, and when
  replacing or enabling it fails it is put back. A daemon the unit already runs without
  lingering (started at login, or by `setup.sh`) is not replaced; `servers.daemonStatus`
  says so in `serviceNote` and the server view warns before a workspace is opened. The unit
  sets `OOMPolicy=continue`: at its memory ceiling only the process the kernel kills ends,
  not the service. A daemon the unit started is checked against the
  client's version like one found running. Uninstall disables and removes the unit.
  `packaging/server/setup.sh` does the same installation by hand and has a `check` subcommand
  for configuration and health; `docs/REMOTE_SETUP.md` is the procedure.
  The helper is the Linux x86_64 `viscosityd` whatever the desktop's platform: the desktop
  looks for the bundled resource `helpers/viscosityd` on every platform, `scripts/dist.mjs`
  bundles the build named by `VISCOSITY_HELPER_LINUX_X64` (refusing one that is not a Linux
  x86_64 program or whose SHA-256 differs from `VISCOSITY_HELPER_LINUX_X64_SHA256`), and the
  release workflow builds it once in a Linux job for all three installers. A build without
  it says so in the server view. The setup guide, `setup.sh` and the unit are built into the
  UI (Show Manual Server Setup), so the manual setup can be followed from an installed app.

  The daemon is identified by asking it, not by process tools: it is running when the recorded
  port answers `host.hello` with the recorded `instanceId`, and stopped when the record is gone,
  the port is closed or no process has the recorded pid. Anything else is unknown
  (`helper_unresponsive`): it is not reported stopped, signalled or uninstalled over. A running
  daemon whose `hostVersion` differs from the client's is reported (`helper_outdated`), never
  attached to or replaced; `servers.daemonStop` followed by attach starts the client's version.
  The holder of the lock records `{pid, session}` in `daemon.lock`.

  On a server whose sshd forbids forwarding the port cannot be asked. A daemon that is
  already running there (started by its unit at boot, or before the rule was added) is then
  identified on the server: it is the daemon when the kernel's lock table (`/proc/locks`)
  shows the recorded pid holding the lock on `daemon.lock` and that file names the same pid
  as a persistent daemon. Status, stop and uninstall work on it; attach reports
  `forwarding_prohibited`. A recorded pid that fails this is unknown and is left alone; no
  process with that pid means stopped.

The daemon never listens on a non-loopback address and the token never leaves the SSH channel.

**Server manager.** Everything the server view shows is read from the server or measured, and a
value that was not is `null` on the wire and "Unavailable" on screen.

- *Latency.* `servers.latency` times one SSH request and its reply (a keepalive ping) and, when
  a remote workspace is attached, `host.hello` through the tunnel. The host measures both every
  30 seconds while connected and publishes `servers.latency`; `servers.probe` carries the SSH
  value too.
- *Resources.* `servers.probe` (Linux only) reads CPU count, load, memory, uptime and the free
  space of the data directory and of the profile's default directory. A profile without a
  default directory has no project directory to measure: those two values stay `null`. The
  view reads the probe again every 15 seconds while it is open.
- *Tools.* `servers.tools` is one probe for each agent CLI and ACP adapter and each runtime
  dependency (path and version, or not found). It searches the PATH of the SSH session, what
  the user's login shell adds to it, and the usual per-user install directories. The login
  shell and each `--version` call run for at most five seconds with their output in a
  temporary file, never through a pipe: a profile that leaves a job running, or never returns,
  cannot hold up the probe or a daemon start, and no `timeout` program is needed. A command
  that is cut off runs in its own process group (where `setsid` exists) and the whole group
  is ended, and the temporary file is removed however the script ends, including when the
  SSH channel closes under it. The remote
  daemon is started through the same script, so it finds what the probe found. Before
  `systemctl --user start` the helper records that PATH in `<data_dir>/daemon.path`; a daemon
  started without `--token-stdin` appends the recorded directories its own PATH lacks by
  starting itself again in place (same PID), because a unit runs with systemd's environment.
  An empty PATH entry, which would mean the working directory, is never kept or added: a
  daemon started with one starts itself again without it, whether or not a PATH is recorded.
- *Owned processes.* `host.processes` lists the children a host started and still owns (agent
  turns, terminals, tasks, language servers) with, on Linux, memory and CPU time from `/proc`.
  `host.processStop` and `host.processRestart` act through the owning subsystem and refuse any
  other pid with `permission_denied`. A restart sends the turn's stored prompt again, which is
  the text the agent was given (redaction happens before the first send). Its context is
  checked before the turn is cancelled, so a refused restart leaves the turn running; a turn
  of a mission or an arena run is refused (`unsupported`), because its driver waits for the
  result. A stopped language server keeps its open documents, reports state `stopped`, and
  starts again when one of them is edited, saved or opened, or on `lsp.restart`. These are
  ordinary host methods: the
  "This Computer" view lists and stops the local backend's processes, and for an attached
  server the local host forwards `servers.processes`, `servers.processStop` and
  `servers.processRestart` through the tunnel.
- *Diagnostics.* A failure carries a kind, a summary, the detail and a suggested fix. The
  server view shows all of them for every remote action, and an error toast carries the same
  three. The owner's causes map to kinds:
  authentication (`auth_failed`, `passphrase_required`, `agent_unavailable`, `key_file`),
  unreachable (`dns`, `timeout`, `network_unreachable`), service not running
  (`helper_not_installed`, `helper_not_running`, `helper_unresponsive`, `helper_not_attached`),
  refused (`connection_refused`), port forwarding (`forwarding_prohibited`,
  `forward_target_closed`, `port_in_use`), pairing (`pairing_invalid`: the service on the
  recorded port rejects the stored token or is another instance; it is reported, never
  signalled), expired authentication (`auth_expired`: a reconnect rejected with credentials
  that opened this connection; `agent_signed_out`), missing agent CLI (`agent_cli_missing`),
  working directory (`workdir_invalid`), permissions (`permission_denied`). `servers.attach`
  checks that sshd permits forwarding before it starts a daemon in either mode, so
  `forwarding_prohibited` never leaves a daemon behind that could not be reached or stopped.
  A forward that cannot be opened is not an RPC error: `tunnels.add` and `tunnels.check`
  return the forward with its diagnostic, which the forward's row shows.
- *Logs.* A daemon that outlives its starter writes `<data_dir>/daemon.log`: owner-only,
  redacted, rotated at 1 MiB with one previous file kept. `servers.daemonLog` returns its end.
  What a detached start prints before that goes to `daemon.start.log`. Started by hand in a
  terminal, the daemon also prints its log there.
- *Project directories.* A profile keeps the directories that were opened or added (migration
  0014, the 50 most recent). `servers.projectAdd` requires the directory to exist and to be
  readable and writable by the SSH user.
- *Terminals.* `servers.terminal.list` returns the direct SSH terminals still running in the
  host, so a reloaded UI shows them again.

**Network Git and GitHub.** Every `vc-git` call is offline (`protocol.allow=never`) except
three, which run the user's own git with its configuration and credential helpers:
`git.fetch`, `git.push` and the remote default-branch read push uses (`ls-remote --symref`,
asked of the remote each time). They keep an inherited `GIT_ALLOW_PROTOCOL` but refuse `ext::`,
never prompt
(`GIT_TERMINAL_PROMPT=0`, ssh in `BatchMode` unless the user configured an ssh command), run
in their own process group outside the host's Git lock and ordering key (`git-remote:{root}`,
so a silent remote never holds staging or committing), and end after 120 seconds
(`timeout`). A remote that needs credentials git cannot supply is `permission_denied` with
details.kind `auth_required`. Only a configured remote is named, never a URL; `git.remotes`
replaces user information in URLs with `***`. `git.push` pushes `refs/heads/<b>` to the same
name without `+` or a force option (a rejection, including `[remote rejected]` from a hook or
protected branch, is `conflict`, kind `rejected`), needs `confirm`, and for the remote's
default branch (as the remote reports it, or as recorded in `refs/remotes/<remote>/HEAD`,
which a rename on the remote leaves stale), or a remote with none yet, also
`confirmDefaultBranch` equal to the branch (otherwise kind `default_branch_confirm_required`
with `defaultBranch`); it is audited as `git.push`. GitHub goes through the user's installed
`gh` (user setting `github.executable`, else PATH) run from argument vectors in the
repository with prompts disabled and a 60 second limit. Sign-in state is `gh auth status
--json hosts`, which carries no token; the host never runs a command that prints one.
Missing gh is `unavailable`/`gh_missing`, gh's exit code 4 is
`permission_denied`/`gh_signed_out`, and `github.status` reports either with the fix.
`github.prCreate` (head, base, title, body, draft) needs `confirm` and is audited as
`github.prCreate`; values are passed as `--flag=value`. `github.prList`, `github.prView`,
`github.prChecks` (gh's `bucket`; exit codes 1 and 8 still carry the JSON) and `github.issue`
read. Nothing merges a pull request. Guests are denied all of these.

**Instance identity.** `host.hello` returns `instanceId`, a random value generated per daemon
start. A client that reconnects and sees the same `instanceId` knows running turns continued; a
different value means the daemon restarted and mid-flight turns were marked interrupted. The UI
never infers completion from a reconnect.

**Events.** Ordered streams keep their own cursor (`agents.event.seq`, PTY byte offset, mission
log `seq`); clients resynchronise a stream by asking for entries after the last cursor, and
applying an entry twice is a no-op. The bus itself is lossy by design under backpressure, so
loss is made explicit: a transport that drops events for a slow client delivers
`host.eventsLost`, and the client refetches the streams it is showing.

**Client reconnection.** The UI holds the local backend and at most one attached remote
workspace, on screen or kept in the background while the user works locally (`src/main.tsx`).
When the remote connection closes the UI follows the host rather than racing it: once
`servers.state` reports `connected` again it calls `servers.attach`, retrying with capped
exponential backoff and jitter (`src/host/reconnect.ts`), and compares `instanceId` before and
after. While the host is still retrying SSH it publishes the cause of each failed attempt in
`servers.state`, and the dialog shows it. The remote view is then built again: the agent view
starts from the persisted events it had loaded and asks for those after its last `seq`, so a
continued turn shows its later events once and a restarted service shows the interrupted state
the daemon recorded, with a notice that it restarted. Streamed deltas are not persisted, so the
text of a message that was streaming during the gap appears when its final event does. A local
WebSocket host that closes is redialled the same way; a rejected token or a different protocol
version is not retried; if the same host instance answers, the remote workspace it held is
followed again. On `host.eventsLost` the agent view asks for events after its last `seq` and
merges them by `seq`; terminals replay from their byte offset; mission, session, connection,
checkpoint and timeline lists, settings, loaded explorer directories and shared documents are
read again; task output, which has no cursor, gets a line saying part of it is missing.

**Adapters.** Integration kinds: `native-cli`, `acp`, `http-api`, and `cloud-api` (a vendor's
cloud agent driven through its documented REST API; the work does not run on this machine).
`AdapterCapabilities.manifest` covers the brief's fifteen capabilities, each `supported`,
`unsupported`, or `per-session` (negotiated when a session starts). It states what the
integration delivers through this app, not what the vendor's product can do. For an ACP agent
the `per-session` entries (sign-in, model list, resumption) are settled from its `initialize`
and `session/new` answers and reported on the session (`AgentSessionOptions.capabilities`).
The orchestrator reads the manifest and refuses a role an adapter cannot fill
(`vc_orchestrator::role_gap`): an implementer needs filesystem operations; a reviewer must be
unable to write, run in a read-only mode, or ask before each change. An ACP agent in
`agent-managed` mode is accepted as a reviewer on trust: it supports approval requests, but the
host cannot check that the agent's own configuration asks before each change, and the role
editor and the shadow review dialog say so. A new agent that speaks
ACP is added as data (an argument vector), not code. The ACP client never sends `authenticate`
with a key or token method: an agent that answers `auth_required` is reported as not signed in.

**Session lifecycle.** `AgentStatus` (the runtime state used by the scheduler) is unchanged. A
session also reports `lifecycle`, derived from stored facts, with the brief's values: `created`
(no turn yet), `connecting` (turn started, vendor session not yet confirmed), `running`,
`waiting_for_approval`, `paused` (only a mission can pause), `interrupted`, `recovering` (the
client is resynchronising after a reconnect), `completed`, `failed`, `cancelled`. The field is
additive on the wire. The store derives it whenever a session is read or written, from the
status and the newest turn's events (`vc-store/src/agents.rs`, index from migration 0015);
`paused` means the session's mission is paused and its task is unfinished; a host never sends
`recovering`, a client shows it while it reads the events it missed. A session also carries
`environment` (the host's name), `branch` and `worktree` (observed from the working directory
when the session is read, not on change events), `task` (the mission task's title, otherwise
the first prompt), `lastError` and, for agents that advertise one, `effort`. A permission
request left open by a host that stopped is closed at the next start with a
`permissionResolved` whose `resolvedBy` is `host`.

**Handoff package (version 2).** One structure for standalone and mission handoffs: objective,
original requirements, acceptance criteria, relevant files, Git diff (capped), worktree and
branch, completed steps, remaining work, tests executed with exit codes, known failures,
decisions, next actions. Every field is either observed by the host (Git state, command
results, recorded events) or written visibly by the user or an agent; a field with no source is
omitted rather than filled. The receiving session starts in the same worktree and branch.

The package is `HandoffPackage` (`version: 2`); a mission passport is the same type, and a
stored version 1 passport still reads. The host observes the source's working directory
(`agents.handoffPreview`): branch, linked worktree, HEAD, and the working tree diffed against
HEAD with untracked files listed and the patch capped at 16 KiB. From the stored events it takes
the latest prompt (objective), the first prompt when different (requirements), the latest plan
(completed and remaining steps), shell tool calls with status, exit code where the agent reports
one, and output tail, turn errors and failed commands. Acceptance criteria, decisions and next
actions come only from the dialog (`AgentHandoffParams.edits`); for a mission, acceptance is its
validation command. A session that itself received a handoff starts from that package: the
objective, requirements, acceptance criteria, decisions and next actions carry over, and the
composer's "Continue from the handoff above." is not taken as an objective. The patch, its file
list and command lines are scrubbed like every other prompt text. Rendered for a standalone
handoff, the package header has a 30 KiB budget that only the patch and the command output tails
shrink to fit; the user's fields and known failures come before the diff and are never cut. A
mission passport is rendered uncapped (its patch is capped at 200 KiB). Orchestrator instructions (work in the worktree, do not commit; the reviewer
contract) follow the package as their own prompt section, not as package fields. `agents.handoff`
runs the receiving session in the source's directory, refuses a
directory that no longer exists (`not_found`, details `kind: cwd_missing`), and stores the
package in `handoffs` (migration 0018: source, target, package, time, initiator `user` or
`fallback`), listed by `agents.handoffs` for either session and shown in both timelines. The receiving
session is not linked to the source's mission or arena: no driver sends its prompts, so it is
the user's session (with before-turn checkpoints); the link is read through the handoff record's
source session. A mission does not adopt the session; it adopts its work. Inside a mission the
move to another agent is `missions.reassignTask` (below). While a handed-off session works in a
mission worktree, retrying or reassigning that task refuses (`conflict`, `kind:
handed_off_worktree`), because two agents would edit the same files; once the session is
deleted its changes are still in the worktree and the mission's next agent continues them.
Rebuilding the task, a discarding mission finish or delete, and arena cleanup refuse the same
way, because they would force-remove the worktree. A review session continues read-only: the
receiving agent runs in its reviewer mode, or the handoff is refused.

**Mission scheduling.** A mission's tasks come from its planner's contract (at most twelve; the
planner cannot choose an agent or a command: `spec.assignee` and `spec.completion` in its
answer are dropped) or from the user (`MissionCreateParams.tasks`, no planner turn). No agent
can create a task or a mission. Each task has a `spec` (`MissionTaskSpec`, migration 0019
`mission_tasks.spec_json`): assignee (adapter, model, permission mode, checked like a crew
implementer against the manifest, `invalid_params` with `kind: role_unsupported` for a gap),
scope, required interfaces, acceptance criteria, documentation paths, completion (`validation`
command or `review_approval`) and priority. Scope, interfaces and documentation are rendered
in the package's requirements, acceptance and completion in its acceptance criteria. After each
commit the paths changed outside a declared scope are recorded (`outOfScope`) and logged; the
merge waits until `missions.acceptScope`. Ready tasks start by priority, then plan order, under
the mission's `maxParallel` and a host-wide ceiling on agent turns and validation commands of
all missions and arenas (`orchestrator.maxConcurrentProcesses`, default 4, applied when the
setting changes; turns the user starts take a slot too and are refused when none is free). Slots are served first come, first served: a job's slot passes only to the same
task's next step (validation, review), and otherwise to whoever waits longest, so one mission
cannot keep the host's slots for its whole run. A task that cannot get a slot stays `ready` and
the mission logs `host_limit`. Paths outside a scope are read from every side of the change
(`git diff --no-renames --name-only`): a rename's source and a file turned into a symlink count. Every
agent turn has a per-role limit (`plannerTimeoutSecs` 900, `implementerTimeoutSecs` 3600,
`reviewerTimeoutSecs` 900 when a mission does not set them): on expiry the turn is cancelled,
its process waited for, and the step fails with `timeout`. A turn the user cancels (from its
conversation or the board's Stop Turn) stops its task as `cancelled`: nothing is committed,
validated, reviewed or merged. A reviewer turn that is cancelled or times out stops the task the
same way; only a reviewer answer that fails its contract goes to the merge gate as `review
unavailable`. The planner's permission prompts are listed in `missions.queue`. `maxAutoRetries`
(0–3, default 0) retries a task in place after its implementer's process exited, timed out or
was unreachable, logged as `auto_retry`; never after a failed validation or a rejected review.
`missions.retryTask` continues a failed, interrupted or cancelled task in place (same worktree,
branch, commits and session, which resumes where the adapter supports it) with a new implementer
turn, also for a task interrupted while validating, reviewing or merging; a conflict is
rebuilt with `missions.rebuildTask`, which needs `confirm`. `missions.reassignTask` gives such a
task to another adapter and model with a reason (logged as `reassigned`): the new session runs
in the same worktree and branch, the earlier one is kept in `previousSessions`, and the package
adds the worktree's uncommitted changes and, for the new session's first turn only, what the
earlier session's events show (steps, commands, failures); if the user deleted that session, the
package says its history is unavailable. A mission stopped while planning is `needs_attention` and
`missions.replan` plans again. `missions.queue` lists what waits on the user across missions
(plan approvals, merge approvals, out-of-scope changes, permission requests); the decisions are
mission log entries (`plan_approved`, `merge_approved`, `scope_accepted`) and audit log rows
(`mission.plan`, `mission.merge`, `mission.scope`, actor `user`).

**Agents dashboard.** `agents.overview` returns one row per agent the host knows to be
active or recently finished (running or waiting, in a mission that is not finished, in a
running arena, or updated in the last 24 hours), across workspaces, newest first and paged by
`(createdAt, id)`; tracked Devin sessions come with the first page. `workspaceId` narrows it to
one workspace's sessions (Devin sessions belong to none and are left out); the bottom panel's
Test results tab reads it that way. Every value is a stored
fact or an observation: lifecycle, task, model, the last three tool calls, commands and file
edits from the event log, the newest turn's start and end, the last error, reported usage
summed per session, the validation run, an open permission request, and for mission tasks
and arena contestants the steps of their pipeline (`turn_started`, `first_output`,
`committed`, `validated` with its exit code, `reviewed` with its verdict, `merged`), each
reached or not. Other agents have no milestone model. Changed files come from one bounded
`git diff --raw --numstat <base>` and one `git ls-files --others` per directory on the page
(base: the task's or arena's base, otherwise `HEAD`); no other process is started.
A task's `validated` step exists only where the orchestrator validates it (its own
validation command, or the mission's when the task names no completion; never for review
approval); an arena contestant's `merged` step is the merge commit `arena.merge` records. A
mission session the mission no longer names (an earlier reviewer, a replaced implementer) has
no role, steps or diff. The host folds the bus into
`agents.overviewChanged {ids, missionIds, arenaIds, reload}` at most every 250 ms (`reload`:
its watcher lagged and missed changes); the UI reads those rows again with `ids` (by primary
key, unpaged, at most 200 per call), one read at a time so an older answer never replaces a
newer one, and keeps one summary row per agent. No value is a percentage, and an unknown one
is "Unavailable". `timeline.query` without `workspaceId`
covers every workspace (the dashboard's activity panel).

**Rate-limit classification.** Claude Code: a failed result after a `rate_limit_event` whose
status is `rejected`, or with `api_error_status` 429, is `rate_limit` (401/403 stay `auth`).
Codex and ACP agents state no limit in their errors, so a `vendor_error` or `process_exit` is
reclassified as `rate_limit` only while the agent's own current limit report (Codex's app-server
read, Claude Code's stream; the ACP variants share their CLI's) says the limit is used up; any
other failure stays as reported. After `rate_limit`, `auth` or `unreachable` the conversation
offers "Hand Off To…": `routing.recommend` with `sessionId` excludes the session's agent and agents
whose manifest lacks file changes or terminal commands the session used, each with its reason;
routing already excludes agents that are not signed in. Agents whose sign-in state their CLI
does not report stay offered ("sign-in state unknown"), after signed-in ones, and are never
preselected. A metered account is never preselected, is
hidden from the offer unless the fallback policy allows it, and needs metered consent at the host.

**Audit record.** Append-only `audit_log` rows (migration 0021; an `UPDATE` trigger aborts):
time, actor (`user`, `host`, `guest:<id>`), action, subject, decision, detail (JSON, redacted by
the store on append), and the session and workspace when there is one. Written by the host at the
point of decision for permission answers (in the transaction that stores the answer, so every
path that resolves a request is covered), mission plan, merge and scope decisions, destructive Git
operations, server trust and connection, daemon lifecycle, credential changes, metered consent and
spending-limit overrides, Devin session creation, handoffs, owned-process stop and restart, and
the agent environment decision. A decision the host made on its own (denying pending prompts when
a turn is cancelled or the host restarted, the environment filter, daemon start and stop) is
recorded with actor `host`. `audit.query` (filters: actions, actor, time range, text, session;
cursor `beforeId`; an unparsable time bound is `invalid_params`), `audit.export` (at most 50,000
rows, `truncated` when more matched; the UI downloads it, never into a workspace) and
`audit.retention`; retention by `audit.retentionDays` (≥ 30)
and `audit.maxRows` (≥ 10,000), pruned at start and hourly. Destructive Git methods and the merge
into a mission's base take `confirm`; without it they fail with `invalid_params` and
`details.kind = "confirm_required"` (protocol version 2). Agent processes get the environment of
`vc_secrets::environment` with their own vendor CLI's documented variables (each adapter's
`AgentAdapter::environment`), validation commands with none, plus the active environment profile; children are process-group
leaders killed with their group on exit, cancel and host shutdown. `docs/SECURITY.md` lists what is
and is not covered.

**Agent event retention.** Stored agent events are kept by default. Two user settings bound
them: `agents.eventRetentionDays` (0 keeps everything, otherwise 1–3650) and
`agents.eventsPerSession` (0, or 1,000–10,000,000). A background pass (at start, then every ten
minutes, at most 5,000 events per pass) moves events the policy names to the session's archive
`<data_dir>/archive/agent-events/<session id>.jsonl.gz`: one gzip member per pass of JSON lines
`{"seq","ts","event"}`, appended by writing the old file and the new member to a temporary
file that is synced and renamed over it (directory synced), and only then deleted in a
transaction that checks again that the session is settled and adds the count to
`agent_sessions.archived_events` (migration 0023). A crash between the two leaves events in
both places; reading deduplicates by `seq`. Never moved: user and assistant messages, tool
calls and their results (handoff packages and routing read the calls), permission requests and
decisions, turn ends, errors and review results (`vc_store::KEPT_KINDS`), anything of the newest
turn, the newest session options, plan and session start (`vc_store::LATEST_KINDS`), and any
event of a session that is running, waiting for approval, interrupted, or in a mission that is
not finished. `AgentSession.archivedEvents` says how many were moved; `agents.archive` returns
them (at most 50,000 and 32 MiB, oldest first; `truncated` says more remain) and the
conversation shows the count with a download whenever it is above zero. Each pass streams the
existing archive into the temporary file (bounded memory, one read of the archive per pass).
The archive of a deleted session is removed by the next pass. The UI applies one window to
every load of the displayed session (live events, selection, catch-up after a reconnect,
earlier pages): while the user follows the latest output it keeps the newest 5,000 events and
drops the oldest; while the user reads back it keeps up to 10,000 and drops the newest instead,
ignores the live stream, and catches up from the store when the user returns to the latest
output. Scrolling to the top pages earlier events in with `beforeSeq`; kept kinds stay before
and between archived ranges, so paging continues past them and ends only at an empty page.

**Terminals.** `pty.signal {ptyId, signal}` (ordered under `pty:{ptyId}`) sends `interrupt`,
`terminate`, `kill` or `hangup` to the terminal's foreground process group (the job in front,
else the shell) on Unix. Windows has no console process groups: `interrupt` types Ctrl+C into
ConPTY and the others end the terminal's process tree like `pty.kill` (written, not run here).
A host keeps at most 32 terminals open (running, or exited and not closed), local PTYs and
direct SSH terminals (`servers.terminal.spawn`) together; each holds at most 2 MiB of
scrollback, so scrollback is bounded at 64 MiB. Beyond it `pty.spawn` and
`servers.terminal.spawn` fail with `unavailable`, details
`{kind: "terminal_limit", limit, scrollbackLimitBytes}`. Output is
delivered as bytes (base64), never decoded on the host, so a character split across reads
arrives intact.

**Remote root restriction.** `viscosityd` reads `<data_dir>/daemon.roots` (`{"roots": [...]}`)
on every `workspace.open`, in addition to any `--root`: a directory outside every listed root is
refused with `path_outside_workspace` (also for `--root`, previously `permission_denied`); no
file means no further restriction and an unreadable one allows nothing. The desktop writes the
file over SFTP (0600, atomic rename) on `servers.attach` from the profile's project directories
plus the directory being opened, on `servers.projectAdd` before the profile is changed (a failed
write leaves the profile as it was), and on `servers.projectRemove` before the profile is changed
(the same). A connection that is reconnecting keeps the list and writes it when the reconnect
reattaches; a host lock keeps these steps from interleaving. A running persistent daemon
applies the change at its next open. Removing a project does not close a workspace the daemon
already has open: its path policy keeps that root until the workspace is closed or the daemon
restarts. The file belongs to the remote account, not the profile: two profiles that reach the
same account (directly and through a jump host, or from two desktops) each write only their own
projects, so the other profile's projects are refused until it attaches again.

### 12.3 Order of work

1. Execution infrastructure: persistent daemon, instance identity, UI reconnection, server
   manager facts (latency, resources, tools, owned processes), specific diagnostics.
2. Providers: OpenCode and Grok Build over ACP, capability manifest and lifecycle, Devin REST
   adapter, Codex account and limit reads, usage corrections.
3. Orchestration: handoff package, rate-limit classification and fallback offer, task
   reassignment, turn timeouts, retry in place, the agents dashboard.
4. Hardening: audit log and approvals, environment filtering, GitHub operations through the
   user's `gh`, tests for the brief's categories, documentation.

Each step lands with its tests and is recorded in the checklist with how it was verified.
