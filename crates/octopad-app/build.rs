//! Links the application icon into the Windows executable (ADR 0015).

fn main() {
    println!("cargo:rerun-if-changed=assets/octopad.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut resource = winresource::WindowsResource::new();
        resource.set_icon("assets/octopad.ico");
        resource.set("ProductName", "OctoPad");
        resource.set("FileDescription", "OctoPad");
        resource.set("OriginalFilename", "octopad-app.exe");
        if let Err(error) = resource.compile() {
            // A missing resource compiler must not stop a build: the app only
            // loses its icon.
            println!("cargo:warning=could not embed the icon: {error}");
        }
    }
}
