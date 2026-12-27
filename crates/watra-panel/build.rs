//! Compiles `firmware/browser` to WebAssembly, so that a build of the firmware is one command.

use std::{env, path::Path, process::Command};

const TARGET: &str = "wasm32-unknown-unknown";

fn main() {
    let out = env::var("OUT_DIR").expect("cargo sets it");
    let source = Path::new("../../firmware/browser");
    for p in [&source.join("src"), &source.join("Cargo.toml"), &source.join("Cargo.lock"), Path::new("../watra-proto")]
    {
        println!("cargo::rerun-if-changed={}", p.display());
    }
    let status = Command::new(env::var("CARGO").expect("cargo sets it"))
        .args(["build", "--release", "--quiet", "--locked", "--target", TARGET, "--manifest-path"])
        .arg(source.join("Cargo.toml"))
        .arg("--target-dir")
        .arg(&out)
        // The flags of the outer build are for another processor.
        .env("CARGO_ENCODED_RUSTFLAGS", "")
        .env_remove("RUSTC_WORKSPACE_WRAPPER")
        .status();
    if !status.is_ok_and(|s| s.success()) {
        println!("cargo::error=firmware/browser does not build. Is the target there? rustup target add {TARGET}");
    }
    println!("cargo::rustc-env=PANEL_WASM={out}/{TARGET}/release/watra_browser.wasm");
}
