"""An editor signs the person in: it opens the setup screens in a terminal, reads
their exit status, then starts sessions in any project."""
from concurrent.futures import ThreadPoolExecutor
import fcntl
import json
import os
from pathlib import Path
import pty
import re
import select
import struct
import subprocess
import tempfile
import termios
import time

from fixture_model import Model
from pty_checks import model_fixture_env, screen_text, wait_for_exit

SECRET = "fixture-private-key"
AUTH_REQUIRED = -32000
ROWS, COLS = 40, 110


class Launch:
    """The editor's launch configuration: every process it starts shares it."""

    def __init__(self, root, *options, **env):
        self.root, self.project = root, root / "project"
        self.project.mkdir(parents=True)
        self.command = [str(BINARY), "--acp", "--state-dir", str(root / "state"), "--no-animations", *options]
        self.env = {**model_fixture_env(), "TERM": "xterm-256color", **env}

    def ask(self, *requests, terminal=True):
        """Start the agent as the editor does, and return each request's reply."""
        # Unbuffered: select does not see a reply that came with the line before it
        # and that Python already holds.
        process = subprocess.Popen(self.command, cwd=self.root, env=self.env, bufsize=0,
                                   stdin=subprocess.PIPE, stdout=subprocess.PIPE)
        hello = ("initialize", {"protocolVersion": 1, "clientCapabilities": {"auth": {"terminal": terminal}}})
        replies = []
        try:
            for number, (method, params) in enumerate([hello, *requests]):
                if callable(params):
                    params = params(replies)
                request = dict(jsonrpc="2.0", id=number, method=method, params=params)
                process.stdin.write(json.dumps(request).encode() + b"\n")
                while True:
                    assert select.select([process.stdout], [], [], 20)[0], f"No reply to {method}"
                    reply = json.loads(process.stdout.readline())
                    if reply.get("id") == number:
                        replies.append(reply)
                        break
            process.stdin.close()
            assert process.wait(timeout=10) == 0
        finally:
            if process.poll() is None:
                process.kill()
                process.wait()
        return replies

    def session(self, project=None):
        return "session/new", {"cwd": str(project or self.project), "mcpServers": []}

    def sign_in(self, method):
        """Open the terminal of a sign-in method: its arguments follow the launch's own."""
        assert method["type"] == "terminal" and not method.get("env"), method
        return Terminal([*self.command, *method["args"]], self.project, self.env)


class Terminal:
    def __init__(self, command, cwd, env):
        self.master, self.slave = pty.openpty()
        fcntl.ioctl(self.slave, termios.TIOCSWINSZ, struct.pack("HHHH", ROWS, COLS, 0, 0))
        self.original = termios.tcgetattr(self.slave)
        self.process = subprocess.Popen(command, cwd=cwd, env=env, start_new_session=True,
                                        stdin=self.slave, stdout=self.slave, stderr=self.slave)
        self.captured = bytearray()

    def __enter__(self):
        return self

    def __exit__(self, *_):
        if self.process.poll() is None:
            self.process.kill()
            self.process.wait()
        os.close(self.master)
        os.close(self.slave)

    def screen(self):
        return screen_text(self.captured, ROWS, COLS)

    def wait_for(self, marker, after=0):
        end = time.monotonic() + 15
        while marker.encode() not in re.sub(rb"\x1b\[[0-9;:]*[A-Za-z]", b"", self.captured[after:]):
            if time.monotonic() >= end or self.process.poll() is not None:
                raise RuntimeError(f"Missing {marker!r}:\n{self.screen()}")
            if select.select([self.master], [], [], 0.05)[0]:
                self.captured.extend(os.read(self.master, 65536))

    def send(self, keys, marker=None):
        after = len(self.captured)
        os.write(self.master, keys.encode())
        if marker:
            self.wait_for(marker, after)

    def ends(self, status, line):
        """The process ends by itself, says `line` and restores the terminal."""
        wait_for_exit(self.process, self.master, self.captured)
        assert self.process.returncode == status, (self.process.returncode, self.screen())
        assert line.encode() in self.captured, self.screen()
        assert termios.tcgetattr(self.slave) == self.original


def refused(reply, reason):
    error = reply["error"]
    assert error["code"] == AUTH_REQUIRED, error
    assert reason in error["message"] and "roomkit-code --setup" in error["message"], error


