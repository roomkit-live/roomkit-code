use super::{FileAccess, Scope};
use roomkit::model::Metadata;
use roomkit_ai::{AiTool, Tool, ToolError, ToolFuture, current_tool_call};
use std::sync::Arc;

type BuildTool = dyn Fn(&Scope) -> Arc<dyn Tool> + Send + Sync;

struct Scoped {
    access: Arc<FileAccess>,
    definition: AiTool,
    build: Arc<BuildTool>,
    write: bool,
}

impl FileAccess {
    pub(crate) fn tool(
        self: &Arc<Self>,
        write: bool,
        build: impl Fn(&Scope) -> Arc<dyn Tool> + Send + Sync + 'static,
    ) -> Arc<dyn Tool> {
        Arc::new(Scoped {
            definition: build(&Scope {
                roots: vec![],
                readable: vec![],
                excluded: vec![],
            })
            .definition(),
            access: self.clone(),
            build: Arc::new(build),
            write,
        })
    }
}

impl Tool for Scoped {
    fn definition(&self) -> AiTool {
        self.definition.clone()
    }

    fn handler(&self, name: String, args: Metadata) -> ToolFuture {
        let access = self.access.clone();
        let build = self.build.clone();
        let write = self.write;
        Box::pin(async move {
            let room = current_tool_call().and_then(|call| call.room_id);
            let (root, _lease) =
                crate::sync::blocking(|| access.scope(room.as_ref().map(|r| r.as_str()), write))
                    .map_err(ToolError::refused)?;
            let tool = build(&root);
            let result = tool.handler(name.clone(), args).await;
            match result {
                Err(ToolError::Refused(reason))
                    if reason.contains("outside the workspace root") =>
                {
                    let mode = if write { "read/write" } else { "read" };
                    Err(ToolError::refused(format!(
                        "{name}: {reason}. Use /access to grant {mode} access to the folder."
                    )))
                }
                result => result,
            }
        })
    }
}
