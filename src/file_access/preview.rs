//! Compute the proposed local change with the same grants and validation as
//! execution. Release the scope before waiting for the person's decision.
use super::FileAccess;
use roomkit::ToolCallEvent;
use roomkit_tools_fs::{EditTool, PatchInput, PatchTool, Workspace, WriteTool};
use serde_json::Value;
use tokio_util::sync::CancellationToken;

impl FileAccess {
    pub(crate) async fn preview(
        &self,
        mutations: &Workspace,
        event: &mut ToolCallEvent,
    ) -> crate::Result<Option<String>> {
        let name = event.name.as_str();
        if !matches!(name, "write" | "edit" | "patch")
            || (name == "patch" && event.arguments.get("dry_run") != Some(&Value::Bool(false)))
        {
            return Ok(None);
        }
        let room = crate::permissions::room_of(event);
        let (scope, _lease) = crate::sync::blocking(|| self.scope(Some(room), true))?;
        let workspace = mutations.scoped(&scope.roots, &scope.excluded);
        let cancel = CancellationToken::new();
        let args = Value::Object(event.arguments.clone());
        let preview = match name {
            "patch" => {
                // Patch checks the complete original contents and absence of new paths again on apply.
                let mut input: PatchInput = serde_json::from_value(args)?;
                input.dry_run = true;
                let result = PatchTool::from_workspace(workspace)
                    .patch(input, &cancel)
                    .await?;
                return Ok(Some(
                    result
                        .data
                        .previews
                        .into_iter()
                        .map(|preview| preview.text)
                        .collect::<Vec<_>>()
                        .join("\n"),
                ));
            }
            "edit" => {
                EditTool::from_workspace(workspace)
                    .preview(serde_json::from_value(args)?, &cancel)
                    .await?
            }
            _ => {
                WriteTool::from_workspace(workspace)
                    .preview(serde_json::from_value(args)?, &cancel)
                    .await?
            }
        };
        // The approval covers these bytes only. A write to an absent path
        // must still be a creation when the tool actually runs.
        let mut text = preview.text;
        if let Some(revision) = preview.expected_revision {
            event
                .arguments
                .insert("expected_revision".into(), Value::String(revision));
            if text.is_empty() {
                text.push_str("No content changes.");
            }
        } else {
            event
                .arguments
                .insert("overwrite".into(), Value::Bool(false));
            if text.is_empty() {
                text.push_str("Create an empty file.");
            }
        }
        if preview.clipped {
            text.push_str("\n[Preview truncated]");
        }
        Ok(Some(text))
    }
}
