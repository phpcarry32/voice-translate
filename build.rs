//! Adds the icon, version information and manifest to the Windows program.

fn main() {
    println!("cargo:rerun-if-changed=assets");
    // The resource compiler only exists on Windows; checks elsewhere skip it.
    #[cfg(windows)]
    winresource::WindowsResource::new()
        .set_icon("assets/icon.ico")
        .set_manifest_file("assets/app.manifest")
        .set("ProductName", "Voice Translate")
        .set("FileDescription", "Voice Translate")
        .set("LegalCopyright", "MIT License")
        .compile()
        .expect("resources compile");
}
