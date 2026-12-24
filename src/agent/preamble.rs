//! What an agent's requests carry before their messages: the system prompt
//! and the tool inventory, and how many bytes each part takes. The
//! sidebar's context breakdown shows these measures.

use roomkit_ai::{AiChannelOptions, AiTool, SkillRegistry, TOOL_SEARCH_INFRA_TOOL_NAMES};
use std::path::PathBuf;

mod discovery;

use crate::names::READ_STORED_RESULT;
use crate::profiles::{McpTools, model::Agent};

const INSTRUCTIONS: &str = include_str!("coding-agent.txt");
const ACTIVITY_INSTRUCTIONS: &str = r#"When a tool offers _roomkit_intent, write in it a short description of your next action, in the user's language. In one plain sentence, say what you will do and why it helps with the user's request. Leave risk, approval scope and expiry to the application. Never urge the user to approve. Put action announcements there, not in a separate message. Keep messages for findings, questions, explanations and the final answer.
Use this only for the field described as "Shown to the user; never passed to the tool"; respect any tool-owned parameter of the same name. Never add an absent field."#;

/// What every request of an agent carries before its messages, in bytes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Composition {
    /// The application's instructions, the agent's own and, with hidden tools,
    /// the names of the tools.
    pub system: usize,
    /// Initially declared native schemas and any discovery tools.
    pub tools: usize,
    /// The skills manifest, its discovery context and the skill tools.
    pub skills: usize,
    /// Per MCP server, by label: its instructions, and its tool schemas unless
    /// they wait behind the discovery tools.
    pub mcp: Vec<(String, usize)>,
}

/// The tools an agent exposes, and what every one of its requests carries.
#[derive(Clone, Debug, Default)]
pub(crate) struct Inventory {
    pub tools: Vec<AiTool>,
    pub composition: Composition,
}

/// The engine adds the same discovery pair to every searchable catalogue.
static DISCOVERY_TOOLS: std::sync::LazyLock<usize> =
    std::sync::LazyLock::new(|| schema_chars(&roomkit_ai::discovery::definitions(), false));
const SEARCH_PREAMBLE: usize = "\n\n".len() + roomkit_ai::discovery::PREAMBLE.len();

/// Tools as an OpenAI-compatible request sends them: with the reserved intent
/// property the engine adds for the tools that ask for one, required when the
/// application requires it, each wrapped as a function.
fn schema_chars<'a>(tools: impl IntoIterator<Item = &'a AiTool>, intent_required: bool) -> usize {
    tools
        .into_iter()
        .map(|tool| {
            let shown = super::asks_intent(&tool.name)
                .then(|| {
                    roomkit::tool_intent::presented_parameters_with_requirement(
                        &tool.parameters,
                        intent_required,
                    )
                })
                .flatten();
            let parameters = shown.unwrap_or_else(|| tool.parameters.clone());
            serde_json::json!({
                "type": "function",
                "function": {"name": tool.name, "description": tool.description, "parameters": parameters}
            })
            .to_string()
            .len()
        })
        .sum()
}

/// Charge each server only for the bytes it adds, including the common
/// introduction once with the first nonempty section. The engine owns
/// truncation at word boundaries, escaping and the separators between servers.
fn server_bytes<'a>(
    servers: impl IntoIterator<Item = (&'a str, Option<&'a str>)>,
) -> Result<Vec<(String, usize)>, roomkit_ai::AiError> {
    let mut instructions = roomkit_ai::ServerInstructions::default();
    let mut previous = 0;
    let mut sizes = Vec::new();
    for (label, text) in servers {
        instructions.add(label, text)?;
        let total = instructions.after(Some("")).map_or(0, |block| block.len());
        sizes.push((label.to_owned(), total - previous));
        previous = total;
    }
    Ok(sizes)
}

