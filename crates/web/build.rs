//! Version the asset directory as a unit. wasm-bindgen loads its WASM relative
//! to the JS module, so query strings on the entry point alone are insufficient.

use std::{
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    io::{ErrorKind, Result},
};

fn main() -> Result<()> {
    println!("cargo:rerun-if-changed=assets");
    let mut fingerprint = DefaultHasher::new();
    for file in [
        "site.css",
        "rosetta.png",
        "start.js",
        "pkg/editor.js",
        "pkg/editor_bg.wasm",
    ] {
        file.hash(&mut fingerprint);
        match fs::read(format!("assets/{file}")) {
            Ok(bytes) => bytes.hash(&mut fingerprint),
            Err(e) if e.kind() == ErrorKind::NotFound && file.starts_with("pkg/") => {}
            Err(e) => return Err(e),
        }
    }
    println!(
        "cargo:rustc-env=ROSETTA_ASSET_PATH=/assets/{:016x}",
        fingerprint.finish()
    );
    Ok(())
}
