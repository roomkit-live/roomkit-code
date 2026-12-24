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


def settled_extents(node, timeout=8, still=0.6):
    """The node's screen bounds once they have not moved for `still` seconds.

    While a sheet closes, the content below it keeps an intermediate layout
    for a moment, then moves when the window header returns: a click on the
    intermediate position lands on whatever is there afterwards.
    """
    def bounds():
        box = node.get_extents(Atspi.CoordType.SCREEN)
        return box.x, box.y, box.width, box.height

    previous = bounds()
    since = time.monotonic()
    while time.monotonic() - since < timeout:
        time.sleep(0.1)
        current = bounds()
        if current != previous:
            previous, since = current, time.monotonic()
        elif time.monotonic() - since >= still:
            return current
    raise AssertionError(f"{node.get_name()!r} kept moving for {timeout}s")


def focused(node):
    return node.get_state_set().contains(Atspi.StateType.FOCUSED)


def click(node):
    # A button can remove itself from the tree: ask before clicking it.
    entry = node.get_role() == Atspi.Role.ENTRY
    for _ in range(2):
        x, y, width, height = settled_extents(node)
        xdo("mousemove", str(x + width // 2), str(y + height // 2), "click", "1")
        if not entry:
            return
        # Typing follows: the click must leave the keyboard with the field. A
        # page can focus its field as it opens and still report the bounds of
        # its first frame. The click then lands beside the field and takes the
        # focus away a moment later, so the focus has to last.
        deadline = time.monotonic() + 3
        since = None
        while time.monotonic() < deadline:
            if not focused(node):
                since = None
            elif since is None:
                since = time.monotonic()
            elif time.monotonic() - since >= 0.5:
                return
            time.sleep(0.1)
    raise AssertionError(f"Clicking {node.get_name()!r} did not focus it")


def clear_entry(find, name, process, emptied=None):
    """Empty the focused text field `name` and confirm it.

    Accessibility keeps the last text of a field emptied with ctrl+a and
    BackSpace, so the check types a marker and expects it alone. The field is
    looked up on each read: the view can replace it with a new node. Where
    the window shows something only while the field holds text, `emptied`
    confirms that the last BackSpace has been handled too.
    """
    wait_for(lambda: focused(find(name, Atspi.Role.ENTRY)), f"{name} focused before clearing", process)
    xdo("key", "ctrl+a", "BackSpace")
    xdo("type", "x")
    wait_for(lambda: Atspi.Text.get_text(find(name, Atspi.Role.ENTRY), 0, -1) == "x", f"{name} cleared", process)
    xdo("key", "BackSpace")
    if emptied:
        wait_for(emptied, f"{name} empty", process)


def select_setting(find, name):
    click(find("Settings", Atspi.Role.PUSH_BUTTON))
    click(find(name, Atspi.Role.MENU_ITEM))


def check_locked_setting(find, name):
    click(find("Settings", Atspi.Role.PUSH_BUTTON))
    entry = find(name, Atspi.Role.MENU_ITEM)
    assert not entry.get_state_set().contains(Atspi.StateType.ENABLED)
    xdo("key", "Escape")