/// Whether the agent's MCP tools wait behind the engine's discovery tools.
/// The application decides, by the engine's own thresholds on what these tools
/// alone cost: behind a `base_url` the engine has no window to read and would
/// count the native tools too, searching a catalogue with nothing hidden.
fn hides_mcp(mcp: &[McpTools], intent_required: bool, window: Option<u64>) -> bool {
    let chars: usize = mcp
        .iter()
        .map(|server| schema_chars(&server.tools, intent_required))
        .sum();
    let count = mcp.iter().map(|server| server.tools.len()).sum();
    past_search_thresholds(chars.div_ceil(4), count, window)
}

/// The engine's thresholds for `tokens` of schemas of `count` tools: its token
/// cap, then its share of a known window, else its tool count.
fn past_search_thresholds(tokens: usize, count: usize, window: Option<u64>) -> bool {
    let engine = AiChannelOptions::default();
    let tokens = u64::try_from(tokens).unwrap_or(u64::MAX);
    if engine
        .tool_search_threshold_tokens
        .is_some_and(|cap| tokens > cap)
    {
        return true;
    }
    match window {
        Some(window) => tokens as f64 > window as f64 * engine.tool_search_threshold_pct / 100.0,
        None => count > engine.tool_search_threshold,
    }
}

/// An agent's system prompt with its inventory and measures, and what its
/// requests declare outright.
pub(super) struct Preamble {
    pub prompt: String,
    pub capability_prompt: Option<String>,
    pub inventory: Inventory,
    pub tool_snapshot: String,
    /// Whether any catalogue is served through RoomKit Tool Search.
    pub search: bool,
    /// Selected tools declared from the first request.
    pub pinned: Vec<String>,
}

/// A compact catalogue for the application instruction that follows the user's message.
fn tool_snapshot(tools: &[AiTool], search: bool) -> String {
    let mut names: Vec<_> = tools.iter().map(|tool| tool.name.as_str()).collect();
    names.push(READ_STORED_RESULT);
    names.sort_unstable();
    let discovery = if search {
        "Use find_tools for deferred tools and list_tools for an overview."
    } else {
        "Tool discovery is off."
    };
    format!(
        "Current tool configuration for this agent. Use this snapshot when earlier messages describe different capabilities.\nConfigured tools: {}.\n{discovery}",
        names.join(", ")
    )
}

/// What the prompt states of an agent's shell and background jobs.
#[derive(Clone, Copy, Debug)]
pub(super) struct ShellFacts {
    /// The longest command the shell runs, in milliseconds.
    pub maximum_ms: u64,
    /// Whether the agent is told when its background jobs end.
    pub told_ends: bool,
    /// Whether a command still running at its timeout moves to the
    /// background as a process instead of being stopped.
    pub moves_on_timeout: bool,
}

/// What the agent reads of a command that reaches its timeout and is stopped.
const STOPPED_AT_TIMEOUT: &str =
    "A command is stopped after 10 seconds unless timeout_ms asks for more.";

/// The shell commands run in, as the agent reads it.
#[cfg(not(windows))]
const SH: &str = "/bin/sh";
#[cfg(windows)]
const SH: &str = "the sh of Git for Windows (this machine runs Windows; cmd and PowerShell are programs to call by name, and paths take /, as in C:/Users)";

/// What the agent reads of a command that reaches its timeout and moves to
/// the background.
const MOVED_AT_TIMEOUT: &str = "A command still running after 10 seconds, or the timeout_ms it asks for, is not stopped: it moves to the background as a process, and its result gives the process_id.";

/// What the agent reads of a shell command's background jobs, when it is
/// told of their end.
const SHELL_JOB_ENDS: &str = " A job a command leaves running in the background (&) runs on; once every such job has ended, the application tells you in a message.";

/// What the agent reads of its processes, when it is told of their end.
const PROCESS_ENDS: &str = " When a process ends, the application tells you in a message. Start long builds and tests in the background when there is independent work. Keep reviewing while they run. Read output without waiting when useful, and check the final status before reporting success. Avoid repeated status checks.";

