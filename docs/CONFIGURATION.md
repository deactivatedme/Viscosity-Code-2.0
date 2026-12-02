# Configuration

Everything the app can be configured with: user and workspace settings, server profiles, the
`viscosityd` command line and environment variables. Every entry below is read by the code named
with it; nothing here is a planned option.

## Settings

Settings are stored in the profile database (`state.db`, table `settings`) under scope `user` or
`workspace:<id>`, and are changed in **Settings** in the app or with the `settings.set` RPC
method (`settings.getAll`, `settings.remove`). The host validates the keys it reads itself; the
UI validates the rest before it writes. A stored value that no longer validates is replaced by
the default when read (the ACP custom-agent list is read leniently so a colliding entry can be
renamed; see [Migration notes](MIGRATION_NOTES.md)).

Where the database is (`<data dir>/state.db`): the desktop app uses Tauri's app data directory
for the identifier `com.viscosity.code` (Linux `~/.local/share/com.viscosity.code`, macOS
`~/Library/Application Support/com.viscosity.code`, Windows `%APPDATA%\com.viscosity.code`)
unless `VISCOSITY_DATA_DIR` is set; a local `viscosityd` uses `<platform data dir>/viscosity-code/daemon`
unless `--data-dir` is given; a remote daemon started by the app uses `~/.viscosity-code/daemon`
on the server.

Example: point Claude Code at a specific executable and allow 8 concurrent agent processes, over
the RPC (the same call the Settings view makes):

```json
{"id": 1, "method": "settings.set", "params": {"scope": "user", "key": "agents.claude.executable", "value": "/opt/claude/bin/claude"}}
{"id": 2, "method": "settings.set", "params": {"scope": "user", "key": "orchestrator.maxConcurrentProcesses", "value": 8}}
```

Example values for the agent settings that take structures:

```json
{
  "agents.acp.overrides": { "opencode-acp": "/home/me/.local/bin/opencode", "grok-acp": "/usr/local/bin/grok" },
  "agents.acp.custom": [
    { "id": "my-agent", "name": "My ACP agent", "command": "/usr/local/bin/my-agent", "args": ["acp"] }
  ]
}
```

`agents.acp.overrides` maps a built-in ACP adapter id (`devin-acp`, `claude-acp`, `codex-acp`,
`cursor-acp`, `antigravity-acp`, `opencode-acp`, `grok-acp`) to an absolute executable path; it is
read by the host and has no field in the Settings view. `agents.acp.custom` holds at most 20
entries whose ids are lower-case letters, digits and hyphens and must not be a built-in id.

The table is generated from `src/features/settings/registry.ts` (the UI registry; key, type,
default and description are copied from it). "(hidden)" marks a key that is stored but not shown
as a field. `src/features/settings/configurationDoc.test.ts` fails when a registry key has no row or
a documented default is not valid JSON equal to the registry's.

### Codeshare

