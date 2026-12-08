fn main() {
    // `std-widgets` is not used: the widget kit is ours (U4). The catalogue is generated from the
    // message tables of `src/i18n` by `npm run i18n:po`. Debug builds keep the debug info the tests
    // need to find elements.
    let config = slint_build::CompilerConfiguration::new()
        .with_bundled_translations("translations")
        .with_debug_info(std::env::var("PROFILE").is_ok_and(|profile| profile == "debug"));
    slint_build::compile_with_config("ui/app.slint", config).expect("the Slint UI compiles");
}
