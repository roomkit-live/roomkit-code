"""Open the packaged executable from a managed installation and observe its native window."""
import os
import shutil
from pathlib import Path
import plistlib
import subprocess
import sys
import tempfile

artifact = Path(sys.argv[1]).resolve()
if sys.platform == "darwin":
    section = subprocess.check_output(["otool", "-v", "-s", "__TEXT", "__info_plist", artifact])
    start = section.index(b"<?xml")
    end = section.index(b"</plist>", start) + len(b"</plist>")
    assert plistlib.loads(section[start:end])["NSMicrophoneUsageDescription"].strip()
with tempfile.TemporaryDirectory(prefix="roomkit-release-window-") as directory:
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
    gui = subprocess.Popen([root / "bin/roomkit-code", "--gui", directory, "--state-dir", root / "state",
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
