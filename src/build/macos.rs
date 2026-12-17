pub fn embed(relative: &str) {
    println!("cargo:rerun-if-changed={relative}");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        // Cargo runs the linker from the package root. Keep cached arguments
        // valid when a checkout moves with its target directory.
        for arg in ["-sectcreate", "__TEXT", "__info_plist", relative] {
            println!("cargo:rustc-link-arg-bin=roomkit-code=-Xlinker");
            println!("cargo:rustc-link-arg-bin=roomkit-code={arg}");
        }
    }
}
