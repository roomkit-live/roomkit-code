//! Embed the compilation target and explicit distribution build marker.
#[path = "src/build/macos.rs"]
mod macos;

fn main() {
    macos::embed("src/build/Info.plist");
    println!("cargo:rerun-if-env-changed=ROOMKIT_RELEASE_BUILD");
    println!(
        "cargo:rustc-env=ROOMKIT_BUILD_TARGET={}",
        std::env::var("TARGET").unwrap_or_default()
    );
    println!(
        "cargo:rustc-env=ROOMKIT_RELEASE_BUILD={}",
        std::env::var("ROOMKIT_RELEASE_BUILD").unwrap_or_else(|_| "0".into())
    );
}
