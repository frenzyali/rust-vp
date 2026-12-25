//! On Windows, puts the app icon into the .exe file itself, so that Explorer, the taskbar, "Open with" and
//! the installer's shortcuts show it (the window's own icon is set in `main.rs`), together with the file
//! details (product name and version) that code signing requires.

use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../../assets/icon/rust-vp.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "windows") {
        let result = embed_resource::compile(write_resource_script(), embed_resource::NONE);
        // Where the build runs on a server (CI is set) a missing icon is a failure; on a developer PC
        // without the Windows resource compiler the program is still built, just without the icon.
        let outcome = if std::env::var_os("CI").is_some() { result.manifest_required() } else { result.manifest_optional() };
        if let Err(error) = outcome {
            println!("cargo:warning=the icon could not be put into the .exe: {error}");
            if std::env::var_os("CI").is_some() {
                std::process::exit(1);
            }
        }
    }
}

/// Writes the Windows resource script into Cargo's output folder, with the version from Cargo.toml.
fn write_resource_script() -> PathBuf {
    let var = |name: &str| std::env::var(name).unwrap_or_else(|error| panic!("{name}: {error}"));
    let version = var("CARGO_PKG_VERSION");
    let numbers = format!(
        "{},{},{},0",
        var("CARGO_PKG_VERSION_MAJOR"),
        var("CARGO_PKG_VERSION_MINOR"),
        var("CARGO_PKG_VERSION_PATCH")
    );
    let icon = PathBuf::from(var("CARGO_MANIFEST_DIR")).join("../../assets/icon/rust-vp.ico");
    let icon = icon.display().to_string().replace('\\', "/");
    let script = format!(
        r#"1 ICON "{icon}"

1 VERSIONINFO
FILEVERSION {numbers}
PRODUCTVERSION {numbers}
FILEOS 0x40004
FILETYPE 0x1
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904b0"
    BEGIN
      VALUE "CompanyName", "rust-vp contributors"
      VALUE "FileDescription", "rust-vp video player"
      VALUE "FileVersion", "{version}"
      VALUE "InternalName", "rust-vp"
      VALUE "OriginalFilename", "rust-vp.exe"
      VALUE "ProductName", "rust-vp"
      VALUE "ProductVersion", "{version}"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#
    );
    let path = PathBuf::from(var("OUT_DIR")).join("rust-vp.rc");
    std::fs::write(&path, script).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    path
}
