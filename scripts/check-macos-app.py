"""Open the application of a disk image as the Finder does, then with a project.

Usage: python3 scripts/check-macos-app.py dist/macos/roomkit-code-macOS.dmg

The application is copied out of the image, never to the Applications folder.
"""
from pathlib import Path
import plistlib
import subprocess
import sys
import tempfile
import time

image = Path(sys.argv[1]).resolve()
NAME = "RoomKit Code.app"

# WindowServer tells the size of windows and their process without accessibility permission.
WINDOWS = """
import CoreGraphics
let pid = Int(CommandLine.arguments[1])!
for w in CGWindowListCopyWindowInfo(.optionOnScreenOnly, kCGNullWindowID) as? [[String: Any]] ?? [] {
    guard w[kCGWindowOwnerPID as String] as? Int == pid, w[kCGWindowLayer as String] as? Int == 0,
          let bounds = w[kCGWindowBounds as String] as? [String: Double] else { continue }
    print(Int(bounds["Width"]!))
}
"""


def run(*command):
    return subprocess.run(command, check=True, capture_output=True, text=True).stdout


with tempfile.TemporaryDirectory(prefix="roomkit-macos-app-") as directory:
    root = Path(directory).resolve()
    mount, app, project = root / "image", root / NAME, root / "project"
    for path in (mount, project):
        path.mkdir()
    run("hdiutil", "attach", "-nobrowse", "-readonly", "-mountpoint", mount, image)
    try:
        assert (mount / "Applications").readlink() == Path("/Applications")
        run("ditto", mount / NAME, app)
    finally:
        run("hdiutil", "detach", "-force", mount)
    run("codesign", "--verify", "--deep", "--strict", app)
    program = app / "Contents/MacOS/roomkit-code"
    info = plistlib.loads((app / "Contents/Info.plist").read_bytes())
    version = info["CFBundleShortVersionString"]
    assert run(program, "--version").strip() == f"roomkit-code {version}"
    windows = root / "windows"
    (root / "windows.swift").write_text(WINDOWS)
    run("swiftc", root / "windows.swift", "-o", windows)

    def processes():
        found = subprocess.run(["pgrep", "-f", f"^{program}"], capture_output=True, text=True)
        return found.stdout.split()

    def opens(least, most, *arguments):
        """The application shows one window of an expected width and stays open."""
        run("open", "-n", app, *(["--args", *arguments] if arguments else []))
        try:
            deadline = time.monotonic() + 60
            while time.monotonic() < deadline:
                shown = [int(width) for pid in processes() for width in run(windows, pid).split()]
                if any(least <= width <= most for width in shown):
                    time.sleep(3)
                    assert processes(), "the application closed by itself"
                    return
                time.sleep(.5)
            raise AssertionError(f"no expected window: {shown}, processes {processes()}")
        finally:
            for pid in processes():
                subprocess.run(["kill", pid])
            deadline = time.monotonic() + 15
            while processes() and time.monotonic() < deadline:
                time.sleep(.2)
            assert not processes(), "the application did not close"

    # Opened from its icon, it asks for a project: the window is the small one.
    opens(500, 600)
    opens(900, 4000, "--gui", project, "--state-dir", root / "state", "--no-update-check", "--no-herdr")
print(f"The disk image's application {version} asks for a project and opens one.")
