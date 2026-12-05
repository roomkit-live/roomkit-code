"""Delegate from the host to a pool worker in the Docker sandbox.

scripts/start-docker-executor.sh builds the images, imports a scratch
project's committed history into the worker's private checkout and starts
the stack under a per-run Compose project. The coordinator on the host runs
the same release binary, copied out of the worker image. Both models are
scripted HTTP fixtures, so no credentials are needed. `make docker-check`
runs both scenarios: the distroless sandbox, then the worker with git and
Rust running cargo_test at a pinned commit.
"""

from contextlib import ExitStack, contextmanager
import json
import os
from pathlib import Path
import re
import socket
import subprocess
import sys
import tempfile
import threading
import time
import uuid

from executor_fixture import StreamingModel, Terminal, tool, wait_for_redis
from fixture_http import LoopbackHTTPServer
from pty_checks import model_fixture_env

REPO = Path(__file__).resolve().parent.parent
HELPER = REPO / "scripts" / "start-docker-executor.sh"
# The terminal arms a newly drawn permission card after 500 ms.
APPROVAL_ARMING = .65
SAMPLE_MANIFEST = '[package]\nname = "sample"\nversion = "0.1.0"\nedition = "2021"\n'


def sample_library(answer):
    """A crate whose test passes only when answer is 42."""
    return (f"pub fn answer() -> u8 {{ {answer} }}\n"
            "#[test]\nfn expected_answer() { assert_eq!(answer(), 42); }\n")


class Model(StreamingModel):
    def reply(self, request):
        last = request["messages"][-1]
        content = str(last.get("content", ""))
        if request["model"] == "owner":
            if last["role"] == "tool":
                return {"content": "Task handed to remote-linux."}
            if "[Background task from remote-linux " in content:
                if self.server.proof in content:
                    return {"content": f"Worker report received {self.server.proof}."}
                return {"content": "Unexpected worker outcome."}
            return tool("delegate_task", "delegate", agent="remote-linux", task="Check the workspace")
        if request["model"] != "worker":
            raise ValueError("unexpected model")
        if self.server.commit:
            return self.pinned_tests(last, content)
        if last["role"] != "tool":
            return tool("write", "first", path="denied.txt", content="first proposal")
        if last["tool_call_id"] == "first":
            return tool("write", "second", path="allowed.txt", content="worker edit")
        if last["tool_call_id"] == "second":
            return tool("read", "third", path="proof.txt")
        if self.server.proof in content:
            return {"content": f"Read worker proof {self.server.proof}."}
        return {"content": "Could not read worker proof."}

    def pinned_tests(self, last, content):
        if last["role"] != "tool":
            return tool("cargo_test", "test", cwd="sample", commit=self.server.commit)
        self.server.report = content
        lines = content.splitlines()
        if f"commit={self.server.commit}" in lines and "exit_code=0" in lines:
            return {"content": f"Pinned tests passed {self.server.proof}."}
        return {"content": "Pinned tests did not pass."}


