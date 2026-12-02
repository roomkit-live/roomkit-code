//! Desktop distribution of RoomKit Code. Both frontends share one application.

fn main() -> std::process::ExitCode {
    roomkit_code::run_with_workspace(|client, observer, tools, history, remove| {
        roomkit_gui::run_with_workspace("RoomKit Code", client, observer, tools, history, remove)
    })
}
