"""Process waits and screen reconstruction for native terminal integration checks."""

import errno
import os
import re
import select
import subprocess
import time
import unicodedata


def model_fixture_env():
    """Keep a scripted model's request sequence independent of background title generation."""
    env = {k: v for k, v in os.environ.items() if not k.startswith(("ROOMKIT_", "HERDR_"))}
    env["ROOMKIT_NO_AUTO_TITLE"] = "true"
    return env


def wait_for_exit(process, master, output, timeout=10):
    """Drain terminal output until exit without extending the shutdown deadline.

    A frame can exceed the PTY buffer before the application reads its exit
    key. Waiting without reading would block both the renderer and this check.
    Keep trailing output for terminal restoration and diagnostic assertions.
    """
    deadline = time.monotonic() + timeout
    while True:
        code = process.poll()
        remaining = deadline - time.monotonic()
        if remaining <= 0:
            raise subprocess.TimeoutExpired(process.args, timeout, output=bytes(output))
        ready = select.select([master], [], [], 0 if code is not None else min(0.05, remaining))[0]
        if not ready:
            if code is not None:
                return code
            continue
        try:
            chunk = os.read(master, 65536)
        except OSError as error:
            if error.errno != errno.EIO:
                raise
            chunk = b""  # Linux reports a closed PTY slave as EIO.
        if not chunk:
            return process.wait(timeout=max(0, deadline - time.monotonic()))
        output.extend(chunk)


OSC = re.compile(r"\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)")
CSI = re.compile(r"\x1b\[([0-9;?<]*)([A-Za-z])")


def _erase(line, start, end):
    """Clear whole glyphs. An empty cell is the second half of a wide glyph."""
    if start >= end:
        return
    if start and not line[start]:
        start -= 1
    if end < len(line) and not line[end]:
        end += 1
    line[start:end] = [" "] * (end - start)


def screen_text(captured: bytes | bytearray, rows: int, cols: int) -> str:
    """Reconstruct the visible grid from incremental terminal updates."""
    cells = [[" "] * cols for _ in range(rows)]
    row = col = 0
    data = captured.decode(errors="replace")
    index = 0
    while index < len(data):
        # Match in place. Slicing the remaining transcript at every
        # character makes screen reconstruction quadratic.
        osc = OSC.match(data, index)
        if osc:
            index = osc.end()
            continue
        csi = CSI.match(data, index)
        if csi:
            args, command = csi.groups()
            if command in ("H", "f"):
                position = args.split(";")
                row, col = [max(1, int(n)) - 1 if n.isdigit() else 0
                            for n in (position + [""])[:2]]
            elif command == "J" and args == "2":
                cells = [[" "] * cols for _ in range(rows)]
            elif command == "K" and row < rows:
                if args in ("", "0"):
                    _erase(cells[row], col, cols)
                elif args == "1":
                    _erase(cells[row], 0, min(cols, col + 1))
                elif args == "2":
                    cells[row] = [" "] * cols
            index = csi.end()
            continue
        char = data[index]
        index += 1
        if char == "\r":
            col = 0
        elif char == "\n":
            row += 1
        elif char == "\b":
            col = max(0, col - 1)
        elif row < rows and not unicodedata.category(char).startswith("C"):
            line = cells[row]
            if unicodedata.category(char) in ("Mn", "Me"):
                if 0 < col <= cols:
                    # A mark modifies the previous glyph, even at the right margin.
                    base = col - 1 if line[col - 1] else col - 2
                    line[base] += char
                continue
            width = 2 if unicodedata.east_asian_width(char) in "WF" else 1
            if col + width <= cols:
                _erase(line, col, col + width)
                line[col] = char
                if width == 2:
                    line[col + 1] = ""
            col += width
    return "\n".join("".join(line) for line in cells)
