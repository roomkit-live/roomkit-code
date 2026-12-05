//! Desktop distribution of RoomKit Code. Both frontends share one application.

use roomkit_gui::ChoiceRole;

fn main() -> std::process::ExitCode {
    roomkit_code::run_with_workspace(|client, observer, tools, history, remove| {
        roomkit_gui::set_app_id("live.roomkit.Code");
        roomkit_gui::Workspace::new(history, remove)
            .with_choice_roles(profile_choice)
            .with_profile_editor(profile_editor)
            .with_agent_tools(roomkit_code::agent_profile_tools())
            .with_italic_messages(roomkit_code::is_session_correspondence)
            .run("RoomKit Code", client, observer, tools)
    })
}

fn profile_editor(command: &str, value: &str) -> Option<String> {
    let id = value.strip_prefix("open:")?;
    match (command, id) {
        (_, "") => None,
        ("agents", _) => Some(format!("edit:{id}")),
        ("providers", _) => Some(format!("configure:{id}")),
        _ => None,
    }
}

// Profile action values belong to RoomKit Code. The generic window only knows their visual role.
fn profile_choice(command: &str, value: &str, selected_agent: &str) -> ChoiceRole {
    if !matches!(command, "agents" | "providers") {
        return ChoiceRole::Plain;
    }
    let (action, id) = value.split_once(':').unwrap_or((value, ""));
    match (command, action) {
        ("agents", "new") if id.is_empty() => ChoiceRole::Create,
        ("providers", "add") => ChoiceRole::Create,
        (_, "open") => ChoiceRole::Configured {
            active: command == "agents" && id == selected_agent,
        },
        (_, "edit") => ChoiceRole::Edit,
        ("agents", "models") | ("providers", "test") => ChoiceRole::Models,
        ("agents", "select") => ChoiceRole::Select,
        ("agents", "new" | "use-model") | ("providers", "model" | "typed") => ChoiceRole::Option,
        (_, "delete" | "confirm-delete") => ChoiceRole::Destructive,
        _ => ChoiceRole::Plain,
    }
}
