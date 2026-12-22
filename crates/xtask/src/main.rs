//! `cargo xtask fetch`: sherpa-onnx's libraries, its build without speech synthesis where there is one, into models/, each archive checked
//! against its SHA-256; the engine links them, so a fresh clone runs this before its first build.
//!
//! `cargo xtask pack`: the Ukoo app and its DMG, on a Mac, with the engine inside as `ukoo serve`'s program and the two
//! libraries in Contents/Frameworks. Signed ad hoc; needs the Tauri CLI (`cargo tauri`). On Linux, the AppImage and the
//! .deb (linux.rs); `--release` lets them update, as a release's do.
//!
//! `cargo xtask release <tag>`: a draft on the releases page that release builds of Ukoo update from (release.rs).
//!
//! `cargo xtask minds`: signs minds.json and puts it on the `minds` release, where every Ukoo looks for new Minds.

mod linux;
mod release;

use std::env;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

const VERSION: &str = "1.13.8";
// The windows-parts release's any-voice.onnx, which windows.yml checks against the same fingerprint.
const DETECTOR_SHA256: &str = "d8cb31d07a96c64b2caf65fb516ff0be220bf8d633d2fb6ceb60c50f8a0db212";

/// sherpa-onnx's archive for this computer, and its SHA-256 from the release's own list.
fn archive() -> Result<(&'static str, &'static str), String> {
    match (env::consts::OS, env::consts::ARCH) {
        ("macos", "aarch64") => Ok(("osx-arm64-shared-no-tts-lib", "f3e0cbd86cc3f38dad30c97921b40e9a8bcc6f2c943777eb76ad77176993e417")),
        ("linux", "x86_64") => Ok(("linux-x64-shared-no-tts-lib", "bf2d998c8b07012cd5098f3b92673bc1333fd9b927767d7cb664be8190d8bc0b")),
        // ARM64 has no build without speech synthesis, so espeak-ng (GPL-3.0, which AGPL allows) is inside, never called.
        ("linux", "aarch64") => Ok(("linux-aarch64-shared-cpu-lib", "fb98b80628a383909bf83626daca2e0d0ffc93bf1f7d222eaaa4282b388f072f")),
        ("windows", "x86_64") => {
            Ok(("win-x64-shared-MD-Release-no-tts-lib", "b90992b888710715d613a4fedcd75d5b4db294ef64f3194e4f77ea0a8b387441"))
        }
        (os, arch) => Err(format!("no sherpa-onnx build is set up for {os} on {arch}")),
    }
}

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(2).expect("xtask sits in crates/").to_path_buf()
}

fn run(command: &mut Command) -> Result<(), String> {
    let shown = format!("{command:?}");
    match command.status() {
        Ok(status) if status.success() => Ok(()),
        Ok(status) => Err(format!("{shown} ended with {status}")),
        Err(e) => Err(format!("{shown} didn't start: {e}")),
    }
}

/// The folder with the libraries, fetched if it isn't there yet.
fn fetch() -> Result<PathBuf, String> {
    let (name, sum) = archive()?;
    let folder = root().join(format!("models/sherpa-onnx/sherpa-onnx-v{VERSION}-{name}"));
    let lib = folder.join("lib");
    if lib.is_dir() {
        println!("sherpa-onnx's libraries are already in {}.", folder.display());
        return Ok(lib);
    }
    let file = format!("sherpa-onnx-v{VERSION}-{name}.tar.bz2");
    let temp = env::temp_dir().join(format!("ukoo-fetch-{}", std::process::id()));
    std::fs::create_dir_all(&temp).map_err(|e| e.to_string())?;
    let archive = temp.join(&file);
    let url = format!("https://github.com/k2-fsa/sherpa-onnx/releases/download/v{VERSION}/{file}");
    run(Command::new("curl").args(["-fL", "--retry", "3", "-o"]).arg(&archive).arg(&url))?;
    let bytes = std::fs::read(&archive).map_err(|e| e.to_string())?;
    let found = sha256(&bytes);
    if found != sum {
        std::fs::remove_dir_all(&temp).ok();
        return Err(format!("{file} isn't the one expected: SHA-256 {found}, not {sum}"));
    }
    std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    // Relative paths: Git Bash's tar on Windows reads a drive letter as a remote host.
    run(Command::new("tar").current_dir(&temp).args(["-xjf", &file, "--strip-components=1", "-C"]).arg(&folder))?;
    std::fs::remove_dir_all(&temp).ok();
    println!("sherpa-onnx's libraries are in {}.", folder.display());
    Ok(lib)
}

/// Where and how the app is built.
struct Build {
    /// The engine's build folder, apart from the app's: Tauri copies the sidecar beside the app's own program, which in
    /// the engine's folder would replace the engine's build.
    engine: PathBuf,
    app: PathBuf,
    /// Merged into Tauri's configuration in order, after the sidecar's: JSON, or a file in crates/app.
    configs: Vec<String>,
    /// For cargo, and the compiler under it.
    env: Vec<(String, String)>,
}

