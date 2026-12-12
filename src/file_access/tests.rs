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
        fs::create_dir(base.join("tmp")).unwrap();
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
        Arc::new(
            FileAccess::with_temp(
                &self.project,
                &self.state,
                &self.state,
                &self._temp.path().join("tmp"),
            )
            .unwrap(),
        )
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
    let first = access.scratch("first", true).path(false);
    let other = access.scratch("other", true).path(false);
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

#[test]
fn temporary_scratch_is_private_even_with_a_grant_to_its_parent_and_recovers_after_cleanup() {
    use std::os::unix::fs::PermissionsExt;
    let f = Fixture::new();
    let access = f.access();
    let temp = f._temp.path().join("tmp");
    access
        .add("one", temp.to_str().unwrap(), true, false)
        .unwrap();
    access.enable("one", true).unwrap();
    access.enable("two", true).unwrap();
    let scratch = access.scratch("one", true);
    let other = access.scratch("two", true).path(false);
    assert_eq!(
        scratch.path(false).parent().unwrap(),
        temp.join("roomkit-code")
    );
    for path in [temp.join("roomkit-code"), scratch.path(false)] {
        assert_eq!(
            fs::metadata(path).unwrap().permissions().mode() & 0o777,
            0o700
        );
    }
    assert!(
        access
            .add("three", other.to_str().unwrap(), true, false)
            .is_err()
    );
    let workspace = || {
        let (scope, _) = access.scope(Some("one"), true).unwrap();
        roomkit_tools_core::WorkspaceRoot::new(f.project.clone(), &f.project)
            .scoped(&scope.roots, &scope.excluded)
    };
    let allowed = |path: &Path| workspace().join(path.to_str().unwrap()).is_ok();
    assert!(allowed(&temp.join("notes")));
    assert!(allowed(&scratch.path(false)));
    assert!(!allowed(&other));
    access.enable("one", false).unwrap();
    assert!(!allowed(&scratch.path(false)));
    access.enable("one", true).unwrap();
    fs::remove_dir_all(temp.join("roomkit-code")).unwrap();
    assert!(allowed(&scratch.path(false)));
    assert!(scratch.path(false).is_dir());
    assert!(!other.exists());

    let second_state = f.external.join("state");
    fs::create_dir(&second_state).unwrap();
    let second = FileAccess::with_temp(&f.project, &second_state, &second_state, &temp).unwrap();
    second.enable("one", true).unwrap();
    assert_ne!(scratch.path(false), second.scratch("one", true).path(false));
}

