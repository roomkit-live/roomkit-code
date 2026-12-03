"""Exercise the exit summary: resume command, session-wide usage and stopped processes."""
import fcntl
from http.server import BaseHTTPRequestHandler
import json
import os
from pathlib import Path
import pty
import re
import select
import shlex
import signal
import struct
import subprocess
import tempfile
import termios
import threading
import time

from pty_checks import model_fixture_env
from fixture_http import LoopbackHTTPServer

metadata = json.loads(subprocess.check_output(["cargo", "metadata", "--locked", "--no-deps", "--format-version", "1"], text=True))
binary = Path(metadata["target_directory"]) / "debug" / "roomkit-code"
SERVER = "echo $$ > server.pid; exec sleep 300"
requests = []
# One model reply per request: the first turn starts a process, then answers.
replies = [
    ("process_start", {"command": SERVER, "_roomkit_intent": "I start the server"}),
    "Exit fixture first.",
    "Exit fixture second.",
]
usage = [
    {"prompt_tokens": 200, "completion_tokens": 20, "prompt_tokens_details": {"cached_tokens": 100}},
    {"prompt_tokens": 300, "completion_tokens": 30, "prompt_tokens_details": {"cached_tokens": 200}},
    {"prompt_tokens": 400, "completion_tokens": 40, "prompt_tokens_details": {"cached_tokens": 300}},
]


class Model(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_POST(self):
        requests.append(json.loads(self.rfile.read(int(self.headers["Content-Length"]))))
        index = len(requests) - 1
        reply = replies[index]
        if isinstance(reply, tuple):
            name, args = reply
            delta = {"tool_calls": [{"index": 0, "id": f"call-{index}", "type": "function", "function": {"name": name, "arguments": json.dumps(args)}}]}
            reason = "tool_calls"
        else:
            delta, reason = {"content": reply}, "stop"
        body = ("data: " + json.dumps({"choices": [{"index": 0, "delta": delta}]}) + "\n\n"
                + "data: " + json.dumps({"choices": [{"index": 0, "delta": {}, "finish_reason": reason}]}) + "\n\n"
                + "data: " + json.dumps({"choices": [], "usage": usage[index]}) + "\n\ndata: [DONE]\n\n").encode()
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)


def take_terminal():
    """Make the child a session leader whose controlling terminal is its stdin."""
    os.setsid()
    fcntl.ioctl(0, termios.TIOCSCTTY, 0)


class App:
    def __init__(self, argv, storage, controlling=False):
        self.master, self.slave = pty.openpty()
        fcntl.ioctl(self.slave, termios.TIOCSWINSZ, struct.pack("HHHH", 48, 160, 0, 0))
        self.original = termios.tcgetattr(self.slave)
        env = model_fixture_env()
        env.update({"TERM": "xterm-256color", "HOME": str(storage / "home"), "XDG_DATA_HOME": str(storage / "data")})
        # As its controlling terminal, which a real one is, closing the PTY's
        # master hangs the application up. The other checks keep it a plain
        # PTY: the system revokes a controlling terminal when its session
        # ends, and its restored settings could no longer be read.
        session = {"preexec_fn": take_terminal} if controlling else {"start_new_session": True}
        self.process = subprocess.Popen(argv, stdin=self.slave, stdout=self.slave, stderr=self.slave, env=env, **session)
        self.output = bytearray()

    def close_terminal(self):
        """Close the terminal under the application, as closing its window does, and wait for it to end."""
        os.close(self.slave)
        os.close(self.master)
        try:
            self.process.wait(timeout=10)
        except subprocess.TimeoutExpired:
            self.process.kill()
            self.process.wait(timeout=5)
            raise AssertionError("The application outlived its terminal")
        assert self.process.returncode == 128 + signal.SIGHUP, self.process.returncode

    def send(self, data):
        offset = len(self.output)
        os.write(self.master, data.encode())
        return offset

    def screen(self, after=0):
        return re.sub(rb"\x1b\[[0-?]*[ -/]*[@-~]", b"", self.output[after:]).decode(errors="replace")

    def wait(self, text, after=0):
        deadline = time.monotonic() + 15
        while text not in self.screen(after):
            if time.monotonic() > deadline or self.process.poll() is not None:
                raise AssertionError(f"Missing {text!r}: {self.output[-6000:]!r}")
            if select.select([self.master], [], [], 0.02)[0]:
                self.output.extend(os.read(self.master, 65536))

    def quit(self, signalled=None):
        """Detach with Ctrl+D, or end with a signal, and return the lines printed after the view closed."""
        try:
            offset = len(self.output)
            if signalled is None:
                self.send("\x04")
            else:
                self.process.send_signal(signalled)
            deadline = time.monotonic() + 10
            while time.monotonic() < deadline:
                if select.select([self.master], [], [], 0.02)[0]:
                    self.output.extend(os.read(self.master, 65536))
                elif self.process.poll() is not None:
                    break
            expected = 0 if signalled is None else 128 + signalled
            assert self.process.poll() == expected, f"Clean shutdown failed: {self.process.poll()}"
            assert termios.tcgetattr(self.slave) == self.original
            # The report follows the terminal's restoration of the main screen.
            report = bytes(self.output[offset:]).rsplit(b"\x1b[?1049l", 1)[-1]
            text = re.sub(rb"\x1b\[[0-?]*[ -/]*[@-~]", b"", report).decode(errors="replace")
            return text.replace("\r", "").splitlines()
        finally:
            if self.process.poll() is None:
                self.process.kill()
                self.process.wait(timeout=5)
            os.close(self.master)
            os.close(self.slave)


