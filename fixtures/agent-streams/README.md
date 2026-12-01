# Agent stream fixtures

Real output captured on 2026-11-28 from the vendor CLIs' documented machine-readable modes, then
scrubbed: session/message/request identifiers replaced with stable placeholders, paths normalised to
`/workspace`, account-specific lists (MCP servers, plugins, skills, tools) emptied, rate-limit numbers
replaced. Shapes and field names are untouched. Use them as parser test input; do not hand-edit the
event structure.

| File | Produced by |
| --- | --- |
| `claude-stream.ndjson` | `claude -p "<prompt>" --output-format stream-json --verbose --include-partial-messages` (Claude Code 2.1.332), one text-only turn with partial `stream_event` deltas |
| `claude-multi.ndjson` | `claude -p --input-format stream-json --output-format stream-json --verbose --permission-mode acceptEdits`, two user turns on one process; turn 1 uses the Write and Read tools |
| `codex-stream.ndjson` | `codex exec --json "<prompt>"` (codex-cli 0.172.0), text-only turn |
| `codex-tool.ndjson` | `codex exec --json -s workspace-write "<prompt>"`, includes `file_change` items (the write failed inside that sandbox; the failure shape is intentional test input) |
| `acp-init-cursor.json` | response to ACP `initialize` (protocolVersion 1) from `cursor-agent acp` |
| `acp-init-agy.json` | response to ACP `initialize` (protocolVersion 1) from `agy acp` |

There is no captured `initialize` response for OpenCode or Grok Build: neither binary was available.
Their exchanges are reproduced by scripted stand-ins written from the vendors' repositories
(`crates/viscosityd/tests/fixtures/opencode_agent.py`, `grok_agent.py`), which are not captures.
