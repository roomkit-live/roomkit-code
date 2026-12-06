"""Native input and accessibility queries for the isolated desktop checks."""
import subprocess
import time

import gi
gi.require_version("Atspi", "2.0")
from gi.repository import Atspi, GLib


def wait_for(predicate, label, process, timeout=25):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        try:
            if value := predicate():
                return value
        except GLib.Error:
            # An asynchronous screen change invalidated a node during traversal.
            pass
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
        if name in node.get_name() and (role is None or node.get_role() == role):
            return node
    return None


def xdo(*args):
    subprocess.run(["xdotool", *args], check=True)


def verify_window_icon(window):
    def property(*arguments):
        return subprocess.check_output(["xprop", "-id", window, *arguments], text=True)
    icon = property("-f", "_NET_WM_ICON", "32c", "-len", "524304", "_NET_WM_ICON")
    assert icon.startswith("_NET_WM_ICON(CARDINAL) = 256, 256, ")
    assert str(0xff6366f1) in icon, "RoomKit violet missing from the native window icon"
    assert '"live.roomkit.Code"' in property("WM_CLASS")


def click(node):
    bounds = node.get_extents(Atspi.CoordType.SCREEN)
    xdo("mousemove", str(bounds.x + bounds.width // 2), str(bounds.y + bounds.height // 2), "click", "1")


def select_setting(find, name):
    click(find("Settings", Atspi.Role.PUSH_BUTTON))
    click(find(name, Atspi.Role.MENU_ITEM))


def check_locked_setting(find, name):
    click(find("Settings", Atspi.Role.PUSH_BUTTON))
    entry = find(name, Atspi.Role.MENU_ITEM)
    assert not entry.get_state_set().contains(Atspi.StateType.ENABLED)
    xdo("key", "Escape")
