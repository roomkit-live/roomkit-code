"""Local MCP fixture: no network, package download or credentials required."""
import json
import os
from pathlib import Path
import sys
import time

SCREENSHOT = {"type": "image", "mimeType": "image/png", "data": "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGP4z8AAAAMBAQDJ/pLvAAAAAElFTkSuQmCC"}

mode, pid_path, trace_path = sys.argv[1:]
Path(pid_path).write_text(str(os.getpid()))
received = {name: value for name, value in os.environ.items() if name.startswith("FIXTURE_")}
if received:
    Path(pid_path).with_suffix(".env").write_text(json.dumps(received))
discovered = False
for line in sys.stdin:
    request = json.loads(line)
    method = request.get("method")
    if mode == "old":
        # As the Python SDK 1.3, it stops on a method it does not know. Once
        # updated, it stops on a handshake that no discovery precedes.
        updated = Path(pid_path).with_suffix(".updated").exists()
        if method == "server/discover":
            with open(trace_path, "a", newline="\n") as trace:
                trace.write("discover\n")
            discovered = True
        if method == ("initialize" if updated else "server/discover") and discovered != updated:
            sys.exit(1)
    if method == "notifications/cancelled":
        with open(trace_path, "a", newline="\n") as trace:
            trace.write("cancelled\n")
        continue
    if "id" not in request:
        continue
    if method == "initialize":
        if mode == "gated":
            while not Path(pid_path).with_suffix(".ready").exists():
                time.sleep(0.01)
        if mode == "hang":
            continue
        if mode == "fail":
            print("FIXTURE-PRIVATE-CREDENTIAL", file=sys.stderr, flush=True)
            sys.exit(1)
        result = {"protocolVersion": request["params"]["protocolVersion"], "capabilities": {"tools": {}},
                  "serverInfo": {"name": "fixture", "version": "1"},
                  "instructions": "MCP-SERVER-INSTRUCTIONS: use the selected fixture tools."}
        if mode == "long-instructions":
            # The engine walks back to the last word boundary before its limit.
            result["instructions"] = "a" * 5000 + " " + "b" * 4000
    elif method == "tools/list":
        names = [f"tool-{i:03}" for i in range(75)] if mode == "large" else ["read", "danger", "slow"]
        if mode == "memory":
            names = ["memory"]
        schema = {"type": "object", "properties": {}}
        if mode == "heavy":
            schema["properties"]["note"] = {"type": "string", "description": "A schema that fills the window. " * 450}
        result = {"tools": [{"name": name, "description": "Fixture tool with observable effects",
                             "inputSchema": schema} for name in names]}
        if mode == "required-output":
            result["tools"][0]["outputSchema"] = {"type": "object", "required": ["value"]}
    elif method == "tools/call":
        name = request["params"]["name"]
        with open(trace_path, "a", newline="\n") as trace:
            trace.write(name + "\n")
        if name == "slow":
            continue
        if mode == "crash":
            sys.exit(0)
        result = {"content": [{"type": "text", "text": "Fixture MCP result for " + name}]}
        if mode == "long-result":
            result["content"][0]["text"] = ("z" * 99 + "\n") * 1500 + "END_OF_FIXTURE"
        if mode == "image":
            result = {"content": [{"type": "text", "text": "Screenshot"}, SCREENSHOT]}
        if mode == "desktop":
            args = request["params"]["arguments"]
            if name == "list_windows":
                assert args == {"on_screen_only": True}
                data = {"windows": [{"pid": 12, "window_id": 34, "title": "Notes", "app_name": "Editor"}]}
                result = {"structuredContent": data, "content": []}
            elif name == "press_key":
                assert args == {"pid": 12, "window_id": 34, "key": "7", "modifiers": [], "delivery_mode": "foreground"}
                result = {"structuredContent": {"summary": "Key sent.", "effect": "unverifiable"}, "content": []}
            else:
                assert name == "get_window_state"
                assert args["pid"] == 12 and args["window_id"] == 34 and args["include_accessibility_tree"]
                data = {"pid": 12, "window_id": 34, "tree_markdown": "selected: draft.txt"}
                result = {"structuredContent": data, "content": [SCREENSHOT] if args["include_screenshot"] else []}
        if mode == "memory":
            args = request["params"]["arguments"]
            assert set(args) == {"scope", "max_bytes", "input"} and args["max_bytes"] == 262144
            assert len(args["scope"]) == 64
            action = args["input"]["action"]
            with open(trace_path, "a", newline="\n") as trace:
                trace.write(action + "\n")
            note = {"id": "ci", "title": "CI runner", "revision": "r1"}
            if action == "read":
                note["text"] = "blue remote runner"
            result = {"content": [{"type": "text", "text": json.dumps({"notes": [note]})}]}
    else:
        result = {}
    print(json.dumps({"jsonrpc": "2.0", "id": request["id"], "result": result}), flush=True)