def first_sign_in(root, model):
    """From nothing to an answer, in a project the setup never opened."""
    launch = Launch(root)
    hello, started = launch.ask(launch.session())
    [method] = hello["result"]["authMethods"]
    refused(started, "No agent is set up yet")
    hello, started = launch.ask(launch.session(), terminal=False)
    assert hello["result"]["authMethods"] == []
    refused(started, "No agent is set up yet")

    with launch.sign_in(method) as terminal:
        terminal.wait_for("Press Enter to get started")
        assert "Set up your first agent" in terminal.screen()
        terminal.send("\r", "Providers · shared across your projects")
        terminal.send("Other API or server", "Filter: Other API or server")
        terminal.send("\r", "Provider connection")
        for value in ["fixture", "Fixture provider", None, model.url, "\x1b[C", SECRET]:
            terminal.send({None: "", "\x1b[C": "\x1b[C"}.get(value, f"\x15{value}") + "\t")
        terminal.send("\x13", "choose a model to create an agent")
        terminal.wait_for("fixture-model")
        terminal.send("\r", "Agent profile")
        terminal.send("\x13")
        terminal.ends(0, "RoomKit Code is set up.")
        assert SECRET.encode() not in terminal.captured

    other = root / "other"
    other.mkdir()
    prompt = "session/prompt", lambda replies: {
        "sessionId": replies[1]["result"]["sessionId"], "prompt": [{"type": "text", "text": "Hello."}]}
    _, started, answered = launch.ask(launch.session(other), prompt)
    assert answered["result"]["stopReason"] == "end_turn", answered
    assert len(model.requests) == 1, "Setting up asked the model"


def left_unfinished(root, _):
    launch = Launch(root)
    [hello] = launch.ask()
    with launch.sign_in(hello["result"]["authMethods"][0]) as terminal:
        terminal.wait_for("Press Enter to get started")
        terminal.send("\x04")
        terminal.ends(1, "RoomKit Code is not set up. No agent is set up yet")


def already_set_up(root, model):
    """Nothing to do, or another model to choose: no message leaves from here."""
    launch = Launch(root, "--base-url", model.url, "--model", "fixture-model")
    hello, started = launch.ask(launch.session())
    assert "result" in started, started
    [method] = hello["result"]["authMethods"]
    asked = len(model.requests)
    with launch.sign_in(method) as terminal:
        terminal.wait_for("Your agent is ready")
        terminal.send("Hello.\r", "This window only sets up RoomKit Code")
        terminal.send("\x03")
        terminal.send("\x04")
        terminal.ends(0, "RoomKit Code is set up.")
    with launch.sign_in(method) as terminal:
        terminal.wait_for("Your agent is ready")
        terminal.send("/model fixture-other\r")
        terminal.ends(0, "RoomKit Code is set up.")
    assert len(model.requests) == asked, "Setting up asked the model"


def missing_credential(root, model):
    """The key's variable is set in the person's shell, not in the editor."""
    launch = Launch(root, "--base-url", model.url, "--model", "fixture-model", ROOMKIT_API_KEY=SECRET)
    hello, started = launch.ask(launch.session())
    assert "result" in started, started
    del launch.env["ROOMKIT_API_KEY"]
    reason = "The provider's credential environment variable is missing or empty"
    refused(launch.ask(launch.session())[1], reason)
    with launch.sign_in(hello["result"]["authMethods"][0]) as terminal:
        terminal.wait_for("Reconnect your agent")
        terminal.wait_for("credential environment variable")
        terminal.send("\x04")
        terminal.ends(1, reason)
    with launch.sign_in(hello["result"]["authMethods"][0]) as terminal:
        terminal.wait_for("Reconnect your agent")
        assert "/update" not in terminal.screen(), "Setting up offers a command it does not have"
        terminal.send("\r", "Providers · shared across your projects")
        terminal.send("Imported connection", "Filter: Imported connection")
        terminal.send("\r", "Edit connection")
        terminal.send("\r", "Provider connection")
        terminal.send("\t" * 4 + "\x1b[D" + "\t" + SECRET + "\x13")
        terminal.ends(0, "RoomKit Code is set up.")
        assert SECRET.encode() not in terminal.captured
    assert "result" in launch.ask(launch.session())[1]


def not_a_terminal(root, _):
    launch = Launch(root)
    ended = subprocess.run([*launch.command, "--setup"], env=launch.env, stdin=subprocess.DEVNULL,
                           capture_output=True, text=True, timeout=10)
    assert ended.returncode == 1 and "requires a terminal" in ended.stderr, ended
    assert not ended.stdout and not (root / "state").exists()


def run(scenario, root):
    model = Model(["Fixture answer."], models=["fixture-model", "fixture-other"])
    try:
        scenario(root / scenario.__name__, model)
    finally:
        model.close()


if __name__ == "__main__":
    metadata = subprocess.check_output(["cargo", "metadata", "--locked", "--no-deps", "--format-version", "1"])
    BINARY = Path(json.loads(metadata)["target_directory"]) / "debug" / "roomkit-code"
    scenarios = [first_sign_in, left_unfinished, already_set_up, missing_credential, not_a_terminal]
    with tempfile.TemporaryDirectory(prefix="roomkit-setup-") as temp, ThreadPoolExecutor() as pool:
        for ran in [pool.submit(run, scenario, Path(temp).resolve()) for scenario in scenarios]:
            ran.result()
    print("Setup checks passed: sign-in announced and required, first agent, early exit, a ready agent, a missing credential and its repair, and no terminal.")
