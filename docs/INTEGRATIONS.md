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

## Integration surfaces

| Provider | Surface we will use | Kind | Auth owner | Verified |
| --- | --- | --- | --- | --- |
| Claude Code | `claude -p --output-format stream-json --input-format stream-json --verbose --include-partial-messages`; sessions via `--session-id` / `--resume`; permissions via `--permission-mode` and `--permission-prompt-tool` | native-cli | the `claude` binary (subscription sign-in or the user's API key) | Local: v2.1.332 help and `claude auth status`. Docs: `code.claude.com/docs/en/headless`, `.../legal-and-compliance` |
| OpenAI Codex | `codex exec --json` (JSONL events), `codex exec resume`, `-s` sandbox modes, `-C` working dir. `codex app-server` exists but is marked experimental, so it is not the default | native-cli | the `codex` binary (`codex login`: ChatGPT sign-in or API key) | Local: codex-cli 0.172.0 help and `codex login status` |
| Devin (ACP) | `devin acp --process-model in-process` | acp | Devin CLI | 3000.15.14 negotiated v1 and opened a session. The first prompt required sign-in. File edits and resume were unverified. |
| Claude Code (ACP) | [`claude-agent-acp`](https://github.com/agentclientprotocol/claude-agent-acp/blob/main/README.md) | acp | Adapter and Claude Code | 0.113.0 negotiated v1. Text, an exact two-byte file write, and `session/load` passed. No API-key or OAuth-token environment variables were supplied. The result is consistent with the existing Claude Code sign-in. The adapter did not identify the credential it used. |
| Codex (ACP) | [`codex-acp`](https://github.com/agentclientprotocol/codex-acp/blob/main/README.md) | acp | Adapter and Codex | 2.12.1 negotiated v1. Text, an exact two-byte file write, and `session/load` passed in the advertised default `agent` mode. The adapter included Codex and used its existing authentication without a key supplied by this app. |
| Cursor | `cursor-agent acp` (ACP stdio server); fallback `cursor-agent -p --output-format stream-json`; `cursor-agent models` | acp / native-cli | the `cursor-agent` binary | Local: 2026.11.22-e9042b2 help, CLI status and ACP session setup. See Phase 2b. |
| Gemini CLI | ACP mode of `gemini` (still supported for API-key and enterprise users) | acp | the `gemini` binary | Docs only (ACP agents page). Not installed locally; flags must be re-checked at implementation time |
| Antigravity CLI (Gemini CLI successor) | `agy acp` (ACP stdio server); `agy -p --output-format stream-json`; `agy models` | acp / native-cli | the `agy` binary | Local: `agy` 1.5.18 help and ACP initialization. See Phase 2b. |
| OpenCode | ACP mode (`opencode acp`) | acp | the `opencode` binary and its configured providers | Docs only (ACP agents page). Not installed locally |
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

Only data a tool or API reports through a documented interface is shown as "reported". Token counts
taken from a stream's usage events are "observed". Cost computed from a price list is an "estimate"
and is labelled as such. Subscription quota that a vendor shows only inside its own interactive UI is
"Unavailable"; we do not scrape it.

### Multiple accounts

Several API keys for the same provider are supported as separate profiles. Several subscription
logins for the same vendor CLI are supported only through that CLI's documented profile or
config-directory mechanism, each profile isolated, and switching is always an explicit user action.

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
