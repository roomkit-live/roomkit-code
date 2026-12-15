"""Check the terminal grid and shutdown with finite PTY buffers."""

import os
import pty
import subprocess
import sys
import time
import unittest

from pty_checks import screen_text, wait_for_exit


class ScreenTests(unittest.TestCase):
    def test_combining_marks_do_not_move_the_cursor(self):
        self.assertEqual(screen_text("e\u0301X\x1b[1;2HY".encode(), 1, 3), "e\u0301Y ")
        self.assertEqual(screen_text("e\u0301".encode(), 1, 1), "e\u0301")

    def test_wide_glyph_occupies_two_columns_and_can_be_overwritten(self):
        self.assertEqual(screen_text("文x\x1b[1;3Hy".encode(), 1, 4), "文y ")
        self.assertEqual(screen_text("文x\x1b[;2Hz".encode(), 1, 3), " zx")
        self.assertEqual(screen_text("文\u0301".encode(), 1, 2), "文\u0301")

    def test_erase_line_respects_cursor_and_mode(self):
        for mode, expected in [("", "ab   "), ("0", "ab   "), ("1", "   de"), ("2", "     ")]:
            with self.subTest(mode=mode):
                self.assertEqual(screen_text(f"abcde\x1b[1;3H\x1b[{mode}K".encode(), 1, 5), expected)

    def test_positioning_and_control_sequences_are_not_visible_text(self):
        data = b"\x1b]0;window title\x07\x1b[32mabc\x1b[0m\rX\r\n12\b3"
        self.assertEqual(screen_text(data, 2, 3), "Xbc\n13 ")
        self.assertEqual(screen_text(data + b"\x1b[2J\x1b[H!", 2, 3), "!  \n   ")


class PtyWaitTests(unittest.TestCase):
    def start(self, source, *, keep_slave=True):
        master, slave = pty.openpty()
        self.addCleanup(os.close, master)
        if keep_slave:
            # Match application fixtures: retain the slave until all output is
            # collected. macOS flushes unread output when its last slave closes.
            self.addCleanup(os.close, slave)
        try:
            process = subprocess.Popen(
                [sys.executable, "-c", source], stdin=subprocess.DEVNULL,
                stdout=slave, stderr=slave,
            )
        finally:
            if not keep_slave:
                os.close(slave)
        self.addCleanup(self.stop, process)
        return process, master

    @staticmethod
    def stop(process):
        if process.poll() is None:
            process.kill()
        process.wait(timeout=5)

    def test_large_output_is_drained_and_failure_status_is_preserved(self):
        process, master = self.start(
            "import sys; sys.stdout.buffer.write(b'x' * 262144 + b'end'); sys.exit(7)"
        )
        output = bytearray(b"previous")
        self.assertEqual(wait_for_exit(process, master, output), 7)
        self.assertEqual(output, b"previous" + b"x" * 262144 + b"end")

    def test_output_is_collected_after_the_child_has_exited(self):
        process, master = self.start("import sys; sys.stdout.write('restored')")
        process.wait(timeout=5)
        output = bytearray()
        self.assertEqual(wait_for_exit(process, master, output), 0)
        self.assertEqual(output, b"restored")

    def test_closed_terminal_still_waits_for_the_child(self):
        process, master = self.start(
            "import os, time; os.close(1); os.close(2); time.sleep(0.1); os._exit(9)",
            keep_slave=False,
        )
        self.assertEqual(wait_for_exit(process, master, bytearray()), 9)

    def test_a_closed_terminal_does_not_hide_a_hung_child(self):
        process, master = self.start(
            "import os, time; os.close(1); os.close(2); time.sleep(30)",
            keep_slave=False,
        )
        started = time.monotonic()
        with self.assertRaises(subprocess.TimeoutExpired):
            wait_for_exit(process, master, bytearray(), timeout=0.2)
        self.assertLess(time.monotonic() - started, 5)
        self.assertIsNone(process.poll())

    def test_continuous_output_does_not_extend_the_deadline(self):
        process, master = self.start("import os\nwhile True: os.write(1, b'x' * 65536)")
        started = time.monotonic()
        with self.assertRaises(subprocess.TimeoutExpired):
            wait_for_exit(process, master, bytearray(), timeout=0.2)
        self.assertLess(time.monotonic() - started, 5)
        self.assertIsNone(process.poll())


if __name__ == "__main__":
    unittest.main()
