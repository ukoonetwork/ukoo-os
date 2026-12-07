//! Updates, in release builds only: `tauri.release.json` gives them the address to look at. A newer release, signed
//! for its version by the key in tauri.conf.json, waits on disk until Restart to update or the next start.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use anyhow::{Context, Result};
use tauri::menu::{Menu, MenuItem};
use tauri::{AppHandle, Manager, Wry};
use tauri_plugin_updater::{Update, Updater, UpdaterExt};

use crate::Shell;

/// After start, so looking never slows Fren's own start.
const FIRST_LOOK: Duration = Duration::from_secs(60);
const EVERY: Duration = Duration::from_secs(24 * 60 * 60);
pub const RESTART: &str = "restart-to-update";
/// The waiting release as the releases page described it, and its package.
const RELEASE: &str = "release.json";
const PACKAGE: &str = "package";

#[derive(Default)]
pub struct Updates {
    /// Held while the waiting update is written or taken, so it's never read half written.
    held: Mutex<()>,
    menu: OnceLock<Menu<Wry>>,
}

/// Looks a minute after start and then once a day, and offers what it fetches in `menu`.
pub async fn watch(app: AppHandle, menu: Menu<Wry>) {
    app.state::<Updates>().menu.set(menu).ok();
    let updater = match updater(&app) {
        Ok(Some(updater)) if replaceable() => updater,
        Ok(Some(_)) => {
            eprintln!("Ukoo: no updates while it runs from where it was downloaded; it gets them once it's in Applications");
            return;
        }
        Ok(None) => return,
        Err(e) => {
            eprintln!("Ukoo: no updates: {e:#}");
            return;
        }
    };
    tokio::time::sleep(FIRST_LOOK).await;
    loop {
        match look(&app, &updater).await {
            Ok(true) => offer(&app),
            Ok(false) => {}
            Err(e) => eprintln!("Ukoo: looking for an update: {e:#}"),
        }
        tokio::time::sleep(EVERY).await;
    }
}

/// At start, before Fren: an update that's waiting goes in, and Ukoo starts again on it. True when it has.
pub fn put_in_waiting(app: &AppHandle) -> bool {
    let updater = match updater(app) {
        Ok(Some(updater)) if replaceable() => updater,
        _ => return false,
    };
    let done = take(app, &updater).and_then(|waiting| match waiting {
        Some((update, package)) => put_in(app, &update, &package).map(|()| true),
        None => Ok(false),
    });
    done.unwrap_or_else(|e| {
        eprintln!("Ukoo: the update didn't go in: {e:#}");
        false
    })
}

/// Restart to update, from the menu.
pub fn restart_to_update(app: &AppHandle) {
    let app = app.clone();
    // Off the main thread: unpacking takes a moment, and on Windows Fren stops first.
    tauri::async_runtime::spawn_blocking(move || {
        let done = updater(&app)
            .and_then(|updater| updater.context("this build has no updates"))
            .and_then(|updater| take(&app, &updater)?.context("the update isn't waiting any more"))
            .and_then(|(update, package)| put_in(&app, &update, &package));
        if let Err(e) = done {
            eprintln!("Ukoo: the update didn't go in: {e:#}");
            withdraw(&app);
        }
    });
}

/// The updater, which stops Fren before Windows' installer starts; none in a build with nowhere to look.
fn updater(app: &AppHandle) -> Result<Option<Updater>> {
    let engine = app.state::<Shell>().engine.clone();
    let built = app
        .updater_builder()
        .on_before_exit(move || {
            if let Some(engine) = &engine {
                engine.stop();
            }
        })
        .build();
    match built {
        Ok(updater) => Ok(Some(updater)),
        Err(tauri_plugin_updater::Error::EmptyEndpoints) => Ok(None),
        Err(e) => Err(e.into()),
    }
}

/// Whether an update can replace this copy: macOS runs a download opened where it landed from a place of its own.
#[cfg(target_os = "macos")]
fn replaceable() -> bool {
    std::env::current_exe().ok().as_deref().and_then(crate::place::bundle_of).is_some_and(|bundle| !crate::place::translocated(bundle))
}

#[cfg(not(target_os = "macos"))]
fn replaceable() -> bool {
    true
}

/// Whether a release newer than this Ukoo is waiting, fetched first when it's a new one.
async fn look(app: &AppHandle, updater: &Updater) -> Result<bool> {
    let Some(update) = updater.check().await? else { return Ok(false) };
    let folder = folder(app)?;
    if waiting_version(&folder).as_deref() != Some(update.version.as_str()) {
        let package = update.download(|_, _| {}, || {}).await?;
        keep(app, &folder, &update, &package)?;
    }
    Ok(true)
}

/// Where an update waits: the app's own cache, since an update is the app's, not one person's Ukoo folder's.
fn folder(app: &AppHandle) -> Result<PathBuf> {
    Ok(app.path().app_cache_dir()?.join("update"))
}

fn waiting_version(folder: &Path) -> Option<String> {
    let release: serde_json::Value = serde_json::from_slice(&fs::read(folder.join(RELEASE)).ok()?).ok()?;
    Some(release.get("version")?.as_str()?.to_string())
}

