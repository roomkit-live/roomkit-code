use super::{deletion, executors, mcp, ui};

/// One interactive editor or confirmation owns the current profile view.
pub(super) enum PendingUi {
    Profile(ui::Pending),
    /// A committed connection whose model listing is still in flight.
    ProviderModels(String),
    DeleteProfile(deletion::Pending),
    Executor(executors::Pending),
    RemoveModel(ui::downloads::Removal),
    McpForm {
        room: String,
        form: String,
        id: Option<String>,
        draft: Box<mcp::Server>,
        advanced: bool,
    },
    DeleteMcp {
        room: String,
        token: String,
        id: String,
    },
}
