use std::path::Path;

fn main() {
    embed_resources();

    // The add-on DLLs are embedded with include_bytes! (see src/embedded.rs).
    // scripts/build.ps1 stages the real DLLs into embedded/ before building a
    // release; for a plain `cargo build` they may be absent, so create empty
    // placeholders here. An empty payload means "add-on not available in this
    // build" at runtime (see engine::patch), so the exe still compiles and runs.
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("embedded");
    std::fs::create_dir_all(&dir).expect("create embedded dir");
    for name in ["filezilla_darkmode.dll", "zlib1.dll"] {
        let path = dir.join(name);
        if !path.exists() {
            std::fs::write(&path, []).expect("write placeholder");
        }
        println!("cargo:rerun-if-changed={}", path.display());
    }
}

/// Compile the Windows resources into the exe: the application manifest, the
/// icon (resource 1, which GPUI also loads for the window and taskbar), and the
/// version information shown in Properties > Details. The resource script is
/// generated so its version numbers always match Cargo.toml.
fn embed_resources() {
    let res = Path::new(env!("CARGO_MANIFEST_DIR")).join("resources");
    let manifest = res.join("app.manifest");
    let icon = res.join("app.ico");
    println!("cargo:rerun-if-changed={}", manifest.display());
    println!("cargo:rerun-if-changed={}", icon.display());

    let version = std::env::var("CARGO_PKG_VERSION").expect("CARGO_PKG_VERSION");
    let mut nums = version
        .split(['.', '-', '+'])
        .map(|p| p.parse::<u16>().unwrap_or(0));
    let mut next = || nums.next().unwrap_or(0);
    let (major, minor, patch) = (next(), next(), next());
    let numeric = format!("{major},{minor},{patch},0");
    // rc.exe accepts forward slashes, which need no escaping in its strings.
    let path = |p: &Path| p.display().to_string().replace('\\', "/");

    let rc = format!(
        r#"#pragma code_page(65001)
1 24 "{manifest}"
1 ICON "{icon}"

1 VERSIONINFO
FILEVERSION {numeric}
PRODUCTVERSION {numeric}
FILEFLAGSMASK 0x3F
FILEFLAGS 0x0
FILEOS 0x40004
FILETYPE 0x1
FILESUBTYPE 0x0
BEGIN
    BLOCK "StringFileInfo"
    BEGIN
        BLOCK "040904B0"
        BEGIN
            VALUE "CompanyName", "WelFedTed"
            VALUE "FileDescription", "FileZilla Dark Mode Patcher"
            VALUE "FileVersion", "{version}"
            VALUE "InternalName", "filezilla-darkmode-patcher"
            VALUE "LegalCopyright", "Copyright (c) 2026 WelFedTed. MIT License."
            VALUE "OriginalFilename", "filezilla-darkmode-patcher.exe"
            VALUE "ProductName", "FileZilla Dark Mode Patcher"
            VALUE "ProductVersion", "{version}"
            VALUE "Comments", "Unofficial dark mode add-on for the FileZilla client; not affiliated with the FileZilla project. https://github.com/WelFedTed/filezilla-darkmode-patch"
        END
    END
    BLOCK "VarFileInfo"
    BEGIN
        VALUE "Translation", 0x409, 1200
    END
END
"#,
        manifest = path(&manifest),
        icon = path(&icon),
    );

    let out = Path::new(&std::env::var("OUT_DIR").expect("OUT_DIR")).join("app.rc");
    std::fs::write(&out, rc).expect("write app.rc");
    embed_resource::compile(&out, embed_resource::NONE)
        .manifest_required()
        .unwrap();
}
