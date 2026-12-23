//! `cargo xtask release <tag>`: a draft on the releases page that release builds of Ukoo update from.
//!
//! On a Mac, in a clean checkout at a pushed tag, which names the app's version (`v0.0.1` is 0.0.1, `v0.1` 0.1.0);
//! windows.yml builds the Windows installer on the tag and has SignPath sign it, and linux.yml the Linux packages. The updater's key is TAURI_SIGNING_PRIVATE_KEY,
//! TAURI_SIGNING_PRIVATE_KEY_PATH or ~/.tauri/ukoo-updates.key, its password asked unless
//! TAURI_SIGNING_PRIVATE_KEY_PASSWORD holds it. APPLE_SIGNING_IDENTITY signs with a Developer ID, and APPLE_API_KEY,
//! APPLE_API_ISSUER and APPLE_API_KEY_PATH notarize; without them it's signed ad hoc.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};

use crate::{Build, build_app, root, run};

/// What each release carries, named the same every time so the site can link to the latest.
const MAC_DISK: &str = "Ukoo-mac.dmg";
const MAC_UPDATE: &str = "Ukoo-mac.app.tar.gz";
const WINDOWS: &str = "Ukoo-windows-setup.exe";
const LINUX_APPIMAGE: &str = "Ukoo-linux.AppImage";
const LINUX_DEB: &str = "Ukoo-linux.deb";
const LATEST: &str = "latest.json";
const MINDS: &str = "minds.json";
const MINDS_TAG: &str = "minds";
/// What the signature names in place of an app version.
const MINDS_SIGNED_AS: &str = "minds";
const LSREGISTER: &str = "/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister";

pub fn release(tag: Option<String>) -> Result<(), String> {
    let tag = tag.ok_or("cargo xtask release <tag>, such as v0.0.1")?;
    let root = root();
    let version = checked(&root, &tag)?;
    let repo = releases_repo(&root)?;
    let pubkey = json_file(&root.join("crates/app/tauri.conf.json"))?["plugins"]["updater"]["pubkey"]
        .as_str()
        .map(str::to_string)
        .ok_or("tauri.conf.json has no updater key")?;
    let dist = root.join("target/dist.noindex");
    let out = dist.join(&tag);
    fs::remove_dir_all(&out).ok();
    fs::create_dir_all(&out).map_err(|e| format!("{}: {e}", out.display()))?;
    // First, since it's quick to find it missing and the Mac's build is long.
    let windows = windows_installer(&root, &tag, &version, &out)?;
    let [appimage, deb] = linux_packages(&root, &tag, &out)?;
    let bundles = build_mac(&root, &dist)?;
    let disk = bundles.join(format!("dmg/Ukoo_{version}_aarch64.dmg"));
    fs::copy(&disk, out.join(MAC_DISK)).map_err(|e| format!("{}: {e}", disk.display()))?;
    let update = out.join(MAC_UPDATE);
    // The updater unpacks what's under the archive's top folder in place of Ukoo.app; no owner, no extended attributes.
    run(Command::new("tar")
        .env("COPYFILE_DISABLE", "1")
        .args(["--no-mac-metadata", "--numeric-owner", "--uid", "0", "--gid", "0", "-czf"])
        .arg(&update)
        .arg("-C")
        .arg(bundles.join("macos"))
        .arg("Ukoo.app"))?;
    // The size lets the app say how big an update is; the SHA-256 is what the site's install.sh and winget check, having
    // no minisign to read the signature with.
    let entry = |file: &Path, name: &str| -> Result<Value, String> {
        let signature = sign(file, &version, &pubkey)?;
        Ok(json!({ "url": download(&repo, &tag, name), "signature": signature, "size": size(file)?, "sha256": hash(file)? }))
    };
    let platforms = json!({
        "darwin-aarch64": entry(&update, MAC_UPDATE)?,
        "windows-x86_64": entry(&windows, WINDOWS)?,
        // The updater looks for its own package's entry first, then for one without a package's name.
        "linux-x86_64": entry(&appimage, LINUX_APPIMAGE)?,
        "linux-x86_64-deb": entry(&deb, LINUX_DEB)?,
    });
    let notes = git(&root, &["tag", "-l", "--format=%(contents)", &tag])?;
    let published = output(Command::new("date").args(["-u", "+%Y-%m-%dT%H:%M:%SZ"]))?;
    let latest = json!({ "version": version, "notes": notes, "pub_date": published, "platforms": platforms });
    fs::write(out.join(LATEST), format!("{latest:#}\n")).map_err(|e| e.to_string())?;
    let mut draft = Command::new("gh");
    draft.args(["release", "create", &tag, "--repo", &repo, "--draft", "--title", &tag, "--notes", &notes]);
    draft.arg(out.join(MAC_DISK)).arg(out.join(LATEST));
    for name in [MAC_UPDATE, WINDOWS, LINUX_APPIMAGE, LINUX_DEB] {
        draft.arg(out.join(name)).arg(out.join(format!("{name}.sig")));
    }
    run(&mut draft)?;
    println!("\nA draft of {tag} is on https://github.com/{repo}/releases, its files in {}.", out.display());
    println!("Install {MAC_DISK} on a new macOS account, {WINDOWS} on Windows and both Linux packages, then publish it:");
    println!("  gh release edit {tag} --repo {repo} --draft=false");
    Ok(())
}

