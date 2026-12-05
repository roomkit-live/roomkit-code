#[path = "../src/build/macos.rs"]
mod macos;

fn main() {
    macos::embed("../src/build/Info.plist");
}
