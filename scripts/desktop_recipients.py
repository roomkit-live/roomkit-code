"""Drive the GUI's recipient picker against a second live RoomKit session."""
from contextlib import ExitStack
import json

from desktop_ui import Atspi, click, descendants, wait_for, xdo
from executor_fixture import Terminal


def verify_recipients(binary, args, env, model, find, process):
    with ExitStack() as stack:
        peer_args = args.copy()
        for flag, value in [("--session", "desktop-recipient"), ("--mode", "plan")]:
            peer_args[peer_args.index(flag) + 1] = value
        peer = Terminal(stack, [binary, *peer_args], env)
        before = len(model.requests)

        def reply():
            mail = next(m["content"] for m in model.requests[-1]["messages"] if m["role"] == "user"
                        and "Incoming session correspondence" in m["content"])
            payload = json.loads(mail.splitlines()[-1])
            assert payload["message"] == "Check the note from the desktop."
            return "send_message", {"reply_to": payload["message_id"], "text": "The peer checked the desktop note."}

        model.replies[before:] = [reply, "I sent the peer reply."]

        def recipient():
            return next((n for n in descendants(Atspi.get_desktop(0))
                         if n.get_role() == Atspi.Role.PUSH_BUTTON
                         and n.get_description() == "Local session · desktop-recipient"), None)

        editor = find("Message", Atspi.Role.ENTRY)
        click(editor)
        xdo("type", "@desktop-rec")
        wait_for(recipient, "filtered recipient in the welcome composer", process)
        xdo("key", "Escape")
        wait_for(lambda: recipient() is None, "dismissed recipients", process)
        assert Atspi.Text.get_text(editor, 0, -1) == "@desktop-rec"
        xdo("type", "i")
        click(wait_for(recipient, "recipient after editing again", process))
        find("Message to desktop-recipient", Atspi.Role.LABEL)
        find("Send", Atspi.Role.PUSH_BUTTON)
        xdo("type", "Check the note from the desktop.")
        xdo("key", "ctrl+s")
        find("Message to @desktop-recipient", Atspi.Role.LABEL)
        peer.approve_message(0, "The peer checked the desktop note.")
        find("The peer checked the desktop note.", Atspi.Role.LABEL)
        wait_for(lambda: len(model.requests) == before + 2, "recipient finishing its turn", process)
        editor = find("Message", Atspi.Role.ENTRY)
        click(editor)
        xdo("type", "@desktop-rec")
        # The active transcript can move the suggestion while its X11
        # accessibility bounds still describe the previous frame.
        wait_for(recipient, "recipient in an active conversation", process)
        xdo("key", "Tab")
        find("Message to desktop-recipient", Atspi.Role.LABEL)
        click(find("Close", Atspi.Role.PUSH_BUTTON))
