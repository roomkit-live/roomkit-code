use std::path::Path;

pub fn embed(relative: &str) {
    println!("cargo:rerun-if-changed={relative}");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        let plist = Path::new(env!("CARGO_MANIFEST_DIR")).join(relative);
        for arg in [
            "-sectcreate",
            "__TEXT",
            "__info_plist",
            &plist.display().to_string(),
        ] {
            println!("cargo:rustc-link-arg-bin=roomkit-code=-Xlinker");
            println!("cargo:rustc-link-arg-bin=roomkit-code={arg}");
        }
    }
}
