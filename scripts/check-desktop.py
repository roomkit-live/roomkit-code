"""Drive the real desktop window on an isolated X display, then resume in a PTY."""
import base64
import fcntl
import hashlib
import json
import os
from pathlib import Path
import pty
import re
import select
import struct
import sqlite3
import threading
import subprocess
import sys
import tempfile
import termios
import time

from desktop_composer import inspect_completions, verify_send_now
from desktop_onboarding import first_conversation
from desktop_profiles import (
    edit_connection, inspect_agents, inspect_compact_details, inspect_details, inspect_provider_layout,
    seed_connections,
)
from desktop_recipients import verify_recipients
from desktop_ui import (
    Atspi, check_locked_setting, clear_entry, click, control, descendants, verify_window_icon, wait_for, xdo,
)
from fixture_model import Model, call
from pty_checks import model_fixture_env, screen_text, wait_for_exit


def inspect_welcome(find):
    label = Atspi.Role.LABEL
    button = Atspi.Role.PUSH_BUTTON
    heading = find("RoomKit Code · Start a conversation", label)
    assert control(" · /update", label) is None
    wordmarks = [node.get_extents(Atspi.CoordType.SCREEN) for node in descendants(Atspi.get_desktop(0))
                 if node.get_role() == Atspi.Role.IMAGE and node.get_name() == "RoomKit"]
    logo = max(wordmarks, key=lambda box: box.width)
    title = heading.get_extents(Atspi.CoordType.SCREEN)
    editor = find("Message", Atspi.Role.ENTRY).get_extents(Atspi.CoordType.SCREEN)
    mode = find("Mode ·", button).get_extents(Atspi.CoordType.SCREEN)
    assert logo.width >= 180 and logo.y + logo.height <= title.y < editor.y < mode.y
    assert abs((logo.x + logo.width / 2) - (title.x + title.width / 2)) <= 3
    find("Agent ·", button)
    find("Model ·", button)
    find("Effort ·", button)


def verify_permission_ink(node):
    # Accessibility can expose the entire argument string even if the renderer paints it white.
    box = node.get_extents(Atspi.CoordType.SCREEN)
    assert box.width > 0 and box.height > 0
    crop = f"{box.width}x{box.height}+{box.x}+{box.y}"
    contrast = subprocess.check_output(["import", "-window", "root", "-crop", crop,
                                        "-colorspace", "gray", "-format", "%[fx:maxima-minima]", "info:"], text=True)
    assert float(contrast) > 0.45, f"Permission arguments are unreadable (pixel range {contrast})"


def choose_mode(find):
    button = Atspi.Role.PUSH_BUTTON
    click(find("Mode · Ask", button))
    find("Interaction mode", Atspi.Role.LABEL)
    xdo("key", "Escape")
    click(find("Mode · Ask", button))
    click(find("Plan", button))
    click(find("Mode · Plan", button))
    click(find("Ask", button))
    find("Mode · Ask", button)


def seed_history(binary, args, env, model):
    model.replies.insert(0, "The earlier design is ready.")
    seed = args.copy()
    prompts = ["Review the sidebar design.", "Update the setup guide.", "Compare renderer options.",
               "Trace a slow build.", "Review release notes.", "Simplify the settings form.",
               "Document the keyboard shortcuts.", "Check the window layout.", "Review menu labels."]
    for index, prompt in enumerate(prompts):
        seed[seed.index("--session") + 1] = "design-notes" if index == 0 else f"history-{index}"
        result = subprocess.run([binary, *seed, "--prompt", prompt], env=env,
                                check=True, capture_output=True, text=True, timeout=30)
        assert "The earlier design is ready." in result.stdout
        model.requests.clear()
    model.replies.pop(0)


def search_history(find, query):
    click(find("Search conversations", Atspi.Role.ENTRY))
    xdo("key", "ctrl+a")
    xdo("type", query)


