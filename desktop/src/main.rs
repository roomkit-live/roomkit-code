//! Desktop distribution of RoomKit Code. Both frontends share one application.

fn main() -> std::process::ExitCode {
    roomkit_code::run(Some(|client, observer, tools| {
        roomkit_gui::run("RoomKit Code", client, observer, tools)
    }))
}