#[test]
fn nonempty_legacy_scratchpads_keep_their_files_and_location() {
    let f = Fixture::new();
    let access = f.access();
    fs::write(f.state.join("file-access.json"), r#"{"project":{},"rooms":{"enabled":{"folders":{},"scratch":true},"disabled":{"folders":{},"scratch":false}}}"#).unwrap();
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(
        f.state.join("file-access.json"),
        fs::Permissions::from_mode(0o600),
    )
    .unwrap();
    for room in ["enabled", "disabled"] {
        let scratch = access.scratch(room, false);
        scratch.open(true).unwrap();
        let file = scratch.path(false).join("note");
        fs::write(&file, "keep").unwrap();
        access.enable(room, true).unwrap();
        let (scope, lease) = access.scope(Some(room), true).unwrap();
        assert_eq!(scope.roots, [(scratch.path(true), scratch.path(false))]);
        assert_eq!(fs::read_to_string(&file).unwrap(), "keep");
        drop(lease);
        access.erase(room).unwrap();
        assert!(!file.exists());
    }
    assert!(!access.temp_display.exists());
}

#[test]
fn activating_or_resuming_an_empty_legacy_scratchpad_uses_the_same_temporary_path_everywhere() {
    let f = Fixture::new();
    let access = f.access();
    for room in ["disabled", "resumed"] {
        let legacy = access.scratch(room, false);
        legacy.open(true).unwrap();
        let enabled = room == "resumed";
        let mut settings = access.settings().unwrap();
        let mut next = settings.value.clone();
        next.rooms.entry(room.into()).or_default().scratch = enabled;
        settings.save(next).unwrap();
        let action = if enabled { "list" } else { "enable" };
        let Event::Panel { panel, .. } = access.invoke(room, action).unwrap() else {
            panic!("expected access settings")
        };
        let temp = access.scratch(room, true);
        assert!(panel.body.contains(temp.path(false).to_str().unwrap()));
        assert!(!legacy.path(false).exists());
        assert!(temp.path(false).is_dir());
        assert!(
            f.access()
                .note(room)
                .contains(temp.path(false).to_str().unwrap())
        );
        let (scope, _) = access.scope(Some(room), true).unwrap();
        assert_eq!(scope.roots, [(temp.path(true), temp.path(false))]);
    }
}

#[test]
fn an_active_tool_keeps_its_legacy_scratchpad_until_it_finishes() {
    let f = Fixture::new();
    let access = f.access();
    let legacy = access.scratch("busy", false);
    let lease = FileLease::shared(legacy.open(true).unwrap()).unwrap();
    access.enable("busy", true).unwrap();
    assert!(!access.settings().unwrap().value.rooms["busy"].temporary_scratch);
    assert!(legacy.path(false).is_dir());
    drop(lease);
    access.invoke("busy", "list").unwrap();
    assert!(access.settings().unwrap().value.rooms["busy"].temporary_scratch);
    assert!(!legacy.path(false).exists());
}

#[test]
fn unsafe_temporary_storage_is_refused_without_touching_its_contents() {
    use std::os::unix::fs::PermissionsExt;
    let f = Fixture::new();
    let access = f.access();
    let base = &access.temp_display;
    let legacy = access.scratch("one", false);
    legacy.open(true).unwrap();
    symlink(&f.external, base).unwrap();
    assert!(access.enable("one", true).is_err());
    assert_eq!(fs::read_dir(&f.external).unwrap().count(), 0);
    assert!(legacy.path(false).is_dir());
    fs::remove_file(base).unwrap();
    fs::create_dir(base).unwrap();
    fs::set_permissions(base, fs::Permissions::from_mode(0o777)).unwrap();
    assert!(access.enable("one", true).unwrap_err().contains("0700"));
    assert_eq!(fs::read_dir(base).unwrap().count(), 0);
    access.erase("unrelated").unwrap();
}

use roomkit_tui::protocol::Event;

#[tokio::test]
async fn copy_accepts_a_read_only_source_and_requires_a_writable_destination() {
    let f = Fixture::new();
    let access = f.access();
    let file = f.external.join("original.txt");
    fs::write(&file, "source").unwrap();
    access
        .add("first", f.external.to_str().unwrap(), false, false)
        .unwrap();
    let base = Workspace::new(&f.project).await.unwrap();
    let copy = access.tool(true, move |scope| {
        Arc::new(roomkit_tools_roomkit::Copy::new(
            roomkit_tools_fs::CopyTool::from_workspace(base.scoped(&scope.roots, &scope.excluded))
                .with_source_workspace(&base.scoped(&scope.readable, &scope.excluded)),
        ))
    });
    let import = |room| {
        crate::testing::call(
            &copy,
            room,
            "agent",
            "copy",
            json!({"source":file,"destination":"imported.txt"}),
        )
    };
    assert!(import("second").await.is_err());
    import("first").await.unwrap();
    assert_eq!(
        fs::read_to_string(f.project.join("imported.txt")).unwrap(),
        "source"
    );
    let outside = f.external.join("other");
    let response = crate::testing::call(
        &copy,
        "first",
        "agent",
        "copy",
        json!({"source":"imported.txt","destination":outside}),
    )
    .await;
    assert!(response.is_err() && !outside.exists());
    access.restrict("first", true).unwrap();
    fs::remove_file(f.project.join("imported.txt")).unwrap();
    assert!(import("first").await.is_err());
}
