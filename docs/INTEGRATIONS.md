# Provider integrations: verified interfaces and boundaries

Checked on 2026-11-28. Each row says what was actually verified and how. "Local" means the interface
was read from the installed tool on the development machine (`--help`, status commands); "Docs" means
the vendor's primary documentation was fetched and read. Nothing here is a claim that the integration
is implemented; implementation status is tracked in `docs/ROADMAP.md`.

## Ground rules

1. A consumer subscription, an OAuth session, and an API key are three different things. The app
   never treats one as another and never converts one into another.
2. Subscription-backed access is used only by launching the vendor's own, unmodified CLI, which
   performs its own sign-in and holds its own credentials. Viscosity Code does not read, copy, store,
   proxy, or forward those credentials, and does not offer a vendor's account login inside its own UI.
3. Direct API access uses an API key the user supplies, stored in the OS credential store. Metered
   usage is always labelled as metered and is never selected silently.
4. No quota circumvention: no automatic account cycling, no credential sharing across profiles.
5. A metric the provider does not expose is displayed as "Unavailable".

## Verification summary

One row per provider the app integrates. "Live" is what was run against the vendor's real
product, with the date; "Stand-in" is what the automated tests run instead. Nothing in the
2.0 brief work (2026-11-30 onward) was verified live: no vendor CLI other than `claude` is
installed in the development environment and none is signed in. Details per provider follow in
the sections below.

| Provider | Surface (kind) | Authentication | Live | Stand-in in tests |
| --- | --- | --- | --- | --- |
| Claude Code | `claude -p` stream-json (native-cli); limit and sign-in reads from the CLI | the CLI's own sign-in or the user's key, never read by the app | 2026-11-28: text, file creation, resume, both permission decisions (Rust and Playwright, opt-in tests). Not rerun since | shell stand-ins in `agents.rs`, `adapter_contract_tests.rs`, e2e specs; scripted limit fixtures (`crates/vc-agents/tests/fixtures`) |
| OpenAI Codex | `codex exec --json` (native-cli); `codex app-server` for account and limit reads only | `codex login` (ChatGPT or key), never read by the app | 2026-11-28: a text turn; the sandboxed write was refused by Codex's workspace-write sandbox. `app-server` reads never run live | shell stand-ins; `crates/vc-agents/tests/fixtures/codex_app_server.py` |
| OpenCode | `opencode acp` (acp) | `opencode auth login` | Never | `crates/viscosityd/tests/fixtures/opencode_agent.py` |
| Grok Build | `grok agent --no-leader stdio` (acp) | `grok login` | Never | `grok_agent.py` |
| Devin cloud | REST API v3 (`cloud-api`, `devin.*`) | `cog_` service-user key in the OS credential store, organisation id | Never (Blocked: no key) | local conformance server (`crates/vc-host/src/devin_tests.rs`, `e2e/devin.spec.ts`) |
| Devin, Claude Code, Codex over ACP | `devin acp`, `claude-agent-acp`, `codex-acp` (acp) | each CLI's own sign-in | 2026-11-28: Claude and Codex ACP text, file creation and resume; Devin initialized and reported not signed in | `crates/viscosityd/tests/fixtures/acp_agent.py` |
| Cursor, Antigravity | `cursor-agent acp`, `agy acp` (acp) | each CLI's own sign-in | 2026-11-28: initialized; stopped at the account gate (payment method, not signed in) | `acp_agent.py` |
| OpenAI, Anthropic, Gemini, OpenRouter, Ollama, LM Studio, compatible APIs | HTTP APIs (http-api) | the user's API key in the OS credential store (none for local servers) | Never | loopback conformance servers (`crates/vc-providers/src/tests.rs`, `e2e/stack.spec.ts`, `e2e/routing.spec.ts`) |
| GitHub | the user's `gh` (pull requests, issues, checks); Git network operations through the user's `git` | `gh auth` and Git credential helpers, never read by the app | Never | `crates/vc-host/tests/fixtures/gh` |

