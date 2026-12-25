"""Open the packaged executable from a managed installation and observe its native window."""
import os
import shutil
from pathlib import Path
import plistlib
import subprocess
import sys
import tempfile
import time

artifact = Path(sys.argv[1]).resolve()
COMMAND = "roomkit-code.exe" if sys.platform == "win32" else "roomkit-code"


def windows_of(pid):
    """The visible windows of a Windows process: their title, width and height."""
    import ctypes
    from ctypes import wintypes
    user = ctypes.WinDLL("user32", use_last_error=True)
    found = []

    @ctypes.WINFUNCTYPE(wintypes.BOOL, wintypes.HWND, wintypes.LPARAM)
    def see(window, _):
        owner = wintypes.DWORD()
        user.GetWindowThreadProcessId(window, ctypes.byref(owner))
        if owner.value == pid and user.IsWindowVisible(window):
            title = ctypes.create_unicode_buffer(256)
            user.GetWindowTextW(window, title, len(title))
            box = wintypes.RECT()
            user.GetWindowRect(window, ctypes.byref(box))
            found.append((title.value, box.right - box.left, box.bottom - box.top))
        return True

    user.EnumWindows(see, 0)
    return found


def opened(process, timeout=60):
    """Whether the process shows its main window, still there a few seconds later."""
    def shown():
        return any(title == "RoomKit Code" and width > 100 and height > 100
                   for title, width, height in windows_of(process.pid))

    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline and process.poll() is None:
        if shown():
            # The first frame can be drawn before the graphics device is ready.
            time.sleep(5)
            return process.poll() is None and shown()
        time.sleep(0.2)
    return False


if sys.platform == "darwin":
    section = subprocess.check_output(["otool", "-v", "-s", "__TEXT", "__info_plist", artifact])
    start = section.index(b"<?xml")
    end = section.index(b"</plist>", start) + len(b"</plist>")
    assert plistlib.loads(section[start:end])["NSMicrophoneUsageDescription"].strip()
# Windows keeps a program's file busy for a moment after its process ends.
with tempfile.TemporaryDirectory(prefix="roomkit-release-window-",
                                 ignore_cleanup_errors=sys.platform == "win32") as directory:
    root = Path(directory)
    env = {k: v for k, v in os.environ.items() if not k.startswith(("ROOMKIT_", "HERDR_"))}
    env.update(HOME=directory, XDG_DATA_HOME=str(root / "data"))
    env.pop("WAYLAND_DISPLAY", None)
    subprocess.run([artifact, "--install-dir", root / "bin"], env=env, check=True)
    if sys.platform == "linux":
        # A 0.5.0 updater activates only the executable. Reproduce its missing XDG files.
        icon = root / "data/icons/hicolor/scalable/apps/live.roomkit.Code.svg"
        launcher = root / "data/applications/live.roomkit.Code.desktop"
        icon.unlink()
        launcher.unlink()
        shutil.rmtree(root / "bin/.roomkit-code/desktop")
    gui = subprocess.Popen([root / "bin" / COMMAND, "--gui", directory, "--state-dir", root / "state",
                            "--no-update-check", "--no-herdr"], env=env)
    try:
        if sys.platform == "darwin":
            # WindowServer exposes window bounds and owner PID without accessibility permission.
            subprocess.run(["swift", "-e", """
import CoreGraphics
import Foundation
let pid = Int(CommandLine.arguments[1])!
for _ in 0..<100 {
    let windows = CGWindowListCopyWindowInfo(.optionOnScreenOnly, kCGNullWindowID) as? [[String: Any]] ?? []
    if windows.contains(where: { w in
        guard w[kCGWindowOwnerPID as String] as? Int == pid,
              w[kCGWindowLayer as String] as? Int == 0,
              let bounds = w[kCGWindowBounds as String] as? [String: Double] else { return false }
        return bounds["Width", default: 0] > 100 && bounds["Height", default: 0] > 100
    }) { exit(0) }
    Thread.sleep(forTimeInterval: 0.2)
}
exit(1)
""", str(gui.pid)], check=True, timeout=120)
        elif sys.platform == "win32":
            assert opened(gui), f"No window: {windows_of(gui.pid)}, exit status {gui.poll()}"
        else:
            subprocess.run(["xdotool", "search", "--sync", "--onlyvisible", "--all", "--pid",
                            str(gui.pid), "--name", "^RoomKit Code$"],
                           check=True, timeout=45)
            assert icon.is_symlink() and icon.is_file() and launcher.is_symlink() and launcher.is_file()
        if gui.poll() is not None:
            raise AssertionError(f"Desktop process exited with status {gui.returncode}")
    finally:
        gui.terminate()
        try:
            gui.wait(timeout=10)
        except subprocess.TimeoutExpired:
            gui.kill()
            gui.wait()
print("Installed release opened a native desktop window.")