fn keep(app: &AppHandle, folder: &Path, update: &Update, package: &[u8]) -> Result<()> {
    let updates = app.state::<Updates>();
    let _held = updates.held.lock().unwrap();
    fs::create_dir_all(folder).with_context(|| format!("can't make {}", folder.display()))?;
    // The release goes last, so one on disk always has its whole package beside it.
    fs::remove_file(folder.join(RELEASE)).ok();
    write_whole(&folder.join(PACKAGE), package)?;
    write_whole(&folder.join(RELEASE), &serde_json::to_vec(&update.raw_json)?)
}

/// Writes under another name first, so the file is never seen half written.
fn write_whole(path: &Path, bytes: &[u8]) -> Result<()> {
    let part = path.with_extension("part");
    fs::write(&part, bytes).with_context(|| format!("can't write {}", part.display()))?;
    fs::rename(&part, path).with_context(|| format!("can't put {} in place", path.display()))
}

/// The waiting update when it's newer than this Ukoo. It's taken off the disk either way, so a package that won't go
/// in is never tried twice.
fn take(app: &AppHandle, updater: &Updater) -> Result<Option<(Update, Vec<u8>)>> {
    let updates = app.state::<Updates>();
    let _held = updates.held.lock().unwrap();
    let folder = folder(app)?;
    let waiting = fs::read(folder.join(RELEASE)).and_then(|release| Ok((release, fs::read(folder.join(PACKAGE))?)));
    fs::remove_dir_all(&folder).ok();
    let Ok((release, package)) = waiting else { return Ok(None) };
    let update = updater.restore_update(serde_json::from_slice(&release)?)?;
    Ok(update.map(|update| (update, package)))
}

/// Puts `update` in and starts Ukoo again on it. On Windows its installer does both, and the app ends as it starts.
fn put_in(app: &AppHandle, update: &Update, package: &[u8]) -> Result<()> {
    update.install(package)?;
    reopen(app)?;
    app.exit(0);
    Ok(())
}

/// What the helper does: waits for the app ($1) to end, since a second app can't start while it holds the Ukoo folder,
/// then opens Ukoo.app ($2) with the app's own arguments.
#[cfg(target_os = "macos")]
const REOPEN: &str = r#"while kill -0 "$1" 2>/dev/null; do sleep 0.2; done
app=$2
shift 2
[ $# -gt 0 ] && exec /usr/bin/open "$app" --args "$@"
exec /usr/bin/open "$app""#;

/// Opens Ukoo again once this app has ended, as it was started.
#[cfg(target_os = "macos")]
fn reopen(_: &AppHandle) -> Result<()> {
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};
    let program = std::env::current_exe()?;
    let bundle = crate::place::bundle_of(&program).context("Ukoo isn't running from inside its app")?;
    Command::new("/bin/sh")
        .args(["-c", REOPEN, "sh"])
        .arg(std::process::id().to_string())
        .arg(bundle)
        .args(std::env::args_os().skip(1).filter(|arg| !arg.to_string_lossy().starts_with("-psn_")))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .context("can't start what opens Ukoo again")?;
    Ok(())
}

/// Windows' installer starts Ukoo again by itself, so only other systems get here.
#[cfg(not(target_os = "macos"))]
fn reopen(app: &AppHandle) -> Result<()> {
    app.restart()
}

/// Offers Restart to update in the menu, after Open Ukoo.
fn offer(app: &AppHandle) {
    let updates = app.state::<Updates>();
    let Some(menu) = updates.menu.get() else { return };
    if menu.get(RESTART).is_some() {
        return;
    }
    let added = MenuItem::with_id(app, RESTART, "Restart to update", true, None::<&str>).and_then(|item| {
        let at = menu.items()?.iter().position(|item| item.id().as_ref() == "open").map_or(0, |open| open + 1);
        menu.insert(&item, at)
    });
    if let Err(e) = added {
        eprintln!("Ukoo: no Restart to update in the menu: {e}");
    }
}

fn withdraw(app: &AppHandle) {
    let updates = app.state::<Updates>();
    let Some(menu) = updates.menu.get() else { return };
    if let Some(item) = menu.get(RESTART) {
        menu.remove(&item).ok();
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    #[test]
    fn the_helper_opens_the_app_only_once_the_old_one_has_ended() {
        let folder = std::env::temp_dir().join(format!("ukoo-reopen-test-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let opened = folder.join("opened");
        // A stand-in for /usr/bin/open, which says what it was given.
        let script = REOPEN.replace("/usr/bin/open", &format!("echo >{} ", opened.display()));
        let mut app = std::process::Command::new("/bin/sleep").arg("0.5").spawn().unwrap();
        let mut helper = std::process::Command::new("/bin/sh")
            .args(["-c", &script, "sh"])
            .arg(app.id().to_string())
            .arg("/Applications/Ukoo.app")
            .args(["--home", "/tmp/a home"])
            .spawn()
            .unwrap();
        std::thread::sleep(Duration::from_millis(200));
        assert!(!opened.exists(), "nothing opens while the app runs");
        app.wait().unwrap();
        assert!(helper.wait().unwrap().success());
        assert_eq!(std::fs::read_to_string(&opened).unwrap().trim(), "/Applications/Ukoo.app --args --home /tmp/a home");
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
