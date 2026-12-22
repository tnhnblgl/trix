fn main() {
    // The dark Fluent style, so the list's scrollbar matches the dark window.
    let config = slint_build::CompilerConfiguration::new().with_style("fluent-dark".into());
    slint_build::compile_with_config("ui/library.slint", config).expect("ui/library.slint compiles");
}
