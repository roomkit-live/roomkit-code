"""Drive the real desktop window on an isolated X display, then resume in a PTY."""
import fcntl
import os
from pathlib import Path
import pty
import select
import struct
import subprocess
import sys
import tempfile
import termios
import time

import gi
gi.require_version("Atspi", "2.0")
from gi.repository import Atspi

from fixture_model import Model, call
from pty_checks import model_fixture_env, screen_text, wait_for_exit


def wait_for(predicate, label, process, timeout=25):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if value := predicate():
            return value
        if process.poll() is not None:
            raise AssertionError(f"Exited with {process.returncode} while waiting for {label}")
        time.sleep(0.1)
    raise AssertionError(f"Timed out waiting for {label}")


def descendants(node):
    yield node
    for index in range(node.get_child_count()):
        child = node.get_child_at_index(index)
        if child:
            yield from descendants(child)


def control(name, role=None):
    for node in descendants(Atspi.get_desktop(0)):
        if name in node.get_name() and (role is None or node.get_role_name() == role):
            return node
    return None


def xdo(*args):
    subprocess.run(["xdotool", *args], check=True)


def click(node):
    bounds = node.get_extents(Atspi.CoordType.SCREEN)
    xdo("mousemove", str(bounds.x + bounds.width // 2), str(bounds.y + bounds.height // 2), "click", "1")


def desktop(binary, args, env, project, model):
    with subprocess.Popen([binary, "--gui", *args], stdin=subprocess.DEVNULL, env=env) as process:
        def find(name, role=None):
            return wait_for(lambda: control(name, role), name, process)
        try:
            def window():
                result = subprocess.run(["xdotool", "search", "--onlyvisible", "--name", "^RoomKit Code$"],
                                        capture_output=True, text=True)
                return result.stdout.strip().splitlines()
            windows = wait_for(window, "native window", process)
            xdo("windowfocus", windows[0])
            editor = wait_for(lambda: next((node for node in descendants(Atspi.get_desktop(0))
                                            if node.get_name() == "Message" and node.get_role_name() in
                                            ("text", "entry", "paragraph")), None), "message editor", process)
            click(editor)
            xdo("type", "Write the note.")
            xdo("key", "Return")
            for expected, decision in [("denied.txt", "Deny"), ("note.txt", "Allow")]:
                find(f"write · {expected}")
                button = find(decision, "button")
                time.sleep(0.65)  # The same arming delay as the terminal.
                assert not (project / "denied.txt").exists()
                assert not (project / "note.txt").exists()
                click(button)
            find("Desktop fixture finished.")
            assert model.said("Write the note.")
            assert len(model.requests) == 3
            assert (project / "note.txt").read_text() == "approved"
            assert not (project / "denied.txt").exists()
            process.terminate()
            assert process.wait(timeout=15) == 143, "The host must finish closing after Rune returns"
        finally:
            if process.poll() is None:
                process.kill()


def resume(binary, args, env):
    master, slave = pty.openpty()
    try:
        fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack("HHHH", 42, 125, 0, 0))
        with subprocess.Popen([binary, *args, "--no-animations"], stdin=slave, stdout=slave,
                              stderr=slave, env=env) as process:
            captured = bytearray()
            def visible():
                if select.select([master], [], [], 0.1)[0]:
                    captured.extend(os.read(master, 65536))
                return "Desktop fixture finished." in screen_text(captured, 42, 125)
            try:
                wait_for(visible, "the same answer in the terminal", process)
                os.write(master, b"\x04")
                assert wait_for_exit(process, master, captured) == 0
            finally:
                if process.poll() is None:
                    process.kill()
    finally:
        os.close(master)
        os.close(slave)


def main():
    binary = Path(sys.argv[1] if len(sys.argv) > 1 else "desktop/target/debug/roomkit-code").resolve()
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory)
        project = root / "workspace"
        project.mkdir()
        model = Model([call("write", path="denied.txt", content="never"),
                       call("write", path="note.txt", content="approved"), "Desktop fixture finished."])
        env = model_fixture_env()
        env.update(HOME=str(root), XDG_DATA_HOME=str(root / "data"), ACCESSKIT_UNIX_ALWAYS_ON="1")
        env.pop("WAYLAND_DISPLAY", None)
        args = [str(project), "--state-dir", str(root / "state"), "--session", "desktop-check",
                "--base-url", model.url, "--model", "fixture", "--no-update-check", "--no-auto-title",
                "--mode", "ask", "--no-herdr"]
        try:
            desktop(binary, args, env, project, model)
            resume(binary, args, env)
        finally:
            model.close()
    print("Desktop prompt, denied and approved file writes, orderly shutdown and terminal resume passed.")


if __name__ == "__main__":
    main()
