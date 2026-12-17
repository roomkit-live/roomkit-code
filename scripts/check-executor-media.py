"""Verify the real worker sees a staged image once and an unavailable marker after revocation."""
from contextlib import ExitStack
import base64
import json
from pathlib import Path
import select
import subprocess
import sys
import tempfile
import threading
import uuid

from executor_fixture import StreamingModel, Terminal, child, redis, tool
from fixture_http import LoopbackHTTPServer
from pty_checks import model_fixture_env


PNG = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGP4z8AAAAMBAQDJ/pLvAAAAAElFTkSuQmCC"


class Model(StreamingModel):
    def reply(self, request):
        messages = request["messages"]
        if request["model"] == "owner":
            assert PNG not in json.dumps(messages)
            if "Background task from" in str(messages[-1]["content"]):
                return {"content": "Background recorded."}
            if messages[-1]["role"] == "tool":
                return {"content": "Submitted task."}
            return tool("delegate_task", "submit", agent="remote-linux", task="Describe the image.",
                        context={"executor": {"attachments": [self.server.reference]}})
        self.server.requests.append(json.dumps(messages))
        return {"content": "Worker finished."}


def main():
    metadata = json.loads(subprocess.check_output(
        ["cargo", "metadata", "--locked", "--no-deps", "--format-version", "1"]))
    binary = Path(metadata["target_directory"]) / "debug" / "roomkit-code"
    with ExitStack() as stack:
        root = Path(stack.enter_context(tempfile.TemporaryDirectory())).resolve()
        group = "media-" + uuid.uuid4().hex
        env = model_fixture_env()
        env.update(ROOMKIT_EXECUTOR_REDIS_URL=stack.enter_context(redis()), HOME=str(root / "home"),
                   XDG_CONFIG_HOME=str(root / "config"), XDG_DATA_HOME=str(root / "data"),
                   ROOMKIT_NO_UPDATE_CHECK="true", TERM="xterm-256color")
        server = stack.enter_context(LoopbackHTTPServer(("127.0.0.1", 0), Model))
        server.requests = []
        threading.Thread(target=server.serve_forever, daemon=True).start()
        stack.callback(server.shutdown)

        def args(role):
            (root / role).mkdir()
            return [binary, root / role, "--state-dir", root / (role + "-state"),
                    "--base-url", f"http://127.0.0.1:{server.server_port}/v1", "--model", role,
                    "--mode", "plan", "--no-herdr", "--no-animations"]

        command = args("worker") + ["--serve-pool", group, "--worker-name", "fixture"]
        probe = subprocess.run(command + ["--worker-profile", "missing"], env=env,
                               capture_output=True, text=True, timeout=16)
        assert "Unknown worker profile missing" in probe.stderr, probe.stderr
        profiles = next((root / "worker-state").glob("projects/*/agents.json"))
        settings = json.loads(profiles.read_text())
        settings["agents"]["code"]["vision"] = True
        profiles.write_text(json.dumps(settings))
        (root / "image.png").write_bytes(base64.b64decode(PNG))
        stage = [sys.executable, Path(__file__).with_name("stage-executor-png.py"),
                 "--state-dir", root / "worker-state", "--workspace", root / "worker", "--room", "main"]
        server.reference = subprocess.check_output(stage + ["--png", root / "image.png"], text=True).strip()
        proc = stack.enter_context(child(command, env, stdout=subprocess.PIPE, text=True))
        if not select.select([proc.stdout], [], [], 20)[0] or not proc.stdout.readline().startswith("Serving"):
            raise AssertionError("The worker did not start serving the pool")
        term = Terminal(stack, args("owner") + ["--session", "main", "--executor-pool", group], env)
        term.send("Delegate a task", "Background recorded.")
        assert "data:image/png;base64," + PNG in server.requests[0]
        subprocess.run(stage + ["--revoke", server.reference], check=True)
        term.send("Delegate another task", "Background recorded.")
        assert "Image unavailable" in server.requests[1] and PNG not in server.requests[1]
        print("PASS  The worker resolved a staged PNG and honored revocation on the next task.")


if __name__ == "__main__":
    main()
