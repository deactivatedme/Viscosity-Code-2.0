# Scripted fixtures (not captures)

No vendor CLI could be driven to a real usage limit here, so these files are scripted from the
captured lines in `fixtures/agent-streams` with only the values named below changed. They are
not vendor output.

| File | Built from | Changed |
| --- | --- | --- |
| `claude-limit-rejected.ndjson` | `claude-stream.ndjson` lines 1, 2 and 11 | `rate_limit_info.status` and its window's `status` set to `rejected` (the value Claude Code reports for a refused window, audit verifier note), utilisation 1.0; the result has `is_error: true` and placeholder `result` text |
| `claude-api-429.ndjson` | the same lines | the result has `is_error: true` and `api_error_status: 429` (the field is in the captured result; 429 is named in the audit's verifier note) |
| `claude-api-500.ndjson` | the same lines | as above with `api_error_status: 500`: an error that is not a limit stays a vendor error |
| `codex-turn-failed.ndjson` | `codex-stream.ndjson` lines 1 and 2 | ends with `turn.failed {error: {message}}`, the shape in Codex's `exec_events.rs`; the message names no limit because Codex's limit text is not known: the limit comes from Codex's own limit report |

`codex_app_server.py` is a scripted stand-in for `codex app-server`; see its docstring.
