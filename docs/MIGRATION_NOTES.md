# Migration notes

What changes for someone who used an earlier build of Viscosity Code 2.0 (schema version 12 or
lower, `PROTOCOL_VERSION` 1) and starts a build of this tree (schema version 23,
`PROTOCOL_VERSION` 2). There is no import from any other product.

## The database is upgraded in place, once

The profile database (`state.db`, location in [Configuration](CONFIGURATION.md#settings)) is
migrated when the app or `viscosityd` opens it: every numbered file in
`crates/vc-store/migrations` that is not yet recorded in `schema_migrations` runs, in order, in a
transaction. Each step has an upgrade test that writes rows at the earlier version and reads them
back after the upgrade (`crates/vc-store/src/tests.rs`).

| Migration | What it does to existing data |
| --- | --- |
| 0013 `server_helper_mode` | Every existing server profile gets `helper_mode = session`: its remote `viscosityd` keeps ending with the connection, as before. New profiles default to `persistent` |
| 0014 `server_projects` | New table of project directories per server; nothing existing changes |
| 0015 `agent_session_facts` | Index on events by kind; nullable `effort` column on sessions |
| 0016 `devin` | Nullable `org_id` on accounts; new table of followed Devin cloud sessions |
| 0017 `usage_provenance` | Existing limit snapshots are labelled `reported`. **Corrects stored rows**: Codex usage rows are marked as already including cached input (they were double-counted), and Claude Code costs stored as `reported` become `estimated` (they are the CLI's price-list estimate). Usage totals for past turns therefore change |
| 0018 `handoffs` | New table of handoffs; earlier handoffs are not reconstructed |
| 0019 `mission_task_spec` | Each existing mission task gets an empty task contract (`{}`) and default scheduling state |
| 0020 `agent_overview` | Indexes for the agents dashboard; nullable merge-commit column on arena contestants |
| 0021 `audit_log` | New append-only audit table; nothing before the upgrade is in it |
| 0022 `dark_default` | A profile already in use that never chose a theme gets `appearance.theme = "auto"` written, so it keeps following the OS. Only brand-new profiles start on Mono Dark. A stored theme is never changed |
| 0023 `event_archive` | `archived_events = 0` on every session. Event retention is **off** by default: nothing is archived or deleted unless `agents.eventRetentionDays` or `agents.eventsPerSession` is set |

Migrations 0001 to 0012 predate this work; they are listed in `crates/vc-store/migrations` and
covered by the same tests.

## Behaviour that changes on upgrade

- **Remote helper version and protocol.** `PROTOCOL_VERSION` is 2 and the helper is installed
  per version under `~/.viscosity-code/bin`, so each server needs **Install Helper** once after the
  upgrade; until then attach reports `helper_not_installed`. A persistent daemon started by an
  earlier build keeps running and is reported, never replaced, because replacing it would end its
  turns: `helper_version_mismatch` when it speaks protocol 1, `helper_outdated` when only its
  version differs. Use **Stop Remote Service** in the server view, then **Open Remote Workspace**.
- **New server profiles are persistent.** The remote service then outlives the connection and is
  stopped only by **Stop Remote Service** or uninstall. Choose **Session** in the profile to keep
  the old behaviour. With `systemd --user` and lingering on the server, install also enables a user
  unit (see [Remote server setup](REMOTE_SETUP.md)).
- **The remote daemon opens only the profile's project directories** (`~/.viscosity-code/daemon.roots`).
  A project you open on the server is added to the profile first.
- **Destructive Git operations and merges need confirmation at the host** (`confirm: true`); the UI
  asks. Older scripts that call these methods directly without `confirm` are refused.
- **Agent processes get a filtered environment**, not the whole environment of the app. A tool
  that relied on an unrelated variable reaching the agent must be configured explicitly.
- **At most `orchestrator.maxConcurrentProcesses` agent processes** (default 4) run at once across
  your turns, missions and arenas; a turn you start beyond it is refused.
- **Custom ACP agents whose id is now a built-in id** (`opencode-acp`, `grok-acp`): the host skips
  that entry and says so on the built-in adapter; Settings still lists it so it can be renamed or
  removed, and the other custom agents are kept.
- **Claude Code and Codex CLI model lists** are shown as "Suggested models" with free entry; the
  adapters do not discover models.
- **The theme** of a profile in use does not change (0022); new profiles start on Mono Dark.

## Rolling back

There are no down migrations. A binary refuses a database whose schema is newer than its own
(`StoreError::NewerSchema`) and leaves it untouched, so an older build will not open a profile this
build has opened. To roll back:

1. Before upgrading, quit the app and copy the data directory (or at least `state.db`,
   `state.db-wal`, `state.db-shm`).
2. To go back, quit the app, restore that copy, and start the older build.

```sh
# Ubuntu (desktop profile)
cp -a ~/.local/share/com.viscosity.code ~/viscosity-code-backup
# macOS
cp -a ~/Library/Application\ Support/com.viscosity.code ~/viscosity-code-backup
```

```powershell
# Windows
Copy-Item -Recurse "$env:APPDATA\com.viscosity.code" "$env:USERPROFILE\viscosity-code-backup"
```

Anything recorded after the upgrade (sessions, audit rows, handoffs) is lost by a restore. On a
server, stop the persistent daemon first (**Stop Remote Service**), then restore
`~/.viscosity-code/daemon` the same way; reinstalling the older helper from the older desktop
build puts its version back in `~/.viscosity-code/bin`.
