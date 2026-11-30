fn main() {
    println!("cargo:rerun-if-changed=native/window_context.m");
    println!("cargo:rerun-if-changed=native/insertion.m");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        let mut build = cc::Build::new();
        build
            .file("native/insertion.m")
            .file("native/window_context.m")
            .flag("-fobjc-arc")
            .flag("-fblocks");
        if std::env::var_os("CARGO_FEATURE_NATIVE_FIXTURE").is_some() {
            build.define("JARGON_INSERTION_FIXTURE", None);
        }
        build.compile("jargon_insertion");
        for framework in ["AppKit", "ApplicationServices", "CoreGraphics", "Carbon"] {
            println!("cargo:rustc-link-lib=framework={framework}");
        }
    }
}
