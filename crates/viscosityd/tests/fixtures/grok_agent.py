"""Scripted stand-in for `grok agent --no-leader stdio` (Grok Build). Not Grok Build.

It reproduces the ACP exchange read in the vendor's repository and the pinned ACP
crates on 2026-11-30 (docs/INTEGRATIONS.md, "Grok Build"); no grok binary was run.
Every frame the client sends is appended to `grok-wire.jsonl` in the working
directory. A file named `grok-signed-out` there means no auth method is set.
"""
import json
import os
import sys

# Every start of the binary carries the auto-update guard, the version probe included.
assert os.environ.get("GROK_DISABLE_AUTOUPDATER") == "1"
if sys.argv[1:] == ["--version"]:
    print("grok 1.0.96")
    sys.exit(0)
assert sys.argv[1:] == ["agent", "--no-leader", "stdio"], sys.argv

SESSION = "0b0c7a4e-6d0f-4a51-9a58-2f6d3c1e9a10"
config = {"model": "grok-4.6", "reasoning_effort": "medium"}
CHOICES = {
    "model": ("model", ["grok-4.6", "grok-build"]),
    "reasoning_effort": ("thought_level", ["minimal", "low", "medium", "high", "xhigh"]),
}
initialized = False


def options():
    return [dict(id=id, name=id, category=category, type="select", currentValue=config[id],
                 options=[dict(value=value, name=value) for value in values])
            for id, (category, values) in CHOICES.items()]


def setup():
    # NewSessionResponse and LoadSessionResponse carry models, configOptions and _meta; no modes.
    return dict(models=dict(currentModelId=config["model"],
                            availableModels=[dict(modelId=value, name=value) for value in CHOICES["model"][1]]),
                configOptions=options(), _meta=dict(agentVersion="1.0.96"))


def emit(frame):
    print(json.dumps(dict(jsonrpc="2.0", **frame)), flush=True)


def read():
    line = sys.stdin.readline()
    if not line:
        return None
    with open("grok-wire.jsonl", "a") as log:
        log.write(line)
    return json.loads(line)


def update(session_update, /, **fields):
    emit(dict(method="session/update", params=dict(
        sessionId=SESSION, update=dict(sessionUpdate=session_update, **fields))))


def text(value):
    return dict(content=dict(type="text", text=value))


signed_out = os.path.exists("grok-signed-out")
while frame := read():
    id, method, params = frame.get("id"), frame["method"], frame.get("params", {})
    if method == "initialize":
        assert params["protocolVersion"] == 1
        initialized = True
        emit(dict(id=id, result=dict(
            protocolVersion=1,
            agentCapabilities=dict(
                loadSession=True, promptCapabilities=dict(embeddedContext=True),
                mcpCapabilities=dict(http=True, sse=True),
                sessionCapabilities=dict(close={}, list={}, resume={}),
                _meta={"x.ai/fs_notify": True, "x.ai/capabilities": dict(toolOverrides=[])}),
            # A key in the environment makes `xai.api_key` the first method; sending it to
            # `authenticate` would store that key in the vendor's auth.json.
            authMethods=[dict(id="xai.api_key", name="xAI API key"), dict(id="grok.com", name="Sign in with Grok")],
            _meta=dict(defaultAuthMethodId=None if signed_out else "cached_token", agentVersion="1.0.96",
                       hostname="stand-in", availableCommands=[]))))
    elif method in ("session/new", "session/load"):
        if not initialized:
            emit(dict(id=id, error=dict(code=-32602, message="initialize must be called before new_session")))
        elif signed_out:
            emit(dict(id=id, error=dict(code=-32000, message="Authentication required",
                                        data="no auth method id provided")))
        else:
            assert method == "session/new" or params["sessionId"] == SESSION
            emit(dict(id=id, result=dict(sessionId=SESSION, **setup()) if method == "session/new" else setup()))
    elif method == "session/set_config_option":
        # The pinned schema crate flattens the value: a nested {"value": ...} does not parse.
        if not isinstance(params.get("value"), str):
            emit(dict(id=id, error=dict(code=-32602,
                                        message="data did not match any variant of untagged enum SessionConfigOptionValue")))
        elif params["configId"] not in CHOICES:
            emit(dict(id=id, error=dict(code=-32602, message=f"unknown config option: {params['configId']}")))
        else:
            config[params["configId"]] = params["value"]
            emit(dict(id=id, result=dict(configOptions=options())))
    elif method == "session/prompt":
        prompt = params["prompt"][0]["text"]
        # Outside ACP: the leader's bare notification, an extension notification, a wrapped
        # forward, and a reverse extension request this client cannot serve.
        emit(dict(method="x.ai/leader_reconnected", params={}))
        emit(dict(method="_x.ai/session/update", params=dict(sessionId=SESSION, kind="recap")))
        emit(dict(method="_x.ai/foo", params=dict(method="x.ai/foo", params={})))
        emit(dict(id="ask_1", method="_x.ai/ask_user_question", params=dict(sessionId=SESSION, question="?")))
        assert read()["error"]["code"] == -32601
        update("agent_message_chunk", **text("Grok "))
        update("agent_message_chunk", **text(f"{config['model']} {config['reasoning_effort']}"))
        update("agent_thought_chunk", **text("Considering"))
        if "edit" in prompt or "cancel" in prompt:
            update("tool_call", toolCallId="tc_1", title="Edit main.rs", kind="edit", status="pending")
            emit(dict(id="perm_1", method="session/request_permission", params=dict(
                sessionId=SESSION, toolCall=dict(toolCallId="tc_1", title="Edit main.rs", kind="edit"),
                options=[dict(optionId="allow-once", kind="allow_once", name="Allow"),
                         dict(optionId="reject-once", kind="reject_once", name="Reject")])))
            answer = read()
            if answer.get("method") == "session/cancel":
                assert read()["result"]["outcome"]["outcome"] == "cancelled"
                emit(dict(id=id, result=dict(stopReason="cancelled")))
                continue
            assert answer["id"] == "perm_1" and answer["result"]["outcome"]["optionId"] == "allow-once"
            update("tool_call_update", toolCallId="tc_1", status="completed",
                   content=[dict(type="diff", path="main.rs", oldText="old\n", newText="new\n")])
            update("plan", entries=[dict(content="Edit main.rs", status="completed", priority="medium")])
        usage = dict(inputTokens=5000, outputTokens=800, totalTokens=5800, cachedReadTokens=3000,
                     cacheCreationTokens=0, reasoningTokens=0, modelCalls=2, apiDurationMs=1234,
                     costUsdTicks=123400000, numTurns=1,
                     modelUsage={"grok-4.6": dict(inputTokens=5000, outputTokens=800)})
        if "partial" in prompt:
            usage["costIsPartial"] = True
        if "incomplete" in prompt:
            usage["usageIsIncomplete"] = True
        # The siblings of `usage` describe the last model call only.
        emit(dict(id=id, result=dict(stopReason="end_turn", _meta=dict(
            sessionId=SESSION, requestId="req_1", promptId="p_1", modelId=config["model"],
            totalTokens=900, inputTokens=700, outputTokens=200, usage=usage))))
    elif method == "session/cancel":
        pass
    else:
        # `authenticate` included: recorded in the wire log for the test to find.
        emit(dict(id=id, error=dict(code=-32601, message=f"Unexpected client method: {method}")))
