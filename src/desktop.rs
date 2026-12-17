//! Optional native view entry points. Reads of the project catalogue never occupy
//! the engine's command channel, which also carries live permission decisions.

mod removal;
pub(crate) mod timeline;
pub(crate) use removal::for_app as history_removal;

use crate::application::Application;
use roomkit_tui::{Client, SessionObserver, protocol::Choice};
use std::{
    io,
    path::Path,
    sync::{Arc, mpsc},
};

/// Application-owned presentations shared by the terminal and native views.
pub type ToolPresentations =
    std::collections::BTreeMap<&'static str, Box<dyn roomkit_tui::render::ToolRenderer>>;

/// Native frontend entry point, called on the main thread.
pub type DesktopView = fn(Client, SessionObserver, ToolPresentations) -> io::Result<()>;

/// Starts a read of the project's conversations, including the displayed room when available.
pub type HistoryLoader = Box<dyn Fn(&str) -> mpsc::Receiver<Result<Vec<Choice>, String>> + Send>;

/// Native frontend that also displays the project's conversation catalogue.
pub type DesktopHistoryView =
    fn(Client, SessionObserver, ToolPresentations, HistoryLoader) -> io::Result<()>;

/// Explicit confirmation and the result of a single project-scoped deletion.
pub type RemovalTicket = (Box<dyn FnOnce() + Send>, mpsc::Receiver<Result<(), String>>);
/// Prepare a deletion. Dropping the confirmation cancels it.
pub type HistoryRemoval = Box<dyn Fn(&str) -> RemovalTicket + Send>;
/// Native frontend with a searchable and editable conversation catalogue.
pub type DesktopWorkspaceView =
    fn(Client, SessionObserver, ToolPresentations, HistoryLoader, HistoryRemoval) -> io::Result<()>;

/// Poll for changed project paths. An empty batch invalidates all open files.
/// No batch means no new changes. Keeping the poller enables project file links.
pub type FileUpdates = Box<dyn FnMut() -> Option<Vec<String>>>;

/// Native frontend that can also browse the resolved project directory.
pub type DesktopProjectView = fn(
    &Path,
    FileUpdates,
    Client,
    SessionObserver,
    ToolPresentations,
    HistoryLoader,
    HistoryRemoval,
) -> io::Result<()>;

#[derive(Clone, Copy)]
pub(crate) enum Desktop {
    View(DesktopView),
    History(DesktopHistoryView),
    Workspace(DesktopWorkspaceView),
    Project(DesktopProjectView),
}

impl Desktop {
    pub fn show(
        self,
        app: &Application,
        workspace: &Path,
        client: Client,
        observer: SessionObserver,
    ) -> io::Result<()> {
        let tools = crate::tool_views::desktop(workspace);
        let client = client
            .with_image_reader(app.profiles.images.clone())
            .with_timeline_reader(timeline::for_app(app));
        match self {
            Self::Project(view) => {
                let removal = history_removal(app, workspace, observer.clone());
                view(
                    workspace,
                    app.profiles.resources.files.file_updates(),
                    client,
                    observer,
                    tools,
                    history_loader(app, workspace),
                    removal,
                )
            }
            Self::Workspace(view) => {
                let removal = history_removal(app, workspace, observer.clone());
                view(
                    client,
                    observer,
                    tools,
                    history_loader(app, workspace),
                    removal,
                )
            }
            Self::View(view) => view(client, observer, tools),
            Self::History(view) => view(client, observer, tools, history_loader(app, workspace)),
        }
    }
}

fn history_loader(app: &Application, workspace: &Path) -> HistoryLoader {
    let sessions = Arc::new(app.router(workspace));
    let scope = app.view.clone();
    let runtime = tokio::runtime::Handle::current();
    Box::new(move |room| {
        let (tx, rx) = mpsc::sync_channel(1);
        let mut current = scope.clone();
        let Ok(room) = roomkit::model::RoomId::new(room) else {
            let _ = tx.send(Err("Invalid conversation identity".into()));
            return rx;
        };
        current.room = room;
        let sessions = sessions.clone();
        runtime.spawn(async move {
            let _ = tx.send(sessions.history_choices(&current).await);
        });
        rx
    })
}