/// Signs minds.json, the Minds every Ukoo offers by its computer's memory (engine's setup/list.rs), and puts it with
/// its signature on the `minds` release: a pre-release, so it's never the latest an app updates from.
pub fn minds() -> Result<(), String> {
    let root = root();
    let list = json_file(&root.join(MINDS))?;
    for mind in list["minds"].as_array().ok_or("minds.json has no minds")? {
        let sha = mind["sha256"].as_str().unwrap_or_default();
        if mind["url"].as_str() != Some(&format!("https://registry.ollama.ai/v2/ukoo/ufren/blobs/sha256:{sha}")) {
            return Err(format!("{}: its url isn't ollama.com's file for its sha256, so no Ukoo would take the list", mind["file"]));
        }
    }
    let repo = releases_repo(&root)?;
    let pubkey = json_file(&root.join("crates/app/tauri.conf.json"))?["plugins"]["updater"]["pubkey"]
        .as_str()
        .map(str::to_string)
        .ok_or("tauri.conf.json has no updater key")?;
    let out = root.join("target/dist.noindex/minds");
    fs::create_dir_all(&out).map_err(|e| format!("{}: {e}", out.display()))?;
    let file = out.join(MINDS);
    fs::copy(root.join(MINDS), &file).map_err(|e| e.to_string())?;
    sign(&file, MINDS_SIGNED_AS, &pubkey)?;
    if output(Command::new("gh").args(["release", "view", MINDS_TAG, "--repo", &repo])).is_err() {
        run(Command::new("gh").args(["release", "create", MINDS_TAG, "--repo", &repo, "--prerelease", "--latest=false"]).args([
            "--title",
            "Minds",
            "--notes",
            "The list of Minds Ukoo offers, signed. Not a release of the app.",
        ]))?;
    }
    let mut upload = Command::new("gh");
    upload.args(["release", "upload", MINDS_TAG, "--repo", &repo, "--clobber"]).arg(&file).arg(out.join(format!("{MINDS}.sig")));
    run(&mut upload)?;
    println!("minds.json is on https://github.com/{repo}/releases/tag/{MINDS_TAG}: every Ukoo reads it within a day.");
    Ok(())
}

/// The app version `tag` names, once this checkout is where it's released from.
fn checked(root: &Path, tag: &str) -> Result<String, String> {
    if env::consts::OS != "macos" {
        return Err("a release is made on a Mac".into());
    }
    let version = version_of(tag)?;
    let ours = env!("CARGO_PKG_VERSION");
    if version != ours {
        return Err(format!("{tag} is app version {version}, but Cargo.toml says {ours}: set it, commit, and tag that commit"));
    }
    let changed = git(root, &["status", "--porcelain", "--untracked-files=no"])?;
    if !changed.is_empty() {
        return Err(format!("a release is built from its tag alone, and this checkout has changes:\n{changed}"));
    }
    if git(root, &["rev-parse", "HEAD"])? != git(root, &["rev-parse", &format!("{tag}^{{commit}}")])? {
        return Err(format!("this checkout isn't at {tag}: git switch --detach {tag}"));
    }
    Ok(version)
}

/// The app version a release tag names.
fn version_of(tag: &str) -> Result<String, String> {
    let wrong = || format!("{tag} isn't a release tag, such as v0.1 or v0.1.1");
    let numbers: Vec<u64> =
        tag.strip_prefix('v').ok_or_else(wrong)?.split('.').map(str::parse).collect::<Result<_, _>>().map_err(|_| wrong())?;
    match numbers[..] {
        [major, minor] => Ok(format!("{major}.{minor}.0")),
        [major, minor, patch] => Ok(format!("{major}.{minor}.{patch}")),
        _ => Err(wrong()),
    }
}

