fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        println!("cargo:rerun-if-changed=windows-icon.rc");
        println!("cargo:rerun-if-changed=../../icons/icon.ico");
        embed_resource::compile_for("windows-icon.rc", ["xhape"], embed_resource::NONE)
            .manifest_required()
            .expect("embed the Xhape icon in xhape.exe");
    }

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("linux") {
        // Where the deb and the rpm put FFmpeg. As RPATH, not RUNPATH: it also serves the libraries of
        // FFmpeg that only others of it need.
        println!("cargo:rustc-link-arg-bins=-Wl,--disable-new-dtags,-rpath,$ORIGIN/../lib/xhape");
        // The folders of this script come first: another library's may have the FFmpeg of the system.
        println!("cargo:rerun-if-env-changed=FFMPEG_DIR");
        if let Ok(ffmpeg) = std::env::var("FFMPEG_DIR") {
            println!("cargo:rustc-link-search=native={ffmpeg}/lib");
        }
    }

    // The widget kit is ours (U4). The Spanish catalogue is written by hand; `scripts/slint-i18n.test.mjs`
    // keeps it in step with the `@tr` messages of `ui/`.
    // Debug builds keep the debug info the tests need to find elements.
    let config = slint_build::CompilerConfiguration::new()
        .with_style("fluent-dark".into())
        .with_bundled_translations("translations")
        .with_debug_info(std::env::var("PROFILE").is_ok_and(|profile| profile == "debug"));
    slint_build::compile_with_config("ui/app.slint", config).expect("the Slint UI compiles");
}
