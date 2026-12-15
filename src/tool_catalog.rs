//! The selectable native tools, in the order presented to the user.

/// One tool's treatment, before command hooks add their own decision.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Rule {
    /// Ask and Yolo: runs without an approval, unless a hook asks for one.
    pub direct: bool,
    /// Plan: permitted, with the same approval as in Ask.
    pub plan: bool,
    /// The first line of its approval card.
    pub label: &'static str,
}

const CHANGE: &str = "Proposed workspace change · exact tool arguments";

/// Reads of the workspace, the agent's processes and archives, the outcomes the
/// engine stored, its skills, its tool catalogue and the guide, and the agent's
/// own plans, which it also writes.
pub(crate) const READ: Rule = Rule {
    direct: true,
    plan: true,
    label: CHANGE,
};
/// Cleanup of the agent's own processes and archives: Plan permits neither.
const CLEANUP: Rule = Rule {
    direct: true,
    plan: false,
    label: CHANGE,
};
const MUTATION: Rule = Rule {
    direct: false,
    plan: false,
    label: CHANGE,
};
pub(crate) const COMMAND: Rule = Rule {
    direct: false,
    plan: false,
    label: "Command · runs with your user permissions (not sandboxed)",
};
const fn review_in_plan(label: &'static str) -> Rule {
    Rule {
        direct: false,
        plan: true,
        label,
    }
}

// Each entry supplies the stable profile ID, display label, editor group and approval rule.
type Entry = (&'static str, &'static str, &'static str, Rule);
const EXPLORE: &str = "Project exploration";
const CHANGE_FILES: &str = "File changes";
const PROCESS: &str = "Processes and output";
const PLANS: &str = "Planning and memory";
const DOCS: &str = "Documentation";
const COMPUTER_USE: &str = "Computer use";

const STANDARD: &[Entry] = &[
    ("code_outline", "Outline code", EXPLORE, READ),
    ("list", "List files", EXPLORE, READ),
    ("glob", "Find files", EXPLORE, READ),
    ("grep", "Search file contents", EXPLORE, READ),
    ("read", "Read files", EXPLORE, READ),
    ("diff", "View changes", EXPLORE, READ),
    ("write", "Write files", CHANGE_FILES, MUTATION),
    ("edit", "Edit files", CHANGE_FILES, MUTATION),
    ("patch", "Apply patches", CHANGE_FILES, MUTATION),
    (crate::names::RUN_TESTS, "Run tests", "Terminal", COMMAND),
    ("shell", "Run shell commands", "Terminal", COMMAND),
    (
        "web_fetch",
        "Fetch a page",
        "Web",
        review_in_plan("Web request · retrieves this public URL"),
    ),
    (
        "web_search",
        "Search the web",
        "Web",
        review_in_plan("Web search · sends this query to Exa's anonymous service"),
    ),
    ("process_start", "Start a process", PROCESS, COMMAND),
    ("process_status", "Check process status", PROCESS, READ),
    ("process_read", "Read process output", PROCESS, READ),
    (
        "process_write",
        "Send process input",
        PROCESS,
        Rule {
            label: "Process input · may trigger further actions in the running command",
            ..MUTATION
        },
    ),
    ("process_stop", "Stop a process", PROCESS, CLEANUP),
    ("output_read", "Read saved output", PROCESS, READ),
    ("output_forget", "Forget saved output", PROCESS, CLEANUP),
    ("plan_create", "Create a plan", PLANS, READ),
    ("plan_read", "Read a plan", PLANS, READ),
    ("plan_list", "List plans", PLANS, READ),
    ("plan_update", "Update a plan", PLANS, READ),
    ("plan_delete", "Delete a plan", PLANS, READ),
    ("memory", "Use project memory", PLANS, MUTATION),
    ("docs_list", "List guides", DOCS, READ),
    ("docs_search", "Search guides", DOCS, READ),
    ("docs_read", "Read guides", DOCS, READ),
];

const OPTIONAL: &[Entry] = &[
    (
        "move",
        "Move or rename files and folders",
        CHANGE_FILES,
        MUTATION,
    ),
    ("copy", "Copy files and folders", CHANGE_FILES, MUTATION),
    ("make_directory", "Create folders", CHANGE_FILES, MUTATION),
    (
        "trash",
        "Move files and folders to the trash",
        CHANGE_FILES,
        Rule {
            label: "Move to system trash · includes the contents of a folder",
            ..MUTATION
        },
    ),
    (
        crate::names::COMPUTER_ACT,
        "Operate a desktop window",
        COMPUTER_USE,
        Rule {
            label: "Desktop input · changes the selected window using the shown arguments",
            ..MUTATION
        },
    ),
    (
        crate::names::COMPUTER_LIST_WINDOWS,
        "List desktop windows",
        COMPUTER_USE,
        review_in_plan(
            "Desktop observation · shares visible window titles and applications with the model",
        ),
    ),
    (
        crate::names::COMPUTER_INSPECT_WINDOW,
        "Inspect a window",
        COMPUTER_USE,
        review_in_plan(
            "Window inspection · shares accessible text and any requested screenshot with the model",
        ),
    ),
    (
        crate::names::CARGO_TEST,
        "Run Cargo tests",
        "Pool workers",
        COMMAND,
    ),
];

pub(crate) static DEFAULT_TOOL_IDS: std::sync::LazyLock<Vec<&str>> =
    std::sync::LazyLock::new(|| STANDARD.iter().map(|entry| entry.0).collect());

/// Section, stable tool ID and display name for the agent editor.
pub fn agent_profile_tools() -> impl Iterator<Item = (&'static str, &'static str, &'static str)> {
    STANDARD
        .iter()
        .chain(OPTIONAL)
        .map(|&(id, label, group, _)| (group, id, label))
}

pub(crate) fn profile_rules() -> impl Iterator<Item = (&'static str, Rule)> {
    STANDARD
        .iter()
        .chain(OPTIONAL)
        .map(|&(id, _, _, rule)| (id, rule))
}