/// Uzu retains a stable operator prompt. Put examples with the current tools
/// so a profile change also updates which actions the model sees.
fn inspection_hint(tools: &[AiTool]) -> &'static str {
    let has = |name: &str| tools.iter().any(|tool| tool.name == name);
    if ["list", "glob", "grep", "read"].into_iter().all(has) {
        "For a code review, use list and glob to locate files, grep to find references and read for contents. For example, request three known files with three separate read calls in the same response. Wait for a search result before reading paths it reveals.\n\n"
    } else {
        ""
    }
}

pub(super) struct ToolOptions {
    pub ceiling: Option<u64>,
    pub max_tools: Option<usize>,
    pub intent_required: bool,
    pub compact: bool,
    pub capability_updates: bool,
    pub engine: Vec<AiTool>,
}

/// The preamble of `profile` with its selected `native` tools, its skills
/// and its MCP servers, whether every call carries an intent, the tools the
/// engine serves it (delegation, `ask_user`), and what it is told of its
/// shell.
pub(super) fn preamble(
    profile: &Agent,
    native: Vec<AiTool>,
    skills: &SkillRegistry,
    skill_roots: &[PathBuf],
    mcp: &[McpTools],
    options: ToolOptions,
    shell: ShellFacts,
) -> crate::Result<Preamble> {
    let ToolOptions {
        intent_required,
        ceiling,
        compact,
        max_tools,
        capability_updates,
        engine,
    } = options;
    let mut tools = native.clone();
    tools.extend(skills.tool_definitions());
    for server in mcp {
        tools.extend(server.tools.iter().cloned());
    }
    // The engine serves the delegation tools (RMK-1532) and `ask_user`:
    // listed and declared outright with the native ones, though no agent
    // selects them.
    let listed = [tools.as_slice(), &engine].concat();
    // The engine also declares read_stored_result. Never pin a light MCP
    // catalogue when doing so would put a request past the vendor's cap.
    let over_limit = max_tools.is_some_and(|limit| listed.len() + 1 > limit);
    let deferred_mcp = over_limit || hides_mcp(mcp, intent_required, ceiling);
    let deferred_native = (compact || over_limit)
        && discovery::worth_deferring(&native, intent_required, &listed, deferred_mcp);
    let search = deferred_native || deferred_mcp;
    let mut served = native;
    if deferred_native {
        served.retain(discovery::immediate);
    }
    served.extend(engine);
    let listing = match (search, compact) {
        (false, _) => ToolListing::Declared,
        (true, false) => ToolListing::Names,
        (true, true) => ToolListing::ByTask,
    };
    let context = skill_context(skills, skill_roots);
    let mut pinned: Vec<_> = served.iter().map(|tool| tool.name.clone()).collect();
    if search && !deferred_mcp {
        pinned.extend(
            mcp.iter()
                .flat_map(|s| s.tools.iter().map(|t| t.name.clone())),
        );
    }
    let (prompt, capability_prompt) = if capability_updates {
        // Keep operator instructions and identity in the leading system message.
        // The per-tool permission summary follows the current declarations.
        let paragraphs = || INSTRUCTIONS.split("\n\n");
        let fixed_template = paragraphs()
            .filter(|p| tagged(p).is_none())
            .collect::<Vec<_>>()
            .join("\n\n")
            .replace("{permissions} ", "");
        let fixed =
            render_instructions(std::iter::once(fixed_template.as_str()), &[], false, shell);
        let guidance = render_instructions(
            paragraphs()
                .filter(|p| tagged(p).is_some())
                .chain(std::iter::once("{permissions}")),
            &listed,
            search,
            shell,
        );
        (
            format!("{fixed}\n{}\n{ACTIVITY_INSTRUCTIONS}", identity(profile)),
            Some(format!(
                "{}{guidance}\n\n{}\n\n{context}",
                inspection_hint(&listed),
                available(&listed, listing)
            )),
        )
    } else {
        let base = base_prompt(profile, &listed, listing, shell);
        (format!("{base}\n{context}\n{ACTIVITY_INSTRUCTIONS}"), None)
    };
    let system = prompt.len()
        + capability_prompt
            .as_ref()
            .map_or(0, |s| "\n\n".len() + s.len());
    let composition = measure(
        (system - context.len(), context.len()),
        &served,
        skills,
        mcp,
        intent_required,
        (search, deferred_mcp),
    )?;
    Ok(Preamble {
        prompt,
        capability_prompt,
        inventory: Inventory { tools, composition },
        tool_snapshot: tool_snapshot(&listed, search),
        search,
        pinned,
    })
}

