//! The names several parts of the application know each other by: the
//! channels and the tools that are named across modules.
//!
//! They live here, in a module that depends on nothing, so that naming a
//! tool or the terminal's channel does not make a module depend on the
//! whole module that serves it: through these few constants, most of the
//! application's modules would form one cycle.

/// The engine's tool for paging through stored results.
pub(crate) const READ_STORED_RESULT: &str = "read_stored_result";

/// The channel of the application's views, the terminal's: what a row the
/// application writes for its views alone comes from.
pub(crate) const TERMINAL: &str = "terminal";

/// The participant the person at a view writes as, in every conversation.
pub(crate) const PERSON: &str = "local-user";

/// The agent that stands for the remote worker, or the pool's workers.
pub(crate) const REMOTE_AGENT: &str = "remote-linux";

/// The tool an agent asks the person a question with.
pub(crate) const ASK_USER: &str = "ask_user";

/// Run a test executable and report its exit status.
pub(crate) use roomkit_tools_coding_agent::RUN_TESTS;

/// Optional tools that observe the configured desktop.
pub(crate) use roomkit_tools_coding_agent::COMPUTER_ACT;
pub(crate) use roomkit_tools_coding_agent::COMPUTER_INSPECT_WINDOW;
pub(crate) use roomkit_tools_coding_agent::COMPUTER_LIST_WINDOWS;

pub(crate) use roomkit_tools_coding_agent::LIST_SESSIONS;
/// The tools of the correspondence between sessions.
pub(crate) use roomkit_tools_coding_agent::SEND_MESSAGE;

pub(crate) use roomkit_tools_coding_agent::ANSWER_PEER;
pub(crate) use roomkit_tools_coding_agent::ASK_PEER;
pub(crate) use roomkit_tools_coding_agent::CARGO_TEST;
/// The executor pool's tools: its inventory, a commit's tests on a worker,
/// and the consultation between the tasks of one conversation.
pub(crate) use roomkit_tools_coding_agent::LIST_EXECUTORS;
