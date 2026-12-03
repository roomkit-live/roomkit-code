#!/usr/bin/env python3
"""Run the voice prototype with its composer preview on the pinned terminal UI."""
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[1]
PATCH = ROOT / "scripts/voice-composer.patch"


def frontend():
    # Cargo resolves the exact dependency, including mirrors and CARGO_HOME.
    metadata = json.loads(subprocess.check_output(
        ["cargo", "metadata", "--locked", "--format-version", "1", "--features", "voice"],
        cwd=ROOT,
    ))
    package = next(p for p in metadata["packages"] if p["name"] == "roomkit-tui")
    crate = Path(package["manifest_path"]).parent
    revision = package["source"].split("#")[-1]
    fingerprint = hashlib.sha256(PATCH.read_bytes() + Path(__file__).read_bytes()).hexdigest()[:12]
    cache = Path(metadata["target_directory"]) / "voice-ui"
    cache.mkdir(exist_ok=True)
    final = cache / f"{revision}-{fingerprint}"
    if not final.exists():
        with tempfile.TemporaryDirectory(dir=cache) as temp:
            work = Path(temp) / "ui"
            ui = work / "crates/roomkit-tui"
            shutil.copytree(crate, ui)
            # A path override must keep the pinned crate's dependency graph.
            # Resolve its sibling crates from the same original git revision.
            manifest = (crate.parents[1] / "Cargo.toml").read_text()
            for name in ("roomkit-tui-protocol", "roomkit-tui-transport"):
                manifest = manifest.replace(f'path = "crates/{name}"',
                    f'git = "https://github.com/roomkit-live/roomkit-tui", rev = "{revision}"')
            (work / "Cargo.toml").write_text(manifest)
            manifest = ui / "Cargo.toml"
            manifest.write_text(manifest.read_text().replace("[package]", '[package]\nworkspace = "../.."', 1))
            subprocess.run(["git", "apply", str(PATCH)], cwd=work, check=True,
                           env={**os.environ, "GIT_CEILING_DIRECTORIES": str(work.parent)})
            try:
                work.rename(final)
            except OSError:
                if not final.is_dir():
                    raise
    return final / "crates/roomkit-tui"


if __name__ == "__main__":
    override = "paths=" + json.dumps([str(frontend())])
    os.execvp("cargo", ["cargo", "--config", override, "run", "--manifest-path",
        str(ROOT / "Cargo.toml"), "--locked", "--features", "voice", "--", *sys.argv[1:]])
