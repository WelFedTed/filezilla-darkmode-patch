use std::path::Path;

fn main() {
    println!("cargo:rerun-if-changed=resources/app.rc");
    println!("cargo:rerun-if-changed=resources/app.manifest");
    embed_resource::compile("resources/app.rc", embed_resource::NONE)
        .manifest_required()
        .unwrap();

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
