//! `cargo xtask pack` on Linux: the AppImage and the .deb, each with the app and `ukoo` in usr/bin, and the
//! "Hey Fren" detector and the notices in usr/lib/Ukoo, where the .deb has the libraries `ukoo` loads too.

use std::env;
use std::fs;
use std::path::Path;
use std::process::Command;

use serde_json::json;

use crate::{check_detector, fetch, root, run};

/// From sherpa-onnx's archive.
const LIBRARIES: [&str; 2] = ["libsherpa-onnx-c-api.so", "libonnxruntime.so"];

pub fn pack(release: bool) -> Result<(), String> {
    let lib = fetch()?;
    let root = root();
    check_detector(&root)?;
    let target = env::var_os("CARGO_TARGET_DIR").map_or_else(|| root.join("target"), Into::into);
    run(Command::new("cargo").current_dir(&root).env("SHERPA_ONNX_LIB_DIR", &lib).args(["build", "--release", "-p", "ukoo-engine"]))?;
    let app = root.join("crates/app");
    fs::create_dir_all(app.join("binaries")).map_err(|e| e.to_string())?;
    // Tauri takes its sidecar by the name with the target's triple, and packs it as usr/bin/ukoo.
    let sidecar = app.join(format!("binaries/ukoo-{}-unknown-linux-gnu", env::consts::ARCH));
    fs::copy(target.join("release/ukoo"), &sidecar).map_err(|e| e.to_string())?;
    // Packed, the libraries are never in this checkout.
    run(Command::new("patchelf").args(["--set-rpath", "$ORIGIN/../lib/Ukoo"]).arg(&sidecar))?;
    let mut tauri = Command::new("cargo");
    // Apart from the engine's: Tauri copies the sidecar beside the app's own program, over the engine's build.
    let out = target.join("app");
    tauri.current_dir(&app).env("CARGO_TARGET_DIR", &out).env("CI", "true");
    // Tauri's packer looks here for the libraries the sidecar loads.
    tauri.env("LD_LIBRARY_PATH", &lib).args(["tauri", "build", "--config", &packed(&lib)]);
    if release {
        tauri.args(["--config", "tauri.release.json"]);
    }
    run(&mut tauri)?;
    for kind in ["appimage", "deb"] {
        println!("{}", out.join("release/bundle").join(kind).display());
    }
    Ok(())
}

/// What the packages carry beside the app, for Tauri's configuration.
fn packed(lib: &Path) -> String {
    let resources = json!({ "../../models/keywords/any-voice.onnx": "any-voice.onnx", "../../NOTICES.md": "NOTICES.md" });
    // The AppImage's packer finds the libraries itself, and puts them in its usr/lib.
    let libraries: serde_json::Map<_, _> = LIBRARIES.iter().map(|name| (format!("/usr/lib/Ukoo/{name}"), json!(lib.join(name)))).collect();
    json!({ "bundle": { "externalBin": ["binaries/ukoo"], "resources": resources, "linux": { "deb": { "files": libraries } } } })
        .to_string()
}