def composer_settings(find):
    button = Atspi.Role.PUSH_BUTTON
    click(find("Model · fixture", button))
    click(find("fixture-next", button))
    find("Model · fixture-next", button)
    click(find("Effort · default", button))
    click(find("high", button))
    find("Effort · high", button)


def filtered_history_button(find, process, query, label, *, delete=False):
    search_history(find, query)

    def only_match():
        buttons = [node for node in descendants(Atspi.get_desktop(0))
                   if node.get_role() == Atspi.Role.PUSH_BUTTON]
        deletes = [node for node in buttons if node.get_name().startswith("Delete ")]
        if len(deletes) == 1 and deletes[0].get_name() == f"Delete {label}":
            return deletes[0] if delete else next((b for b in buttons if b.get_name() == label), None)

    return wait_for(only_match, f"filtered row for {label}", process)


def saved_attachment(database, room):
    # The same one-pixel PNG belongs independently to both fixture conversations.
    png = base64.b64decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR4nGP4z8DwHwAFAAH/iZk9HQAAAABJRU5ErkJggg==")
    root = database.parent / "attachments"
    root.mkdir(mode=0o700, exist_ok=True)
    folder = root / hashlib.sha256(room.encode()).hexdigest()
    folder.mkdir(mode=0o700, exist_ok=True)
    path = folder / (hashlib.sha256(png).hexdigest() + ".png")
    path.write_bytes(png)
    return path


def verify_deletion(find, process, project):
    button = Atspi.Role.PUSH_BUTTON
    database, = (project.parent / "state").rglob("history.sqlite3")
    attachment = saved_attachment(database, "history-1")
    neighbor = saved_attachment(database, "desktop-check")
    locked = "history-2"
    lease_name = hashlib.sha256(locked.encode()).hexdigest() + ".lock"

    compare = filtered_history_button(find, process, locked, "Compare renderer options.", delete=True)
    with (database.parent / "session-locks" / lease_name).open("a") as lease:
        fcntl.flock(lease, fcntl.LOCK_EX)
        click(compare)
        find("open in another RoomKit Code instance", Atspi.Role.LABEL)
    click(find("Delete Compare renderer options.", button))
    # The X11 accessibility bounds for centered dialog buttons can be offset.
    # Activate the button through its native AT-SPI action.
    assert find("Delete permanently", button).do_action(0)
    wait_for(lambda: control("Compare renderer options.", button) is None, "inactive row removed", process)
    target = "Update the setup guide."
    click(filtered_history_button(find, process, "history-1", target, delete=True))
    find("Delete conversation?")
    find(f"“{target}” and its local message history will be permanently deleted.", Atspi.Role.LABEL)
    assert find("Cancel", button).do_action(0)
    wait_for(lambda: control("Delete permanently", button) is None, "delete dialog dismissed", process)
    assert attachment.is_file()
    click(find(target, button))
    find("The earlier design is ready.", Atspi.Role.LABEL)
    click(find(f"Delete {target}", button))
    assert find("Delete permanently", button).do_action(0)
    find("Start a conversation", Atspi.Role.LABEL)
    wait_for(lambda: control("Delete permanently", button) is None and control(target, button) is None,
             "deleted conversation leaves the history", process)
    assert not attachment.parent.exists() and neighbor.is_file()
    with sqlite3.connect(f"{database.as_uri()}?mode=ro", uri=True) as db:
        for query in ["SELECT count(*) FROM rooms WHERE id IN (?, ?)",
                      "SELECT count(*) FROM events WHERE room_id IN (?, ?)"]:
            assert db.execute(query, ("history-1", locked)).fetchone() == (0,)
        assert db.execute("SELECT count(*) FROM events WHERE room_id='desktop-check'").fetchone()[0] > 0
        draft, = db.execute("SELECT id FROM rooms WHERE id LIKE 'session-%'").fetchone()
        click(filtered_history_button(find, process, draft, "New session", delete=True))
        # A draft uses the same confirmation as a saved conversation.
        find("“New session” and its local message history will be permanently deleted.", Atspi.Role.LABEL)
        assert find("Delete permanently", button).do_action(0)
        wait_for(lambda: db.execute("SELECT 1 FROM rooms WHERE id = ?", (draft,)).fetchone() is None,
                 "deletion of the current empty draft", process)
        assert db.execute("SELECT count(*) FROM rooms WHERE id LIKE 'session-%'").fetchone() == (1,)
    search_history(find, "desktop-check")
    click(find("Write the note.", button))
    find("Desktop fixture finished.", Atspi.Role.LABEL)


