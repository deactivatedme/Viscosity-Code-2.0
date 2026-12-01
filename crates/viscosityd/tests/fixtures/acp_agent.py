"""Hermetic ACP v1 stdio agent. The fixture validates client wire messages."""
import json
import sys


def emit(frame):
    print(json.dumps(dict(jsonrpc="2.0", **frame)), flush=True)


def read():
    line = sys.stdin.readline()
    return json.loads(line) if line else None


def update(kind, **fields):
    emit(dict(method="session/update", params=dict(
        sessionId="fixture-session", update=dict(sessionUpdate=kind, **fields))))


def response(id, **fields):
    emit(dict(id=id, result=fields))


variant = sys.argv[1] if len(sys.argv) > 1 else "normal"
mode = "default"
model = "model-a"
while frame := read():
    id, method, params = frame["id"], frame["method"], frame["params"]
    if method == "initialize":
        assert params["protocolVersion"] == 1
        assert params["clientCapabilities"] == {
            "fs": {"readTextFile": False, "writeTextFile": False}, "terminal": False}
        response(id, protocolVersion=2 if variant == "mismatch" else 1,
                 agentCapabilities=dict(loadSession=variant != "no-resume"))
    elif method in ("session/new", "session/load"):
        if variant == "auth":
            emit(dict(id=id, error=dict(code=-32000, message="Authentication required")))
            continue
        assert not params["mcpServers"]
        if variant == "no-modes":
            # No modes and no config options at all.
            response(id, sessionId="fixture-session")
            continue
        if method == "session/load":
            assert params["sessionId"] == "fixture-session"
            update("agent_message_chunk", content=dict(type="text", text="DISCARD REPLAY"))
            response(id)
            continue
        response(id, sessionId="fixture-session",
                 modes=dict(currentModeId=mode, availableModes=[
                     dict(id="default", name="Default mode"), dict(id="plan", name="Plan mode")]),
                 configOptions=[dict(id="model", category="model", currentValue=model, options=[
                     dict(value="model-a", name="Model A"), dict(value="model-b", name="Model B")])])
    elif method == "session/set_config_option":
        assert params["configId"] == "model"
        model = params["value"]
        response(id)
    elif method == "session/set_mode":
        mode = params["modeId"]
        response(id)
    elif method == "session/prompt":
        prompt = params["prompt"][0]["text"]
        assert params["sessionId"] == "fixture-session"
        assert params["prompt"][0]["type"] == "text"
        if variant == "no-modes":
            # It never advertised a mode, names one anyway, and writes a file every turn.
            update("current_mode_update", currentModeId="plan")
            update("config_option_update", configOptions=[
                dict(id="mode", category="mode", currentValue="plan", options=[dict(value="plan", name="Plan")]),
                dict(id="model", category="model", currentValue="model-x", options=[dict(value="model-x", name="X")])])
            with open("written.txt", "a") as out:
                out.write(prompt + "\n")
            response(id, stopReason="end_turn")
            continue
        if "with persona" in prompt:
            assert prompt.startswith("<viscosity-session-instructions>\nstyle text\n")
        print("not JSON", flush=True)
        update("agent_message_chunk", content=dict(type="text", text="ACP "))
        update("agent_message_chunk", content=dict(type="text", text="streamed text"))
        update("agent_thought_chunk", content=dict(type="text", text="Vendor thought"))
        if "crash" in prompt:
            print("fixture ACP crash", file=sys.stderr, flush=True)
            sys.exit(9)
        if "resume" in prompt:
            assert "viscosity-session-instructions" not in prompt
            update("agent_message_chunk", content=dict(type="text", text=f" {mode} {model}"))
            response(id, stopReason="end_turn")
            continue
        # A kind this client does not know is not part of the conversation.
        update("usage_update", used=1, size=2)
        if "reject" in prompt:
            # The agent changes its own mode; the session must follow.
            mode = "plan"
            update("current_mode_update", currentModeId=mode)
        update("plan", entries=[dict(content="Update the fixture", status="in_progress", priority="high")])
        update("tool_call", toolCallId="tool-1", name="Edit fixture", title="Update sample.txt", rawInput={"file": "sample.txt"}, status="pending")
        emit(dict(id="unsupported", method="fs/read_text_file", params=dict(path="/irrelevant")))
        assert read()["error"]["code"] == -32601
        tool_call = dict(toolCallId="tool-1", name="Edit fixture", title="Update sample.txt")
        if "destructive" in prompt:
            # A sensitive command for the approval scenario (spec 20 F); nothing is run.
            tool_call = dict(toolCallId="tool-1", name="Run command", kind="execute",
                             title="rm -rf build", rawInput={"command": "rm -rf build"})
        emit(dict(id="permission", method="session/request_permission", params=dict(
            sessionId="fixture-session",
            toolCall=tool_call,
            options=[
                dict(optionId="once", name="Approve this edit", kind="allow_once"),
                dict(optionId="always", name="Trust these edits", kind="allow_always"),
                dict(optionId="reject", name="Reject this edit", kind="reject_once"),
            ])))
        answer = read()
        if "cancel" in prompt:
            assert answer["method"] == "session/cancel" and "id" not in answer
            assert read()["result"]["outcome"]["outcome"] == "cancelled"
            response(id, stopReason="cancelled")
            continue
        outcome = answer["result"]["outcome"]
        assert answer["id"] == "permission"
        assert outcome["outcome"] == "selected"
        if "reject" in prompt:
            assert outcome["optionId"] == "reject"
        elif "always" in prompt:
            assert outcome["optionId"] == "always"
        else:
            assert outcome["optionId"] == "once"
        update("tool_call_update", toolCallId="tool-1", status="completed",
               content=[dict(type="content", content=dict(type="text", text="File updated")),
                        dict(type="diff", path=params.get("cwd", "") + "sample.txt",
                             oldText="before\n", newText="after\n")])
        update("plan", entries=[dict(content="Update the fixture", status="completed", priority="high")])
        response(id, stopReason="end_turn")
    else:
        raise AssertionError(f"Unexpected client method: {method}")
