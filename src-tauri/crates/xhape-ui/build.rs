fn main() {
    // `std-widgets` is not used: the widget kit is ours (U4).
    slint_build::compile("ui/app.slint").expect("the Slint UI compiles");
}
