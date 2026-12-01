#!/usr/bin/env python3
"""Deterministic Claude CLI stand-in for local mission fixtures.

Named codex-*, it stands in for the Codex CLI (`codex exec --json`) instead."""
import json
import os
import pathlib
import re
import sys
import time


def emit(value):
    print(json.dumps(value), flush=True)


codex = pathlib.Path(sys.argv[0]).name.startswith("codex")
if "--version" in sys.argv:
    print("codex-cli 0.172.0 (stand-in)" if codex else "2.1.0")
    sys.exit()
if sys.argv[1:3] == ["auth", "status"]:
    emit({"loggedIn": True, "authMethod": "fixture"})
    sys.exit()
if sys.argv[1:3] == ["login", "status"]:
    print("Logged in using ChatGPT")
    sys.exit()

prompt = sys.stdin.read()
if codex:
    os.chdir(sys.argv[sys.argv.index("-C") + 1])
    resume = "resume" in sys.argv
    session = sys.argv[-2] if resume else "codex-thread-" + str(os.getpid())
    emit({"type": "thread.started", "thread_id": session})
    emit({"type": "turn.started"})
else:
    session = next(sys.argv[sys.argv.index(flag) + 1] for flag in ["--session-id", "--resume"] if flag in sys.argv)
    resume = "--resume" in sys.argv
    emit({"type": "system", "subtype": "init", "session_id": session})
config = json.loads(pathlib.Path("mission-fixture.json").read_text())
agent = "codex" if codex else "claude"

if "Planner contract:" in prompt:
    if config.get("holdPlan"):
        (pathlib.Path(config["markerDir"]) / "plan.started").touch()
        while not (pathlib.Path(config["markerDir"]) / "release").exists():
            time.sleep(.01)
    answer = "invalid planner answer" if config.get("badPlan") else "```json\n" + json.dumps({"tasks": config["tasks"]}) + "\n```"
elif "Reviewer contract:" in prompt:
    patch = prompt
    if config.get("holdReview"):
        while not (pathlib.Path(config["markerDir"]) / "release").exists():
            time.sleep(.01)
    if config.get("badReview"):
        answer = "invalid reviewer answer"
    else:
        request = config.get("reviewChanges") and "revised content" not in patch
        answer = "```json\n" + json.dumps({
            "verdict": "request_changes" if request else "approve",
            "findings": [{"severity": "major", "file": config["tasks"][0]["files"][0], "line": 1,
                          "message": "Use revised content."}] if request else [],
        }) + "\n```"
else:
    key = re.search(r"^Task ([\w-]+):", prompt, re.M).group(1)
    task = next(task for task in config["tasks"] if task["key"] == key)
    def mark(stage):
        (markers / f"{key}.{stage}").touch()
        if config.get("serialTrace"):
            fd = os.open(markers / "order", os.O_WRONLY | os.O_CREAT | os.O_APPEND, 0o600)
            try:
                os.write(fd, f"{key} {stage}\n".encode())
            finally:
                os.close(fd)

    def wait_for(path):
        deadline = time.monotonic() + 30
        while not path.exists():
            if time.monotonic() >= deadline:
                sys.exit(f"Timed out waiting for fixture marker: {path}")
            time.sleep(.01)

    def write(files, resumed):
        for file in files:
            path = pathlib.Path(file)
            path.parent.mkdir(parents=True, exist_ok=True)
            value = ("revised content" if resumed else "first content") + " " + key
            if config.get("alwaysInvalid"):
                value += " validation-failure"
            path.write_text(value + "\n")

    markers = pathlib.Path(config["markerDir"]) if "markerDir" in config else None
    hold = config.get("hold")
    held = hold is True or (isinstance(hold, list) and key in hold)
    # "failAs": {"t1": "claude"} ends that agent's turn on t1 with a process failure.
    fails = config.get("failAs", {}).get(key) == agent
    if markers:
        mark("started")
        # Which agent worked on the task, and where (a reassignment keeps the worktree).
        with open(markers / f"{key}.agents", "a") as trace:
            trace.write(f"{agent} {os.getcwd()}\n")
        other = config.get("rendezvous", {}).get(key)
        if other:
            wait_for(markers / f"{other}.started")
            mark(f"observed-{other}")
        if held and config.get("writeBeforeHold") and not config.get("noChanges"):
            write(task["files"], resume)
        if held:
            wait_for(markers / "release")
    if fails:
        write(task["files"], False)
        sys.exit(f"{agent} stand-in failed on {key}")
    if not config.get("noChanges"):
        write(task["files"] + config.get("extraFiles", {}).get(key, []), resume or codex)
    # "renames": {"t1": [["from", "to"]]} moves files; "symlinks": {"t1": {"path": "target"}}
    # replaces a file with a symlink (a type change).
    for source, target in config.get("renames", {}).get(key, []):
        if os.path.exists(source):
            pathlib.Path(target).parent.mkdir(parents=True, exist_ok=True)
            os.rename(source, target)
    for path, target in config.get("symlinks", {}).get(key, {}).items():
        if not os.path.islink(path):
            os.remove(path)
            os.symlink(target, path)
    answer = "Visible summary for " + key + (" after revision" if resume else "")

    if markers:
        mark("finished")
    if not codex:
        emit({"type": "assistant", "message": {"id": session + "thinking", "content": [
            {"type": "thinking", "thinking": "fixture-private-marker"}]}})

if codex:
    emit({"type": "item.completed", "item": {"id": "item_0", "type": "agent_message", "text": answer}})
    emit({"type": "turn.completed", "usage": {"input_tokens": 1, "cached_input_tokens": 0, "output_tokens": 1}})
    sys.exit()
emit({"type": "assistant", "message": {"id": session + "msg", "content": [{"type": "text", "text": answer}]}})
emit({"type": "result", "subtype": "success", "is_error": False})