def verify_history(find, process, model):
    def wait_for_sent_text(text):
        wait_for(lambda: any(node.get_role() == Atspi.Role.LABEL and node.get_name() == text
                             for node in descendants(Atspi.get_desktop(0))), text, process)

    button = Atspi.Role.PUSH_BUTTON
    entry = Atspi.Role.ENTRY
    click(find("Message", entry))
    wait_for(lambda: find("Message", entry).get_state_set().contains(Atspi.StateType.FOCUSED),
             "composer focused after closing details", process)
    xdo("type", "Keep this draft")
    wait_for(lambda: Atspi.Text.get_text(find("Message", entry), 0, -1) == "Keep this draft",
             "draft before switching", process)
    check_history_positions(find)
    check_history_scroll(find, process)
    search_history(find, "no such conversation")
    find("No matching conversations")
    click(filtered_history_button(find, process, "design-notes", "Review the sidebar design."))
    find("The earlier design is ready.", Atspi.Role.LABEL)
    other = find("Message", Atspi.Role.ENTRY)
    click(other)
    xdo("type", "Draft for design notes")
    model.replies.extend(["The sidebar draft is separate.", "The original draft is restored."])
    click(find("Send", button))
    find("The sidebar draft is separate.", Atspi.Role.LABEL)
    wait_for_sent_text("Draft for design notes")
    click(filtered_history_button(find, process, "write the NOTE", "Write the note."))
    find("Desktop fixture finished.", Atspi.Role.LABEL)
    click(find("Send", button))
    find("The original draft is restored.", Atspi.Role.LABEL)
    wait_for_sent_text("Keep this draft")


def check_history_positions(find):
    button = Atspi.Role.PUSH_BUTTON
    labels = ["Review menu labels.", "Check the window layout.", "Document the keyboard shortcuts."]
    def positions():
        return [find(label, button).get_extents(Atspi.CoordType.SCREEN).y for label in labels]
    before = positions()
    click(find(labels[1], button))
    find("The earlier design is ready.", Atspi.Role.LABEL)
    assert positions() == before, "Selecting a conversation moved the visible history rows"
    click(find("Write the note.", button))
    find("Desktop fixture finished.", Atspi.Role.LABEL)
    assert positions() == before


