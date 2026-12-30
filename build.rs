fn main() {
    println!("cargo:rerun-if-changed=assets/mdview.ico");
    // winresource is a cfg(windows) build-dependency. Also check Cargo's target
    // so a Windows host doesn't embed resources for a non-Windows target.
    #[cfg(target_os = "windows")]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/mdview.ico");
        res.set("ProductName", "mdview");
        res.set("FileDescription", "mdview");
        if let Err(e) = res.compile() {
            panic!("Failed to compile Windows resources: {e}");
        }
    }
}
