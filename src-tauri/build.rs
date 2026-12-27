fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").unwrap() == "macos" {
        println!("cargo:rerun-if-changed=src/camera.m");
        cc::Build::new()
            .file("src/camera.m")
            .flag("-fobjc-arc")
            .flag("-fblocks")
            .compile("camera");
        println!("cargo:rustc-link-lib=framework=ImageCaptureCore");
        println!("cargo:rustc-link-lib=framework=Foundation");
    }
    tauri_build::build()
}
