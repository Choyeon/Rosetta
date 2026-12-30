//! A clean checkout can run Rust tests and serve native forms without first
//! installing browser tooling. Release packages always include the editor.
use std::{env, path::Path};

fn main() {
    println!("cargo:rustc-check-cfg=cfg(editor_assets)");
    println!("cargo:rerun-if-changed=../web/assets");
    let assets = Path::new("../web/assets/pkg");
    if assets.join("editor.js").is_file() && assets.join("editor_bg.wasm").is_file() {
        println!("cargo:rustc-cfg=editor_assets");
    } else if env::var("PROFILE").as_deref() == Ok("release") {
        eprintln!(
            "Missing editor assets. Run scripts/build-release.ps1 or sh scripts/build-release.sh."
        );
        std::process::exit(1);
    } else {
        println!(
            "cargo:warning=Using plain HTML forms. Build the editor to enable local drafts and preview."
        );
    }
}
