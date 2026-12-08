//! Compiles the Windows app's window (`../iphone-link-desktop/ui/main_window.slint`)
//! for macOS builds. The Mac sets its `host-video` property, which draws the
//! video as a Slint Image and takes input on it. Other targets only build the
//! pure-logic stub, so nothing is compiled there.

fn main() {
    println!("cargo:rerun-if-changed=../iphone-link-desktop/ui/main_window.slint");
    println!("cargo:rerun-if-changed=../iphone-link-desktop/ui/icons.slint");
    println!("cargo:rerun-if-changed=../iphone-link-desktop/ui/theme.slint");
    println!("cargo:rerun-if-changed=../iphone-link-desktop/ui/assets/logo.png");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return;
    }
    slint_build::compile("../iphone-link-desktop/ui/main_window.slint").expect("compile main_window.slint");
}
