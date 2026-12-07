use super::*;
use roomkit_tui_engine::CommandResult;

pub(super) fn install(root: &std::path::Path, body: &str) {
    let skill = root.join(".agents/skills/project-review");
    std::fs::create_dir_all(skill.join("references")).unwrap();
    std::fs::write(
        skill.join("SKILL.md"),
        format!("---\nname: project-review\ndescription: Review project structure\n---\n{body}\n"),
    )
    .unwrap();
    std::fs::write(
        skill.join("references/checklist.md"),
        "REFERENCE-CHECKLIST: inspect public entry points.",
    )
    .unwrap();
}

async fn command(app: &Application, arguments: &str) -> std::result::Result<CommandResult, String> {
    app.profiles
        .skills(&app.kit, app.view.clone(), arguments)
        .await
}

fn system(request: &Value) -> String {
    request["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|m| m["role"] == "system")
        .map(|m| m["content"].as_str().unwrap_or_default())
        .collect::<Vec<_>>()
        .join("\n")
}

#[tokio::test]
async fn first_skill_creation_has_host_locations_before_discovery_and_enablement() {
    let root = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let state_dir = state.path().join("custom state");
    let path = ".agents/skills/project-review/SKILL.md";
    let body = "---\nname: project-review\ndescription: Review project structure\n---\nNEW-SKILL-INSTRUCTIONS\n";
    let mock = Mock::start(vec![("write", json!({"path":path,"content":body}))]).await;
    let mut settings = settings(root.path(), &state_dir, &mock.base_url);
    settings.mode = crate::permissions::Mode::Yolo;
    let app = Application::open(&settings, String::new()).await.unwrap();
    turn_operation(&app, "create-first-skill").await;
    let first = mock.requests.lock().unwrap().first().unwrap().clone();
    let prompt = system(&first);
    let roots = [
        state_dir.join("skills"),
        settings.workspace.join(".agents/skills"),
        settings.workspace.join(".roomkit/skills"),
    ];
    let CommandResult::Events(events) = command(&app, "locations").await.unwrap() else {
        panic!("Expected discovery information")
    };
    let panel = events
        .iter()
        .find_map(|event| match event {
            Event::Panel { panel, .. } => Some(panel),
            _ => None,
        })
        .unwrap();
    // The model and UI see the actual configured roots, even with an empty catalogue.
    for directory in roots {
        assert!(prompt.contains(&json!(directory.to_string_lossy()).to_string()));
        assert!(panel.body.contains(directory.to_str().unwrap()));
    }
    assert!(prompt.contains(".agents/skills/<name>/SKILL.md"));
    assert!(prompt.contains("/skills reload"));
    assert!(!prompt.contains("NEW-SKILL-INSTRUCTIONS"));
    assert!(
        !first["tools"]
            .as_array()
            .unwrap()
            .iter()
            .any(|tool| tool["function"]["name"] == "activate_skill")
    );
    assert_eq!(
        std::fs::read_to_string(root.path().join(path)).unwrap(),
        body
    );
    // Creating the file neither refreshes the catalogue nor grants availability.
    assert!(!format!("{:?}", command(&app, "list").await.unwrap()).contains("project-review"));
    let CommandResult::Events(events) = command(&app, "reload").await.unwrap() else {
        panic!("Reload must show the newly discovered skills in the open catalogue")
    };
    let [Event::Choices { title, choices, .. }] = events.as_slice() else {
        panic!("Expected the refreshed catalogue")
    };
    assert!(title.contains("1 discovered · Reloaded"));
    let row = choices
        .iter()
        .find(|c| c.value == "open:project-review")
        .unwrap();
    let setting = row.setting.as_ref().unwrap();
    assert_eq!(setting.checked, Some(false));
    assert!(command(&app, "use project-review").await.is_err());
    let CommandResult::Events(events) = command(&app, setting.switch_action.as_deref().unwrap())
        .await
        .unwrap()
    else {
        panic!("Enabling a skill from the catalogue must keep the catalogue open")
    };
    let [Event::Choices { choices, .. }] = events.as_slice() else {
        panic!("Expected choices")
    };
    let row = choices
        .iter()
        .find(|c| c.value == "open:project-review")
        .unwrap();
    assert_eq!(row.setting.as_ref().unwrap().checked, Some(true));
    assert!(
        app.profiles
            .tools("code")
            .await
            .iter()
            .any(|tool| tool.name == "activate_skill")
    );
    app.close().await.unwrap();
}

#[tokio::test]
async fn skills_are_opt_in_progressive_and_resume_for_the_same_agent() {
    let root = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    install(
        root.path(),
        "PRIVATE-SKILL-BODY: read references/checklist.md before your review.",
    );
    let mock = Mock::start(vec![
        ("activate_skill", json!({"name":"project-review"})),
        (
            "read_skill_reference",
            json!({"skill_name":"project-review","filename":"checklist.md"}),
        ),
    ])
    .await;
    let settings = settings(root.path(), state.path(), &mock.base_url);
    let mut app = Application::open(&settings, String::new()).await.unwrap();
    assert!(
        !app.profiles
            .tools("code")
            .await
            .iter()
            .any(|t| t.name == "activate_skill")
    );
    assert!(command(&app, "use project-review").await.is_err());
    let listing = format!("{:?}", command(&app, "list").await.unwrap());
    assert!(listing.contains("project-review · disabled"));
    assert!(!listing.contains("PRIVATE-SKILL-BODY"));
    command(&app, "enable project-review").await.unwrap();
    let prepared = command(
        &app,
        "use project-review Inspect https://example.test/api:version",
    )
    .await
    .unwrap();
    assert!(
        matches!(prepared, CommandResult::Submit(text) if text.contains("Inspect https://example.test/api:version"))
    );
    assert!(
        app.profiles
            .tools("code")
            .await
            .iter()
            .any(|t| t.name == "activate_skill")
    );
    let session = turn_operation(&app, "skills-first").await;
    assert!(session.snapshot().unwrap().items.iter().any(|item| matches!(item, Item::Tool { call: t, .. } if t.name == "activate_skill" && t.state == ToolState::Succeeded)));
    let requests = mock.requests.lock().unwrap().clone();
    // The breakdown counts the skills preamble, manifest and tools as sent.
    super::breakdown::fixed_parts_match(&app, &requests[0]).await;
    assert!(system(&requests[0]).contains("project-review"));
    assert!(!system(&requests[0]).contains("PRIVATE-SKILL-BODY"));
    assert!(requests[1].to_string().contains("PRIVATE-SKILL-BODY"));
    assert!(requests[2].to_string().contains("REFERENCE-CHECKLIST"));
    // Editing unrelated agent settings preserves its skill selection.
    edit_profile(&mut app, "agents", "edit:code", &[("label", "Reviewer")]).await;
    app.close().await.unwrap();
    drop(app);
    let mut app = Application::open(&settings, String::new()).await.unwrap();
    turn_operation(&app, "skills-resumed").await;
    assert!(system(mock.requests.lock().unwrap().last().unwrap()).contains("PRIVATE-SKILL-BODY"));
    // A different agent in the same room does not inherit this catalogue.
    let provider = saved_provider_id(&settings);
    edit_profile(
        &mut app,
        "agents",
        "add",
        &[
            ("id", "observer"),
            ("provider", &provider),
            ("model", "fixture-model"),
        ],
    )
    .await;
    turn_operation(&app, "observer").await;
    let request = mock.requests.lock().unwrap().last().unwrap().clone();
    assert!(!system(&request).contains("PRIVATE-SKILL-BODY"));
    assert!(
        !request["tools"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["function"]["name"] == "activate_skill")
    );
    app.close().await.unwrap();
}

/// A skill whose frontmatter adds `extra` lines, in the project's root.
fn install_declaring(root: &std::path::Path, name: &str, extra: &str) {
    let skill = root.join(".agents/skills").join(name);
    std::fs::create_dir_all(&skill).unwrap();
    std::fs::write(
        skill.join("SKILL.md"),
        format!("---\nname: {name}\ndescription: Fixture skill\n{extra}\n---\nBODY-OF-{name}\n"),
    )
    .unwrap();
}

fn declares(request: &Value, tool: &str) -> bool {
    request["tools"]
        .as_array()
        .unwrap()
        .iter()
        .any(|t| t["function"]["name"] == tool)
}

/// The engine reads `allowed_tools` and `requires`: a skill gating `write`
/// keeps it from the model until it is activated, and one requiring a tool
/// the agent lacks cannot be activated.
#[tokio::test]
async fn a_skill_s_allowed_tools_open_on_activation_and_requires_refuses_a_missing_tool() {
    let root = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    install_declaring(root.path(), "guarded-writer", "allowed_tools: [write]");
    install_declaring(root.path(), "needs-browser", "requires: [browser_open]");
    let mock = Mock::start(vec![
        ("activate_skill", json!({"name":"needs-browser"})),
        ("activate_skill", json!({"name":"guarded-writer"})),
    ])
    .await;
    let settings = settings(root.path(), state.path(), &mock.base_url);
    let app = Application::open(&settings, String::new()).await.unwrap();
    let listing = format!("{:?}", command(&app, "list").await.unwrap());
    assert!(listing.contains("guarded-writer · disabled"), "{listing}");
    assert!(listing.contains("needs-browser · disabled"), "{listing}");
    command(&app, "enable guarded-writer").await.unwrap();
    command(&app, "enable needs-browser").await.unwrap();
    turn_operation(&app, "gated").await;
    let requests = mock.requests.lock().unwrap().clone();
    assert_eq!(requests.len(), 3);
    assert!(!declares(&requests[0], "write"));
    let refusal = requests[1]["messages"]
        .as_array()
        .unwrap()
        .iter()
        .rfind(|m| m["role"] == "tool")
        .unwrap()["content"]
        .to_string();
    assert!(refusal.contains("browser_open"), "{refusal}");
    assert!(!refusal.contains("BODY-OF-needs-browser"), "{refusal}");
    assert!(!declares(&requests[1], "write"));
    assert!(declares(&requests[2], "write"));
    app.close().await.unwrap();
}

#[tokio::test]
async fn reload_updates_instructions_and_missing_or_disabled_skills_leave_the_catalogue() {
    let root = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    install(root.path(), "VERSION-ONE");
    let mock = Mock::start(vec![("activate_skill", json!({"name":"project-review"}))]).await;
    let settings = settings(root.path(), state.path(), &mock.base_url);
    let app = Application::open(&settings, String::new()).await.unwrap();
    command(&app, "enable project-review").await.unwrap();
    turn_operation(&app, "activate").await;
    install(root.path(), "VERSION-TWO");
    command(&app, "reload").await.unwrap();
    turn_operation(&app, "updated").await;
    let prompt = system(mock.requests.lock().unwrap().last().unwrap());
    assert!(prompt.contains("VERSION-TWO") && !prompt.contains("VERSION-ONE"));
    command(&app, "disable project-review").await.unwrap();
    app.close().await.unwrap();
    drop(app);
    let app = Application::open(&settings, String::new()).await.unwrap();
    assert!(command(&app, "use project-review").await.is_err());
    turn_operation(&app, "disabled").await;
    assert!(!system(mock.requests.lock().unwrap().last().unwrap()).contains("VERSION-TWO"));
    command(&app, "enable project-review").await.unwrap();
    std::fs::remove_file(root.path().join(".agents/skills/project-review/SKILL.md")).unwrap();
    command(&app, "reload").await.unwrap();
    assert!(command(&app, "use project-review").await.is_err());
    assert!(
        !app.profiles
            .tools("code")
            .await
            .iter()
            .any(|t| t.name == "activate_skill")
    );
    app.close().await.unwrap();
}