| Key | Type | Default | What it does |
| --- | --- | --- | --- |
| `share.displayName` | string | `""` | Display name. The name other participants see in Codeshare sessions. |
| `share.relayUrl` | string | `""` | Relay URL. A viscosity-relay you trust (ws:// or wss://). Used when you share through a relay. |
| `share.defaultPermissions` | json-map | `{"edit":true,"propose":true,"terminal":false,"git":false,"meteredDirect":false}` | Default guest permissions. What a guest may do when you start sharing. You can change it per guest. |
| `share.hiddenFromGuests` | string[] | `[".git/**",".env",".env.*","**/.env","**/.env.*","*.pem","*.key","*.p12","*.pfx","id_rsa*","id_ed25519*","**/.aws/**","**/.ssh/**","**/.npmrc","**/.netrc","**/secrets.*"]` | Hidden from guests. Glob patterns of files guests cannot see, list, search, or open. A pattern without / matches a name at any depth. .git is always hidden. |

### Project Intelligence

| Key | Type | Default | What it does |
| --- | --- | --- | --- |
| `index.enabled` | boolean | `true` | Project index. Build a local index of workspace files, symbols and imports. |
| `index.exclude` | string[] | `["**/node_modules/**","**/target/**","**/dist/**"]` | Index exclusions. Glob patterns to exclude from project indexing. |

### Agents

| Key | Type | Default | What it does |
| --- | --- | --- | --- |
| `agents.includeProjectMemory` | boolean | `false` | Include project memory (hidden). Offer a removable attachment for enabled memory items. |
| `agents.eventRetentionDays` | number 0–3650 | `0` | Agent event retention days. Older agent events move to a compressed archive per session; 0 keeps everything. Messages, tool results, permission decisions and the latest turn are never moved, nor anything of a running, interrupted or resumable session. |
| `agents.eventsPerSession` | number 0–10000000 | `0` | Agent events kept per session. Beyond this many stored events, the oldest move to the session's archive; 0 keeps everything, otherwise at least 1,000. The same events are never moved as for the age limit. |
| `agents.claude.executable` | string | `""` | Claude Code Executable. Path to the installed Claude Code CLI. Empty searches PATH. |
| `agents.codex.executable` | string | `""` | Codex Executable. Path to the installed Codex CLI. Empty searches PATH. |
| `agents.showCliIntegrations` | boolean | `false` | Show CLI integrations. Also list the direct CLI integrations for Claude Code and Codex (these report token usage, and Claude Code its rate limits) |
| `agents.acp.custom` | json-array | `[]` | Custom ACP Agents. For ACP-compatible agents that are not built in, such as Gemini CLI. The command is run as-is on your machine. |
| `agents.defaultAdapter` | string | `"claude-acp"` | Default Adapter. Preferred installed agent for a new chat |
| `agents.defaultModel` | string | `""` | Default Model. Optional model name for new chats |
| `orchestrator.maxConcurrentProcesses` | number 1–64 | `4` | Concurrent Agent Processes. Agent processes this host runs at once: turns you start, and the agent turns and validation commands of missions and arenas. A turn you start beyond it is refused. |
| `agents.memoryLimitMiB` | number 0–1048576 | `0` | Agent Memory Ceiling (MiB). Linux only: each agent process may reserve at most this much address space (setrlimit RLIMIT_AS before it starts; inherited by its children, each counted on its own). 0 sets no ceiling. Not enforced on macOS or Windows. Node-based agent CLIs need several GiB of address space to start. |
| `agents.defaultPersona` | string | `""` | Default Persona. Default persona for new chats |

### General

| Key | Type | Default | What it does |
| --- | --- | --- | --- |
| `workflows.items` | json-array | `[]` | Saved workflows (hidden). Reusable mission presets. |
| `themeStudio.draft` | json-array | `[]` | Theme Studio Draft. Last Theme Studio draft |
| `github.executable` | string | `""` | GitHub CLI Executable. Path to the installed GitHub CLI (gh) used for pull requests. Empty searches PATH. |

### Environments

| Key | Type | Default | What it does |
| --- | --- | --- | --- |
| `environments.profiles` | json-array | `[]` | Environment profiles (hidden). Saved working directories, shells, variables, and tasks. |
| `environments.active` | string | `""` | Active environment (hidden). Profile applied to new terminals and tasks. |
| `health.runAfterAgentTurn` | boolean | `false` | Test after agent turns. Run the active environment’s test tasks after an agent changes files. |

### Editor

| Key | Type | Default | What it does |
| --- | --- | --- | --- |
| `lsp.enabled` | boolean | `true` | Language servers. Start installed language servers when opening a supported file. |
| `lsp.servers` | json-map | `{}` | Language server overrides (hidden). Configure executable and arguments by language. |
| `editor.breadcrumbs` | boolean | `true` | Breadcrumbs. Show the workspace path under editor tabs |
| `editor.fontSize` | number 8–32 | `13` | Font Size. Text size in pixels |
| `editor.fontFamily` | string | `""` | Font Family. Empty uses the theme's monospace font |
| `editor.lineHeight` | number 12–40 | `20` | Line Height. Line height in pixels |
| `editor.tabSize` | number 1–8 | `2` | Tab Size. Columns per tab stop |
| `editor.insertSpaces` | boolean | `true` | Insert Spaces. Indent with spaces |
| `editor.detectIndentation` | boolean | `true` | Detect Indentation. Use indentation detected in the file |
| `editor.wordWrap` | one of `off`, `on` | `"off"` | Word Wrap. Wrap long lines |
| `editor.minimap` | boolean | `false` | Minimap. Show a condensed view of the document |
| `editor.renderWhitespace` | one of `none`, `boundary`, `all` | `"none"` | Render Whitespace. Choose which spaces and tabs are visible |
| `editor.formatOnSave` | boolean | `false` | Format on Save. Format the document before saving |

### Layout

| Key | Type | Default | What it does |
| --- | --- | --- | --- |
| `layout.mode` | one of `chat`, `ide` | `"chat"` | Layout. Choose the chat-first layout or the IDE layout. |
| `layout.workbenchWidth` | number 20–75 | `52` | Workbench width (hidden). Width as a percentage of the window. |
| `layout.chatSidebarWidth` | number 220–420 | `272` | Chat sidebar width (hidden). Width of the chat navigation. |
| `layout.workbenchMaximized` | boolean | `false` | Workbench maximized (hidden). Expand the workbench over the conversation. |
| `layout.agentPanelWidth` | number 320–760 | `420` | Agent Panel Width (hidden). Width of the right agent panel |
| `layout.agentPanelVisible` | boolean | `false` | Agent Panel Visible (hidden). Show the agent conversation panel |
| `layout.panelHeight` | number 120–9007199254740991 | `280` | Panel Height (hidden). Height of the terminal panel in pixels |
| `layout.panelVisible` | boolean | `false` | Panel Visible (hidden). Show the terminal panel |
| `layout.sidebarWidth` | number 180–520 | `260` | Sidebar Width (hidden). Width of the Explorer sidebar in pixels |
| `layout.sidebarCollapsed` | boolean | `false` | Sidebar Collapsed (hidden). Hide the Explorer sidebar |

### Checkpoints

| Key | Type | Default | What it does |
| --- | --- | --- | --- |
| `checkpoints.auto` | boolean | `true` | Automatic checkpoints. Snapshot before editing agent turns. |
| `checkpoints.exclude` | string[] | `[]` | Checkpoint exclusions. Additional Git ignore patterns. |
| `checkpoints.maxFiles` | number 1–1000000 | `50000` | Maximum snapshot files. Maximum file count per checkpoint. |
| `checkpoints.maxBytes` | number 1–1073741824 | `1073741824` | Maximum snapshot bytes. Maximum total file bytes per checkpoint. |
| `checkpoints.keepAutomatic` | number 0–10000 | `50` | Automatic checkpoints to keep. Maximum recent unnamed automatic checkpoints. |
| `checkpoints.maxAgeDays` | number 0–3650 | `30` | Maximum automatic checkpoint age. Age in days for unnamed automatic checkpoints. |

### Notifications

| Key | Type | Default | What it does |
| --- | --- | --- | --- |
| `notifications.enabled` | boolean | `false` | Notifications. Show desktop notifications when the app is out of focus. |
| `notifications.onTurnFinished` | boolean | `true` | Agent turn finished. Notify when an agent turn finishes or fails. |
| `notifications.onNeedsAttention` | boolean | `true` | Needs attention. Notify when permissions or mission approvals are requested. |
| `notifications.sound` | boolean | `false` | Notification sound. Play a short chime with desktop notifications. |

### Appearance

| Key | Type | Default | What it does |
| --- | --- | --- | --- |
| `appearance.customVoices` | json-array | `[]` | Custom Voices. User voice profiles |
| `appearance.femboyMode` | boolean | `false` | Femboy Mode ♡. Pink theme, falling petals, your wallpapers, cute wording, and the femboy chat persona. |
| `appearance.femboyVariant` | one of `light`, `night` | `"light"` | Femboy Variant. Choose the light or night palette for Femboy Mode |
| `appearance.femboyMode.previous` | json-array | `[]` | Previous Preset Settings (hidden). Stored values to restore after Femboy Mode |
| `appearance.voice` | string | `"default"` | Voice. Wording used in the interface |
| `appearance.theme` | string | `"mono-dark"` | Theme. Active color theme |
| `appearance.accent` | string | `""` | Accent Color. Hex color. Empty uses the theme accent |
| `appearance.uiFontFamily` | string | `""` | UI Font Family. Empty uses the default interface font |
| `appearance.uiFontSize` | number 11–16 | `14` | UI Font Size. Base interface text size in pixels |
| `appearance.density` | one of `compact`, `comfortable`, `spacious` | `"comfortable"` | Density. Spacing of rows and controls |
| `appearance.motion` | one of `system`, `on`, `off` | `"system"` | Motion. Control interface animations |
| `appearance.customThemes` | json-array | `[]` | Custom Themes. Imported theme definitions |

### Privacy

| Key | Type | Default | What it does |
| --- | --- | --- | --- |
| `audit.retentionDays` | number 30–3650 | `365` | Audit log retention days. Older audit entries are removed in the background. Never less than 30 days. |
| `audit.maxRows` | number 10000–1000000 | `100000` | Audit log entries kept. Only the newest entries are kept. Never fewer than 10,000. |
| `privacy.usageRetentionDays` | number 1–3650 | `365` | Usage retention days. Older usage records are removed when the host starts. |

### Background

| Key | Type | Default | What it does |
| --- | --- | --- | --- |
| `background.animation` | one of `none`, `petals`, `stars` | `"none"` | Animation. Animate the workspace background |
| `background.animationDensity` | one of `low`, `medium`, `high` | `"medium"` | Animation Density. Number of particles |
| `background.animationSpeed` | number 0.25–3 | `1` | Animation Speed. Particle speed multiplier |
| `background.animationColor` | string | `""` | Animation Color. Hex petal color. Empty uses the theme accent |
| `background.wallpaper` | string | `""` | Wallpaper. Active wallpaper reference |
| `background.slideshow` | string[] | `[]` | Slideshow Images. Wallpaper references used in the slideshow |
| `background.slideshowMinutes` | number 1–240 | `5` | Slideshow Minutes. Minutes between wallpapers |
| `background.wallpaperOpacity` | number 10–100 | `100` | Wallpaper Opacity. Image opacity as a percentage |
| `background.wallpaperFit` | one of `cover`, `contain` | `"cover"` | Wallpaper Fit. How the image fills the viewport |
| `background.wallpaperPosition` | one of `left`, `center`, `right` | `"right"` | Wallpaper Position. Align the image horizontally |
| `background.wallpaperBlur` | number 0–24 | `0` | Wallpaper Blur. Image blur in pixels |
| `background.wallpaperOffsetX` | number -50–50 | `0` | Wallpaper Horizontal Offset. Shift the image by a percentage of the viewport width |
| `background.surfaceOpacity` | number 40–100 | `85` | Surface Opacity. Editor and shell surface opacity with a background |

### Keyboard Shortcuts

| Key | Type | Default | What it does |
| --- | --- | --- | --- |
| `keybindings.overrides` | json-object | `{}` | Keybinding Overrides. User shortcuts and explicitly unbound commands |

### Search

| Key | Type | Default | What it does |
| --- | --- | --- | --- |
| `search.exclude` | string[] | `["**/node_modules/**"]` | Files to Exclude. Glob patterns ignored by search and quick open |
| `search.useIgnoreFiles` | boolean | `true` | Use Ignore Files. Respect .gitignore and other ignore files |
| `search.maxResults` | number 100–100000 | `10000` | Maximum Results. The maximum matches in one search |

### Files

| Key | Type | Default | What it does |
| --- | --- | --- | --- |
| `files.autoSave` | one of `off`, `afterDelay`, `onFocusChange` | `"off"` | Auto Save. Choose when the editor saves changes automatically |
| `files.autoSaveDelay` | number 200–60000 | `1000` | Auto Save Delay. Milliseconds from the last edit to auto save |

### Terminal

| Key | Type | Default | What it does |
| --- | --- | --- | --- |
| `terminal.fontFamily` | string | `""` | Font Family. Empty uses the theme’s monospace font |
| `terminal.fontSize` | number 8–32 | `13` | Font Size. Terminal text size in pixels |
| `terminal.lineHeight` | number 1–2 | `1.2` | Line Height. Terminal line height multiplier |
| `terminal.cursorBlink` | boolean | `false` | Blink Cursor. Blink the terminal cursor |
| `terminal.cursorStyle` | one of `block`, `bar`, `underline` | `"block"` | Cursor Style. Shape of the terminal cursor |
| `terminal.scrollback` | number 100–100000 | `5000` | Scrollback. Lines kept in the terminal viewport history |
| `terminal.defaultShell` | string | `""` | Default Shell. Empty uses the host default shell |
| `terminal.copyOnSelect` | boolean | `false` | Copy on Select. Copy terminal selections to the clipboard |

### Settings the host owns

Two stored keys are not in the UI registry and have no field in the Settings view; each has its
own methods.

| Key | Scope | Written by | Read by |
| --- | --- | --- | --- |
| `routing.policy` | `user` or `workspace:<id>` (the workspace value wins) | `routing.setPolicy` (the routing panel in the Stack view); `settings.set` accepts it only when it parses as a routing policy | `routing.getPolicy`, `routing.recommend` and the spending-limit check before a metered turn (`crates/vc-agents/src/sessions.rs`, `effective_policy`) |
| `extensions.registry` | `user` | `extensions.*` methods only; `settings.set` and `settings.remove` refuse it with `permission_denied` | the extension methods, and the agent list (an enabled extension granted `process` contributes its ACP agents) |

With no stored policy, routing is `manual` with no order, no per-task overrides, fallback
handoffs allowed (`fallback.offer`), fallback to metered API accounts refused
(`fallback.allowMetered`) and no spending limits. A turn on a metered API account is refused with
`conflict` (details `kind: "spending_limit"`) once the day's or month's metered spend reaches its
limit, unless the user sends it past the limit, which is recorded. Example: rank agents in a fixed
order, use Codex first for reviews, allow fallback handoffs to metered accounts, and stop metered
turns after $5 a day:

```json
{"id": 1, "method": "routing.setPolicy", "params": {"scope": "user", "policy": {
  "mode": "ordered",
  "order": ["claude-acp", "codex-acp", "opencode-acp"],
  "perTask": { "review": ["codex-acp"] },
  "fallback": { "offer": true, "allowMetered": true },
  "spending": { "dailyUsd": 5, "monthlyUsd": null }
}}}
```

`mode` is one of `manual`, `ordered`, `cost`, `local_first`; `perTask` may hold `chat`, `edit`,
`plan` and `review` lists. Adapter ids in a list must be unique and nonempty; spending limits
must be finite and not negative.

## Server profiles

A server profile is created in **Remote Servers** or with `servers.create`, and changed with
`servers.update`. Its options (`ServerOptions`, `crates/vc-protocol/src/remote.rs`):

| Option | Type | Meaning |
| --- | --- | --- |
| `name` | string | Display name |
| `host`, `port`, `username` | string, number, string | SSH destination |
| `authMethod` | `key` \| `agent` \| `password` | Key file, SSH agent, or a password asked for at connect time and never stored |
| `keyPath` | string or null | Private key file for `key` |
| `jumpServerId` | string or null | Another profile used as the one jump host |
| `defaultDir` | string or null | Directory opened first on the server |
| `connectTimeoutSecs`, `keepaliveSecs` | number | Connection timeout and keepalive interval |
| `autoReconnect` | boolean | Reconnect with backoff (1, 2, 4 … 30 s plus jitter, 10 attempts) after a drop |
| `helperMode` | `persistent` \| `session` | `persistent`: the remote `viscosityd` outlives the connection and is stopped only explicitly; `session`: it ends with the connection. Absent in `servers.create` means `persistent`; absent in `servers.update` keeps the stored mode; profiles from before migration 0013 are `session` |

Project directories per server are stored separately (`servers.projects`, `servers.projectAdd`,
`servers.projectRemove`; migration 0014) and
are the only roots the remote daemon opens (`~/.viscosity-code/daemon.roots`). Example
`servers.create` parameters:

```json
{"name": "Build box", "host": "build.example", "port": 22, "username": "dev",
 "authMethod": "agent", "keyPath": null, "jumpServerId": null, "defaultDir": "/home/dev/src",
 "connectTimeoutSecs": 15, "keepaliveSecs": 30, "autoReconnect": true, "helperMode": "persistent"}
```

Server-side files and the systemd unit are described in [Remote server setup](REMOTE_SETUP.md).

## `viscosityd` command line

| Flag | Effect |
| --- | --- |
| `--port <PORT>` | Bind a port on IPv4 loopback; 0 (default) lets the OS choose |
| `--data-dir <PATH>` | Data directory instead of the platform default |
| `--root <PATH>` | Allow workspaces under this directory; repeatable; without it any directory the user can read is allowed |
| `--allow-origin <ORIGIN>` | Allow this browser origin; repeatable |
| `--token-file <PATH>` | Where to write the generated token (default `<data-dir>/daemon.token`) |
| `--token-stdin` | Read the token from one stdin line and exit when stdin closes (session-mode SSH attach) |
| `--helper-binary <PATH>` | A Linux x86-64 `viscosityd` this daemon may install on servers |
| `--insecure-memory-secrets` | Keep API credentials in memory instead of the OS credential store (tests only) |
| `--devin-test-endpoint <URL>` | Send Devin API calls to a loopback conformance server; requires `--insecure-memory-secrets` (tests only) |

Examples:

```sh
# Ubuntu / macOS
target/release/viscosityd --port 0 --root "$HOME/src" --allow-origin http://127.0.0.1:4173
```

```powershell
# Windows
target\release\viscosityd.exe --port 0 --root "$env:USERPROFILE\src"
```

## Environment variables

| Variable | Read by | Effect |
| --- | --- | --- |
| `VISCOSITYD_TOKEN` | `viscosityd` | Authentication token when it has at least 32 characters; otherwise a random token is written to the token file |
| `VISCOSITY_DATA_DIR` | desktop app | Data directory instead of the platform default (does not move the WebView2 profile) |
| `VISCOSITY_REAL_AGENTS` | tests | `1` opts in to the real-agent tests ([Testing](TESTING.md#opt-in-runs)) |
| `VISCOSITY_HELPER_LINUX_X64`, `VISCOSITY_HELPER_LINUX_X64_SHA256` | `scripts/dist.mjs` | Prebuilt Linux x86-64 helper to bundle, and its expected SHA-256 ([Building](BUILDING.md)) |
| `VITE_BUNDLE_PERSONAL_WALLPAPERS` | UI build | `1` bundles the personal wallpapers |
| `VISCOSITY_UI_SMOKE`, `VC_SMOKE_ARTIFACTS`, `VC_SMOKE_INJECT_FAILURE`, `VISCOSITY_SMOKE_DIAGNOSTICS` | debug desktop build, `e2e-desktop/self-smoke.mjs` | Desktop smoke plan, artifact directory, injected failure, diagnostics stream; ignored by release builds |
| `VISCOSITY_DESKTOP_BINARY`, `VISCOSITY_DESKTOP_PERFORMANCE` | `e2e-desktop/run.sh` | Desktop binary under test; `1` records the performance figures |
| `VC_CHROMIUM` | `tmp/playwright.local.config.ts` (container only) | Chromium executable for Playwright |
| `VISCOSITY_PERMISSION_ADDR`, `VISCOSITY_PERMISSION_TOKEN` | the permission bridge | Set by the host for the Claude Code permission MCP server it launches; not for users |

Agent processes do not inherit the whole environment: one policy in `vc-secrets`
(`environment`) passes what tools need and each vendor's own documented variables, and withholds
the daemon token, other vendors' keys and secret-named variables ([Security](SECURITY.md)).
