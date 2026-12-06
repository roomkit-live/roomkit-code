"""Start without a profile and reach the first reply through the desktop UI."""
import subprocess

from desktop_ui import Atspi, click, control, wait_for, xdo
from fixture_model import Model


def first_conversation(binary, root, env):
    workspace = root / "first-project"
    workspace.mkdir()
    args = [binary, "--gui", workspace, "--state-dir", root / "first-state", "--session", "first-chat",
            "--no-herdr", "--no-update-check", "--no-auto-title"]
    button, field = Atspi.Role.PUSH_BUTTON, Atspi.Role.ENTRY
    model = Model(["Your project is ready."], models=["first-model"])
    try:
        # Leave halfway through and resume the same setup after restarting the application.
        for first_launch in (True, False):
            with subprocess.Popen(args, env=env, stdin=subprocess.DEVNULL) as process:
                def find(name, role=None):
                    return wait_for(lambda: control(name, role), name, process)
                try:
                    window = wait_for(lambda: subprocess.run(
                        ["xdotool", "search", "--onlyvisible", "--pid", str(process.pid), "--name", "^RoomKit Code$"],
                        capture_output=True, text=True).stdout.strip(), "native setup window", process)
                    xdo("windowfocus", window)
                    start = find("Set up your first agent", button)
                    assert control(" · /update", Atspi.Role.LABEL) is None
                    assert control("Dismiss notification", button) is None
                    assert control("Send", button) is None
                    click(start)
                    if first_launch:
                        find("Run locally", Atspi.Role.LABEL)
                        find("Hosted services & APIs", Atspi.Role.LABEL)
                        click(find("Device hardware", button))
                        click(find("Back to providers", button))
                        click(find("Set up llama.cpp", button))
                        find("llama-server executable", field)
                        assert control("API base URL", field) is None
                        assert control("API key", field) is None
                        click(find("Close", button))
                        click(find("Set up your first agent", button))
                        click(find("Other API or server", button))
                        find("Provider connection", Atspi.Role.HEADING)
                        click(find("API base URL", field))
                        xdo("key", "ctrl+a")
                        xdo("type", model.url)
                        wait_for(lambda: Atspi.Text.get_text(find("API base URL", field), 0, -1) == model.url,
                                 "custom endpoint entered", process)
                        click(find("Save", button))
                    candidate = find("first-model", button)
                    if not first_launch:
                        click(candidate)
                        find("Your model is selected.", Atspi.Role.LABEL)
                        click(find("Save", button))
                        click(find("Message", field))
                        xdo("type", "What does this project do?")
                        xdo("key", "Return")
                        find("Your project is ready.", Atspi.Role.LABEL)
                        assert model.said("What does this project do?")
                finally:
                    process.terminate()
                    process.wait(timeout=15)
    finally:
        model.close()
