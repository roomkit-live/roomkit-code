//! Desktop observation uses the provider's image capability and the agent's image setting.
use std::sync::Arc;

use roomkit::model::Metadata;
use roomkit_ai::{AiTool, Tool, ToolError, ToolFuture};
use roomkit_tools_computer_use::{
    ComputerBackend, ComputerInspectWindowTool, ComputerListWindowsTool,
};
use roomkit_tools_roomkit::{ComputerInspectWindow, ComputerListWindows};

pub(super) fn tools(backend: &Arc<dyn ComputerBackend>, vision: bool) -> [Arc<dyn Tool>; 2] {
    let list = ComputerListWindows::new(ComputerListWindowsTool::new(backend.clone()));
    let inspect = ComputerInspectWindow::new(ComputerInspectWindowTool::new(backend.clone()));
    [
        Arc::new(list),
        if vision {
            Arc::new(inspect)
        } else {
            Arc::new(TextWindow(inspect))
        },
    ]
}

/// A text-only agent can always read the accessibility tree. Its tool schema
/// and handler agree on whether the model can request pixels.
struct TextWindow(ComputerInspectWindow);

impl Tool for TextWindow {
    fn definition(&self) -> AiTool {
        let mut tool = self.0.definition();
        tool.description = "Read the accessibility tree of a desktop window by window_id.".into();
        if let Some(properties) = tool.parameters["properties"].as_object_mut() {
            properties.remove("include_screenshot");
        }
        tool
    }

    fn handler(&self, name: String, arguments: Metadata) -> ToolFuture {
        if name == crate::names::COMPUTER_INSPECT_WINDOW
            && arguments
                .get("include_screenshot")
                .and_then(serde_json::Value::as_bool)
                == Some(true)
        {
            return Box::pin(async {
                Err(ToolError::refused(
                    "Screenshots require an agent with image input enabled on a vision-capable provider.",
                ))
            });
        }
        self.0.handler(name, arguments)
    }
}
