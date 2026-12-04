//! Desktop observation uses the provider's image capability and the agent's image setting.
use std::sync::Arc;

use roomkit::model::Metadata;
use roomkit_ai::{AiTool, Tool, ToolError, ToolFuture};
use roomkit_tools_computer_use::{
    ComputerActTool, ComputerBackend, ComputerInspectWindowTool, ComputerListWindowsTool,
};
use roomkit_tools_roomkit::{ComputerAct, ComputerInspectWindow, ComputerListWindows};

pub(super) fn tools(
    backend: Arc<dyn ComputerBackend>,
    vision: bool,
    can_inspect: bool,
) -> [Arc<dyn Tool>; 3] {
    let act = ComputerAct::new(ComputerActTool::new(backend.clone()));
    let list = ComputerListWindows::new(ComputerListWindowsTool::new(backend.clone()));
    let inspect = ComputerInspectWindow::new(ComputerInspectWindowTool::new(backend));
    [
        Arc::new(list),
        if vision && can_inspect {
            Arc::new(act)
        } else {
            Arc::new(RestrictedInput { act, can_inspect })
        },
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
            properties.remove("coordinate_grid");
        }
        tool
    }

    fn handler(&self, name: String, arguments: Metadata) -> ToolFuture {
        if name == crate::names::COMPUTER_INSPECT_WINDOW
            && ["include_screenshot", "coordinate_grid"]
                .iter()
                .any(|field| {
                    arguments.get(*field).and_then(serde_json::Value::as_bool) == Some(true)
                })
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

/// Only offer post-action state that this profile could read using its inspection tool.
struct RestrictedInput {
    act: ComputerAct,
    can_inspect: bool,
}

impl Tool for RestrictedInput {
    fn definition(&self) -> AiTool {
        let mut tool = self.act.definition();
        if let Some(properties) = tool.parameters["properties"].as_object_mut() {
            if self.can_inspect {
                properties.insert("observe".into(), serde_json::json!({
                    "type":"string","enum":["tree"],"description":"Read the resulting accessibility tree after this action."
                }));
            } else {
                properties.remove("observe");
            }
        }
        if let Some(defs) = tool.parameters["$defs"].as_object_mut() {
            defs.remove("ComputerObservation");
        }
        tool.description = "Operate one listed desktop window. For a named control, use click_element with its row and exact name. For Chromium keyboard input, set delivery_mode to foreground alongside window_id.".into();
        if self.can_inspect {
            tool.description
                .push_str(" Set observe to tree to read the result at a checkpoint.");
        }
        tool
    }

    fn handler(&self, name: String, arguments: Metadata) -> ToolFuture {
        if name == crate::names::COMPUTER_ACT
            && let Some(observe) = arguments.get("observe").filter(|v| !v.is_null())
            && !(self.can_inspect && observe.as_str() == Some("tree"))
        {
            return Box::pin(async {
                Err(ToolError::refused(
                    "Post-action observation requires computer_inspect_window. A screenshot also requires image input on a vision-capable provider.",
                ))
            });
        }
        self.act.handler(name, arguments)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn restricted_input_rejects_observation_before_sending_the_action() {
        let backend = Arc::new(roomkit_tools_computer_use::CuaDriver::new(
            "missing-launcher".into(),
            vec![],
        ));
        for (vision, inspect, requested) in [(true, false, "tree"), (false, true, "screenshot")] {
            let [_, act, _] = tools(backend.clone(), vision, inspect);
            let schema = act.definition().parameters;
            if inspect {
                assert_eq!(
                    schema["properties"]["observe"]["enum"],
                    serde_json::json!(["tree"])
                );
            } else {
                assert!(schema["properties"].get("observe").is_none());
            }
            let args = Metadata::from_iter([
                ("window_id".into(), "1:2".into()),
                ("observe".into(), requested.into()),
                (
                    "action".into(),
                    serde_json::json!({"type":"press_key","key":"x"}),
                ),
            ]);
            let result = act.handler(crate::names::COMPUTER_ACT.into(), args).await;
            assert!(
                matches!(result, Err(err) if err.to_string().contains("Post-action observation"))
            );
        }
    }
}
