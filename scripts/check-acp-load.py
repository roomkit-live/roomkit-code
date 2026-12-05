"""An editor reconnects to a real agent process and replays a conversation."""
import asyncio
from contextlib import asynccontextmanager
import json
import os
from pathlib import Path
import subprocess
import tempfile

from fixture_model import Model, call


class Client:
    def __init__(self, process):
        self.process = process
        self.sequence = 0

    async def request(self, method, params):
        self.sequence += 1
        packet = dict(jsonrpc="2.0", id=self.sequence, method=method, params=params)
        self.process.stdin.write(json.dumps(packet).encode() + b"\n")
        await self.process.stdin.drain()
        updates = []
        while True:
            line = await self.process.stdout.readline()
            assert line, f"agent exited during {method}"
            item = json.loads(line)
            if item.get("method") == "session/update":
                updates.append(item["params"])
            else:
                assert "method" not in item and item["id"] == self.sequence, item
                return item, updates


@asynccontextmanager
async def agent(binary, root, model):
    env = {k: v for k, v in os.environ.items() if not k.startswith(("ROOMKIT_", "HERDR_"))}
    process = await asyncio.create_subprocess_exec(
        str(binary), "--acp", "--local", "--model", "fixture", "--base-url", model.url,
        "--state-dir", str(root / "state"), "--no-auto-title", "--no-update-check",
        cwd=root, env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE, limit=1024**2,
    )
    try:
        client = Client(process)
        hello, _ = await client.request("initialize", {"protocolVersion": 1})
        assert hello["result"]["agentCapabilities"]["loadSession"]
        yield client
    finally:
        if process.returncode is None:
            process.stdin.close()
            try:
                await asyncio.wait_for(process.wait(), 5)
            except asyncio.TimeoutError:
                process.kill()
                await process.wait()


def mcp(name, root):
    script = Path(__file__).resolve().parents[1] / "src/application/tests/mcp_server.py"
    return dict(name=name, command="/usr/bin/env", args=[
        "python3", str(script), "ok", str(root / f"{name}.pid"), str(root / f"{name}.trace"),
    ], env=[])


async def prompt(client, session, text):
    response, updates = await client.request("session/prompt", {
        "sessionId": session, "prompt": [{"type": "text", "text": text}],
    })
    assert response["result"]["stopReason"] == "end_turn", response
    return [u["update"] for u in updates]


async def record(client, setup):
    opened, _ = await client.request("session/new", setup)
    session = opened["result"]["sessionId"]
    live = await prompt(client, session, "Remember the green notebook.")
    call_id = next(u["toolCallId"] for u in live if u["sessionUpdate"] == "tool_call")
    return session, call_id


def check_replay(updates, session, call_id):
    assert all(u["sessionId"] == session for u in updates)
    replay = [u["update"] for u in updates]
    messages = [(u["sessionUpdate"], u["content"]["text"]) for u in replay if "message_chunk" in u["sessionUpdate"]]
    assert messages == [("user_message_chunk", "Remember the green notebook."),
                        ("agent_message_chunk", "Noted.")], messages
    tools = [u for u in replay if u["sessionUpdate"].startswith("tool_call")]
    assert tools[0]["sessionUpdate"] == "tool_call" and tools[-1]["status"] == "completed", tools
    assert all(u["toolCallId"] == call_id for u in tools)
    assert replay.index(tools[0]) > 0 and replay.index(tools[-1]) < len(replay) - 1


async def expect_missing(client, setup):
    reply, updates = await client.request("session/load", setup)
    assert reply["error"]["code"] == -32002 and not updates, (reply, updates)


async def exercise(binary, root, model):
    project, other = root / "project", root / "other"
    project.mkdir()
    other.mkdir()
    setup = dict(cwd=str(project), mcpServers=[mcp("first", root)])
    async with agent(binary, root, model) as old:
        session, call_id = await record(old, setup)
        load = dict(cwd=str(project), mcpServers=[mcp("second", root)], sessionId=session)
        async with agent(binary, root, model) as busy:
            refused, updates = await busy.request("session/load", load)
            assert "error" in refused and not updates, refused
        old.process.kill()
        await old.process.wait()

    async with agent(binary, root, model) as new:
        await expect_missing(new, {**load, "cwd": str(other)})
        await expect_missing(new, {**load, "sessionId": "nonexistent-room"})
        await expect_missing(new, {**load, "sessionId": "../outside"})
        reply, updates = await new.request("session/load", load)
        assert "result" in reply, reply
        check_replay(updates, session, call_id)
        assert len(model.requests) == 2, "replay invoked the model"
        duplicate, updates = await new.request("session/load", load)
        assert "error" in duplicate and not updates
        await prompt(new, session, "What did I ask you to remember?")
        request = model.requests[-1]
        assert "Remember the green notebook." in str(request["messages"])
        assert "Noted." in str(request["messages"])
        tools = [t["function"]["name"] for t in request["tools"]]
        assert "ask_user" not in tools
        assert "mcp__acp_second__read" in tools and "mcp__acp_first__read" not in tools
        closed, _ = await new.request("session/close", {"sessionId": session})
        assert "result" in closed
        again, updates = await new.request("session/load", {**load, "mcpServers": []})
        assert "result" in again and updates[-1]["update"]["content"]["text"] == "The green notebook."
        assert len(model.requests) == 3
        asked = await asyncio.wait_for(prompt(new, session, "Ask me which color."), timeout=10)
        assert asked[-1]["content"]["text"] == "Tool unavailable.", asked
        assert any(u["sessionUpdate"] == "tool_call" and u["title"].startswith("ask_user") for u in asked), asked
        assert len(model.requests) == 5
        assert any(m["role"] == "tool" and "Tool 'ask_user' is not declared" in str(m["content"])
                   for m in model.requests[-1]["messages"])


if __name__ == "__main__":
    metadata = subprocess.check_output(["cargo", "metadata", "--locked", "--no-deps", "--format-version", "1"])
    binary = Path(json.loads(metadata)["target_directory"]) / "debug" / "roomkit-code"
    with tempfile.TemporaryDirectory(prefix="roomkit-acp-load-") as temp:
        model = Model([call("list", path="."), "Noted.", "The green notebook.",
                       call("ask_user", questions=[{"header": "Color", "question": "Which color?",
                            "options": [{"label": "Blue"}, {"label": "Green"}]}]), "Tool unavailable."])
        try:
            asyncio.run(asyncio.wait_for(exercise(binary, Path(temp), model), 60))
        finally:
            model.close()
    print("ACP load passed after process death, with ordered history, tool identity, workspace isolation and a continued turn.")
