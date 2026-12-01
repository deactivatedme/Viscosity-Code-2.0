#!/usr/bin/env python3
"""Deterministic Claude CLI stand-in for local mission fixtures."""
import json
import os
import pathlib
import re
import sys
import time


def emit(value):
    print(json.dumps(value), flush=True)


if "--version" in sys.argv:
    print("2.1.0")
    sys.exit()
if sys.argv[1:3] == ["auth", "status"]:
    emit({"loggedIn": True, "authMethod": "fixture"})
    sys.exit()

prompt = sys.stdin.read()
config = json.loads(pathlib.Path("mission-fixture.json").read_text())
session = next(sys.argv[sys.argv.index(flag) + 1] for flag in ["--session-id", "--resume"] if flag in sys.argv)
resume = "--resume" in sys.argv
emit({"type": "system", "subtype": "init", "session_id": session})

if "Planner contract:" in prompt:
    answer = "invalid planner answer" if config.get("badPlan") else "```json\n" + json.dumps({"tasks": config["tasks"]}) + "\n```"
elif "Reviewer contract:" in prompt:
    patch = prompt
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

    markers = pathlib.Path(config["markerDir"]) if "markerDir" in config else None
    if markers:
        mark("started")
        other = config.get("rendezvous", {}).get(key)
        if other:
            wait_for(markers / f"{other}.started")
            mark(f"observed-{other}")
        if config.get("hold"):
            wait_for(markers / "release")
    if not config.get("noChanges"):
        for file in task["files"]:
            path = pathlib.Path(file)
            path.parent.mkdir(parents=True, exist_ok=True)
            value = ("revised content" if resume else "first content") + " " + key
            if config.get("alwaysInvalid"):
                value += " validation-failure"
            path.write_text(value + "\n")
    answer = "Visible summary for " + key + (" after revision" if resume else "")

    if markers:
        mark("finished")
    emit({"type": "assistant", "message": {"id": session + "thinking", "content": [
        {"type": "thinking", "thinking": "fixture-private-marker"}]}})

emit({"type": "assistant", "message": {"id": session + "msg", "content": [{"type": "text", "text": answer}]}})
emit({"type": "result", "subtype": "success", "is_error": False})
