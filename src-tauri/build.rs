fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        println!("cargo:rerun-if-changed=src/macos_notify.m");
        println!("cargo:rerun-if-changed=src/macos_window.m");
        #[cfg(target_os = "macos")]
        {
            cc::Build::new()
                .file("src/macos_notify.m")
                .file("src/macos_window.m")
                .flag("-fobjc-arc")
                .compile("weslack_macos_notify");
            println!("cargo:rustc-link-lib=framework=UserNotifications");
            println!("cargo:rustc-link-lib=framework=CoreGraphics");
            println!("cargo:rustc-link-lib=framework=AppKit");
        }
    }
    tauri_build::build()
}
