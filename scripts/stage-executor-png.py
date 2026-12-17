"""Stage a PNG for delegated tasks on this worker, or revoke the reference."""
import argparse
import hashlib
import os
from pathlib import Path
import re
import struct
import tempfile


def digest(data):
    return hashlib.sha256(data).hexdigest()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--state-dir", required=True, type=Path)
    parser.add_argument("--workspace", required=True, type=Path)
    parser.add_argument("--room", required=True, help="parent conversation ID")
    action = parser.add_mutually_exclusive_group(required=True)
    action.add_argument("--png", type=Path)
    action.add_argument("--revoke", metavar="REFERENCE")
    args = parser.parse_args()
    workspace = args.workspace.resolve(strict=True)
    store = args.state_dir.resolve(strict=True) / "projects" / digest(os.fsencode(workspace))
    if not store.is_dir() or store.resolve() != store:
        parser.error("start the worker in this workspace first")
    for component in ("executor-attachments", digest(args.room.encode())):
        store /= component
        store.mkdir(mode=0o700, exist_ok=True)
        if store.is_symlink() or not store.is_dir():
            parser.error("invalid worker attachment directory")
    if args.revoke:
        match = re.fullmatch(r"worker-png://([0-9a-f]{64})", args.revoke)
        if not match:
            parser.error("invalid worker PNG reference")
        (store / (match[1] + ".png")).unlink(missing_ok=True)
        return
    limit = 4 * 1024 * 1024
    with args.png.open("rb") as file:
        data = file.read(limit + 1)
    if len(data) > limit or len(data) < 33 or not data.startswith(b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR"):
        parser.error("expected a PNG of up to 4 MiB")
    width, height = struct.unpack(">II", data[16:24])
    if not 0 < width * height <= 16_000_000:
        parser.error("expected at most 16 million pixels")
    key = digest(data)
    with tempfile.TemporaryDirectory(dir=store) as staging:
        path = Path(staging) / "image.png"
        path.write_bytes(data)
        path.chmod(0o600)
        path.replace(store / (key + ".png"))
    print("worker-png://" + key)


if __name__ == "__main__":
    main()
