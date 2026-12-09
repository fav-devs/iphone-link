fn main() {
    // Set by iphone-link-win-core, which builds these sources for the WinUI app.
    println!("cargo::rustc-check-cfg=cfg(winui_host)");
    println!("cargo:rerun-if-changed=ui/main_window.slint");
    println!("cargo:rerun-if-changed=ui/icons.slint");
    println!("cargo:rerun-if-changed=ui/theme.slint");
    println!("cargo:rerun-if-changed=ui/assets/logo.png");
    slint_build::compile("ui/main_window.slint").expect("Failed to compile ui/main_window.slint");
}
