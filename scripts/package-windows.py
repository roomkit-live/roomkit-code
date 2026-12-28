"""Make the Windows installer from an already tested program and its launcher.

Usage, on Windows with Inno Setup 6:
    python scripts/package-windows.py <roomkit-code.exe> <roomkit-code-launcher.exe>

The result is dist/roomkit-code-Windows-Setup.exe, with its checksum.
"""
import os
from pathlib import Path
import subprocess
import sys

import release

program, launcher = (Path(argument).resolve(strict=True) for argument in sys.argv[1:])
version = subprocess.check_output([program, "--version"], text=True).strip().removeprefix("roomkit-code ")
compiler = Path(os.environ["ProgramFiles(x86)"]) / "Inno Setup 6" / "ISCC.exe"
subprocess.run([compiler, "/Q", f"/DAppVersion={version}", f"/DProgram={program}", f"/DLauncher={launcher}",
                Path("packaging/windows/installer.iss")], check=True)
setup = Path("dist") / release.WINDOWS_INSTALLER
release.write_checksum(setup)
print(f"Packaged {setup.name} {version} ({setup.stat().st_size} bytes)")
