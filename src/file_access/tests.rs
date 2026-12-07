#![expect(
    clippy::unwrap_used,
    clippy::panic,
    reason = "an invalid fixture or unexpected event must fail the test"
)]

use super::*;
use roomkit_tools_fs::{ReadTool, Workspace, WriteTool};
use serde_json::json;
use std::{fs, os::unix::fs::symlink, sync::Arc};

struct Fixture {
    _temp: tempfile::TempDir,
    project: PathBuf,
    external: PathBuf,
    state: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let base = temp.path().canonicalize().unwrap();
        let project = base.join("project");
        let state = project.join("private-state");
        let external = base.join("shared notes");
        for p in [&project, &external, &state] {
            fs::create_dir(p).unwrap();
        }
        Self {
            _temp: temp,
            project,
            external,
            state,
        }
    }

    fn access(&self) -> Arc<FileAccess> {
        Arc::new(FileAccess::new(&self.project, &self.state, &self.state).unwrap())
    }
}

#[tokio::test]
async fn the_same_tool_observes_grants_revocation_and_room_identity_on_every_call() {
    let f = Fixture::new();
    let access = f.access();
    let file = f.external.join("example.txt");
    fs::write(&file, "test").unwrap();
    let reader = ReadTool::new(&f.project).await.unwrap();
    let tool = access.tool(false, move |scope| {
        Arc::new(roomkit_tools_roomkit::Read::new(
            reader.scoped(&scope.roots, &scope.excluded),
        ))
    });
    let read = |room| crate::testing::call(&tool, room, "agent", "read", json!({ "path": file }));
    let refused = read("first").await.unwrap_err().to_string();
    assert!(refused.contains("/access") && refused.contains("example.txt"));
    access
        .add("first", f.external.to_str().unwrap(), false, false)
        .unwrap();
    assert!(read("first").await.is_ok());
    assert!(read("second").await.is_err());
    let writer = Workspace::new(&f.project).await.unwrap();
    let tool = access.tool(true, move |scope| {
        Arc::new(roomkit_tools_roomkit::Write::new(
            WriteTool::from_workspace(writer.scoped(&scope.roots, &scope.excluded)),
        ))
    });
    let path = f.external.join("created");
    let write = |room| {
        crate::testing::call(
            &tool,
            room,
            "agent",
            "write",
            json!({"path": path, "content": "saved"}),
        )
    };
    assert!(write("first").await.is_err());
    let grant_id = access.settings().unwrap().value.rooms["first"]
        .folders
        .keys()
        .next()
        .unwrap()
        .clone();
    f.access()
        .invoke("first", &format!("remove:{grant_id}"))
        .unwrap();
    assert!(read("first").await.is_err());
    f.access()
        .add("first", f.external.to_str().unwrap(), true, true)
        .unwrap();
    assert!(write("second").await.is_ok());
    f.access().restrict("first", true).unwrap();
    assert!(read("first").await.is_err());
    assert!(read("second").await.is_ok());
    assert_eq!(fs::read_to_string(path).unwrap(), "saved");
}

#[test]
fn scratch_survives_resume_and_deleting_the_room_only_removes_its_own_files() {
    let f = Fixture::new();
    let access = f.access();
    access.enable("first", true).unwrap();
    access.enable("other", true).unwrap();
    let first = access.scratch("first");
    let other = access.scratch("other");
    fs::write(first.join("note"), "keep until deletion").unwrap();
    fs::write(other.join("note"), "keep").unwrap();
    fs::write(f.external.join("note"), "keep").unwrap();
    symlink(&other, first.join("link")).unwrap();
    symlink(&f.external, first.join("outside")).unwrap();
    let access = f.access();
    assert!(access.note("first").contains(first.to_str().unwrap()));
    let granted = || {
        let (scope, _) = access.scope(Some("first"), true).unwrap();
        roomkit_tools_core::WorkspaceRoot::new(f.project.clone(), &f.project)
            .scoped(&scope.roots, &scope.excluded)
    };
    let grant = granted();
    assert!(grant.join(first.join("note").to_str().unwrap()).is_ok());
    assert!(grant.join(other.join("note").to_str().unwrap()).is_err());
    assert!(
        grant
            .resolve(&first.join("link/note"), "read", Path::canonicalize)
            .is_err()
    );
    assert!(grant.join("private-state/file-access.json").is_err());
    access.enable("first", false).unwrap();
    assert!(granted().join(first.to_str().unwrap()).is_err());
    assert!(first.join("note").exists());
    access.enable("first", true).unwrap();
    assert!(access.invoke("first", "empty:invalid").is_err());
    let Event::Panel { panel, .. } = access.invoke("first", "empty").unwrap() else {
        panic!("confirmation expected")
    };
    let token = &panel.actions[1].value;
    assert!(access.invoke("other", token).is_err());
    access.invoke("first", token).unwrap();
    assert_eq!(fs::read_dir(&first).unwrap().count(), 0);
    fs::write(first.join("again"), "another turn").unwrap();
    access.erase("first").unwrap();
    assert!(!first.exists());
    assert!(other.join("note").exists());
    assert!(f.external.join("note").exists());
    assert!(!access.settings().unwrap().value.rooms.contains_key("first"));
}

use roomkit_tui::protocol::Event;
