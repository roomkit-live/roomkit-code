//! Desktop distribution of RoomKit Code. Both frontends share one application.

fn main() -> std::process::ExitCode {
    roomkit_code::run_with_history(|client, observer, tools, history| {
        roomkit_gui::run_with_history("RoomKit Code", client, observer, tools, history)
    })
}
