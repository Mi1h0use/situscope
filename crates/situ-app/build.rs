fn main() {
    // A fixed dark widget style so the window looks the same on every OS.
    let config = slint_build::CompilerConfiguration::new().with_style("fluent-dark".into());
    slint_build::compile_with_config("ui/main.slint", config).expect("compile ui/main.slint");
}
