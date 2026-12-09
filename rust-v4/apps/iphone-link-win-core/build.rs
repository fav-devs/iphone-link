fn main() {
    // The Windows app's sources (compiled here by path) leave out their Slint
    // and DirectComposition parts under this cfg.
    println!("cargo::rustc-check-cfg=cfg(winui_host)");
    println!("cargo::rustc-cfg=winui_host");
}
