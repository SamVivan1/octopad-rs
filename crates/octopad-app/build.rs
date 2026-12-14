//! Links the application icon into the Windows executable (ADR 0015).

fn main() {
    println!("cargo:rerun-if-changed=assets/octopad.ico");
    embed_icon();
}

#[cfg(windows)]
fn embed_icon() {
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

#[cfg(not(windows))]
fn embed_icon() {}
