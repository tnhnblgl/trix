//! Puts the icon and the version into the program.
//!
//! Windows shows both in more places than one would think: `FileDescription` is
//! the name in Task Manager and above every notification of the tray icon, and
//! without it that name is the file name.
//!
//! There is no manifest in here, because gpui brings one: per-monitor DPI, the
//! newer common controls and the segment heap, for both roles.
//!
//! And it says which libraries can wait until they are called.

use std::path::Path;

/// What of Windows only the window uses, or what sends a clip. The recorder is the same
/// program, and would have all of them in its memory for nothing: two megabytes, while a
/// game runs.
const NOT_FOR_THE_RECORDER: [&str; 12] = [
    "comctl32",
    "crypt32",
    "dcomp",
    "dwmapi",
    "dwrite",
    "icuuc",
    "imm32",
    "secur32",
    "uiautomationcore",
    "userenv",
    "version",
    "ws2_32",
];

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    for library in NOT_FOR_THE_RECORDER {
        println!("cargo:rustc-link-arg-bins=/DELAYLOAD:{library}.dll");
    }
    // What loads them.
    println!("cargo:rustc-link-arg-bins=delayimp.lib");
    let icon = Path::new(env!("CARGO_MANIFEST_DIR")).join("icon.ico");
    println!("cargo:rerun-if-changed={}", icon.display());

    let version = env!("CARGO_PKG_VERSION");
    let numbers = ["MAJOR", "MINOR", "PATCH"]
        .map(|part| std::env::var(format!("CARGO_PKG_VERSION_{part}")).expect("cargo sets it"))
        .join(",");
    // Windows gives the window and the program the icon with the lowest number.
    let resources = format!(
        r#"#pragma code_page(65001)
1 ICON "{icon}"

1 VERSIONINFO
FILEVERSION {numbers},0
PRODUCTVERSION {numbers},0
FILEFLAGSMASK 0x3F
FILEFLAGS 0
FILEOS 0x40004
FILETYPE 1
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904B0"
    BEGIN
      VALUE "CompanyName", "Trix"
      VALUE "FileDescription", "Trix"
      VALUE "FileVersion", "{version}"
      VALUE "InternalName", "Trix"
      VALUE "LegalCopyright", "Copyright (c) 2026 tnhnblgl"
      VALUE "OriginalFilename", "Trix.exe"
      VALUE "ProductName", "Trix"
      VALUE "ProductVersion", "{version}"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#,
        icon = icon.display().to_string().replace('\\', r"\\"),
    );
    let out = std::env::var_os("OUT_DIR").expect("cargo sets it");
    let script = Path::new(&out).join("trix.rc");
    std::fs::write(&script, resources).expect("OUT_DIR is writable");
    // Into the tests and the examples as well: what makes a program Trix is in here.
    embed_resource::compile_for_everything(&script, embed_resource::NONE)
        .manifest_required()
        .expect("the icon and the version go into the program");
}