#[derive(Clone, Copy)]
enum ToolListing {
    Declared,
    Names,
    ByTask,
}

/// The application's instructions for an agent with `tools`, stating what it
/// is told of its shell, the agent's identity and instructions, and what it
/// is told of its tools beside their definitions.
fn base_prompt(
    profile: &Agent,
    tools: &[AiTool],
    listing: ToolListing,
    shell: ShellFacts,
) -> String {
    let available = available(tools, listing);
    let instructions = instructions(tools, !matches!(listing, ToolListing::Declared), shell);
    format!("{instructions}\n{}\n{available}\n", identity(profile))
}

fn identity(profile: &Agent) -> String {
    format!(
        "Current agent: {} (ID: {}). Answer as this selected participant. Other participants may have different tools and providers.{}\nAgent instructions:\n{}",
        profile.label,
        profile.id,
        profile.specialty(),
        profile.instructions
    )
}

/// What the agent is told of its tools beside their definitions. Their names
/// are listed only when some of them wait behind the discovery tools: the
/// definitions say the rest.
fn available(tools: &[AiTool], listing: ToolListing) -> String {
    const GUIDANCE: &str = "Apply tool-specific guidance only when that tool is present.";
    match listing {
        ToolListing::Declared => {
            format!("Only the tools you are given are available to you. {GUIDANCE}")
        }
        ToolListing::ByTask => discovery::manifest(tools),
        ToolListing::Names => {
            let names = tools
                .iter()
                .map(|tool| tool.name.as_str())
                .chain(TOOL_SEARCH_INFRA_TOOL_NAMES)
                .collect::<Vec<_>>()
                .join(", ");
            format!(
                "Current capability inventory (provided by the application for this run):\n{names}\nOnly tools in this inventory are available to you. {GUIDANCE}"
            )
        }
    }
}

/// The application's instructions for an agent with `tools`, and the
/// discovery tools when its other tools are `hidden`. A paragraph about tools
/// an agent may lack opens with `{with name ...}`: it is kept, without that
/// tag, only when the agent has one of the tools it names (`prefix*` names any
/// tool starting so), so that a request carries no guidance for a tool it does
/// not declare.
fn instructions(tools: &[AiTool], hidden: bool, shell: ShellFacts) -> String {
    render_instructions(INSTRUCTIONS.split("\n\n"), tools, hidden, shell)
}

