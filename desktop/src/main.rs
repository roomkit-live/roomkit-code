//! Desktop distribution of RoomKit Code. Both frontends share one application.

mod projects;

use roomkit_gui::{ChoiceRole, ProfileAction, rune::MessageDialog};

const APP_ID: &str = "live.roomkit.Code";

fn main() -> std::process::ExitCode {
    if let Some(choice) = roomkit_code::ProjectChoice::requested() {
        return projects::choose(choice);
    }
    roomkit_code::run_with_project(
        |workspace, updates, client, observer, tools, history, remove| {
            roomkit_gui::set_app_id(APP_ID);
            roomkit_gui::Workspace::new(history, remove)
                .with_conversation_tabs()
                .with_file_explorer(workspace)
                .with_menu_on_startup()
                .with_permission_review(permission_review)
                .with_file_updates(updates)
                .with_file_links(|command, argument| {
                    if command == "files" {
                        argument.strip_prefix("open:").map(str::to_owned)
                    } else {
                        None
                    }
                })
                .with_folder_field("access", "path")
                .with_removal_note(
                    "Any files in this conversation’s scratchpad will also be permanently deleted.",
                )
                .with_task_rooms()
                .with_choice_roles(profile_choice)
                .with_profile_editor(profile_editor)
                .with_profile_actions(profile_actions)
                .with_agent_model_search(|form| format!("profile-models {form}"))
                .with_agent_tools(roomkit_code::agent_profile_tools())
                .with_italic_messages(roomkit_code::is_session_correspondence)
                .run("RoomKit Code", client, observer, tools)
        },
        alert,
    )
}

/// Tell an error to a person who has no terminal to read it in.
fn alert(error: &str) {
    MessageDialog::error(error).title("RoomKit Code").show();
}

fn permission_review<'a>(
    title: &'a str,
    detail: &'a str,
) -> Option<roomkit_gui::PermissionReview<'a>> {
    let parts = roomkit_code::permission_sections(title, detail)?;
    Some(roomkit_gui::PermissionReview {
        title: if parts.shell {
            "Run a terminal command?"
        } else {
            title
        },
        minutes: parts.minutes,
        reason: parts.reason,
        impact: parts.impact,
        label: if parts.shell {
            "Shell command"
        } else {
            "Action details"
        },
        operation: parts.operation,
        is_command: parts.shell,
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

fn profile_actions(command: &str, value: &str) -> Vec<ProfileAction> {
    let Some(id) = value.strip_prefix("open:").filter(|id| !id.is_empty()) else {
        return Vec::new();
    };
    let primary = match command {
        "agents" => ProfileAction::Activate(format!("select:{id}")),
        "providers" => ProfileAction::Models(format!("test:{id}")),
        _ => return Vec::new(),
    };
    vec![primary, ProfileAction::Remove(format!("delete:{id}"))]
}

// Profile action values belong to RoomKit Code. The generic window only knows their visual role.
fn profile_choice(command: &str, value: &str, selected_agent: &str) -> ChoiceRole {
    if !matches!(command, "agents" | "providers") {
        return ChoiceRole::Plain;
    }
    let (action, id) = value.split_once(':').unwrap_or((value, ""));
    match (command, action) {
        ("agents", "new") if id.is_empty() => ChoiceRole::Create,
        ("providers", "add-local") => ChoiceRole::LocalRuntime,
        ("providers", "hardware") => ChoiceRole::DeviceHardware,
        ("providers", "add" | "add-api") => ChoiceRole::Create,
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
