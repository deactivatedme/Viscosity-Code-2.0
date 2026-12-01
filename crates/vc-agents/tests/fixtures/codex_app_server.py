#!/usr/bin/env python3
"""Scripted stand-in for `codex app-server` (and `codex --version` / `codex login status`).

NOT a capture and NOT Codex: no Codex binary was available. It reproduces the wire format as
researched from the openai/codex source (docs/INTEGRATIONS.md): newline-delimited JSON-RPC
over stdio without the "jsonrpc" member, `initialize` / `initialized`, `account/read`,
`account/rateLimits/read`, and server-to-client requests.

Run it through a symlink named `codex`. The directory of the symlink holds `mode` (one of
chatgpt | exhausted | apikey | signedout | unknown-request | malformed | hang | longline) and receives
`wire.jsonl`: every message the client wrote, one JSON object per line. The stand-in exits
with status 3 if the client writes a "jsonrpc" member.
"""
import json
import os
import sys
import time

home = os.path.dirname(os.path.abspath(sys.argv[0]))
mode = open(os.path.join(home, "mode")).read().strip()
log_path, args = os.path.join(home, "wire.jsonl"), sys.argv[1:]

if args[:1] == ["--version"]:
    print("codex-cli 0.172.0 (stand-in)")
    sys.exit(0)
if args[:2] == ["login", "status"]:
    if mode == "signedout":
        print("Not logged in")
        sys.exit(1)
    print("Logged in using an API key" if mode == "apikey" else "Logged in using ChatGPT")
    sys.exit(0)
if args[:1] != ["app-server"]:
    sys.exit(2)

log = open(log_path, "a")


def send(message):
    sys.stdout.write(json.dumps(message) + "\n")
    sys.stdout.flush()


def receive():
    line = sys.stdin.readline()
    if not line:
        sys.exit(0)
    message = json.loads(line)
    log.write(json.dumps(message) + "\n")
    log.flush()
    if "jsonrpc" in message:
        sys.exit(3)
    return message


now = int(time.time())
windows = {
    "primary": {"usedPercent": 42, "windowDurationMins": 300, "resetsAt": now + 3600},
    "secondary": {"usedPercent": 7, "windowDurationMins": 10080, "resetsAt": now + 86400},
    "rateLimitReachedType": None,
}
if mode == "exhausted":
    windows = {
        "primary": {"usedPercent": 100, "windowDurationMins": 300, "resetsAt": now + 1800},
        "secondary": {"usedPercent": 61, "windowDurationMins": 10080, "resetsAt": now + 86400},
        "rateLimitReachedType": "rate_limit_reached",
    }

while True:
    message = receive()
    method, ident = message.get("method"), message.get("id")
    if ident is None:
        continue  # `initialized` and any other client notification
    if mode == "hang":
        continue  # never answers
    if mode == "longline":
        # 2 MiB without a newline, then silence: the client must stop at its line cap.
        sys.stdout.write("x" * (2 * 1024 * 1024))
        sys.stdout.flush()
        continue
    if method == "initialize":
        send({"method": "configWarning", "params": {"summary": "stand-in"}})
        # Inbound messages may carry "jsonrpc"; the client must accept them.
        send({"jsonrpc": "2.0", "id": ident, "result": {
            "userAgent": "codex-stand-in/0.172.0", "codexHome": "/nonexistent",
            "platformFamily": "unix", "platformOs": "linux"}})
    elif method == "account/read":
        if mode == "unknown-request":
            send({"id": "srv-1", "method": "attestation/generate", "params": {}})
            reply = receive()
            if reply.get("id") != "srv-1" or "error" not in reply:
                sys.exit(4)
        if mode == "signedout":
            account = None
        elif mode == "apikey":
            account = {"type": "apiKey"}
        else:
            account = {"type": "chatgpt", "email": "owner@example.com",
                       "planType": "pro", "workspaceName": None}
        send({"id": ident, "result": {"account": account, "requiresOpenaiAuth": True,
                                      "userId": "user-standin"}})
    elif method == "account/rateLimits/read":
        if mode == "apikey":
            send({"id": ident, "error": {"code": -32600,
                  "message": "chatgpt authentication required to read rate limits"}})
        elif mode == "malformed":
            send({"id": ident, "result": {"rateLimits": {"primary": {"usedPercent": "high"}}}})
        else:
            snapshot = {"limitId": "codex", "limitName": None, "planType": "pro",
                        "credits": None, "individualLimit": None, "spendControlReached": None,
                        "normalModelSlug": None}
            snapshot.update(windows)
            send({"id": ident, "result": {"rateLimits": snapshot, "rateLimitsByLimitId": None,
                                          "ordinaryUsageAllowed": None,
                                          "rateLimitResetCredits": None, "accountId": None,
                                          "rateLimitUpsell": None}})
    else:
        send({"id": ident, "error": {"code": -32601, "message": "Method not found"}})