fn render_instructions<'a>(
    paragraphs: impl Iterator<Item = &'a str>,
    tools: &[AiTool],
    hidden: bool,
    shell: ShellFacts,
) -> String {
    let has = |name: &str| tools.iter().any(|tool| tool.name == name);
    let names_a_tool = |tag: &str| match tag.strip_suffix('*') {
        Some(prefix) => tools.iter().any(|tool| tool.name.starts_with(prefix)),
        None => has(tag),
    };
    // The permission summary also names the tools the engine serves beside
    // the agent's own: every agent's read_stored_result, and the discovery
    // tools of hidden ones.
    let served = |name: &str| {
        has(name)
            || name == READ_STORED_RESULT
            || (hidden && TOOL_SEARCH_INFRA_TOOL_NAMES.contains(&name))
    };
    paragraphs
        .filter_map(|paragraph| match tagged(paragraph) {
            Some((names, text)) => names.split(' ').any(names_a_tool).then_some(text),
            None => Some(paragraph),
        })
        .collect::<Vec<_>>()
        .join("\n\n")
        .replacen("{permissions}", &crate::permissions::summary(served), 1)
        .replacen("{sh}", SH, 1)
        .replacen(
            "{shell_timeout}",
            if shell.moves_on_timeout {
                MOVED_AT_TIMEOUT
            } else {
                STOPPED_AT_TIMEOUT
            },
            1,
        )
        .replacen("{shell_maximum}", &shell.maximum_ms.to_string(), 1)
        .replacen(
            "{read_wait}",
            &crate::agent::process_limits(!shell.told_ends)
                .max_wait_ms
                .to_string(),
            1,
        )
        .replacen(
            "{shell_job_ends}",
            if shell.told_ends { SHELL_JOB_ENDS } else { "" },
            1,
        )
        .replacen(
            "{process_ends}",
            if shell.told_ends { PROCESS_ENDS } else { "" },
            1,
        )
}

/// The tool names a paragraph's `{with name ...}` tag lists, and the
/// paragraph without it; none for a paragraph every agent reads.
fn tagged(paragraph: &str) -> Option<(&str, &str)> {
    paragraph.strip_prefix("{with ")?.split_once("} ")
}

/// Bytes in each part of the prompt and initial tool declarations.
fn measure(
    (system, context): (usize, usize),
    native: &[AiTool],
    skills: &SkillRegistry,
    mcp: &[McpTools],
    intent_required: bool,
    (search, deferred_mcp): (bool, bool),
) -> crate::Result<Composition> {
    let mut servers = server_bytes(
        mcp.iter()
            .map(|server| (server.label.as_str(), server.instructions.as_deref())),
    )?;
    if !deferred_mcp {
        for ((_, bytes), server) in servers.iter_mut().zip(mcp) {
            *bytes += schema_chars(&server.tools, intent_required);
        }
    }
    // Code lists the local registry without inlining bodies or exposing a
    // script executor. This renders the same notes and XML as a text turn.
    let manifest = if skills.has_entries() {
        "\n\n".len() + roomkit_ai::voice_skills::manifest(skills, skills, false, false)?.len()
    } else {
        0
    };
    Ok(Composition {
        system: system + if search { SEARCH_PREAMBLE } else { 0 },
        tools: schema_chars(native, intent_required) + if search { *DISCOVERY_TOOLS } else { 0 },
        skills: context + manifest + schema_chars(&skills.tool_definitions(), intent_required),
        mcp: servers,
    })
}

/// Installation facts remain available before the first skill is enabled.
/// Only the selected packages' names and paths accompany the engine's metadata;
/// their instructions still load through activate_skill.
fn skill_context(skills: &SkillRegistry, roots: &[PathBuf]) -> String {
    let roots = roots
        .iter()
        .map(|path| format!("- {}", serde_json::json!(path.to_string_lossy())))
        .collect::<Vec<_>>()
        .join("\n");
    let available = if !skills.has_entries() {
        "No skills are currently available to this agent. Creation with available file tools and user configuration through /skills are still supported.".into()
    } else {
        let locations = skills
            .skill_names()
            .into_iter()
            // A local skill's lookup never fails; only a served one's can.
            .filter_map(|name| skills.get_skill(&name).ok().flatten())
            .map(|skill| {
                format!(
                    "- {}: {}",
                    skill.name(),
                    serde_json::json!(skill.path().to_string_lossy())
                )
            })
            .collect::<Vec<_>>()
            .join("\n");
        format!(
            "Available skill package directories (resolve relative paths in their instructions from these directories):\n{locations}"
        )
    };
    format!(
        "Skill discovery roots for this application instance (lowest to highest precedence; later sources override duplicate names; paths are JSON-quoted):\n{roots}\n\n{available}\n"
    )
}

#[cfg(test)]
mod tests;
