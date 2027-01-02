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
    let wasm = format!("{out}/{TARGET}/release/watra_browser.wasm");
    let mut files = Vec::new();
    for (name, source) in [
        ("index.html", "web/index.html"),
        ("button.html", "web/button.html"),
        ("recovery.js", "web/recovery.js"),
        ("panel.webmanifest", "web/panel.webmanifest"),
        ("button.webmanifest", "web/button.webmanifest"),
        ("icon192.png", "web/icon192.png"),
        ("icon512.png", "web/icon512.png"),
        ("offline.js", "web/offline.js"),
        ("connection.js", "web/connection.js"),
        ("protocol.js", "web/protocol.js"),
        ("button.js", "web/button.js"),
        ("icon.png", "web/icon.png"),
        ("style.css", "../../web/style.css"),
        ("language.js", "../../web/language.js"),
        ("app.js", "../../web/app.js"),
        ("chart.js", "../../web/chart.js"),
        ("qr.js", "../../web/qr.js"),
        ("icon.svg", "../../web/icon.svg"),
        // Cloudflare keeps copies of files with this ending, but not of `.wasm`.
        ("protocol.bin", &wasm),
    ] {
        println!("cargo::rerun-if-changed={source}");
        files.push((name, fs::read(source).expect("the file is there")));
    }
    // Every change of any file gives another number. The files mention each other with it, so a
    // browser may keep them forever, and never mixes two versions.
    let mut version = DefaultHasher::new();
    files.hash(&mut version);
    let version = format!("{:016x}", version.finish());
    println!("cargo::rustc-env=PANEL_VERSION={version}");
    let names: Vec<_> = files.iter().map(|f| f.0).filter(|n| !n.ends_with(".html") && *n != "offline.js").collect();
    for (name, mut data) in files {
        if name.ends_with(".html") || (name.ends_with(".js") && name != "offline.js") {
            let mut text = String::from_utf8(data).expect("the page is text");
            for n in &names {
                for start in ["\"/", "\"./"] {
                    text = text.replace(&format!("{start}{n}\""), &format!("{start}{n}?v={version}\""));
                }
            }
            data = text.into_bytes();
        }
        let path = format!("{out}/{name}");
        fs::write(&path, data).expect("the output directory is writable");
        let packed = Command::new("gzip").args(["-9", "-n", "-c", &path]).output().expect("gzip is installed");
        assert!(packed.status.success(), "gzip failed");
        fs::write(format!("{path}.gz"), packed.stdout).expect("the output directory is writable");
    }
}