/// The repository whose latest release tauri.release.json sends every release build to.
fn releases_repo(root: &Path) -> Result<String, String> {
    let file = root.join("crates/app/tauri.release.json");
    let endpoint = json_file(&file)?["plugins"]["updater"]["endpoints"][0].as_str().unwrap_or_default().to_string();
    endpoint
        .strip_prefix("https://github.com/")
        .and_then(|rest| rest.strip_suffix("/releases/latest/download/latest.json"))
        .map(str::to_string)
        .ok_or_else(|| format!("{}: {endpoint:?} isn't a GitHub repository's latest.json", file.display()))
}

fn download(repo: &str, tag: &str, name: &str) -> String {
    format!("https://github.com/{repo}/releases/download/{tag}/{name}")
}

/// The Mac app as released: no path of this computer in it, signed with the Developer ID when there is one.
fn build_mac(root: &Path, dist: &Path) -> Result<PathBuf, String> {
    let home = env::var("HOME").map_err(|_| "HOME isn't set")?;
    let cargo_home = env::var("CARGO_HOME").unwrap_or_else(|_| format!("{home}/.cargo"));
    // File names in messages and panics carry this computer's paths, Rust's own library's too; the last match applies.
    let remap = [format!("{home}=~"), format!("{cargo_home}=cargo"), format!("{}=ukoo-os", root.display())]
        .map(|pair| format!("--remap-path-prefix={pair}"));
    let signing = match env::var("APPLE_SIGNING_IDENTITY") {
        Ok(identity) if !identity.is_empty() => json!({ "bundle": { "macOS": { "signingIdentity": identity } } }),
        _ => {
            println!(
                "No Developer ID in APPLE_SIGNING_IDENTITY: signed ad hoc, so macOS asks for the microphone and camera again after each update."
            );
            json!({ "bundle": { "macOS": { "entitlements": "Entitlements.adhoc.plist" } } })
        }
    };
    let bundles = build_app(&Build {
        engine: dist.join("engine"),
        app: dist.join("app"),
        configs: vec!["tauri.release.json".into(), signing.to_string()],
        env: vec![("CARGO_ENCODED_RUSTFLAGS".into(), remap.join("\x1f")), ("CARGO_PROFILE_RELEASE_STRIP".into(), "true".into())],
    })?;
    let app = bundles.join("macos/Ukoo.app");
    // macOS registers a build like any app, and opening Ukoo could then start it in place of the one installed. Best
    // effort: a build left registered only competes with it.
    Command::new(LSREGISTER).arg("-u").arg(&app).status().ok();
    for program in ["ukoo", "ukoo-app"] {
        let file = app.join("Contents/MacOS").join(program);
        let bytes = fs::read(&file).map_err(|e| format!("{}: {e}", file.display()))?;
        if bytes.windows(home.len()).any(|window| window == home.as_bytes()) {
            return Err(format!("{} still holds {home}, and a release carries no path of this computer", file.display()));
        }
    }
    Ok(bundles)
}

/// A run of a workflow on a tag, finished and passed.
struct Built {
    id: String,
    /// Where the tag was pushed. Named, since gh won't choose among several remotes itself when it could ask instead.
    origin: String,
}

impl Built {
    /// `workflow`'s run on `tag`.
    fn by(root: &Path, workflow: &str, tag: &str) -> Result<Built, String> {
        let commit = git(root, &["rev-parse", &format!("{tag}^{{commit}}")])?;
        let origin = git(root, &["remote", "get-url", "origin"])?;
        let fields = "databaseId,status,conclusion,headSha,url";
        let runs = output(Command::new("gh").args([
            "run",
            "list",
            "--repo",
            &origin,
            "--workflow",
            workflow,
            "--branch",
            tag,
            "--limit",
            "1",
            "--json",
            fields,
        ]))?;
        let runs: Value = serde_json::from_str(&runs).map_err(|e| format!("gh run list: {e}"))?;
        let last = &runs[0];
        if last.is_null() || last["headSha"].as_str() != Some(commit.as_str()) {
            return Err(format!("{workflow} hasn't built {tag}: git push origin {tag}"));
        }
        let id = last["databaseId"].to_string();
        match (last["status"].as_str(), last["conclusion"].as_str()) {
            (Some("completed"), Some("success")) => Ok(Built { id, origin }),
            (Some("completed"), conclusion) => {
                let url = last["url"].as_str().unwrap_or_default();
                Err(format!("{workflow}'s build of {tag} ended {}: {url}", conclusion.unwrap_or("without a result")))
            }
            _ => Err(format!("{workflow} is still building {tag}: gh run watch {id} --repo {origin}")),
        }
    }

