fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let svg_path = "../../../brand/forest/menu-bar-template.svg";
    let tree =
        resvg::usvg::Tree::from_data(&std::fs::read(svg_path)?, &resvg::usvg::Options::default())?;
    let mut pixmap = resvg::tiny_skia::Pixmap::new(44, 44).ok_or("tray raster")?;
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::from_scale(
            44.0 / tree.size().width(),
            44.0 / tree.size().height(),
        ),
        &mut pixmap.as_mut(),
    );
    std::fs::write(
        std::path::PathBuf::from(std::env::var_os("OUT_DIR").ok_or("OUT_DIR")?).join("tray.rgba"),
        pixmap.data(),
    )?;
    println!("cargo:rerun-if-changed={svg_path}");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        cc::Build::new()
            .file("native/privacy.m")
            .file("native/shell.m")
            .file("native/library_portability.m")
            .file("native/capabilities_picker.m")
            .file("native/diagnostics.m")
            .file("native/image_capture.m")
            .file("native/ocr.m")
            .file("native/invocation.m")
            .file("native/services.m")
            .flag("-fobjc-arc")
            .flag("-fblocks")
            .compile("jargon_privacy");
        println!("cargo:rustc-link-lib=framework=AppKit");
        println!("cargo:rustc-link-lib=framework=AVFoundation");
        println!("cargo:rustc-link-lib=framework=ServiceManagement");
        println!("cargo:rustc-link-lib=framework=QuartzCore");
        println!("cargo:rustc-link-lib=framework=Symbols");
        println!("cargo:rustc-link-lib=framework=CoreGraphics");
        println!("cargo:rustc-link-lib=framework=ScreenCaptureKit");
        println!("cargo:rustc-link-lib=framework=Vision");
        println!("cargo:rerun-if-changed=native/ocr.m");
        println!("cargo:rerun-if-changed=native/invocation.m");
        println!("cargo:rerun-if-changed=native/services.m");
        println!("cargo:rustc-link-lib=framework=ApplicationServices");
        // Keyboard layout keycaps (TIS / UCKeyTranslate) for shortcut labels.
        println!("cargo:rustc-link-lib=framework=Carbon");
        println!("cargo:rerun-if-changed=native/image_capture.m");
        println!("cargo:rustc-link-lib=framework=UniformTypeIdentifiers");
        println!("cargo:rerun-if-changed=native/library_portability.m");
        println!("cargo:rerun-if-changed=native/capabilities_picker.m");
        println!("cargo:rerun-if-changed=native/diagnostics.m");
        println!("cargo:rerun-if-changed=native/shell.m");
        println!("cargo:rerun-if-changed=native/privacy.m");
    }
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(
        tauri_build::AppManifest::new().commands(&[
            "practice_ipc",
            "dry_run_available",
            "dry_run_compile",
            "dictation_ipc",
            "input_devices",
            "speech_ipc",
            "setup_permission_status",
            "setup_request_permission",
            "setup_relaunch",
            "settings_ipc",
            "library_ipc",
            "phrase_ipc",
            "insertion_ipc",
            "composition_ipc",
            "direct_ipc",
            "anthropic_ipc",
            "chatgpt_ipc",
            "local_cli_ipc",
            "router_ipc",
            "diagnostics_ipc",
            "reply_ipc",
            "screenshot_ipc",
            "ocr_ipc",
            "invocation_ipc",
            "update_recovery_ipc",
            "model_availability_ipc",
            "preparation_ipc",
            "window_ipc",
            "history_ipc",
            "bundled_ipc",
            "meaning_ipc",
            "recognition_ipc",
            "selection_ipc",
            "profile_ipc",
            "capability_registry_ipc",
            "portability_ipc",
            "shell_status",
            "shortcut_capture",
            "dictation_insert_result",
        ]),
    ))?;
    Ok(())
}