/// The engine as the app's program, and the "Hey Fren" detector, which isn't in git or any download: the app carries
/// it, as Windows' installer does.
const SIDECAR: &str =
    r#"{"bundle": {"externalBin": ["binaries/ukoo"], "resources": {"../../models/keywords/any-voice.onnx": "any-voice.onnx"}}}"#;

/// The app: the engine built for it, then Tauri's bundle around it. Returns the folder of bundles.
fn build_app(build: &Build) -> Result<PathBuf, String> {
    if env::consts::OS != "macos" {
        return Err("this packs the Mac app; windows.yml shows how Windows' installer is made".into());
    }
    let lib = fetch()?;
    let root = root();
    let cargo = |folder: &Path, target: &Path| {
        let mut command = Command::new("cargo");
        command.current_dir(folder).env("CARGO_TARGET_DIR", target).envs(build.env.iter().map(|(name, value)| (name, value)));
        command
    };
    run(cargo(&root, &build.engine).args(["build", "--release", "-p", "ukoo-engine"]))?;
    let app = root.join("crates/app");
    std::fs::create_dir_all(app.join("binaries")).map_err(|e| e.to_string())?;
    // Tauri takes its sidecar by the name with the target's triple, and copies it into the app as Contents/MacOS/ukoo.
    let sidecar = app.join("binaries/ukoo-aarch64-apple-darwin");
    std::fs::copy(build.engine.join("release/ukoo"), &sidecar).map_err(|e| e.to_string())?;
    // In the app the libraries are in Contents/Frameworks, never in this checkout.
    run(Command::new("install_name_tool").arg("-delete_rpath").arg(&lib).arg(&sidecar))?;
    check_detector(&root)?;
    let mut tauri = cargo(&app, &build.app);
    tauri.env("CI", "true").args(["tauri", "build", "--bundles", "app,dmg", "--config", SIDECAR]);
    for config in &build.configs {
        tauri.args(["--config", config]);
    }
    run(&mut tauri)?;
    Ok(build.app.join("release/bundle"))
}

fn check_detector(root: &Path) -> Result<(), String> {
    let detector = root.join("models/keywords/any-voice.onnx");
    let bytes = std::fs::read(&detector).map_err(|e| format!("{}: {e}", detector.display()))?;
    if sha256(&bytes) != DETECTOR_SHA256 {
        return Err(format!("{} isn't the detector the Windows build ships", detector.display()));
    }
    Ok(())
}

/// The app for this Mac, signed ad hoc.
fn pack() -> Result<(), String> {
    let root = root();
    let (name, identity) = worktree_name(&root);
    // A branch's app goes in target/app.noindex, which Spotlight skips, so it isn't found beside the real Ukoo.
    let out = if identity.is_empty() { "target/app" } else { "target/app.noindex" };
    let bundles = build_app(&Build {
        engine: root.join("target"),
        app: root.join(out),
        configs: vec![format!(r#"{{"bundle": {{"macOS": {{"entitlements": "Entitlements.adhoc.plist"}}}}{identity}}}"#)],
        env: Vec::new(),
    })?;
    println!("{}", bundles.join(format!("macos/{name}.app")).display());
    Ok(())
}

/// A worktree's build is an app of its own, "Ukoo <branch>": with one identifier, opening Ukoo starts whichever copy
/// macOS registered last.
fn worktree_name(root: &Path) -> (String, String) {
    let git = |args: &[&str]| {
        Command::new("git").current_dir(root).args(args).output().ok().map(|out| String::from_utf8_lossy(&out.stdout).trim().to_string())
    };
    if git(&["rev-parse", "--git-dir"]) == git(&["rev-parse", "--git-common-dir"]) {
        return ("Ukoo".into(), String::new());
    }
    let branch: String = git(&["branch", "--show-current"])
        .unwrap_or_default()
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let name = format!("Ukoo {branch}");
    (name.clone(), format!(r#", "productName": "{name}", "identifier": "network.ukoo.Ukoo.{branch}""#))
}

/// SHA-256 as lowercase hex.
fn sha256(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes).iter().map(|byte| format!("{byte:02x}")).collect()
}

fn main() -> ExitCode {
    let task = env::args().nth(1).unwrap_or_default();
    let done = match task.as_str() {
        "fetch" => fetch().map(|lib| {
            if env::consts::OS != "macos" {
                println!("Before cargo: export SHERPA_ONNX_LIB_DIR={}", lib.display());
            }
        }),
        "pack" if env::consts::OS == "linux" => linux::pack(env::args().nth(2).as_deref() == Some("--release")),
        "pack" => pack(),
        "release" => release::release(env::args().nth(2)),
        "minds" => release::minds(),
        _ => Err("cargo xtask fetch | pack | release <tag> | minds".into()),
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}
