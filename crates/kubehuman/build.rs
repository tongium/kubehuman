//! Embeds a minimal Info.plist in the macOS binary, so an unbundled build
//! (`cargo run`, `target/release/kubehuman`) shows "KubeHuman" in the menu bar,
//! Dock and ⌘-Tab instead of the executable's name. The `.app` keeps its own.

fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return;
    }
    let version = std::env::var("CARGO_PKG_VERSION").unwrap_or_default();
    let plist = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleName</key><string>KubeHuman</string>
    <key>CFBundleDisplayName</key><string>KubeHuman</string>
    <key>CFBundleIdentifier</key><string>io.github.tongium.kubehuman</string>
    <key>CFBundleShortVersionString</key><string>{version}</string>
    <key>CFBundleVersion</key><string>{version}</string>
</dict>
</plist>
"#
    );
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("Info.plist");
    std::fs::write(&out, plist).unwrap();
    println!(
        "cargo:rustc-link-arg-bins=-Wl,-sectcreate,__TEXT,__info_plist,{}",
        out.display()
    );
    println!("cargo:rerun-if-changed=build.rs");
}