def check_history_scroll(find, process):
    button = Atspi.Role.PUSH_BUTTON
    search = find("Search conversations", Atspi.Role.ENTRY).get_extents(Atspi.CoordType.SCREEN)
    top = find("Review menu labels.", button).get_extents(Atspi.CoordType.SCREEN)
    # Scroll changes the rows below the pointer while the search field stays pinned.
    crop = f"{top.width}x{top.height}+{top.x}+{top.y + 2 * top.height}"
    def rows_on_screen():
        return subprocess.check_output(["import", "-window", "root", "-crop", crop, "rgb:-"])
    before = rows_on_screen()
    xdo("mousemove", str(top.x + 20), str(top.y + top.height // 2), "click", "--repeat", "6", "5")
    wait_for(lambda: rows_on_screen() != before, "sidebar wheel scroll", process)
    assert find("Search conversations", Atspi.Role.ENTRY).get_extents(Atspi.CoordType.SCREEN).y == search.y


def desktop(binary, args, env, project, model):
    with subprocess.Popen([binary, "--gui", *args], stdin=subprocess.DEVNULL, env=env) as process:
        def find(name, role=None):
            return wait_for(lambda: control(name, role), name, process)
        try:
            def window():
                result = subprocess.run(["xdotool", "search", "--onlyvisible", "--name", "^RoomKit Code$"],
                                        capture_output=True, text=True)
                return result.stdout.strip().splitlines()
            windows = wait_for(window, "native window", process)
            geometry = subprocess.check_output(["xdotool", "getwindowgeometry", "--shell", windows[0]], text=True)
            assert {"WIDTH=1180", "HEIGHT=800"}.issubset(geometry.splitlines()), geometry
            verify_window_icon(windows[0])
            xdo("windowfocus", windows[0])
            find("Message", Atspi.Role.ENTRY)
            inspect_welcome(find)
            # Menu is visible at startup and Files remains available on demand.
            find("Settings", Atspi.Role.PUSH_BUTTON)
            find("Files", Atspi.Role.RADIO_BUTTON)
            # The fixture has no saved voice connection. No audio hardware is needed.
            editor = find("Message", Atspi.Role.ENTRY)
            click(editor)
            xdo("type", "Voice draft")
            xdo("key", "ctrl+g")
            find("Choose a saved provider connection", Atspi.Role.LABEL)
            click(find("Voice settings", Atspi.Role.PUSH_BUTTON))
            find("Speaker or headphones", Atspi.Role.PUSH_BUTTON)
            click(find("Close", Atspi.Role.PUSH_BUTTON))
            editor = find("Message", Atspi.Role.ENTRY)
            assert Atspi.Text.get_text(editor, 0, -1) == "Voice draft"
            click(editor)
            clear_entry(find, "Message", process)
            inspect_completions(find, process)
            click(find("Message", Atspi.Role.ENTRY))
            prompt = "Write the note."
            xdo("type", prompt)
            wait_for(lambda: Atspi.Text.get_text(find("Message", Atspi.Role.ENTRY), 0, -1) == prompt,
                     "complete draft before opening settings", process)
            choose_mode(find)
            inspect_provider_layout(find, process, windows[0])
            draft = Atspi.Text.get_text(find("Message", Atspi.Role.ENTRY), 0, -1)
            assert draft == prompt, f"Closing Commands changed the draft to {draft!r}"
            inspect_agents(find, process)
            edit_connection(find)
            composer_settings(find)
            release = threading.Event()
            reply = model.replies[0]
            def held_reply():
                release.wait(40)
                return reply
            model.replies[0] = held_reply
            click(find("Send", Atspi.Role.PUSH_BUTTON))
            try:
                find("Waiting for the agent", Atspi.Role.LABEL)
                find("Interrupt", Atspi.Role.PUSH_BUTTON)
                wait_for(lambda: any(node.get_role() == Atspi.Role.LABEL and
                                     re.fullmatch(r"[1-9][0-9]*s", node.get_name())
                                     for node in descendants(Atspi.get_desktop(0))),
                         "elapsed working time", process)
                click(find("Message", Atspi.Role.ENTRY))
                xdo("type", "Follow up")
                steer_hint = "Enter sends to the running turn at its next step."
                find(steer_hint, Atspi.Role.LABEL)
                find("Send now", Atspi.Role.PUSH_BUTTON)
                # Before the reply is released: its permission prompt takes the focus,
                # and a BackSpace it receives leaves the marker in the next draft.
                # The hint shows only while the draft holds text.
                clear_entry(find, "Message", process,
                            emptied=lambda: control(steer_hint, Atspi.Role.LABEL) is None)
            finally:
                release.set()
            connection_file = project.parent / "state" / "connections.json"
            assert any(p["label"] == "Desktop connection" for p in
                       json.loads(connection_file.read_text())["profiles"].values())
            for expected, decision in [("denied.txt", "Deny"), ("note.txt", "Allow once")]:
                find(f"write · {expected}")
                find("Permission request", Atspi.Role.LABEL)
                find("One action only", Atspi.Role.LABEL)
                find("What this allows", Atspi.Role.LABEL)
                find("Expires after 5 min", Atspi.Role.LABEL)
                find("I call write", Atspi.Role.LABEL)
                check_locked_setting(find, "Agents")
                button = find(decision, Atspi.Role.PUSH_BUTTON)
                time.sleep(0.65)  # The same arming delay as the terminal.
                find("Local file preview", Atspi.Role.LABEL)
                verify_permission_ink(find("Proposed workspace change", Atspi.Role.LABEL))
                assert not (project / "denied.txt").exists()
                assert not (project / "note.txt").exists()
                click(button)
            find("Which wording should the note use?")
            find("Single choice", Atspi.Role.LABEL)
            click(find("Short wording", Atspi.Role.TOGGLE_BUTTON))
            click(find("Answer", Atspi.Role.PUSH_BUTTON))
            find("Desktop fixture finished.")
            assert control("RoomKit Code · Start a conversation", Atspi.Role.LABEL) is None
            wait_for(lambda: control("Waiting for the agent") is None, "idle after the reply", process)
            find("Execution completed", Atspi.Role.LABEL)
            assert model.said(prompt)
            assert len(model.requests) == 6
            assert model.requests[0]["model"] == "fixture-next"
            assert model.requests[0]["reasoning_effort"] == "high"
            assert "Short wording" in json.dumps(model.tool_results())
            assert (project / "note.txt").read_text() == NOTE
            assert not (project / "denied.txt").exists()
            inspect_tool_activity(find, process)
            inspect_timeline_scroll(find, process, windows[0])
            inspect_details(find, process, windows[0])
            verify_history(find, process, model)
            verify_deletion(find, process, project)
            xdo("windowsize", windows[0], "620", "600")
            def compact_commands():
                node = control("Commands", Atspi.Role.PUSH_BUTTON)
                if node and 0 < node.get_extents(Atspi.CoordType.SCREEN).width < 60:
                    return node
            wait_for(compact_commands, "compact navigation rail", process)
            logo = find("RoomKit", Atspi.Role.IMAGE).get_extents(Atspi.CoordType.SCREEN)
            new, files, history = [
                find(name, Atspi.Role.PUSH_BUTTON).get_extents(Atspi.CoordType.SCREEN)
                for name in ("New conversation", "Files", "Conversations")
            ]
            assert logo.y + logo.height <= new.y < files.y < history.y, "Unexpected sidebar icon order"
            inspect_compact_details(find)
            click(find("Commands", Atspi.Role.PUSH_BUTTON))
            click(find("Conversations", Atspi.Role.PUSH_BUTTON))
            search_history(find, "sidebar design")
            find("Review the sidebar design.", Atspi.Role.PUSH_BUTTON)
            click(find("Commands", Atspi.Role.PUSH_BUTTON))
            search = find("Find a command", Atspi.Role.ENTRY)
            click(search)
            xdo("type", "rename")
            wait_for(lambda: Atspi.Text.get_text(search, 0, -1) == "rename"
                     and control("/update", Atspi.Role.PUSH_BUTTON) is None,
                     "filtered command list", process)
            assert find("/rename", Atspi.Role.PUSH_BUTTON).do_action(0)
            editor = find("Message", Atspi.Role.ENTRY)
            click(editor)
            xdo("key", "End")
            xdo("type", "Desktop review")
            xdo("key", "Return")
            find("Desktop review", Atspi.Role.LABEL)
            click(find("New conversation", Atspi.Role.PUSH_BUTTON))
            inspect_welcome(find)
            verify_recipients(binary, args, env, model, find, process)
            click(find("Conversations", Atspi.Role.PUSH_BUTTON))
            search_history(find, "desktop review")
            click(find("Desktop review", Atspi.Role.PUSH_BUTTON))
            find("Desktop fixture finished.", Atspi.Role.LABEL)
            verify_send_now(find, process, model)
            process.terminate()
            assert process.wait(timeout=15) == 143, "The host must finish closing after Rune returns"
        finally:
            if process.poll() is None:
                process.kill()


def resume(binary, args, env):
    master, slave = pty.openpty()
    try:
        fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack("HHHH", 42, 125, 0, 0))
        with subprocess.Popen([binary, *args, "--no-animations"], stdin=slave, stdout=slave,
                              stderr=slave, env=env) as process:
            captured = bytearray()
            def visible():
                if select.select([master], [], [], 0.1)[0]:
                    captured.extend(os.read(master, 65536))
                return "Desktop fixture finished." in screen_text(captured, 42, 125)
            try:
                wait_for(visible, "the same answer in the terminal", process)
                os.write(master, b"\x04")
                assert wait_for_exit(process, master, captured) == 0
            finally:
                if process.poll() is None:
                    process.kill()
    finally:
        os.close(master)
        os.close(slave)


NOTE = "approved\nsecond line\nfull note output"


def inspect_tool_activity(find, process):
    label = Atspi.Role.LABEL
    button = Atspi.Role.PUSH_BUTTON
    name = "I call read · 2 calls"
    thought = find("Thought for ", button)
    assert control("Considering the note.", label) is None
    assert thought.do_action(0)
    find("Considering the note.", label)
    assert find("Thought for ", button).do_action(0)
    wait_for(lambda: control("Considering the note.", label) is None, "folded reasoning", process)
    find("1 │ approved", label)
    assert control("full note output", label) is None
    assert find(name, button).do_action(0)
    find("read · completed", label)
    find("full note output", label)
    assert find(name, button).do_action(0)
    wait_for(lambda: control("full note output", label) is None, "folded tool details", process)


def inspect_timeline_scroll(find, process, window):
    xdo("windowsize", "--sync", window, "1024", "540")
    editor = find("Message", Atspi.Role.ENTRY).get_extents(Atspi.CoordType.SCREEN)
    xdo("mousemove", str(editor.x + 40), "170", "click", "--repeat", "8", "4")
    click(find("Back to bottom", Atspi.Role.PUSH_BUTTON))
    wait_for(lambda: control("Back to bottom", Atspi.Role.PUSH_BUTTON) is None,
             "timeline following new messages", process)
    xdo("windowsize", window, "1024", "740")


def main():
    binary = Path(sys.argv[1] if len(sys.argv) > 1 else "desktop/target/debug/roomkit-code").resolve()
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory)
        project = root / "workspace"
        project.mkdir()
        model = Model([call("write", path="denied.txt", content="never", _thought="Considering the note."),
                       call("write", path="note.txt", content=NOTE),
                       call("ask_user", questions=[{"question": "Which wording should the note use?",
                                                    "options": [{"label": "Short wording"}, {"label": "Long wording"}]}]),
                       call("read", text="I will verify the note.", path="note.txt"),
                       call("read", path="note.txt"),
                       "Desktop fixture finished."],
                      models=["fixture", {"id": "fixture-next", "max_model_len": 32768},
                              *(f"fixture-spare-{index}" for index in range(20))],
                      usage={"prompt_tokens": 20430, "completion_tokens": 50, "total_tokens": 20480})
        env = model_fixture_env()
        env.update(HOME=str(root), XDG_DATA_HOME=str(root / "data"))
        env.pop("WAYLAND_DISPLAY", None)
        args = [str(project), "--state-dir", str(root / "state"), "--session", "desktop-check",
                "--base-url", model.url, "--model", "fixture", "--no-update-check", "--no-auto-title",
                "--mode", "ask", "--no-herdr"]
        try:
            first_conversation(binary, root, env)
            seed_history(Path(sys.argv[2]).resolve() if len(sys.argv) > 2 else binary, args, env, model)
            seed_connections(root / "state" / "connections.json")
            desktop(binary, args, env, project, model)
            resume(binary, args, env)
        finally:
            model.close()
    print("Desktop voice controls and settings, profile menus, session details, history navigation and deletion, model and effort controls, working status, drafts, tool disclosure, permissions, recipient selection and delivery, and terminal resume passed.")


if __name__ == "__main__":
    main()
