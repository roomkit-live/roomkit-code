"""Keyboard paths shared by the native welcome and conversation editors."""
import threading

from desktop_ui import Atspi, click, control, wait_for, xdo


def inspect_completions(find, process):
    button, entry = Atspi.Role.PUSH_BUTTON, Atspi.Role.ENTRY
    click(find("Message", entry))
    xdo("type", "/eff")
    find("/effort", button)
    xdo("key", "Tab")
    wait_for(lambda: Atspi.Text.get_text(find("Message", entry), 0, -1) == "/effort ",
             "completed effort command", process)
    # Continue typing without clicking the editor again.
    xdo("type", "high")
    xdo("key", "Return")
    assert find("Effort · high", button).do_action(0)
    find("Filter choices", entry)
    xdo("key", "Escape")
    wait_for(lambda: control("Filter choices", entry) is None, "dismissed effort picker", process)
    assert find("Effort · high", button).do_action(0)
    assert find("default", button).do_action(0)
    find("Effort · default", button)
    click(find("Message", entry))
    xdo("type", "!")
    find("Run a shell command in this project", Atspi.Role.LABEL)
    xdo("key", "BackSpace")


def verify_send_now(find, process, model):
    release = threading.Event()
    first = len(model.requests)

    def slow():
        release.wait(25)
        return "Original turn ended."

    model.replies[first:] = [slow, "The immediate follow-up was answered."]
    try:
        click(find("Message", Atspi.Role.ENTRY))
        xdo("type", "Start a slow turn.")
        xdo("key", "Return")
        wait_for(lambda: len(model.requests) == first + 1, "slow model request", process)
        click(find("Message", Atspi.Role.ENTRY))
        xdo("type", "Answer this now.")
        find("Send now", Atspi.Role.PUSH_BUTTON)
        xdo("key", "ctrl+s")
        find("The immediate follow-up was answered.", Atspi.Role.LABEL)
        assert len(model.requests) == first + 2
        assert any(m["role"] == "user" and m["content"] == "Answer this now."
                   for m in model.requests[-1]["messages"])
        click(find("Message", Atspi.Role.ENTRY))
        xdo("key", "Up")
        wait_for(lambda: Atspi.Text.get_text(find("Message", Atspi.Role.ENTRY), 0, -1) == "Answer this now.",
                 "recalled follow-up", process)
        xdo("key", "Down")
        wait_for(lambda: not find("Send", Atspi.Role.PUSH_BUTTON).get_state_set().contains(Atspi.StateType.ENABLED),
                 "restored empty draft", process)
    finally:
        release.set()