def after(lines, heading):
    return lines[lines.index(heading) + 1].strip()


def process_pid(app, project):
    """Identify the child even when the shell replaces itself with sleep."""
    path = project / "server.pid"
    deadline = time.monotonic() + 15
    while True:
        value = path.read_text().strip() if path.exists() else ""
        if value.isdigit():
            return int(value)
        assert time.monotonic() < deadline, f"No server PID: {app.output[-6000:]!r}"
        if select.select([app.master], [], [], 0.02)[0]:
            app.output.extend(os.read(app.master, 65536))


def alive(pid):
    try:
        os.kill(pid, 0)
        return True
    except ProcessLookupError:
        return False


server = LoopbackHTTPServer(("127.0.0.1", 0), Model)
thread = threading.Thread(target=server.serve_forever, daemon=True)
thread.start()
try:
    with tempfile.TemporaryDirectory(prefix="roomkit-exit-") as directory:
        root = Path(directory)
        project, storage = root / "project", root / "state"
        project.mkdir()
        storage.mkdir()
        url = f"http://127.0.0.1:{server.server_port}/v1"
        app = App([str(binary), str(project), "--state-dir", str(storage), "--base-url", url, "--model", "fixture",
                   "--mode", "yolo", "--color", "never", "--no-animations", "--no-herdr", "--no-terminal-status"], storage)
        app.wait("[Yolo]")
        offset = app.send("Start the server\r")
        app.wait("Exit fixture first.", offset)
        # The answer streams before the provider reports usage and the host commits the turn.
        app.wait("Execution Completed", offset)
        pid = process_pid(app, project)
        assert alive(pid), "The fixture process must run before exit"
        # The badge follows the exit warning: once it shows, Ctrl+D must ask first.
        app.wait("Processes: 1 running")
        # With a running process, the first Ctrl+D only states what exiting stops.
        offset = app.send("\x04")
        app.wait("Press Ctrl+D again to exit · 1 running process will be stopped", offset)
        assert app.process.poll() is None and alive(pid), "The first Ctrl+D must only warn"
        # F6 disarms the exit and opens the Processes panel, which states the warning too.
        offset = app.send("\x1b[17~")
        app.wait("Background processes", offset)
        offset = app.send("\x04")
        app.wait("Press Ctrl+D again to exit · 1 running process will be stopped", offset)
        assert app.process.poll() is None and alive(pid), "Ctrl+D over a panel must only warn"
        lines = app.quit()
        session = next(line for line in lines if line.startswith("Session: "))[len("Session: "):]
        command = shlex.split(after(lines, "To continue this session, run:"))
        assert command[0] == "roomkit-code" and command[command.index("--session") + 1] == session, lines
        assert "Token usage: total=250 input=200 (+ 300 cached) output=50 · 1 turn" in lines, lines
        assert after(lines, "Stopped 1 background process:").split(" · ")[1] == SERVER, lines
        assert not alive(pid), "Closing must stop the background process"

        # The printed command reopens the same conversation; usage spans both launches.
        app = App([str(binary)] + command[1:], storage)
        app.wait("Start the server")
        offset = app.send("Continue\r")
        app.wait("Exit fixture second.", offset)
        app.wait("Execution Completed", offset)
        lines = app.quit()
        assert f"Session: {session}" in lines, lines
        assert "Token usage: total=390 input=300 (+ 600 cached) output=90 · 2 turns" in lines, lines
        # Without running processes, a single Ctrl+D detaches at once.
        assert not any("background process" in line for line in lines), lines
        assert len(requests) == 3

        # SIGTERM, SIGINT, SIGHUP on a live terminal, and the terminal closing
        # under the application all close as leaving does: the agent's process
        # is stopped, and SIGTERM and SIGINT still print the report.
        for number in (signal.SIGTERM, signal.SIGINT, signal.SIGHUP, None):
            del requests[:]
            (project / "server.pid").unlink()
            app = App([str(binary), str(project), "--state-dir", str(storage), "--base-url", url, "--model", "fixture",
                       "--mode", "yolo", "--color", "never", "--no-animations", "--no-herdr", "--no-terminal-status"], storage,
                      controlling=number is None)
            app.wait("[Yolo]")
            offset = app.send("Start the server\r")
            app.wait("Exit fixture first.", offset)
            pid = process_pid(app, project)
            assert alive(pid), "The fixture process must run before the signal"
            if number is None:
                app.close_terminal()
                assert not alive(pid), "A closed terminal must stop the background process"
                continue
            lines = app.quit(number)
            assert not alive(pid), f"Signal {number} must stop the background process"
            if number in (signal.SIGTERM, signal.SIGINT):
                assert after(lines, "Stopped 1 background process:").split(" · ")[1] == SERVER, lines
finally:
    server.shutdown()
    server.server_close()
    thread.join(timeout=5)
print("PTY exit passed: Ctrl+D warns about running processes in the conversation and over a panel, resume command reopens the session, usage spans launches, background process stopped, SIGTERM, SIGINT, SIGHUP and a closed terminal close the same way.")
