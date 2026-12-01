"""Scripted stand-in for `opencode acp` (OpenCode 2). Not OpenCode.

It reproduces the ACP exchange read in the vendor's repository on 2026-11-30
(docs/INTEGRATIONS.md, "OpenCode"); no OpenCode binary was run. Every frame the
client sends is appended to `opencode-wire.jsonl` in the working directory.
A file named `opencode-signed-out` there makes prompts fail with auth_required,
`opencode-v1` makes the agent report OpenCode 1.
"""
import json
import os
import sys

if sys.argv[1:] == ["--version"]:
    print("2.4.3")
    sys.exit(0)
assert sys.argv[1:] == ["acp"], sys.argv

SESSION = "ses_123"
config = {"model": "anthropic/claude-sonnet-5-5", "effort": "medium", "mode": "build"}
CHOICES = {
    "model": ("model", ["anthropic/claude-sonnet-5-5", "opencode-go/kimi-k3"]),
    "effort": ("thought_level", ["low", "medium", "high"]),
    "mode": ("mode", ["build", "plan"]),
}


def options():
    return [dict(id=id, name=id.title(), category=category, type="select", currentValue=config[id],
                 options=[dict(value=value, name=value) for value in values])
            for id, (category, values) in CHOICES.items()]


def emit(frame):
    print(json.dumps(dict(jsonrpc="2.0", **frame)), flush=True)


def read():
    line = sys.stdin.readline()
    if not line:
        return None
    with open("opencode-wire.jsonl", "a") as log:
        log.write(line)
    return json.loads(line)


def update(session_update, /, meta=None, **fields):
    body = dict(sessionUpdate=session_update, **fields)
    if meta:
        body["_meta"] = meta
    emit(dict(method="session/update", params=dict(sessionId=SESSION, update=body)))


def text(value):
    return dict(content=dict(type="text", text=value))


while frame := read():
    id, method, params = frame.get("id"), frame["method"], frame.get("params", {})
    if method == "initialize":
        assert params["protocolVersion"] == 1
        # The client must not claim it can run the terminal sign-in.
        assert "auth" not in params["clientCapabilities"]
        emit(dict(id=id, result=dict(
            protocolVersion=1,
            agentInfo=dict(name="OpenCode", version="1.19.6" if os.path.exists("opencode-v1") else "2.4.3"),
            agentCapabilities=dict(
                loadSession=True, mcpCapabilities=dict(http=True, sse=False),
                promptCapabilities=dict(embeddedContext=True, image=True),
                sessionCapabilities=dict(additionalDirectories={}, close={}, delete={}, fork={}, list={}, resume={}),
                _meta={"opencode/child-session-updates": True}),
            authMethods=[dict(id="opencode-login", name="OpenCode Login")],
            _meta=dict(steering=dict(supported=True)))))
    elif method in ("session/new", "session/load"):
        assert os.path.isabs(params["cwd"]) and params["mcpServers"] == []
        if method == "session/load":
            assert params["sessionId"] == SESSION
            update("agent_message_chunk", **text("REPLAYED HISTORY"))
            emit(dict(id=id, result=dict(configOptions=options())))
        else:
            emit(dict(id=id, result=dict(sessionId=SESSION, configOptions=options())))
    elif method == "session/set_config_option":
        assert params["sessionId"] == SESSION and isinstance(params["value"], str)
        assert params["value"] in CHOICES[params["configId"]][1]
        config[params["configId"]] = params["value"]
        update("config_option_update", configOptions=options())
        emit(dict(id=id, result=dict(configOptions=options())))
    elif method == "session/prompt":
        prompt = params["prompt"][0]["text"]
        if os.path.exists("opencode-signed-out"):
            emit(dict(id=id, error=dict(code=-32000, message="Authentication required",
                                        data=dict(errorName="ProviderAuthError"))))
            continue
        update("available_commands_update", availableCommands=[dict(name="init", description="Create AGENTS.md")])
        update("session_info_update", title="Stand-in session", _meta={"opencode/retry": None})
        update("agent_message_chunk", **text("OpenCode "))
        update("agent_message_chunk", **text(f"{config['mode']} {config['model']} {config['effort']}"))
        if "switch" in prompt:
            # The agent changes its own mode (its `plan` agent took over).
            config["mode"] = "plan"
            update("config_option_update", configOptions=options())
        if "edit" in prompt or "cancel" in prompt:
            update("tool_call", toolCallId="call_1", title="Write notes.txt", kind="edit", status="pending",
                   rawInput=dict(filePath="notes.txt"))
            emit(dict(id="perm_1", method="session/request_permission", params=dict(
                sessionId=SESSION, toolCall=dict(toolCallId="call_1", title="Write notes.txt", kind="edit"),
                options=[dict(optionId="once", kind="allow_once", name="Allow once"),
                         dict(optionId="always", kind="allow_always", name="Always allow"),
                         dict(optionId="reject", kind="reject_once", name="Reject")])))
            answer = read()
            if answer.get("method") == "session/cancel":
                assert read()["result"]["outcome"]["outcome"] == "cancelled"
                update("tool_call_update", toolCallId="call_1", status="failed")
                emit(dict(id=id, result=dict(stopReason="cancelled")))
                continue
            assert answer["id"] == "perm_1" and answer["result"]["outcome"]["optionId"] == "once"
            update("tool_call_update", toolCallId="call_1", status="completed",
                   content=[dict(type="diff", path="notes.txt", oldText=None, newText="note\n")])
            # A child session's updates are projected onto the parent: its tool call, its
            # own agent and model, and its reply text.
            child = {"opencode/child-session": dict(id="ses_child", parentID=SESSION, depth=1, title="Explore")}
            update("tool_call", toolCallId="ses_child:call_2", title="Search", kind="search", status="completed",
                   meta=child)
            parent = dict(config)
            config.update(mode="build", model="opencode-go/kimi-k3")
            update("config_option_update", configOptions=options(), meta=child)
            config.update(parent)
            update("agent_message_chunk", **text(" CHILD REPLY"), meta=child)
        update("usage_update", used=1540, size=200000, cost=dict(amount=0.0123, currency="USD"))
        update("compaction_update", status="idle")
        emit(dict(id=id, result=dict(stopReason="end_turn",
                                     usage=dict(inputTokens=1200, outputTokens=340, totalTokens=1540))))
    elif method == "session/cancel":
        pass
    else:
        # `authenticate` included: this client must leave sign-in to OpenCode's own CLI.
        emit(dict(id=id, error=dict(code=-32601, message=f"Unexpected client method: {method}")))
