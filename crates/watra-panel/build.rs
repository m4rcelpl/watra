//! Compiles `firmware/browser` to WebAssembly, so that a build of the firmware is one command, and
//! packs the files of the page. They take a third of the room in flash and of the time on the way.

use std::{
    env, fs,
    hash::{DefaultHasher, Hash, Hasher},
    path::Path,
    process::Command,
};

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
    // Every change of any file gives another number, and browsers keep the files until then.
    let mut version = DefaultHasher::new();
    let wasm = format!("{out}/{TARGET}/release/watra_browser.wasm");
    for source in [
        "web/index.html",
        "web/connection.js",
        "web/offline.js",
        "../../web/style.css",
        "../../web/app.js",
        "../../web/chart.js",
        "../../web/icon.svg",
        &wasm,
    ] {
        println!("cargo::rerun-if-changed={source}");
        fs::read(source).expect("the file is there").hash(&mut version);
        let packed = Command::new("gzip").args(["-9", "-n", "-c", source]).output().expect("gzip is installed");
        assert!(packed.status.success(), "gzip failed");
        let name = Path::new(source).file_name().expect("it is a file").to_string_lossy();
        fs::write(format!("{out}/{name}.gz"), packed.stdout).expect("the output directory is writable");
    }
    println!("cargo::rustc-env=PANEL_VERSION=\"{:016x}\"", version.finish());
}