The opt-in commands that rerun the live checks are in [Testing](TESTING.md#opt-in-runs).

## Integration surfaces

| Provider | Surface we will use | Kind | Auth owner | Verified |
| --- | --- | --- | --- | --- |
| Claude Code | `claude -p --output-format stream-json --verbose --include-partial-messages` with the prompt on stdin (the adapter does not pass `--input-format`); sessions via `--session-id` / `--resume`; permissions via `--permission-mode` and `--permission-prompt-tool` | native-cli | the `claude` binary (subscription sign-in or the user's API key) | Local: v2.1.332 help and `claude auth status`. Docs: `code.claude.com/docs/en/headless`, `.../legal-and-compliance` |
| OpenAI Codex | `codex exec --json` (JSONL events), `codex exec resume`, `-s` sandbox modes, `-C` working dir. `codex app-server` exists but is marked experimental, so it is not used for turns; it is used only to read account and plan limits (`usage.codexAccount`) | native-cli | the `codex` binary (`codex login`: ChatGPT sign-in or API key) | Local: codex-cli 0.172.0 help and `codex login status` |
| Devin (ACP) | `devin acp --process-model in-process` | acp | Devin CLI | 3000.15.14 negotiated v1 and opened a session. The first prompt required sign-in. File edits and resume were unverified. |
| Claude Code (ACP) | [`claude-agent-acp`](https://github.com/agentclientprotocol/claude-agent-acp/blob/main/README.md) | acp | Adapter and Claude Code | 0.113.0 negotiated v1. Text, an exact two-byte file write, and `session/load` passed. No API-key or OAuth-token environment variables were supplied. The result is consistent with the existing Claude Code sign-in. The adapter did not identify the credential it used. |
| Codex (ACP) | [`codex-acp`](https://github.com/agentclientprotocol/codex-acp/blob/main/README.md) | acp | Adapter and Codex | 2.12.1 negotiated v1. Text, an exact two-byte file write, and `session/load` passed in the advertised default `agent` mode. The adapter included Codex and used its existing authentication without a key supplied by this app. |
| Cursor | `cursor-agent acp` (ACP stdio server); fallback `cursor-agent -p --output-format stream-json`; `cursor-agent models` | acp / native-cli | the `cursor-agent` binary | Local: 2026.11.22-e9042b2 help, CLI status and ACP session setup. See Phase 2b. |
| Gemini CLI | ACP mode of `gemini` (still supported for API-key and enterprise users) | acp | the `gemini` binary | Docs only (ACP agents page). Not installed locally; flags must be re-checked at implementation time |
| Antigravity CLI (Gemini CLI successor) | `agy acp` (ACP stdio server); `agy -p --output-format stream-json`; `agy models` | acp / native-cli | the `agy` binary | Local: `agy` 1.5.18 help and ACP initialization. See Phase 2b. |
| OpenCode | `opencode acp` (OpenCode 2), built-in `opencode-acp` | acp | the `opencode` binary and its configured providers (`opencode auth login`) | Vendor repository read on 2026-11-30; exercised only against a scripted stand-in (`crates/viscosityd/tests/fixtures/opencode_agent.py`). No binary was run |
| Grok Build | `grok agent --no-leader stdio` with `GROK_DISABLE_AUTOUPDATER=1`, built-in `grok-acp` | acp | the `grok` binary (`grok login`) | Vendor repository and pinned ACP crates read on 2026-11-30; exercised only against a scripted stand-in (`grok_agent.py`). No binary was run |
| OpenAI API | Chat/Responses HTTP API with streaming; `GET /v1/models` | http-api | user's API key | To verify at implementation time against current API reference |
| Anthropic API | Messages API with streaming; models endpoint | http-api | user's API key | To verify at implementation time |
| Google Gemini API | `generateContent` streaming; models list | http-api | user's API key | To verify at implementation time |
| OpenRouter | OpenAI-compatible API; models list includes pricing | http-api | user's API key | To verify at implementation time |
| Ollama | Local HTTP API (`/api/tags`, `/api/chat`), OpenAI-compatible endpoint | http-api (local) | none | To verify at implementation time; not installed locally |
| LM Studio | Local OpenAI-compatible server | http-api (local) | none | To verify at implementation time; not installed locally |
| Other compatible APIs | User-defined base URL + key, OpenAI-compatible | http-api | user's API key | Generic adapter |

### Agent Client Protocol

ACP (agentclientprotocol.com) is JSON-RPC over stdio between a client (us) and an agent process.
Protocol v1 is stable; v2 is in Preview and changes the prompt lifecycle. The spec asks clients to
negotiate per connection and to keep v1 working. Phase 2b implements v1 using a small Tokio stdio client. Add v2 once
the agents we target negotiate it. Agents confirmed on the official agents page include Cursor, Gemini CLI, OpenCode, and GitHub Copilot CLI natively, and Claude
and Codex through separately maintained adapters. Viscosity Code lists those ACP integrations alongside the native CLI integrations. Captures for the three new ACP adapters are under `fixtures/agent-streams/`. Viscosity Code does not expose token usage or rate limits for ACP sessions.

## Boundaries that constrain the design

### Anthropic (primary source: `code.claude.com/docs/en/legal-and-compliance`, "Authentication and credential use")

- OAuth sign-in is for subscribers using Claude Code and Anthropic's own applications.
- Developers building products, including on the Agent SDK, "should use API key authentication".
  Third-party developers may not "offer Claude.ai login into their own applications", may not "route
  requests through Free, Pro, Max, or Ultra plan credentials on behalf of their users", and "may not
  collect, store, or intermediate Claude.ai credentials or session tokens".
- The same page states this does not "prevent an end user from signing in to the unmodified Claude
  Code binary with their own Claude subscription", and that the binary "must not be modified".

What we do: launch the user's installed, unmodified `claude` binary as a subprocess and read its
documented JSON stream. Sign-in happens in Claude Code's own flow (we can open a terminal running
`claude auth login`; we never render or handle the login ourselves). We do not embed the Agent SDK
with subscription credentials, do not read `~/.claude` credential files or the keychain entry, and do
not set or forward OAuth tokens. The separate "Anthropic API" account type takes an API key and is
labelled metered. The UI may say that it runs Claude Code; it does not use Anthropic's names or logos
as its own branding.

Open question for the owner: Anthropic's page directs questions about permitted authentication
methods for a specific product to their sales contact. If Viscosity Code is distributed to other
people, confirm with Anthropic that driving the unmodified CLI in headless mode from this app is
acceptable for subscription users.

The Claude ACP adapter is a separate ACP project built on the Claude Agent SDK. [Anthropic’s published guidance](https://code.claude.com/docs/en/legal-and-compliance.md) directs developers building products with the Agent SDK to API-key authentication and allows end users to sign in to the unmodified Claude Code binary with their own subscription. Viscosity Code handles neither credential for the adapter. The adapter’s authentication is governed by its implementation and Anthropic’s terms. Users distributing or relying on it should check those terms.

### OpenAI Codex, Cursor, Google

The same pattern applies: the vendor CLI owns sign-in (`codex login`, `cursor-agent login`, the `agy`
or `gemini` sign-in flow). We never read `~/.codex/auth.json`, Cursor's or Google's stored tokens.
Model lists come from the tool where it offers them (`cursor-agent models`, `agy models`); otherwise
models are entered by the user or shown as "Unavailable". Terms for each vendor must be re-read when
its adapter is implemented, and the result recorded here.

### Quota and usage data

Every usage figure carries one of the owner's four classes. The wire value (`Provenance`) and the
dashboard label:

| Class | Wire | Meaning | Produced by |
| --- | --- | --- | --- |
| Officially reported | `reported` | The vendor's tool or API sent the number through a documented interface | Token counts from Claude Code's `result`, `codex exec`'s `turn.completed`, OpenCode's `usage`, Grok Build's `_meta.usage`, an API account's stream; Grok Build's cost in ticks; Devin's `acus_consumed`; limit reports from Claude Code's `rate_limit_event` and Codex `account/rateLimits/read` |
| Locally measured | `observed` | This app counted it | Sessions and turns; a turn that ended without a usage report is recorded as `observed` with every token and cost figure unknown |
| Estimate | `estimated` | Computed from a price list | An API account's cost from the provider's model prices; Claude Code's `total_cost_usd`, which the CLI computes from its own price list (for a subscription sign-in it is not a charge) |
| Unsupported | (none) | The integration does not report usage at all | An adapter whose manifest has `usageReporting: unsupported`; its row reads "Unsupported" where a class would be |

A cost is shown as reported only when the vendor reported the amount; nothing computed from a price
list is labelled as billed. A value nobody reported reads "Unavailable", never zero. A limit report
is shown only while it is the provider's last report for the current window (its reset time is
known and in the future); afterwards it reads "Unavailable" with the time it was last reported.
Subscription quota that a vendor shows only inside its own interactive UI is "Unavailable"; we do
not scrape it.

### Multiple accounts

Several API keys for the same provider are supported as separate profiles. Several subscription
logins for the same vendor CLI are not implemented. If they are added, it will be only through that
CLI's documented profile or config-directory mechanism, each profile isolated, with switching always
an explicit user action.

### Phase 2a CLI verification

Rechecked [Claude Code legal and compliance](https://code.claude.com/docs/en/legal-and-compliance) and [OpenAI Terms of Use](https://openai.com/policies/terms-of-use/). The integration launches the vendor's published CLI with the end user's own authentication. It keeps vendor authentication and billing with the vendor CLI. Distribution remains subject to the applicable vendor terms.

Claude Code 2.1.332 accepts `manual` and invokes the configured MCP permission tool with `tool_name`, `input`, and `tool_use_id`. The real permission fixture uses an explicit Ask rule for the harmless echo command because Claude may otherwise approve it under its existing rules. Codex 0.172.0 accepts execution settings before the `resume` subcommand and JSON output flags on the subcommand. Additional instructions use the documented [developer_instructions configuration key](https://developers.openai.com/codex/config-reference) via `-c`.

The final Linux release recheck on 2026-11-28 verified Claude file creation, resume and both
permission decisions in Rust, plus file creation and permission approval through Playwright.
Codex passed its text turn. The workspace-write sandbox prevented the fixture's write, which
passed in full access in the disposable workspace.

### Phase 2b ACP verification

Rechecked the vendor [Cursor ACP docs](https://cursor.com/docs/cli/acp), [Cursor terms](https://cursor.com/terms-of-service), [Antigravity ACP docs](https://antigravity.google/docs/cli/acp) and [Antigravity terms](https://antigravity.google/terms). Both ACP integrations launch the installed CLI and leave sign-in with that CLI. The v1 client manages each turn's subprocess directly to preserve malformed-line diagnostics and partial output across cancellation and process exit.

Against Cursor 2026.11.22-e9042b2, `initialize` advertised `loadSession: true` and `session/new` exposed `agent`, `plan`, `ask` and a 49-choice model selector. Its first `session/prompt` ("Reply with exactly: acp-ok") returned "Add a payment method to continue". Against Antigravity 1.5.18, `initialize` advertised `loadSession: true`; `session/new` returned JSON-RPC error `-32000` (authentication required) before exposing modes or models. File creation and resume were skipped for both agents after those responses. The scripted ACP fixture verified tool calls and diffs, and loading a session without retaining replayed messages.

In the final Linux release recheck on 2026-11-28, Claude Code and Codex over ACP each passed
text, file creation and resume. Cursor again returned “Add a payment method to continue”.
Antigravity reported “Antigravity is not signed in. Sign in with its own CLI.” Devin initialized
and reported “Devin is not signed in. Sign in with its own CLI.” Those three runs stopped at
their account gates.

## Phase 3a API adapters

The API integrations are implemented from the providers' documentation and verified against local
conformance servers. They have not yet been verified against the live services in this build.

- OpenAI and custom OpenAI-compatible endpoints use [Chat Completions](https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create) and [List Models](https://developers.openai.com/api/reference/resources/models/methods/list).
- Anthropic uses [Messages streaming](https://platform.claude.com/docs/en/build-with-claude/streaming) and [List Models](https://platform.claude.com/docs/en/api/models/list).
- Gemini uses [streamGenerateContent](https://aistudio.google.com/api-reference/generate-content), [Models](https://aistudio.google.com/api-reference/models), and [API-key headers](https://aistudio.google.com/docs/api-key).
- OpenRouter uses [Streaming](https://openrouter.ai/docs/api/reference/streaming), [Models](https://openrouter.ai/docs/api/api-reference/models/list-all-models-and-their-properties), and [Usage Accounting](https://openrouter.ai/docs/cookbook/administration/usage-accounting).
- Ollama uses its [OpenAI-compatible endpoints](https://docs.ollama.com/api/openai-compatibility). LM Studio uses [Chat Completions](https://lmstudio.ai/docs/developer/openai-compat/chat-completions) and [List Models](https://lmstudio.ai/docs/developer/openai-compat/models).

API agents provide text chat. A user can explicitly attach workspace context. All provider redirects
are rejected. Phase 3b also recognizes OpenRouter-shaped `pricing.prompt` and
`pricing.completion` values from custom compatible model lists. These are treated as
USD per token and converted to USD per million tokens. Cost computed from them carries
its estimated provenance.

## Provider interface research, 2026-11-30

Research for the owner brief of 2026-11-30 (Codex, OpenCode, Grok Build, Devin). This section
records interfaces to build against. It does not say any of them is implemented; that status is in
`docs/IMPLEMENTATION_CHECKLIST.md`.

> **Evidence and its limit.** The vendors' documentation websites were not reachable from the
> research environment (network policy: `developers.openai.com`, `help.openai.com`, `opencode.ai`,
> `docs.x.ai`, `x.ai`, `docs.devin.ai`, `devin.ai`, `agentclientprotocol.com`, `zed.dev`). The
> evidence is therefore the vendors' official GitHub repositories, read on 2026-11-30 at the commits
> named per provider, and for two providers also vendor-published packages (Devin: the `devin` and
> `@cognition-ai/sdk` npm packages; Grok Build: the ACP crates its lockfile pins). Each provider
> report was re-read by an independent cross-check; where the two disagreed the cross-check is what
> is written here. **Nothing was exercised against a live service or an installed binary.** No
> vendor terms page was read.

Evidence marks used below:

- **Repo**: read in the vendor's repository (source, generated schema, or docs source) at the commit
  named in that provider's evidence line.
- **Pkg**: read in a vendor-published package at the named version (not a Git commit).
- **Unverified**: seen only as a search-result summary, inferred, or not read. Not to be built on
  without a check against the installed tool.

### Summary

| Provider | Surface this project uses | Kind | Launch vector or base URL | Sign-in owner |
| --- | --- | --- | --- | --- |
| Codex | `codex-acp` for turns; native `codex app-server` only to read account, plan and rate limits | acp (+ app-server reads) | `["codex-acp"]` or `["npx","-y","@agentclientprotocol/codex-acp"]`; `["codex","app-server"]` (stdio is its default transport) | Codex (`codex login`) |
| OpenCode | `opencode acp` (OpenCode 2) | acp | `["opencode","acp"]` | OpenCode (`opencode auth login`) |
| Grok Build | `grok agent stdio` | acp | `["grok","agent","--no-leader","stdio"]`, env `GROK_DISABLE_AUTOUPDATER=1` | Grok Build (`grok login`) |
| Devin (cloud) | REST API v3 | cloud-api | `https://api.devin.ai`, paths `/v3/organizations/{org_id}/...` | a `cog_` key the user creates and supplies |
| Devin (local CLI) | `devin acp`, already a built-in | acp | `["devin","acp","--process-model","in-process"]` | Devin CLI (`devin auth login`) |

Effect on the tables above: no existing row is contradicted by this research, so none was changed.
The OpenCode row (`opencode acp`) and the Devin (ACP) row keep their 2026-11-28 wording; the detail
below is newer. Grok Build and the Devin REST API had no row. **Cursor remains optional**: nothing
in this section depends on it, and its status is still the account gate recorded under Phase 2b.

### Codex (OpenAI)

Evidence: `openai/codex` main at `e251a645`, re-read at `9b64b432` (names unchanged);
`agentclientprotocol/codex-acp` at `9b985509` (v2.12.1, tag dated 2026-11-26). The protocol was read
from main, not from the `@openai/codex` ^0.172.0 release that codex-acp pins; that the two match
field for field is Unverified. Pin types with `codex app-server generate-json-schema --out <DIR>`
run against the installed binary.

**Surface and why.** The brief asks to prefer the Codex App Server. codex-acp is that path: it
starts `codex app-server` itself (`["app-server", ...]`, `experimentalApi: true`) and translates it
to ACP v1 and v2, so the existing ACP v1 client gets streaming, approvals, plans, model, effort and
sandbox selection and resume with no new protocol code. It bundles a compatible `@openai/codex`.
What ACP does not carry in structured form is the plan rate-limit meter (codex-acp shows it only as
text in its `/status` command), so a small native app-server client is used for `account/read`,
`account/rateLimits/read` and their notifications only. `codex app-server` is still labelled
`[experimental]` in the CLI help (Repo), so no stability is implied.

| Surface | Launch | Notes (Repo unless marked) |
| --- | --- | --- |
| codex-acp | `npx -y @agentclientprotocol/codex-acp`, or global `codex-acp`; no arguments starts the stdio ACP server | `--version` is the only documented argument. `src/index.ts` also handles undocumented `codex-acp login [args]` and `codex-acp cli [args]`. Env: `CODEX_API_KEY`, `OPENAI_API_KEY`, `CODEX_PATH`, `CODEX_CONFIG`, `MODEL_PROVIDER`, `DEFAULT_AUTH_REQUEST`, `INITIAL_AGENT_MODE` (`read-only`, `workspace-write`, `agent`, `agent-full-access`, `permission-profile:<profile-id>`), `NO_BROWSER`, `APP_SERVER_LOGS` |
| app-server | `codex [--config key=value]... app-server --listen stdio://` (stdio is the default; also `unix://`, `unix://PATH`, `ws://IP:PORT`, `off`) | `--stdio` equals `--listen stdio://`. Do not pass `--analytics-default-enabled` (first-party use). Unix-socket and WebSocket transports were not examined |
| `codex exec --json` | existing native-cli adapter, unchanged | One process per turn; rejects approval requests ("runs non-interactively and immediately rejects approval requests it receives"); no model list, no rate limits; cancel is killing the process |
| Not used | `@openai/codex-sdk` (wraps `codex exec --experimental-json`), `openai-codex` Python SDK (app-server client), `@zed-industries/codex-acp` (repository archived 2026-07-22, superseded) | |

**Authentication.**

- Sign-in belongs to Codex. `codex login` (browser, ChatGPT), `codex login --device-auth`,
  `codex login --with-api-key` (key on stdin), `codex login --with-access-token`,
  `codex login status`, `codex logout`. Every surface reuses Codex's own store under `CODEX_HOME`
  (Repo).
- Environment names: `OPENAI_API_KEY`, `CODEX_API_KEY`, `CODEX_ACCESS_TOKEN` (Repo).
  `CODEX_API_KEY` is honoured by `codex exec` and **not** by `codex app-server` (Repo).
- codex-acp advertises ACP `authMethods` with these ids (Repo, `src/CodexAuthMethod.ts`): `api-key`
  (always, first), `chat-gpt` (omitted when `NO_BROWSER` is set), `chat-gpt-device-code` (only when
  the client declares URL elicitation), `gateway` (only when the client sends
  `clientCapabilities.auth._meta.gateway === true`). A plain ACP v1 client sees `api-key` and
  `chat-gpt`. For `api-key` the key comes from the authenticate request's
  `_meta["api-key"].apiKey`, else `CODEX_API_KEY`, else `OPENAI_API_KEY`. It also implements
  `auth/status` (`authenticated`, `unauthenticated`, `not_required`, `unknown`) and pushes
  `auth/status_update`.
- App-server has its own login requests (`account/login/start` with `apiKey`, `chatgpt`,
  `chatgptDeviceCode`, `chatgptAuthTokens` and Bedrock variants; `account/login/cancel`;
  `account/logout`). They exist (Repo); this project does not call them (ground rule 2).
- Plan names. The repository README names "Plus, Pro, Business, Edu, or Enterprise". The
  `planType` enum read in the schema contains `free`, `go`, `plus`, `pro`, `prolite`, `promax`,
  `team`, `business`, `enterprise`, `edu`, `unknown` and further values
  (`self_serve_business_prolite`, `edu_plus`, `sci` and others). The brief's "ChatGPT Pro 20x" does
  not appear as a name in anything that was read.
- What a subscription grants: that ChatGPT sign-in draws on the plan's included Codex usage, that an
  API key is billed at API rates, and that a ChatGPT subscription provides no API key or API credit
  are all **Unverified** (search summaries of pages that could not be fetched). The repository
  confirms only the two sign-in paths.

**App-server wire details** (Repo; nothing was run, so event order is Unverified).

| Topic | Detail |
| --- | --- |
| Framing | Newline-delimited JSON, one message per line. Not true JSON-RPC 2.0: the server neither sends nor expects `"jsonrpc":"2.0"`. Request `{id, method, params?}` (id string or integer), notification `{method, params?}`, response `{id, result}`, error `{id, error:{code,message,data?}}`. codex-acp strips `jsonrpc` before writing; do the same and do not require it inbound. Whether an inbound `jsonrpc` member is tolerated is Unverified |
| Handshake | `initialize` `{clientInfo:{name, version, title?}, capabilities?:{experimentalApi, optOutNotificationMethods, ...}}` → `{userAgent, codexHome, platformFamily, platformOs}`; then client notification `initialized`. Other requests before it fail with "Not initialized" |
| Session lifecycle | `thread/start` (all optional: `model`, `modelProvider`, `cwd`, `approvalPolicy`, `approvalsReviewer`, `sandbox`, `config`, `baseInstructions`, `developerInstructions`, `ephemeral`, ...) → `{thread:{id,...}, model, modelProvider, cwd, approvalPolicy, approvalsReviewer, sandbox}`. Also `thread/list` (`{data, nextCursor, backwardsCursor}`), `thread/read`, `thread/fork`, `thread/archive`, `thread/delete`. `approvalPolicy`: `untrusted`, `on-request`, `never`, or `{granular:{...}}`. `sandbox`: `read-only`, `workspace-write`, `danger-full-access` |
| Resume | `thread/resume` `{threadId, excludeTurns?, ...}` |
| Turn | `turn/start` `{threadId, input: UserInput[], model?, effort?, cwd?, approvalPolicy?, sandboxPolicy?, ...}` → `{turn:{id, status, items, error?, ...}}`. `UserInput` is tagged by `type`: `text`, `image`, `localImage`, `audio`, `localAudio`, `skill`, `mention`. `turn/steer` `{threadId, expectedTurnId, input}` |
| Cancel | `turn/interrupt` `{threadId, turnId}` → `{}`; the turn ends with `turn/completed` and `turn.status` `interrupted`. `TurnStatus`: `completed`, `interrupted`, `failed`, `inProgress` |
| Streaming | Notifications `turn/started`, `turn/completed`, `item/started`, `item/completed`, `item/agentMessage/delta` (`{threadId, turnId, itemId, delta}`), `item/reasoning/*`, `item/plan/delta`, `turn/plan/updated`, `turn/diff/updated`, `item/commandExecution/outputDelta`, `item/fileChange/outputDelta`, `item/fileChange/patchUpdated`, `item/mcpToolCall/progress`, `error` (`{error:{message, codexErrorInfo, additionalDetails}, willRetry}`), `serverRequest/resolved` |
| Permission | Server-to-client requests answered with the same id. `item/commandExecution/requestApproval` → `{decision}`: `accept`, `acceptForSession`, `{acceptWithExecpolicyAmendment}`, `{applyNetworkPolicyAmendment}`, `decline` (turn continues), `cancel` (turn is interrupted). `item/fileChange/requestApproval` → `accept`, `acceptForSession`, `decline`, `cancel`. `item/permissions/requestApproval` → `{permissions, scope}` (`turn` or `session`). Others: `item/tool/requestUserInput` (experimental), `mcpServer/elicitation/request`, `item/tool/call`, `account/chatgptAuthTokens/refresh`, `attestation/generate`, legacy `applyPatchApproval` and `execCommandApproval`. Answer any unknown server request with an error; never leave it hanging |
| Model selection | `model/list` `{cursor?, limit?, includeHidden?, modelProvider?}` → `{data: Model[], nextCursor}`; `Model` has `id`, `model`, `displayName`, `description`, `hidden`, `isDefault`, `defaultReasoningEffort`, `supportedReasoningEfforts` |
| Review | `review/start` `{threadId, target, delivery?}` → `{turn, reviewThreadId}`; target `uncommittedChanges`, `baseBranch{branch}`, `commit{sha}`, `custom{instructions}`; `delivery` only `inline` |
| Account | `account/read` `{refreshToken?}` → `{account, requiresOpenaiAuth, userId}`; `account` is `{type:"apiKey"}` or `{type:"chatgpt", email, planType, workspaceName}`. Notification `account/updated` `{authMode, planType, reason}`. Do not use the v1 `getAuthStatus`, `getConversationSummary`, `gitDiffToRemote`: they are absent from the stable schema |
| Drift | Main's stable schema has 110 client request methods and `turn/start` has gained fields since the report; fields gated by `experimentalApi` were not enumerated |

**Usage and limits exposed.**

- Plan limits (Repo): `account/rateLimits/read` → `{rateLimits: RateLimitSnapshot,
  rateLimitsByLimitId, ordinaryUsageAllowed, rateLimitResetCredits, accountId, rateLimitUpsell}`.
  `RateLimitSnapshot`: `{limitId, limitName, planType, primary, secondary, credits:{hasCredits,
  unlimited, balance}, rateLimitReachedType, individualLimit:{limit, used, remainingPercent,
  resetsAt}, spendControlReached, normalModelSlug}`. `RateLimitWindow`: `{usedPercent,
  windowDurationMins, resetsAt}` with `resetsAt` in Unix seconds. Push: `account/rateLimits/updated`.
  `rateLimitReachedType`: `rate_limit_reached`, `workspace_owner_credits_depleted`,
  `workspace_member_credits_depleted`, `workspace_owner_usage_limit_reached`,
  `workspace_member_usage_limit_reached`.
- These reads need ChatGPT sign-in; an API-key session gets "authentication required to read rate
  limits" and therefore no plan meter. `account/usage/read` → `{summary, dailyUsageBuckets,
  threadUsage}` has the same requirement.
- Tokens (Repo): `thread/tokenUsage/updated` `{tokenUsage:{total, last, modelContextWindow}}` with
  `inputTokens`, `cachedInputTokens`, `cacheWriteInputTokens`, `outputTokens`,
  `reasoningOutputTokens`, `totalTokens`. `codex exec --json` gives per-turn `usage` on
  `turn.completed` only. codex-acp sends token usage as ACP `usage_update`.
- Not exposed by any of these: dollar billing for API-key use.

**Unsupported or unknown.** No HTTP API for local Codex was found (stdio, Unix socket, WebSocket
only). `codex cloud` was not investigated. The Node.js version codex-acp needs is not stated in its
`package.json`. That no structured rate-limit data reaches ACP clients rests on a search of
codex-acp's `src/` and `docs/`, not a line-by-line read.

**Terms.** No OpenAI terms page was read, so there is no verified statement permitting or
restricting a third-party app driving Codex under a user's ChatGPT sign-in. From the repositories:
`openai/codex`, both SDKs and codex-acp are Apache-2.0. Constraints this project keeps: sign-in stays
inside Codex, the app never holds ChatGPT credentials, plan limits are read-only data. The owner
should read OpenAI's current terms and the Codex auth and pricing pages before distribution.

**App-server reads as implemented (2026-12-01).** `usage.codexAccount` starts the Codex
executable the native adapter would run (`agents.codex.executable`, else `codex` on PATH) as
`codex app-server`, whose default transport is stdio; `--listen` is not passed, so a release
without that flag behaves the same. It writes newline-delimited JSON without a `jsonrpc` member and
accepts inbound messages with or without one; sends `initialize` (`clientInfo` name
`viscosity-code`, no experimental capabilities), the `initialized` notification, `account/read`,
and, for a ChatGPT sign-in only, `account/rateLimits/read`; then closes stdin and stops the process
(killed with its group after 2 s). The whole read is bounded to 20 s. Server notifications are
ignored and every server request is answered with JSON-RPC error `-32601`. From `account/read` it
keeps the sign-in (`account` null means signed out), the method (`apiKey` is "API key", `chatgpt`
is "ChatGPT") and `planType`; the e-mail address is never read. An API-key sign-in is reported as
"Codex plan limits are read only for a ChatGPT sign-in" and no limit read is sent. From the
snapshot it keeps `primary` and `secondary` (`usedPercent` / 100, `resetsAt`, the window length in
the label) and `rateLimitReachedType` as the status of the used-up window (of every window when
none is at 100 %). `rateLimitsByLimitId`, credits and `account/usage/read` are not read. Any answer
of another shape is reported as "Codex did not return limits in the expected form" and nothing is
stored. Limits are stored under the adapter id `codex`; `codex-acp` uses the same account and
shows them too. Agent turns stay on `codex-acp` and `codex exec`. **No Codex binary or account was
available**: this was exercised only against a scripted stand-in
(`crates/vc-agents/tests/fixtures/codex_app_server.py`) that reproduces the wire format above, not
against Codex.

**As implemented (2026-12-01).** Both agents are rows of `AcpAdapter::builtins()` and use the
generic ACP v1 client. The client never sends `authenticate` to them: an agent that answers
`auth_required` is reported as "<Agent> is not signed in. Sign in with its own CLI.", and sign-in
runs the vendor's own command in a terminal. Messages outside ACP (`_x.ai/...`, the bare
`x.ai/leader_reconnected`) and unknown `sessionUpdate` kinds are ignored, unknown requests are
answered with method-not-found. Usage is stored as `reported` from OpenCode's `usage` on the prompt
response (tokens only: the `usage_update` cost is the session's running total, not a turn's) and
from Grok Build's `_meta.usage` (tokens; cost only when present and not partial; nothing when
`usageIsIncomplete`). Cached input is counted inside the input total when the agent's own
`totalTokens` adds up without it, which was not checked against a live agent. `agentInfo.version`
below 2 from `opencode` is refused. A mode or model the agent reports on its own
(`current_mode_update`, `config_option_update`) is followed only when it is a choice of the
selector the session advertised; an update carrying `_meta["opencode/child-session"]` changes
neither, and a child's reply text is left out (its tool calls are shown). An ACP mode id never
skips the automatic checkpoint before a turn: the id is the agent's own word. A custom or
extension agent stored with the ID `opencode-acp` or `grok-acp` by an earlier build is left out
and reported as a problem of the built-in. No OpenCode or Grok binary and no account was
available: every statement here was exercised against scripted stand-ins that follow the notes
below.

### OpenCode

Evidence: `anomalyco/opencode` (the repository `sst/opencode` now resolves to), branch `dev` at
`d39473af`, re-read at `d04e56b1`. Current major is OpenCode 2 (`v2.4.3`, 2026-11-29); OpenCode 1
(`v1.19.6`) is legacy. Docs were read from the site's MDX sources in the repository. Per-command
flags other than `serve` and `acp` come from help fixtures of an unshipped Rust client.

**Surface and why.** `opencode acp` with the existing ACP v1 client: newline-delimited JSON-RPC on
stdio at ACP protocol version 1, one process for many sessions, a private server and no open port.
It avoids the V1-to-V2 server API break (the V2 OpenAPI document calls itself "Experimental HttpApi
surface", version `0.0.1`, and useful routes live under `/api/experimental/`). The brief says not to
mix legacy and current interfaces: target OpenCode 2 only. OpenCode 1 and 2 share the command name
`opencode` and are not installed side by side, so read `agentInfo.version` from the `initialize`
response to tell which one answered.

| Item | Detail (Repo unless marked) |
| --- | --- |
| Launch | `["opencode","acp"]`. Only command flag: `--login`. The docs example puts a global flag before the subcommand (`opencode --print-logs acp`). No `--cwd` or `--port` in V2 (V1 had them). The process exits when stdin closes |
| Install | `curl -fsSL https://opencode.ai/v2/install \| bash`, `npm install -g @opencode/cli`, `brew install anomalyco/tap/opencode-v2`. Binaries `opencode` and `opencode2`. `opencode-ai` and `@opencode-ai/sdk` are V1. Published npm state was not checked |
| Not used now | The V2 HTTP API (`opencode serve`, routes under `/api/...`, spec at `GET /openapi.json`, HTTP Basic with user `opencode` and password from `OPENCODE_PASSWORD`), `@opencode/client` (network client), `@opencode/sdk` (now an in-process host, not a client), `opencode run --format json` (line schema undocumented; types seen: `text`, `reasoning`, `tool_use`, `step_start`, `step_finish`, `error`, `background_wait`, `retry`) |
| If the HTTP API is added later | `opencode serve --stdio` prints one JSON line `{"url":...}` and **never prints the password**, so `OPENCODE_PASSWORD` must be supplied (`OPENCODE_SERVER_PASSWORD` is a fallback). OpenAPI ids of experimental routes carry an `experimental.` prefix (`experimental.usage.limits`); delete is `session.remove`; message list is `session.message.list`. The `x-opencode-directory` header value must be percent-encoded. The background service's registration file is `${XDG_STATE_HOME:-~/.local/state}/opencode/service.json` (`id`, `version`, `url`, `pid`, `password`) |

**Authentication.**

- Sign-in belongs to OpenCode: `opencode auth login [<target>] [--method <id>] [--answer key=value]`
  (alias `opencode login`), `opencode auth list [--format json]`, and `opencode auth logout`,
  `switch`, `export`, `import`, whose positionals are all optional (a picker or stdin is used when
  omitted). Credentials live in OpenCode's SQLite database (usual path
  `~/.local/share/opencode/opencode.db`). `GET /api/credential` returns secret values: never call or
  log it (Repo).
- Over ACP there is one auth method, id `opencode-login`. `authenticate` accepts only that id and
  collects nothing. A prompt without provider credentials fails with ACP `auth_required`. If the
  client sends `clientCapabilities.auth.terminal: true` the method becomes type `terminal` with
  args `["--login"]`: the client runs `opencode acp --login` in a terminal (exit 0 means success),
  reconnects and sends `initialize` again, and must not call `authenticate` (Repo).
- Plan names (Repo, `console/go.mdx`): **a plan named "Go Plus" exists.** Go is $10 per month, Go
  Plus $40 per month ("Higher usage limits"), Go Teams $20 per member per month with a two-member
  minimum. Go grants a curated model set under one allowance (5-hour window 20% of the monthly
  allowance, weekly 50%, reset Monday 00:00 UTC) and is "completely optional"; it grants nothing
  about the OpenCode software. Models are selected as `opencode-go/<model-id>`; pay-as-you-go Console
  models use provider id `opencode`. "Zen" is retired in the V2 docs.
- Console API keys look like `oc_sk_...` and are sent as a Bearer token. Whether OpenCode reads an
  `OPENCODE_API_KEY` variable is Unverified (it appears only in curl examples).

**ACP wire details** (Repo; whether the session methods beyond core v1 are stable ACP or draft RFDs
could not be checked, the ACP site being unreachable).

| Topic | Detail |
| --- | --- |
| Initialize | `protocolVersion: 1`, `agentInfo {name:"OpenCode", version}`. Capabilities: `loadSession: true`, `mcpCapabilities {http: true, sse: false}`, `promptCapabilities {embeddedContext: true, image: true}`, `sessionCapabilities {additionalDirectories, close, delete, fork, list, resume}`. It reads client capabilities `auth.terminal`, `elicitation.form`, `session.compaction`, `_meta["terminal-auth"]`, and the undocumented `_meta["opencode/child-session-updates"]` |
| Methods | `initialize`, `authenticate`, `session/new`, `session/load`, `session/list`, `session/delete`, `session/resume`, `session/close`, `session/fork`, `session/set_config_option`, `session/set_mode`, `session/prompt`, `session/cancel` (notification); the docs also name `elicitation/create` and `$/cancel_request` |
| Session lifecycle | `cwd` must be absolute. `session/list` returns up to 100 per page, with `cwd` filter and `cursor`. `session/close` interrupts and detaches but keeps the saved session. One prompt at a time per session; a second `session/prompt` errors. Prompt failure `data` has `errorName`, and `status` and `retryAfterMs` when the provider sent them |
| Resume | `session/load` replays saved messages; `session/resume` and `session/fork` do not. `cwd` must be the session's directory or another directory of the same project, else invalid params with `data.directory` |
| Cancel | `session/cancel` ends the prompt with `stopReason: "cancelled"`; pending permission requests are rejected; unfinished tool calls are reported `failed` |
| Permission | Exactly three options: `{optionId:"once", kind:"allow_once"}`, `{optionId:"always", kind:"allow_always"}`, `{optionId:"reject", kind:"reject_once"}`; a `diff` is included when a preview can be built |
| Model selection | Config options returned by `session/new`, `load`, `resume`, `fork`: id `model` (values `provider/model`; a `/variant` suffix also sets effort), id `effort` (category `thought_level`), id `mode`. Set with `session/set_config_option` `{sessionId, configId, value}`. The agent pushes `config_option_update`. This is also the only model list over ACP |
| Updates | `available_commands_update`, `config_option_update`, `session_info_update`, `tool_call`, `usage_update`, `compaction_update`, `compaction_summary_chunk`. Child-session updates arrive on the parent with `_meta["opencode/child-session"]`. A strict v1 client must tolerate unknown `sessionUpdate` kinds and `_meta` keys |
| Steering | Undocumented, unstable extension `_session/steering` `{sessionId, prompt: ContentBlock[]}` → `{outcome:"injected"}` or `{outcome:"promptRequired", reason:"noRunningTurn"}`, advertised as `_meta: {steering:{supported:true}}` on `initialize`. Queued delivery is HTTP-only |
| MCP | Client may pass stdio and HTTP MCP servers on session creation; no SSE, no MCP-over-ACP, no OAuth |

**Usage and limits exposed.**

- Over ACP (Repo): per-turn `usage` on the prompt response (`inputTokens`, `outputTokens`,
  `totalTokens`; the session only) and `usage_update` `{used, size, cost:{amount, currency:"USD"}}`
  covering the session and its children. **No plan or allowance information over ACP.**
- Go allowance is available only outside ACP: `GET /api/experimental/usage/limits` on a local
  OpenCode server (`go.rolling`, `go.weekly`, `go.monthly`, each `{percent, limited, resetsAt}` in
  milliseconds; `null` when not signed in), or `GET https://opencode.ai/inference/go/v1/usage` with a
  Go-covered Console key (docs text only; the endpoint was not called).
- No interface reports which of Go, Go Plus or Go Teams the user is on: only percentages and reset
  times.

**Unsupported or unknown.** No ACP method lists providers or reports sign-in state. Whether sessions
created through `opencode acp` appear in OpenCode's own TUI is not stated. The V2 `/api/event`
stream has no replay. V2 does not run language servers and does not load V1 plugins. Whether
`brew install opencode` installs V1 or V2 was not checked.

**Terms.** Hosted terms pages were not read. From the repository: the software is MIT; the README
asks that a project using "opencode" in its name state it is not affiliated. Go "is designed for
OpenCode and other coding agents"; the client-identification rules in the Go docs apply only to an
app that calls the Go inference endpoints itself, which this project does not: it drives the user's
own `opencode` binary.

### Grok Build (xAI)

Evidence: `xai-org/grok-build` main, cross-checked at HEAD `2bdd1d6a` ("Synced from monorepo",
2026-09-29; the report cites source revision `559751fd`); `agentclientprotocol/registry`
(`grok-build/agent.json`, version 1.0.96); crates `agent-client-protocol` 0.10.4 and
`agent-client-protocol-schema` 0.11.4 from crates.io, the versions the repository's `Cargo.lock`
pins (Pkg). The public repository is a periodic sync and may lag the shipped 1.0.96 binary.

**Surface and why.** Grok Build is a first-party ACP agent: the user guide documents
`grok agent stdio`, the ACP registry lists it with args `["agent","stdio"]`, and the source returns
`ProtocolVersion::V1` with `loadSession: true`. The existing ACP v1 client is enough.

| Item | Detail (Repo unless marked) |
| --- | --- |
| Launch | `["grok","agent","--no-leader","stdio"]` with env `GROK_DISABLE_AUTOUPDATER=1`. Agent flags go after `agent` and before the mode: `-m/--model`, `--reasoning-effort`, `--always-approve` (alias `--yolo`), `--reauth`, `--agent-profile`, `--plugin-dir`, `--leader`/`--no-leader`. Do not pass `--always-approve`: it suppresses permission prompts |
| Why `--no-leader` | With leader mode on (default from `[cli] use_leader`) the stdio process proxies a shared leader, injects a bare non-ACP notification `x.ai/leader_reconnected`, and may wrap extension payloads |
| Auto-update | `--no-auto-update` is valid only before the subcommand (`grok --no-auto-update agent stdio`); the environment variable works regardless |
| Without install | Registry distribution `@xai-official/grok@1.0.96` with args `["agent","stdio"]`. That the npm package exists and runs was not checked |
| Install | `curl -fsSL https://x.ai/cli/install.sh \| bash`; `irm https://x.ai/cli/install.ps1 \| iex`; WinGet id `xAI.GrokBuild`; `grok --version`; `grok update` |
| Fallback, not used | `grok -p "<prompt>" --output-format streaming-json`: one-shot per prompt, no interactive permission channel. Other transports: `grok agent serve --bind 127.0.0.1:2419 --secret <token>` (WebSocket), `grok agent headless --grok-ws-url ...` |

**Authentication.**

- Sign-in belongs to the `grok` binary: browser sign-in with grok.com, cached in `~/.grok/auth.json`
  (0600); `grok login` (OAuth at `auth.x.ai`), `grok login --device-auth`, `grok logout` (Repo).
- API key: `XAI_API_KEY` (legacy alias `GROK_CODE_XAI_API_KEY`). It is a fallback below a per-model
  key and below the session token in `auth.json`. Other names: `GROK_HOME`, `GROK_AGENT_SECRET`,
  `GROK_AGENT_METADATA`, `GROK_LOG_FILE`, `RUST_LOG`, `GROK_OIDC_ISSUER`, `GROK_OIDC_CLIENT_ID`,
  `GROK_AUTH_PROVIDER_COMMAND` (Repo).
- ACP auth method ids: `xai.api_key`, `cached_token`, `grok.com`, `oidc` (the last two mutually
  exclusive). `initialize` returns `_meta.defaultAuthMethodId` and already sets it as the session's
  method, so an explicit `authenticate` is needed only when that value is null; then `session/new`
  and `session/load` fail with ACP `auth_required` ("no auth method id provided") until the client
  calls `authenticate` or the user runs `grok login`. An unsupported id returns invalid params.
  **`authenticate` with `xai.api_key` persists the environment key into `auth.json`** (Repo): a
  side effect to weigh against ground rule 1 before sending that id.
- Tiers the client recognises (Repo, `tier.rs`): Free, X Basic, X Premium, X Premium+, SuperGrok,
  SuperGrok Lite, SuperGrok Heavy. A paywall gate lifts for any active non-Free tier; which tiers
  qualify is decided server-side. Which tiers include Grok Build today and the allowance per tier
  are **Unverified** (search snippets conflict).
- A consumer subscription is not shown anywhere to grant `api.x.ai` access (Repo material; terms
  not read).

**ACP wire details** (Repo and Pkg; verified against source and the pinned crates, not the shipped
binary).

| Topic | Detail |
| --- | --- |
| Framing | Newline-delimited JSON-RPC 2.0 on stdio; logs on stderr (drain it) |
| Initialize | `protocolVersion: 1`. `loadSession: true`; `promptCapabilities.embeddedContext: true` only (no image, no audio); `mcpCapabilities {http: true, sse: true}`; `sessionCapabilities` `close`, `list`, `resume`. Result `_meta`: `defaultAuthMethodId`, `agentVersion`, `modelState`, `availableCommands` and others |
| Session lifecycle | `session/new` `{cwd, mcpServers, _meta?}` must follow `initialize`. `_meta` keys: `sessionId` (must be a UUID), `modelId`, `yoloMode`, `autoMode`, `pluginDirs`, and per the docs `rules`, `systemPromptOverride`, `agentProfile`. Response: `sessionId`, `models`, `configOptions`, `_meta`; no `modes`. Also `session/list`, `session/close`. Sessions persist under `~/.grok/sessions/` |
| Resume | `session/load` `{sessionId, cwd, mcpServers}`; `session/resume` rejects non-empty `additionalDirectories` |
| Prompt and streaming | `session/prompt` `{sessionId, prompt:[{type:"text", text}]}`; `session/update` with `sessionUpdate` `agent_message_chunk`, `agent_thought_chunk`, `tool_call`, `tool_call_update`, `plan`; also `config_option_update` |
| Cancel | `session/cancel` notification, optional `_meta.cancelTrigger` |
| Permission | Standard `session/request_permission`. The option ids and kinds the agent sends were not located (repository client code uses `allow-once`, `reject-once`): render whatever options arrive. Other blocking reverse requests: `_x.ai/ask_user_question`, `_x.ai/exit_plan_mode`, `_x.ai/mcp/elicit`; whether they are gated on a client capability is Unverified |
| Model selection | `session/set_config_option` with a **flat** value: `{"sessionId":"...","configId":"reasoning_effort","value":"high"}`. The nested `{"value":{"value":"high"}}` printed in the vendor docs fails to deserialize (shown by a probe compiled against the pinned schema crate, not by running `grok`). Config ids `model` and `reasoning_effort` (`minimal`, `low`, `medium`, `high`, `xhigh`); the response is the full option list; an unknown id is invalid params. Model list: `configOptions` and `models` on `session/new`, and `_meta.modelState` on `initialize` |
| Extensions | On the wire every extension carries the ACP underscore prefix: `_x.ai/session/usage`, `_x.ai/billing`, `_x.ai/models/list`; a bare `x.ai/...` request returns method-not-found. Params are sent unwrapped. `_x.ai/toggle_plan_mode` `{sessionId}` and `_x.ai/permissions/reset` are notifications, not requests. Answer unknown `_x.ai/*` requests with an error and ignore unknown `_x.ai/*` notifications |
| Modes | Mode ids `default` and `plan` appear in source; the full advertised list, and whether `modes` ever reaches ACP clients, is Unverified |

**Usage and limits exposed.**

- Per prompt (Repo): the prompt response carries `_meta.usage`, camelCase with totals flattened:
  `inputTokens`, `outputTokens`, `totalTokens`, `cachedReadTokens`, `cacheCreationTokens`,
  `reasoningTokens`, `modelCalls`, `apiDurationMs`, optional `costUsdTicks` (1e10 ticks per USD) and
  `costIsPartial`, plus `modelUsage.<modelId>`, `numTurns`, optional `usageIsIncomplete`. Trust a
  cost only when present and neither flag is set; absence means unreported, not free.
- Per session (Repo): `_x.ai/session/usage` `{sessionId}` → `{usage}`; totals reset when a session
  is resumed in a new process.
- Account allowance (Repo): `_x.ai/billing`, which requires grok.com sign-in, not an API key:
  `{config:{creditUsagePercent, currentPeriod:{type, start, end}, onDemandCap, onDemandUsed,
  prepaidBalance, ...}, on_demand_enabled, subscription_tier}`. These two extensions appear in
  source only, not in the user guide.
- No rate-limit header or requests-per-minute figure was found.

**Unsupported or unknown.** Payloads of `_x.ai/models/list` and the `_x.ai/auth/*` methods were not
read. Image and audio prompt content are not advertised. No captured `initialize` from a real
process exists.

**Terms.** `x.ai/legal/terms-of-service` was not read. The ACP registry marks the distributed
binary `proprietary`; the source repository states first-party code is Apache-2.0. The user guide
lists third-party ACP clients, so embedding over ACP is a documented use. This project launches the
official binary (every start, the version probe included, with `GROK_DISABLE_AUTOUPDATER=1`),
leaves `~/.grok/auth.json` alone, and does not call the private endpoints seen in source. Neither
`_x.ai/billing` nor `_x.ai/session/usage` is called: plan and allowance read "Unavailable", and
the only usage stored is a turn's `_meta.usage`. Whether the terms restrict third-party use of a
subscription sign-in is unknown.

### xAI: three separate products

| Product | What it is | Integration here |
| --- | --- | --- |
| Grok Build | Coding agent CLI (`grok`), ACP agent, subscription or API-key sign-in owned by the binary | ACP, as above |
| xAI API | Metered HTTP API, API key from `console.x.ai`, billed separately from any subscription | Would be an `http-api` account with the user's key, labelled metered. Base URL `https://api.x.ai/v1`, `POST /v1/chat/completions`, `POST /v1/responses` and Bearer auth are **Unverified** (docs host blocked). The official Python SDK README confirms only that it is gRPC-based and uses `XAI_API_KEY` |
| Persistent Grok bot ("Grok Bot") | Appears in search results as a persistent cloud agent; no page could be fetched | **None.** No officially documented external control interface (API, SDK, CLI, webhook, ACP) was found. No adapter is built and no support is claimed |

### Devin (Cognition)

Evidence: npm `@cognition-ai/sdk@0.0.1-beta.9` (Pkg; Fern-generated v3 client; npm dist-tag `beta`,
`latest` is 0.0.0); npm `devin@3000.15.14-linux-x64` (Pkg; bundled docs and man pages, binary not
run); `CognitionAI/terraform-provider-devin` at `921fd63`; `CognitionAI/devin-cli` at `eb11ea0`
(README only); `agentclientprotocol/registry` at `1541962` (entry and probe matrix). **Every REST
session path, body field and enum below rests on the beta SDK alone.** The Terraform provider's
OpenAPI file contains no session, message, attachment or `/v3/self` path; it confirms only the spec
title "Devin API v3", the bearer scheme and enterprise paths. Whether the live API matches the beta
SDK is Unverified.

**Surface and why.** Devin runs in its own cloud. Delegating a task, polling it and collecting the
pull-request URL (scenario E) needs REST v3: it returns `pull_requests[].pr_url`,
`structured_output` and `acus_consumed`. v1 and v2 are not targeted. The local `devin acp` built-in
stays as it is. `devin acp --cloud` relays stdio ACP to Devin's cloud; it is recorded here and not
relied on, because whether it streams to a plain ACP v1 client is untested.

**What the app implements (package 2b).** Methods `devin.*` on the host. A Devin API account
holds a `cog_` key in the OS credential store only and an organisation id the user enters (filled
from `/v3/self` when it reports one; never replaced; an empty value clears it, and it cannot change
while sessions of the account are followed). Session and organisation ids `.` and `..` are refused,
because a URL would drop them as path segments. Requests go only to `https://api.devin.ai` and
redirects are refused; `viscosityd --devin-test-endpoint <http loopback URL>` points them at a
conformance server for tests and is accepted only with `--insecure-memory-secrets`, so no key from
the OS credential store is sent there. Successful answers are read up to 8 MiB. Create sends `prompt`, `title` and `max_acu_limit` only. The
organisation list is read with `qs[first]` and `qs[after]`; messages with flat `first` and `after`.
`created_at` and `updated_at` are read as seconds below 1e11 and milliseconds above (their unit is
unconfirmed). Followed sessions are polled every 15 s, with doubling backoff per session and the
vendor's `Retry-After` for every session of that account on a 429. Polling stops at `exit`, `error`,
`suspended`, and `running` with detail `finished`. A message wakes the session: it is polled again
(for up to 10 minutes while it still reports itself settled, since the vendor resumes a suspended
session by itself) until an answer shows it active or ended. An answer to a request older than
the stored one is not kept, so a slow poll cannot undo a terminate. A 401 is `permission_denied` with
`details.kind` `auth` and the vendor's (redacted) message. None of this was run against the live
API.

| Item | Detail |
| --- | --- |
| Base URL | `https://api.devin.ai` (Repo and Pkg); header `Authorization: Bearer <cog_ token>` |
| Sessions (Pkg) | `POST` and `GET /v3/organizations/{org_id}/sessions`; `GET` and `DELETE /v3/organizations/{org_id}/sessions/{devin_id}` (`DELETE` takes optional query `archive`); `POST .../sessions/{devin_id}/archive`; `GET` and `POST .../sessions/{devin_id}/messages`; `GET .../sessions/{devin_id}/attachments`; `GET`, `POST`, `PUT .../sessions/{devin_id}/tags` |
| Other (Pkg) | `GET /v3/self`; `POST /v3/organizations/{org_id}/attachments` (multipart field `file`); `GET /v3/organizations/{org_id}/attachments/{uuid}/{name}`; `GET /v3/organizations/{org_id}/consumption/daily` and `/consumption/daily/sessions/{session_id}`; enterprise mirrors under `/v3/enterprise/...` |
| ACP (Pkg, registry) | `devin acp [--agent-type] [--model] [--refusal-fallback] [--cloud] [--process-model <daemon\|in-process>]`. Registry probe on 2026-11-30: `protocolVersion` 1, auth methods `agent` and `terminal`, `loadSession: true` advertised, `session/new` and `session/list` succeeded, `session/load` was **not** exercised, `session/fork`, `session/resume`, `session/stop`, `session/set_model` gave no response |
| No JSONL mode | `devin -p` prints text; no `--output-format` exists in the bundled docs |

**Authentication.**

- REST uses a `cog_` credential: a service-user key or a personal access token (Pkg). Legacy
  organisation keys have prefix `apk_` and belong to v1 and v2 (prefix Pkg; legacy status
  Unverified).
- `GET /v3/self` returns `principal_type` (`service_user`, `pat_user`, `devin_brain`,
  `windsurf_session`) and an `org_id` that is optional and nullable, so the account form must accept
  an organisation id from the user. Treat the id as opaque (the SDK says prefix `org-`, a CLI doc
  shows `org_...`). Session ids have prefix `devin-` (Pkg).
- There is no single official environment variable. Names seen per tool: `DEVIN_TOKEN`,
  `DEVIN_API_URL`, `DEVIN_ORG_TOKEN` (Terraform provider, Repo); `DEVIN_API_KEY`, `DEVIN_BASE_URL`,
  `DEVIN_ORG_ID` (vendor SDK, Pkg). Whether a personal token needs an `x-cog-org-id` header on v3 is
  unknown.
- CLI and ACP: sign-in belongs to the CLI (`devin auth login`). `devin acp` reads `WINDSURF_API_KEY`
  if set, otherwise the stored login, and accepts credentials through ACP `authenticate` (Pkg).
- Plan names: that self-serve plans are Free, Pro, Max and Teams with Enterprise separate, and so
  that a plan named "Max" exists, comes only from search summaries: **Unverified.** Which plans
  include REST API access is unconfirmed. Nothing read says a subscription login yields a REST
  token; REST needs a `cog_` key the user creates.
- Permission names, key expiry defaults and where keys are created are Unverified.

**REST wire details** (Pkg unless marked).

| Topic | Detail |
| --- | --- |
| Create | `POST .../sessions` body: `prompt` (required), `title`, `tags`, `max_acu_limit`, `playbook_id`, `repos`, `attachment_urls`, `knowledge_ids`, `secret_ids`, `session_secrets`, `platform`, `resumable`, `bypass_approval`, `devin_mode` (`normal`, `fast`, `lite`, `ultra`, `fusion`), `structured_output_schema` (JSON Schema Draft 7, max 64 KB, no external `$ref`), `structured_output_required`. No `idempotent` and no `snapshot_id` field. No issue field: put the issue URL in `prompt`; the `repos` value format is unconfirmed |
| Session object | `session_id`, `url`, `org_id`, `status`, `status_detail`, `title`, `tags`, `acus_consumed`, `created_at`, `updated_at`, `pull_requests[{pr_url, pr_state}]`, `structured_output` (only on get and list), `origin`, `parent_session_id`, `child_session_ids`, `is_archived` |
| Status | `status`: `new`, `claimed`, `running`, `exit`, `error`, `suspended`, `resuming`. `status_detail`: `working`, `waiting_for_user`, `waiting_for_approval`, `finished`, `inactivity`, `user_request`, `usage_limit_exceeded`, `out_of_credits`, `out_of_quota`, `no_quota_allocation`, `payment_declined`, `org_usage_limit_exceeded`, `total_session_limit_exceeded`, `error`. A finished task is `status` `running` with `status_detail` `finished` |
| List | Filter names: `first`, `after`, `session_ids`, `tags`, `origins`, `repo_names`, `is_archived`, `created_after`, `updated_after` and others. The SDK sends them for the organisation endpoint under one bracketed key (`qs[first]=...`); the flat form (`?first=...`) is Unverified. Page shape `{items, end_cursor, has_next_page, total}` |
| Progress | No streaming and no session webhook in the client. Poll `GET` session; read `GET .../messages` (flat `first`, `after`; items `{event_id, source: "devin"\|"user", message, created_at}`). Polling interval guidance is Unverified. Honour 429; the SDK retries 408, 429 and 5xx. Typed errors: 401, 403, 404, 409, 422, 429 |
| Send | `POST .../messages` `{message, attachment_urls?}` → session; a suspended session resumes automatically |
| Cancel | `DELETE .../sessions/{devin_id}` terminates; `POST .../archive` archives and puts a running session to sleep. No cancel-turn endpoint |
| Model selection | No model field appears in the create body that was read; `devin_mode` is the only selector seen |
| Outputs | `pull_requests`, `structured_output`, attachments list `[{attachment_id, name, url, source, content_type}]` |

**ACP details for the built-in** (Pkg). The vendor SDK defaults to ACP v2; `session/resume` and
`session/close` are v2-only there, so a v1 host uses `session/load` (which replays the transcript).
Model change is `session/set_config_option` `{sessionId, configId: "model", value}`; in results the
option's key is `id` on ACP v1 and `configId` on v2. For
`--cloud`, organisation and repositories are config options `org_id` and `repos` set before the
first prompt, `session/new` is sent with `cwd: ""`, and the SDK sets
`clientCapabilities._meta["cognition.ai/messageGrouping"] = true` with the comment that without it
the cloud proxy suppresses streaming on v1; whether that applies through the CLI relay is
Unverified. Vendor extensions use the prefix `_cognition.ai/`.

**Usage and limits exposed.**

- Per session (Pkg): `acus_consumed` on every session object; `max_acu_limit` on create caps a
  session.
- Consumption (Pkg): `GET .../consumption/daily` with `time_after`, `time_before` → `total_acus`
  and `consumption_by_date[{date, acus, acus_by_product}]`.
- **No REST endpoint returning the plan name or remaining self-serve quota was found.** An ACP
  extension `_cognition.ai/billingInformation` exists by name only; its payload was not read.

**Unsupported or unknown.** No idempotency mechanism on create. Semantics of `session_links`, the
`resumable` default, the `devin_id` query parameter and the time unit of `created_at` are
unconfirmed. Numeric rate limits were not found. GitHub App setup steps on Devin's side are
Unverified.

**Terms.** Cognition's platform terms were not read (the ACP registry lists the CLI licence as
`proprietary` with that URL). From vendor material: the SDK is MIT and beta-only; "partner builds"
of the CLI are restricted to approved organisations. Listing in the public ACP registry indicates
that a third-party ACP host launching `devin acp`, with the user signed in to their own account, is
an intended use.
