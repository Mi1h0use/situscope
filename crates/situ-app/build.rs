fn main() {
    // A fixed dark widget style so the window looks the same on every OS.
    let config = slint_build::CompilerConfiguration::new().with_style("fluent-dark".into());
    slint_build::compile_with_config("ui/main.slint", config).expect("compile ui/main.slint");

    // Version information shown in the file's Properties on Windows. The
    // version numbers come from the workspace version in Cargo.toml.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set("ProductName", "Situscope")
            .set("CompanyName", "Situscope contributors")
            .set("LegalCopyright", "github.com/Mi1h0use/situscope")
            .set("FileDescription", "Situscope display")
            .set("InternalName", "situscope")
            .set("OriginalFilename", "situscope.exe");
        // When there is an icon: res.set_icon("assets/situscope.ico");
        res.compile().expect("embed Windows version resource");
    }
}
