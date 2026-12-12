//! Puts the icon and the version block into Folio.exe. The bytes are made by
//! `build/res.rs`; this only reads the inputs and hands the file to the linker.

#[path = "build/res.rs"]
mod res;

use std::path::Path;

fn main() {
    // The resource file is for the Windows linker only. Elsewhere (the
    // model tests) there is nothing to embed.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let root = std::env::var_os("CARGO_MANIFEST_DIR").expect("Cargo sets CARGO_MANIFEST_DIR");
    let out_dir = std::env::var_os("OUT_DIR").expect("Cargo sets OUT_DIR");
    println!("cargo:rerun-if-changed=assets/icon.ico");
    println!("cargo:rerun-if-changed=build/res.rs");

    let icon_path = Path::new(&root).join("assets/icon.ico");
    let icon = std::fs::read(&icon_path)
        .unwrap_or_else(|error| panic!("cannot read {}: {error}", icon_path.display()));
    let debug = matches!(std::env::var("PROFILE").as_deref(), Ok("debug"));
    let bytes = res::resource_file(&res::Input {
        icon: &icon,
        version: env!("CARGO_PKG_VERSION"),
        debug,
    })
    .unwrap_or_else(|error| panic!("{}: {error}", icon_path.display()));

    let path = Path::new(&out_dir).join("folio.res");
    std::fs::write(&path, bytes)
        .unwrap_or_else(|error| panic!("cannot write {}: {error}", path.display()));
    println!("cargo:rustc-link-arg-bins={}", path.display());
}
