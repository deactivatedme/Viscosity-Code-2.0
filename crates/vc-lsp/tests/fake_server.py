"""Scripted JSON-RPC peer used by the stdio lifecycle test."""
import json
import os
import sys

def send(body):
    payload = json.dumps({"jsonrpc": "2.0", **body}).encode()
    sys.stdout.buffer.write(("Content-Length: %d\r\n\r\n" % len(payload)).encode() + payload)
    sys.stdout.buffer.flush()

waiting = None
document = None
while line := sys.stdin.buffer.readline():
    length = int(line.decode().split(":")[1])
    assert sys.stdin.buffer.readline() == b"\r\n"
    frame = json.loads(sys.stdin.buffer.read(length))
    method = frame.get("method")
    params = frame.get("params") or {}
    identifier = frame.get("id")
    if method == "initialize":
        assert params["capabilities"]["general"]["positionEncodings"] == ["utf-16"]
        send({"id": identifier, "result": {"serverInfo": {"name": "Fixture"}, "capabilities": {}}})
    elif method == "textDocument/didOpen":
        document = params["textDocument"]
        send({"method": "textDocument/publishDiagnostics", "params": {
            "uri": document["uri"], "version": document["version"],
            "diagnostics": [{"message": document["text"], "severity": 1, "range": {
                "start": {"line": 0, "character": 2}, "end": {"line": 0, "character": 3}
            }}]
        }})
    elif method == "textDocument/didChange":
        document["text"] = params["contentChanges"][0]["text"]
        document["version"] = params["textDocument"]["version"]
    elif method == "fake/first":
        waiting = identifier
        send({"method": "window/logMessage", "params": {"type": 3, "message": "first request received"}})
    elif method == "fake/second":
        send({"id": identifier, "result": 2})
        send({"id": waiting, "result": 1})
    elif method == "fake/document":
        send({"id": identifier, "result": document})
    elif method == "$/cancelRequest":
        send({"method": "window/logMessage", "params": {"message": "cancelled request", "type": 4}})
    elif method == "fake/crash":
        sys.exit(43)
    elif method == "shutdown":
        send({"id": identifier, "result": None})
    elif method == "exit":
        sys.exit(0)