class Run:
    """A scratch project, a model fixture and one Compose project.

    Closing it removes the stack with its volumes, then the scratch files.
    """

    def __init__(self, name, compose_file, files):
        self.stack = ExitStack()
        self.root = Path(self.stack.enter_context(tempfile.TemporaryDirectory()))
        # All interfaces, not just loopback: the worker reaches this fixture
        # through the Docker bridge gateway as host.docker.internal.
        self.server = self.stack.enter_context(LoopbackHTTPServer(("", 0), Model))
        self.server.proof = uuid.uuid4().hex[:12]
        self.server.commit = None
        self.server.report = None
        threading.Thread(target=self.server.serve_forever, daemon=True).start()
        self.stack.callback(self.server.shutdown)
        self.repository = project(self.root / "project", {**files, "proof.txt": self.server.proof})
        self.group = f"docker-{name}-{uuid.uuid4().hex[:8]}"
        self.redis_port = free_port()
        self.env = {**os.environ,
                    "COMPOSE_PROJECT_NAME": f"roomkit-check-{name}-{uuid.uuid4().hex[:8]}",
                    "COMPOSE_FILE": compose_file,
                    "REDIS_PORT": str(self.redis_port),
                    "WORKER_REPO": str(self.repository),
                    "WORKER_GROUP": self.group,
                    "WORKER_NAME": f"docker-{name}",
                    "ROOMKIT_BASE_URL": f"http://host.docker.internal:{self.server.server_port}/v1",
                    "ROOMKIT_MODEL": "worker"}
        self.stack.callback(self.compose, "down", "--volumes", "--remove-orphans", check=False)

    def __enter__(self):
        return self

    def __exit__(self, kind, error, trace):
        if kind is not None:
            print(self.logs(), file=sys.stderr)
        return self.stack.__exit__(kind, error, trace)

    def compose(self, *args, check=True, stdin=None):
        result = subprocess.run(["docker", "compose", *args], cwd=REPO, env=self.env, input=stdin,
                                capture_output=True, text=True)
        if check and result.returncode:
            raise RuntimeError(f"docker compose {' '.join(args)} failed:\n{result.stderr}")
        return result.stdout

    def start(self):
        """Import the project's HEAD through the helper; return its output."""
        result = subprocess.run(["bash", str(HELPER)], cwd=REPO, env=self.env,
                                stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
        if result.returncode:
            raise RuntimeError(f"start-docker-executor.sh failed:\n{result.stdout}")
        return result.stdout

    def logs(self):
        plain = self.compose("logs", "--no-color", "worker", check=False)
        return re.sub(r"\x1b\[[0-?]*[ -/]*[@-~]", "", plain)

    def wait_ready(self, count=1):
        deadline = time.monotonic() + 60
        while time.monotonic() < deadline:
            if self.logs().count(f"Serving remote-linux in group {self.group}") >= count:
                return
            time.sleep(.5)
        raise RuntimeError("The worker did not announce readiness")

    def checkout_file(self, name):
        """A file of the worker's private checkout, or None."""
        result = subprocess.run(["docker", "compose", "run", "--rm", "--no-deps", "-T",
                                 "--entrypoint", "cat", "seed", f"/workspace/project/{name}"],
                                cwd=REPO, env=self.env, capture_output=True, text=True)
        return result.stdout if result.returncode == 0 else None

    def worker(self):
        return self.compose("ps", "--all", "-q", "worker").strip()

    def coordinator(self, image):
        """The host side: the release binary out of the worker image, in a PTY."""
        binary = self.root / "roomkit-code"
        container = subprocess.check_output(["docker", "create", image], text=True).strip()
        try:
            subprocess.run(["docker", "cp", f"{container}:/usr/local/bin/roomkit-code", str(binary)],
                           check=True, capture_output=True)
        finally:
            subprocess.run(["docker", "rm", container], check=True, capture_output=True)
        owner = self.root / "owner"
        owner.mkdir()
        env = model_fixture_env()
        env.update(ROOMKIT_EXECUTOR_REDIS_URL=f"redis://127.0.0.1:{self.redis_port}/0",
                   ROOMKIT_NO_UPDATE_CHECK="true", HOME=str(self.root / "home"),
                   XDG_DATA_HOME=str(self.root / "data"), XDG_CONFIG_HOME=str(self.root / "config"),
                   TERM="xterm-256color")
        args = [binary, owner, "--executor-pool", self.group,
                "--state-dir", self.root / "owner-state",
                "--base-url", f"http://127.0.0.1:{self.server.server_port}/v1",
                "--model", "owner", "--no-herdr", "--no-animations"]
        return Terminal(self.stack, args, env, ready="[Ask]")


def git(repository, *args):
    return subprocess.run(["git", "-C", str(repository), "-c", "user.name=check",
                           "-c", "user.email=check@example.invalid", "-c", "commit.gpgSign=false",
                           "-c", "core.hooksPath=/dev/null", *args],
                          check=True, capture_output=True, text=True).stdout.strip()


def project(repository, files):
    repository.mkdir()
    git(repository, "init", "-q")
    for name, text in files.items():
        (repository / name).parent.mkdir(parents=True, exist_ok=True)
        (repository / name).write_text(text)
    git(repository, "add", "-A")
    git(repository, "commit", "-q", "-m", "fixture")
    return repository


def free_port():
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        return sock.getsockname()[1]


def answer(term, prompt, key, offset):
    """Answer the permission card that shows prompt after offset, once it is armed."""
    term.wait(prompt, offset)
    time.sleep(APPROVAL_ARMING)
    os.write(term.master, key)


def sandbox():
    with Run("sandbox", "docker-compose.yml", {}) as run:
        (run.repository / "host-only.txt").write_text("uncommitted")
        head = git(run.repository, "rev-parse", "HEAD")
        output = run.start()
        assert f"Worker checkout: {head}" in output, output
        assert f"Coordinator Redis address: redis://127.0.0.1:{run.redis_port}/0" in output, output
        wait_for_redis(run.redis_port)
        run.wait_ready()

        config = json.loads(subprocess.check_output(["docker", "inspect", run.worker()], text=True))[0]
        assert config["Config"]["User"] == "65532:65532", config["Config"]["User"]
        host = config["HostConfig"]
        assert host["ReadonlyRootfs"] and host["CapDrop"] == ["ALL"], host
        assert "no-new-privileges:true" in host["SecurityOpt"] and host["Memory"] > 0, host
        shell = subprocess.run(["docker", "exec", run.worker(), "/bin/sh", "-c", "true"],
                               capture_output=True, text=True)
        # Docker reports the runtime's exec error on stdout or stderr by version.
        reason = shell.stdout + shell.stderr
        assert shell.returncode != 0 and "/bin/sh: no such file or directory" in reason, \
            f"The distroless worker has a shell, or stopped: {reason}"
        print("PASS  The distroless worker runs as 65532, read-only, without capabilities or shell.",
              flush=True)

        term = run.coordinator("roomkit-code-executor:local")
        offset = term.send("Check the workspace", "Allow write?")
        answer(term, "denied.txt", b"\x1b", offset)  # Refuse the first proposal.
        answer(term, "allowed.txt", b"\x19", len(term.output))  # Allow the second write once.
        term.wait("Worker report received " + run.server.proof, offset)
        assert run.checkout_file("allowed.txt") == "worker edit"
        assert run.checkout_file("denied.txt") is None
        assert run.checkout_file("host-only.txt") is None
        assert not (run.repository / "allowed.txt").exists(), "The worker wrote on the host"
        print("PASS  Refusal and approval from the host; edits stay in the private checkout.",
              flush=True)
        term.close()

        (run.repository / "next.txt").write_text("next")
        git(run.repository, "add", "next.txt")
        git(run.repository, "commit", "-q", "-m", "next")
        output = run.start()
        incoming = git(run.repository, "rev-parse", "HEAD")
        assert f"Worker checkout: {head}" in output, output
        assert f"Commit available for pinned tests: {incoming}" in output, output
        assert run.checkout_file("allowed.txt") == "worker edit"
        assert run.checkout_file("next.txt") is None
        # The guide's command to advance the worker's checkout.
        run.compose("run", "--rm", "--no-deps", "-T", "--entrypoint", "git", "seed",
                    "-C", "/workspace/project", "switch", "--detach", "refs/roomkit/incoming")
        assert run.checkout_file("next.txt") == "next"
        assert run.checkout_file("allowed.txt") == "worker edit"
        print("PASS  A later import brings the new commit and keeps the worker's edits.", flush=True)

        worker = run.worker()
        run.compose("stop", "worker")
        code = subprocess.check_output(["docker", "inspect", "-f", "{{.State.ExitCode}}", worker],
                                       text=True).strip()
        assert code == "0", f"worker exit code after SIGTERM: {code}"
        print("PASS  docker stop retires the worker gracefully.", flush=True)


def enable_cargo_test(run):
    """Add cargo_test to the worker's Code profile, as /agents would."""
    run.compose("stop", "worker")

    def sh(script, stdin=None):
        return run.compose("run", "--rm", "--no-deps", "-T", "--entrypoint", "sh", "worker",
                           "-c", script, stdin=stdin)
    path = sh("ls /state/projects/*/agents.json").strip()
    agents = json.loads(sh(f"cat '{path}'"))
    agents["agents"]["code"]["tools"].append("cargo_test")
    sh(f"cat > '{path}'", stdin=json.dumps(agents))
    run.compose("start", "worker")
    run.wait_ready(count=2)


def tools():
    files = {"sample/Cargo.toml": SAMPLE_MANIFEST, "sample/src/lib.rs": sample_library(41)}
    with Run("tools", "docker-compose.yml:docker-compose.tools.yml", files) as run:
        failing = git(run.repository, "rev-parse", "HEAD")
        run.start()
        wait_for_redis(run.redis_port)
        run.wait_ready()
        enable_cargo_test(run)

        # The fix reaches the worker by a later import: its checkout stays on
        # the failing commit, the fixed one is only in refs/roomkit/incoming.
        library = run.repository / "sample/src/lib.rs"
        library.write_text(sample_library(42))
        git(run.repository, "commit", "-q", "-am", "fix")
        run.server.commit = git(run.repository, "rev-parse", "HEAD")
        output = run.start()
        assert f"Worker checkout: {failing}" in output, output
        assert f"Commit available for pinned tests: {run.server.commit}" in output, output
        # Uncommitted on the host, this change would fail the test too.
        library.write_text(sample_library(40))

        term = run.coordinator("roomkit-code-executor-tools:local")
        offset = term.send("Check the workspace", "Allow cargo_test?")
        answer(term, "Allow cargo_test?", b"\x19", offset)
        term.wait(("Worker report received " + run.server.proof, "Unexpected worker outcome"),
                  offset)
        report = run.server.report or ""
        assert f"commit={run.server.commit}" in report.splitlines(), report
        assert "exit_code=0" in report.splitlines(), report
        print("PASS  cargo_test runs at a commit only a later import brought to the worker.",
              flush=True)
        term.close()


def main():
    if sys.platform != "linux":
        sys.exit("make docker-check runs on Linux: the coordinator is the image's Linux binary")
    if subprocess.run(["docker", "compose", "version"], capture_output=True).returncode:
        sys.exit("Docker with the Compose plugin is required")
    sandbox()
    tools()


if __name__ == "__main__":
    main()