    fn download(&self, name: &str, into: &Path) -> Result<(), String> {
        output(Command::new("gh").args(["run", "download", &self.id, "--repo", &self.origin, "--name", name, "--dir"]).arg(into)).map(drop)
    }
}

/// The installer windows.yml built from `tag`, in `out` under its release name.
fn windows_installer(root: &Path, tag: &str, version: &str, out: &Path) -> Result<PathBuf, String> {
    let run = Built::by(root, "windows.yml", tag)?;
    let downloaded = out.join("windows");
    // windows.yml signs only once SignPath is set up for the repository.
    if let Err(e) = run.download("Ukoo-windows-installer-signed", &downloaded) {
        println!("No signed Windows installer in {tag}'s build, so SmartScreen will warn ({e})");
        run.download("Ukoo-windows-installer", &downloaded)?;
    }
    let built = downloaded.join(format!("Ukoo_{version}_x64-setup.exe"));
    let installer = out.join(WINDOWS);
    fs::rename(&built, &installer).map_err(|e| format!("windows.yml's build has no {}: {e}", built.display()))?;
    fs::remove_dir_all(&downloaded).ok();
    Ok(installer)
}

/// The AppImage and the .deb linux.yml built from `tag`, in `out`, already under their release names.
fn linux_packages(root: &Path, tag: &str, out: &Path) -> Result<[PathBuf; 2], String> {
    Built::by(root, "linux.yml", tag)?.download("Ukoo-linux", out)?;
    let packages = [LINUX_APPIMAGE, LINUX_DEB].map(|name| out.join(name));
    match packages.iter().find(|package| !package.is_file()) {
        Some(missing) => Err(format!("linux.yml's build has no {}", missing.display())),
        None => Ok(packages),
    }
}

fn hash(file: &Path) -> Result<String, String> {
    fs::read(file).map(|bytes| crate::sha256(&bytes)).map_err(|e| format!("{}: {e}", file.display()))
}

fn size(file: &Path) -> Result<u64, String> {
    fs::metadata(file).map(|meta| meta.len()).map_err(|e| format!("{}: {e}", file.display()))
}

/// Signs `file` for the updater as app version `version`, and checks the signature is one the app takes: by the key
/// whose public half `pubkey` is, with the version in what it signs. Returns the signature.
fn sign(file: &Path, version: &str, pubkey: &str) -> Result<String, String> {
    let mut command = Command::new("cargo");
    command.args(["tauri", "signer", "sign", "--app-version", version]);
    if env::var_os("TAURI_SIGNING_PRIVATE_KEY").is_none() && env::var_os("TAURI_SIGNING_PRIVATE_KEY_PATH").is_none() {
        command.arg("--private-key-path").arg(format!("{}/.tauri/ukoo-updates.key", env::var("HOME").unwrap_or_default()));
    }
    run(command.arg(file))?;
    let mut sig = file.as_os_str().to_owned();
    sig.push(".sig");
    let signature = fs::read_to_string(&sig).map_err(|e| format!("{}: {e}", Path::new(&sig).display()))?;
    takes(&signature, version, pubkey).map_err(|why| format!("{}: {why}", file.display()))?;
    Ok(signature)
}

/// Whether an update with `signature` would go in on an app that holds `pubkey` and requires the version signed.
fn takes(signature: &str, version: &str, pubkey: &str) -> Result<(), String> {
    let signature = minisign(signature)?;
    if key_id(signature.get(1))? != key_id(minisign(pubkey)?.get(1))? {
        return Err("signed with a key whose public half isn't the one in tauri.conf.json, so no Ukoo would take it".into());
    }
    let comment = signature.get(2).and_then(|line| line.strip_prefix("trusted comment: ")).unwrap_or_default();
    if !comment.split('\t').any(|field| field == format!("version:{version}")) {
        return Err(format!("the signature isn't bound to version {version}, which Ukoo requires"));
    }
    Ok(())
}

