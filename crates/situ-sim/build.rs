fn main() {
    // Version information shown in the file's Properties on Windows. The
    // version numbers come from the workspace version in Cargo.toml.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set("ProductName", "Situscope")
            .set("CompanyName", "Situscope contributors")
            .set("LegalCopyright", "github.com/Mi1h0use/situscope")
            .set("FileDescription", "Situscope traffic simulator")
            .set("InternalName", "situ-sim")
            .set("OriginalFilename", "situ-sim.exe");
        // When there is an icon: res.set_icon("assets/situ-sim.ico");
        res.compile().expect("embed Windows version resource");
    }
}
