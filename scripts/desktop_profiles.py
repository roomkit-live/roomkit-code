"""Exercise the profile catalogues and session inspector in the real desktop window."""
import json

from desktop_ui import Atspi, check_locked_setting, click, control, descendants, select_setting, wait_for, xdo


CONNECTIONS = ["Build farm", "Design lab", "Inference server", "Local models",
               "Research lab", "Shared workspace", "Test cluster"]


def seed_connections(path):
    saved = json.loads(path.read_text())
    imported, = saved["profiles"].values()
    for index, label in enumerate(CONNECTIONS):
        identity = f"lab-{index}"
        saved["profiles"][identity] = dict(imported, id=identity, label=label)
    path.write_text(json.dumps(saved))


def inspect_provider_layout(find, process, window):
    button = Atspi.Role.PUSH_BUTTON
    labels = sorted(["Imported connection", *CONNECTIONS])

    def rectangles(names):
        nodes = [control(name, button) for name in names]
        if any(node is None for node in nodes):
            return []
        return [node.get_extents(Atspi.CoordType.SCREEN) for node in nodes]

    def open_catalogue():
        select_setting(find, "Providers")
        find("Other API or server", button)

    def wide_directory():
        cells = rectangles(labels[:4])
        return (len(cells) == 4 and len({cell.x for cell in cells}) == 1
                and all(a.y + a.height <= b.y for a, b in zip(cells, cells[1:]))
                and control("Endpoint", Atspi.Role.LABEL) is not None
                and all(0 < cell.width and 0 < cell.height and 0 <= cell.x <= 1240 - cell.width
                        and 0 <= cell.y <= 820 - cell.height for cell in cells))

    def single_column():
        cells = rectangles(labels[:2])
        if not cells:
            return False
        first, second = cells
        return first.x == second.x and first.y + first.height <= second.y and second.x + second.width <= 620

    open_catalogue()
    select_setting(find, "Agents")
    add_agent = find("Add agent", button)
    assert add_agent.get_extents(Atspi.CoordType.SCREEN).height <= 28
    open_catalogue()
    xdo("windowsize", window, "1240", "820")
    wait_for(wide_directory, "providers in aligned directory rows", process)
    # The setup sections and directory share one scroll area. Reach the last saved connection.
    first = find(labels[0], button).get_extents(Atspi.CoordType.SCREEN)
    xdo("mousemove", str(first.x + first.width // 2), str(first.y + first.height // 2),
        "click", "--repeat", "12", "5")
    def last_rows_visible():
        cells = rectangles(labels[-4:])
        return (len(cells) == 4 and all(c.x == first.x and 0 < c.height and 0 <= c.y <= 820 - c.height for c in cells)
                and all(a.y + a.height <= b.y for a, b in zip(cells, cells[1:])))
    wait_for(last_rows_visible, "last saved providers after scrolling", process)
    click(find(CONNECTIONS[-1], button))
    find("Name *", Atspi.Role.ENTRY)
    open_catalogue()
    xdo("windowsize", window, "620", "600")
    wait_for(single_column, "single column on a narrow window", process)
    field = find("Filter choices", Atspi.Role.ENTRY)
    click(field)
    xdo("type", CONNECTIONS[-1])
    wait_for(lambda: Atspi.Text.get_text(field, 0, -1) == CONNECTIONS[-1]
             and control(labels[0], button) is None, "filtered narrow catalogue", process)
    # A stacked setup panel leaves less room for the results. Scroll the matched row into view.
    bounds = field.get_extents(Atspi.CoordType.SCREEN)
    xdo("mousemove", str(bounds.x + bounds.width // 2), str(bounds.y + bounds.height),
        "click", "--repeat", "8", "5")
    def visible_match():
        cell = find(CONNECTIONS[-1], button).get_extents(Atspi.CoordType.SCREEN)
        return 0 <= cell.y and cell.y + cell.height <= 600
    wait_for(visible_match, "matching provider visible after scrolling", process)
    click(find(CONNECTIONS[-1], button))
    find("Name *", Atspi.Role.ENTRY)
    select_setting(find, "Agents")
    find("Add agent", button)
    click(find("Commands", button))
    find("Find a command", Atspi.Role.ENTRY)
    click(find("Close", button))
    find("Message", Atspi.Role.ENTRY)
    xdo("windowsize", window, "1024", "740")
    wait_for(lambda: find("Settings", button).get_extents(Atspi.CoordType.SCREEN).width > 100,
             "expanded navigation rail", process)


def wait_in_use(name, process):
    """Wait for the named agent's row to say it is in use, and return it.

    The page may still be changing when a control of that name first shows.
    """
    def row():
        node = control(name, Atspi.Role.PUSH_BUTTON)
        return node if node is not None and "In use" in node.get_description() else None
    return wait_for(row, f"{name} marked as in use", process)


def tool_is(name, on):
    """Whether the tool's row is in the window, and switched on or off as `on` says."""
    node = control(name, Atspi.Role.CHECK_BOX)
    if node is None:
        return False
    state = node.get_state_set()
    present = not state.is_empty() and not state.contains(Atspi.StateType.DEFUNCT)
    return present and state.contains(Atspi.StateType.CHECKED) == on


def inspect_agents(find, process):
    button = Atspi.Role.PUSH_BUTTON
    select_setting(find, "Agents")
    find("Add agent", button)
    find("Project agents", Atspi.Role.LABEL)
    click(wait_in_use("Code", process))
    find("Name *", Atspi.Role.ENTRY)
    click(find("Close", button))
    select_setting(find, "Agents")
    find("Code is active", button)
    find("Delete Code", button)
    click(find("Add agent", button))
    find("choose its connection", Atspi.Role.LABEL)
    click(find("Imported connection", button))
    find("choose its model", Atspi.Role.LABEL)
    click(find("Filter choices", Atspi.Role.ENTRY))
    xdo("type", "fixture-next")
    wait_for(lambda: control("fixture-spare-0", button) is None, "filtered model catalogue", process)
    click(find("fixture-next", button))
    find("Agent profile", Atspi.Role.LABEL)
    click(find("Name *", Atspi.Role.ENTRY))
    xdo("key", "ctrl+a")
    xdo("type", "Review assistant")
    click(find("Tools", Atspi.Role.PAGE_TAB))
    click(find("Search tools", Atspi.Role.ENTRY))
    xdo("type", "docs_read")
    # The matching row exists before filtering, at a different screen position.
    wait_for(lambda: sum(node.get_role() == Atspi.Role.CHECK_BOX
                         for node in descendants(Atspi.get_desktop(0))) == 1,
             "filtered tool list", process)
    read_guides = find("Read guides", Atspi.Role.CHECK_BOX)
    assert read_guides.get_state_set().contains(Atspi.StateType.CHECKED)
    click(read_guides)
    wait_for(lambda: not find("Read guides", Atspi.Role.CHECK_BOX).get_state_set().contains(Atspi.StateType.CHECKED),
             "tool disabled in agent draft", process)
    click(find("Save", button))
    find("Model · fixture-next", button)
    select_setting(find, "Agents")
    click(wait_in_use("Review assistant", process))
    click(find("Model", Atspi.Role.PAGE_TAB))
    click(find("Choose model", button))
    click(find("fixture-spare-0", button))
    find("Save and open model library", button)
    click(find("Tools", Atspi.Role.PAGE_TAB))
    click(find("Search tools", Atspi.Role.ENTRY))
    xdo("type", "guides")
    # Filtering moves the rows: a node found before it can have lost its state.
    wait_for(lambda: tool_is("Read guides", False) and tool_is("List guides", True),
             "saved tool selection", process)
    click(find("Close", button))
    select_setting(find, "Agents")
    find("Add agent", button)
    original = find("Code", button)
    assert "In use" not in original.get_description()
    click(find("Activate Code", button))
    find("Message", Atspi.Role.ENTRY)


def inspect_details(find, process, window):
    button = Atspi.Role.PUSH_BUTTON
    # Project windows keep details closed until the user opens them.
    assert control("Close details", button) is None
    click(find("Details", button))
    find("Close details", button)
    find("Message", Atspi.Role.ENTRY)
    xdo("windowsize", window, "620", "600")
    wait_for(lambda: control("Message", Atspi.Role.ENTRY) is None,
             "selected details fill the narrow window", process)
    find("Close details", button)
    xdo("windowsize", window, "1024", "740")
    find("Message", Atspi.Role.ENTRY)
    find("Close details", button)
    find("Agent / model", button)
    find("Effort", Atspi.Role.LABEL)
    find("20480 / 32768 tokens", Atspi.Role.LABEL)
    find("62.5% used", Atspi.Role.LABEL)
    # Clicking the configured connection uses the same action as the rail.
    click(find("Desktop connection", button))
    find("Other API or server", button)
    click(find("Details", button))
    find("20480 / 32768 tokens", Atspi.Role.LABEL)
    click(find("Close details", button))
    # Closing the pane moves the composer. Wait for the new layout before
    # the history check obtains the editor's screen coordinates.
    wait_for(lambda: control("Close details", button) is None, "details pane closed", process)


def inspect_compact_details(find):
    click(find("Details", Atspi.Role.PUSH_BUTTON))
    close = find("Close details", Atspi.Role.PUSH_BUTTON)
    assert control("Message", Atspi.Role.ENTRY) is None, "Compact details should occupy the content area"
    click(close)
    find("Message", Atspi.Role.ENTRY)


def edit_connection(find):
    button = Atspi.Role.PUSH_BUTTON
    select_setting(find, "Providers")
    find("API and account connections", Atspi.Role.LABEL)
    search = find("Filter choices", Atspi.Role.ENTRY).get_extents(Atspi.CoordType.SCREEN)
    for label in ["Other API or server", "Add OpenAI API", "Sign in with ChatGPT",
                  "Connect OpenCode Go", "Sign in with Google"]:
        action = find(label, button).get_extents(Atspi.CoordType.SCREEN)
        assert action.y + action.height <= search.y
    click(find("Other API or server", button))
    find("Provider connection", Atspi.Role.HEADING)
    select_setting(find, "Agents")
    find("Add agent", button)
    select_setting(find, "Providers")
    # The Agents page has a search field of the same name until it goes.
    find("API and account connections", Atspi.Role.LABEL)
    click(find("Filter choices"))
    xdo("type", "absent fixture provider")
    find("No matching choices")
    xdo("key", "ctrl+a")
    xdo("type", "Imported connection")
    click(find("Imported connection", button))
    click(find("Provider type * · OpenAI-compatible", button))
    click(find("Anthropic", button))
    click(find("Provider type * · Anthropic", button))
    click(find("OpenAI-compatible", button))
    name = find("Name *", Atspi.Role.ENTRY)
    click(name)
    xdo("key", "ctrl+a")
    xdo("type", "Desktop connection")
    check_locked_setting(find, "Agents")
    find("Name *", Atspi.Role.ENTRY)
    assert control("Add agent", button) is None
    click(find("Save", button))