/// The lines of a key or a signature as Tauri writes them: minisign's text, in base64.
fn minisign(base64: &str) -> Result<Vec<String>, String> {
    let text = STANDARD.decode(base64.trim()).map_err(|e| format!("not base64: {e}"))?;
    Ok(String::from_utf8_lossy(&text).lines().map(str::to_string).collect())
}

/// The key id in a key's or a signature's own line: the 8 bytes after the algorithm's two.
fn key_id(line: Option<&String>) -> Result<Vec<u8>, String> {
    let bytes = STANDARD.decode(line.ok_or("no key line")?.trim()).map_err(|e| format!("not base64: {e}"))?;
    bytes.get(2..10).map(<[u8]>::to_vec).ok_or_else(|| "too short to hold a key id".into())
}

fn json_file(file: &Path) -> Result<Value, String> {
    let bytes = fs::read(file).map_err(|e| format!("{}: {e}", file.display()))?;
    serde_json::from_slice(&bytes).map_err(|e| format!("{}: {e}", file.display()))
}

fn git(root: &Path, args: &[&str]) -> Result<String, String> {
    output(Command::new("git").current_dir(root).args(args))
}

/// What `command` printed, trimmed, once it has succeeded.
fn output(command: &mut Command) -> Result<String, String> {
    let shown = format!("{command:?}");
    let out = command.output().map_err(|e| format!("{shown} didn't start: {e}"))?;
    if !out.status.success() {
        return Err(format!("{shown} ended with {}: {}", out.status, String::from_utf8_lossy(&out.stderr).trim()));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A throwaway key, and its signature of a file as version 0.0.1, made with `cargo tauri signer`.
    const PUBKEY: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IDk4RTlCRjg0MjdGOUMwRUEKUldUcXdQa25oTC9wbUF0Y2tyWTJnZ1Y1Q2h6Ujhnd1g3emFnSEFqRDZDQW5ocGptVkxtejlvZ2kK";
    const SIGNATURE: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IHNpZ25hdHVyZSBmcm9tIHRhdXJpIHNlY3JldCBrZXkKUlVUcXdQa25oTC9wbUhqWFdCYWJ4NkQ3Qm5zMkNTbU5YenNjaVpRVFVPWDFMTmd3L2E3eWlZTnJMTWhsV1dMc0pSZG80bXVGNFhUWTBJQmJ0V3htNzlWMmFyM29EeFN6YkFNPQp0cnVzdGVkIGNvbW1lbnQ6IHRpbWVzdGFtcDoxNzk2NTk4NTQ1CWZpbGU6cGtnCXZlcnNpb246MC4wLjEKaitkMVlJYkI2NzlKUDlQK0NhbjJ0OFZPdXhwRkRkV1ZLY1BONEY1dGxhMTlhcWJyWHhLQU9pYXhSd1JYbmtrODIxK09IV3owNW5ucGh1eXF5cUQwQUE9PQo=";

    #[test]
    fn a_tag_names_the_app_version() {
        assert_eq!(version_of("v0.0.1").unwrap(), "0.0.1");
        assert_eq!(version_of("v0.1").unwrap(), "0.1.0");
        assert_eq!(version_of("v1.2.3").unwrap(), "1.2.3");
        for wrong in ["0.1", "v0", "v0.x", "v0.1.1.1", "fiti-v0.1", "v-0.1"] {
            assert!(version_of(wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn an_update_is_taken_only_signed_by_the_apps_key_for_its_version() {
        assert_eq!(takes(SIGNATURE, "0.0.1", PUBKEY), Ok(()));
        assert!(takes(SIGNATURE, "0.0.2", PUBKEY).unwrap_err().contains("version 0.0.2"));
        let app = json_file(&root().join("crates/app/tauri.conf.json")).unwrap();
        let release_key = app["plugins"]["updater"]["pubkey"].as_str().unwrap();
        assert!(takes(SIGNATURE, "0.0.1", release_key).unwrap_err().contains("key"));
    }

    #[test]
    fn the_releases_page_is_the_repository_tauri_release_json_names() {
        assert_eq!(releases_repo(&root()).unwrap(), "ukoonetwork/ukoo-os");
        assert_eq!(download("o/r", "v0.0.1", MAC_UPDATE), "https://github.com/o/r/releases/download/v0.0.1/Ukoo-mac.app.tar.gz");
    }
}
