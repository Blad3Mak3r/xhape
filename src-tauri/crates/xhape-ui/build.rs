fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        println!("cargo:rerun-if-changed=windows-icon.rc");
        println!("cargo:rerun-if-changed=../../icons/icon.ico");
        embed_resource::compile_for("windows-icon.rc", ["xhape-slint"], embed_resource::NONE)
            .manifest_required()
            .expect("embed the Xhape icon in xhape-slint.exe");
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
