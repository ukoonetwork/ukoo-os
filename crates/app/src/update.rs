//! Updates, in release builds only: `tauri.release.json` gives them the address to look at. Ukoo looks once a day, a
//! small file; a newer release is fetched only on Download, or by itself when Settings says so, since some connections
//! are paid by the megabyte. Signed for its version by the key in tauri.conf.json, it waits on disk until Restart to
//! update or the next start.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use anyhow::{Context, Result};
use serde::Serialize;
use serde_json::{Value, json};
use tauri::menu::{Menu, MenuItem};
use tauri::{AppHandle, Emitter, Manager, Webview, Wry};
use tauri_plugin_updater::{Update, Updater, UpdaterExt};

use crate::Shell;

/// After start, so looking never slows Fren's own start.
const FIRST_LOOK: Duration = Duration::from_secs(60);
const EVERY: Duration = Duration::from_secs(24 * 60 * 60);
pub const RESTART: &str = "restart-to-update";
pub const DOWNLOAD: &str = "download-update";
/// The waiting release as the releases page described it, and its package.
const RELEASE: &str = "release.json";
const PACKAGE: &str = "package";
/// In the app's config folder: whether Ukoo looks once a day, and whether updates download by themselves.
const SETTINGS: &str = "updates.json";
/// In the app's cache, beside the update folder: the version an update was put in as, so the new app can say so once.
const PUT_IN: &str = "updated.json";

#[derive(Default)]
pub struct Updates {
    /// Held while the waiting update is written or taken, so it's never read half written.
    held: Mutex<()>,
    menu: OnceLock<Menu<Wry>>,
    offer: Mutex<Option<Offer>>,
    /// The newer release last found, for Download to fetch.
    found: Mutex<Option<Update>>,
    fetching: AtomicBool,
    /// Settings' Install asked for it: once the release is fetched, Ukoo restarts on it.
    install: AtomicBool,
}

/// What the page and the menu show of an update.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Offer {
    version: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    size: Option<u64>,
    state: Stage,
    #[serde(skip_serializing_if = "Option::is_none")]
    percent: Option<u8>,
    auto: bool,
    /// The release's notes, which the page shows as What's new.
    #[serde(skip_serializing_if = "Option::is_none")]
    notes: Option<String>,
    /// Settings' Install was clicked: Ukoo restarts on the release once it's fetched.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    install: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Stage {
    Available,
    Downloading,
    Ready,
    Installed,
}

/// Looks a minute after start and then once a day, and offers what it finds in `menu` and on the page.
pub async fn watch(app: AppHandle, menu: Menu<Wry>) {
    app.state::<Updates>().menu.set(menu).ok();
    say_put_in(&app);
    let updater = match updater(&app) {
        Ok(Some(updater)) if replaceable() => updater,
        Ok(Some(_)) => {
            eprintln!("Ukoo: no updates here. {MOVE_IT}");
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
        if !daily(&app) {
            tokio::time::sleep(EVERY).await;
            continue;
        }
        if let Err(e) = look(&app, &updater).await {
            eprintln!("Ukoo: looking for an update: {e:#}");
        }
        tokio::time::sleep(EVERY).await;
    }
}

/// At start, before Fren: an update that's waiting goes in, and Ukoo starts again on it. True when it has.
pub fn put_in_waiting(app: &AppHandle) -> bool {
    if asks_first() {
        return false;
    }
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

/// Restart to update, from the menu or the page.
pub fn restart(app: &AppHandle) {
    let app = app.clone();
    // Off the main thread: unpacking takes a moment, and on Windows Fren stops first.
    tauri::async_runtime::spawn_blocking(move || {
        let done = updater(&app)
            .and_then(|updater| updater.context("this build has no updates"))
            .and_then(|updater| take(&app, &updater)?.context("the update isn't waiting any more"))
            .and_then(|(update, package)| {
                let done = put_in(&app, &update, &package);
                // The password prompt was cancelled, say: the update waits for the next Restart to update.
                if done.is_err() && asks_first() {
                    keep(&app, &folder(&app)?, &update, &package)?;
                }
                done
            });
        if let Err(e) = done {
            eprintln!("Ukoo: the update didn't go in: {e:#}");
            let waits = folder(&app).is_ok_and(|folder| waiting_version(&folder).is_some());
            if !waits {
                set(&app, None);
            }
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

#[cfg(windows)]
fn replaceable() -> bool {
    true
}

#[cfg(target_os = "linux")]
use crate::linux::replaceable;

/// Whether putting an update in asks for a password, as the .deb's does: then it waits for Restart to update, since a
/// prompt at start would come out of nowhere.
fn asks_first() -> bool {
    #[cfg(target_os = "linux")]
    return crate::linux::package() == Some(crate::linux::Package::Deb);
    #[cfg(not(target_os = "linux"))]
    false
}

/// What to do where `replaceable` says no.
const MOVE_IT: &str = if cfg!(target_os = "linux") {
    "Ukoo can't replace itself where it is: put its file in a folder of yours."
} else {
    "Move Ukoo to Applications first: it gets updates there."
};

/// Looks for a release newer than this Ukoo: one already fetched is ready, and a new one is fetched only when
/// updates download by themselves.
async fn look(app: &AppHandle, updater: &Updater) -> Result<()> {
    let Some(update) = updater.check().await? else { return Ok(()) };
    let offer = Offer {
        version: update.version.clone(),
        size: size_of(&update),
        state: Stage::Available,
        percent: None,
        auto: auto(app),
        notes: notes_in(update.body.as_deref()),
        install: false,
    };
    if waiting_version(&folder(app)?).as_deref() == Some(update.version.as_str()) {
        set(app, Some(Offer { state: Stage::Ready, ..offer }));
        return Ok(());
    }
    *app.state::<Updates>().found.lock().unwrap() = Some(update);
    let busy = app.state::<Updates>().fetching.load(Ordering::SeqCst);
    if !busy {
        set(app, Some(offer.clone()));
    }
    if offer.auto && !busy {
        fetch(app.clone()).await;
    }
    Ok(())
}

/// A release's notes, when it has any to show.
fn notes_in(body: Option<&str>) -> Option<String> {
    body.map(str::trim).filter(|notes| !notes.is_empty()).map(str::to_string)
}

/// The package's size, which `cargo xtask release` writes beside each platform's address; none from an older feed.
fn size_of(update: &Update) -> Option<u64> {
    size_in(&update.raw_json, update.download_url.as_str())
}

/// By the address, since Linux has a package for each way it's installed.
fn size_in(feed: &Value, address: &str) -> Option<u64> {
    feed["platforms"].as_object()?.values().find(|package| package["url"] == address)?["size"].as_u64()
}

/// Fetches the release last found, saying how far it's got, and offers Restart once it's whole.
async fn fetch(app: AppHandle) {
    let updates = app.state::<Updates>();
    let Some(update) = updates.found.lock().unwrap().clone() else { return };
    if updates.fetching.swap(true, Ordering::SeqCst) {
        return;
    }
    let offer = Offer {
        version: update.version.clone(),
        size: size_of(&update),
        state: Stage::Downloading,
        percent: Some(0),
        auto: auto(&app),
        notes: notes_in(update.body.as_deref()),
        install: updates.install.load(Ordering::SeqCst),
    };
    set(&app, Some(offer.clone()));
    let (mut got, mut shown) = (0u64, 0u8);
    let fetched = update
        .download(
            |chunk, length| {
                got += chunk as u64;
                let Some(whole) = length.or(offer.size).filter(|whole| *whole > 0) else { return };
                let percent = (got * 100 / whole).min(99) as u8;
                if percent != shown {
                    shown = percent;
                    set(&app, Some(Offer { percent: Some(percent), install: updates.install.load(Ordering::SeqCst), ..offer.clone() }));
                }
            },
            || {},
        )
        .await
        .map_err(anyhow::Error::from)
        .and_then(|package| keep(&app, &folder(&app)?, &update, &package));
    updates.fetching.store(false, Ordering::SeqCst);
    let install = updates.install.swap(false, Ordering::SeqCst);
    match fetched {
        Ok(()) => {
            set(&app, Some(Offer { state: Stage::Ready, percent: None, auto: auto(&app), install, ..offer }));
            if install {
                restart(&app);
            }
        }
        Err(e) => {
            eprintln!("Ukoo: fetching the update: {e:#}");
            set(&app, Some(Offer { state: Stage::Available, percent: None, auto: auto(&app), install: false, ..offer }));
        }
    }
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

fn install(update: &Update, package: &[u8]) -> Result<()> {
    // The updater's own way with a .deb goes on after a Cancel: to a password box of its own, then to `sudo`.
    #[cfg(target_os = "linux")]
    if asks_first() {
        update.verify(package)?;
        return crate::linux::install_deb(package);
    }
    Ok(update.install(package)?)
}

/// Puts `update` in and starts Ukoo again on it. On Windows its installer does both, and the app ends as it starts.
fn put_in(app: &AppHandle, update: &Update, package: &[u8]) -> Result<()> {
    if let Ok(cache) = app.path().app_cache_dir() {
        fs::write(cache.join(PUT_IN), json!({ "version": update.version, "notes": update.body }).to_string()).ok();
    }
    install(update, package)?;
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

#[cfg(target_os = "linux")]
fn reopen(_: &AppHandle) -> Result<()> {
    crate::linux::reopen()
}

/// Windows' installer starts Ukoo again by itself, so it never gets here.
#[cfg(windows)]
fn reopen(app: &AppHandle) -> Result<()> {
    app.restart()
}

/// Once after an update went in: the page says what Ukoo was updated to.
fn say_put_in(app: &AppHandle) {
    let Ok(file) = app.path().app_cache_dir().map(|cache| cache.join(PUT_IN)) else { return };
    let Ok(put_in) = fs::read(&file) else { return };
    fs::remove_file(&file).ok();
    let put_in = serde_json::from_slice::<Value>(&put_in).unwrap_or_default();
    let Some(version) = put_in["version"].as_str() else { return };
    if version == app.package_info().version.to_string() {
        let notes = notes_in(put_in["notes"].as_str());
        let offer = Offer {
            version: version.to_string(),
            size: None,
            state: Stage::Installed,
            percent: None,
            auto: auto(app),
            notes,
            install: false,
        };
        *app.state::<Updates>().offer.lock().unwrap() = Some(offer);
    }
}

fn kept(app: &AppHandle) -> Value {
    let Ok(folder) = app.path().app_config_dir() else { return json!({}) };
    fs::read(folder.join(SETTINGS)).ok().and_then(|kept| serde_json::from_slice(&kept).ok()).unwrap_or_else(|| json!({}))
}

/// Whether updates download and go in by themselves: on unless Settings turned it off, so no one is left on an old one.
fn auto(app: &AppHandle) -> bool {
    on_unless_off(&kept(app), "auto")
}

/// Whether Ukoo looks for an update once a day: on unless Settings turned it off.
pub fn daily(app: &AppHandle) -> bool {
    on_unless_off(&kept(app), "daily")
}

fn on_unless_off(kept: &Value, name: &str) -> bool {
    kept[name] != false
}

fn keep_setting(app: &AppHandle, name: &str, on: bool) -> Result<()> {
    let folder = app.path().app_config_dir()?;
    fs::create_dir_all(&folder)?;
    let mut kept = kept(app);
    if !kept.is_object() {
        kept = json!({});
    }
    kept[name] = json!(on);
    write_whole(&folder.join(SETTINGS), kept.to_string().as_bytes())
}

/// What there is to say about an update now, as the page reads it, with the version running and both settings.
fn said(app: &AppHandle) -> Value {
    let mut said = app.state::<Updates>().offer.lock().unwrap().as_ref().map_or_else(|| json!({ "auto": auto(app) }), |offer| json!(offer));
    said["current"] = json!(app.package_info().version.to_string());
    said["daily"] = json!(daily(app));
    said
}

/// Keeps `offer`, tells the page, and puts the menu's line for it after Open Ukoo: Download, how far, or Restart.
fn set(app: &AppHandle, offer: Option<Offer>) {
    let updates = app.state::<Updates>();
    *updates.offer.lock().unwrap() = offer.clone();
    app.emit("update", said(app)).ok();
    let Some(menu) = updates.menu.get() else { return };
    let (id, text, enabled) = match &offer {
        Some(Offer { state: Stage::Available, size, .. }) => {
            (DOWNLOAD, size.map_or("Download update".to_string(), |size| format!("Download update ({})", megabytes(size))), true)
        }
        Some(Offer { state: Stage::Downloading, percent, .. }) => {
            (DOWNLOAD, format!("Downloading update, {}%", percent.unwrap_or(0)), false)
        }
        Some(Offer { state: Stage::Ready, .. }) => (RESTART, "Restart to update".to_string(), true),
        _ => ("", String::new(), false),
    };
    for other in [DOWNLOAD, RESTART].into_iter().filter(|other| *other != id) {
        if let Some(item) = menu.get(other) {
            menu.remove(&item).ok();
        }
    }
    if id.is_empty() {
        return;
    }
    if let Some(item) = menu.get(id).and_then(|item| item.as_menuitem().cloned()) {
        item.set_text(&text).ok();
        item.set_enabled(enabled).ok();
        return;
    }
    let added = MenuItem::with_id(app, id, &text, enabled, None::<&str>).and_then(|item| {
        let at = menu.items()?.iter().position(|item| item.id().as_ref() == "open").map_or(0, |open| open + 1);
        menu.insert(&item, at)
    });
    if let Err(e) = added {
        eprintln!("Ukoo: no update line in the menu: {e}");
    }
}

/// "44 MB", as the menu and the page say it.
fn megabytes(bytes: u64) -> String {
    format!("{} MB", (bytes + 500_000) / 1_000_000)
}

/// Download update, from the menu.
pub fn download(app: &AppHandle) {
    tauri::async_runtime::spawn(fetch(app.clone()));
}

/// The page asks what there is to say about an update. "Updated to" is said once.
#[tauri::command]
pub fn update(app: AppHandle, webview: Webview) -> Result<Value, String> {
    asked_by_page(&app, &webview)?;
    let now = said(&app);
    let updates = app.state::<Updates>();
    let mut offer = updates.offer.lock().unwrap();
    if offer.as_ref().is_some_and(|offer| offer.state == Stage::Installed) {
        *offer = None;
    }
    Ok(now)
}

#[tauri::command]
pub fn download_update(app: AppHandle, webview: Webview) -> Result<Value, String> {
    asked_by_page(&app, &webview)?;
    if app.state::<Updates>().found.lock().unwrap().is_none() {
        return Err("There's no update to download.".into());
    }
    download(&app);
    Ok(said(&app))
}

#[tauri::command]
pub fn restart_to_update(app: AppHandle, webview: Webview) -> Result<(), String> {
    asked_by_page(&app, &webview)?;
    restart(&app);
    Ok(())
}

/// Settings' Check for updates: looks now, as the daily look does.
#[tauri::command]
pub async fn check_update(app: AppHandle, webview: Webview) -> Result<Value, String> {
    asked_by_page(&app, &webview)?;
    let updater = updater(&app).map_err(|e| format!("{e:#}"))?.ok_or("This copy of Ukoo doesn't get updates.")?;
    if !replaceable() {
        return Err(MOVE_IT.into());
    }
    look(&app, &updater).await.map_err(|e| {
        eprintln!("Ukoo: looking for an update: {e:#}");
        "Couldn't reach the updates page. Check the connection and try again.".to_string()
    })?;
    Ok(said(&app))
}

/// Settings' Install: fetches the release found, if it isn't already, and restarts on it.
#[tauri::command]
pub fn install_update(app: AppHandle, webview: Webview) -> Result<Value, String> {
    asked_by_page(&app, &webview)?;
    let updates = app.state::<Updates>();
    let state = updates.offer.lock().unwrap().as_ref().map(|offer| offer.state);
    match state {
        Some(Stage::Ready) => restart(&app),
        Some(Stage::Available | Stage::Downloading) => {
            updates.install.store(true, Ordering::SeqCst);
            let offer = updates.offer.lock().unwrap().clone();
            set(&app, offer.map(|offer| Offer { install: true, ..offer }));
            download(&app);
        }
        _ => return Err("There's no update to install.".into()),
    }
    Ok(said(&app))
}

/// Settings' Auto update: on, a release already found starts downloading.
#[tauri::command]
pub fn set_update_auto(app: AppHandle, webview: Webview, on: bool) -> Result<Value, String> {
    asked_by_page(&app, &webview)?;
    keep_setting(&app, "auto", on).map_err(|e| format!("{e:#}"))?;
    let offer = app.state::<Updates>().offer.lock().unwrap().clone();
    match offer {
        Some(offer) => {
            set(&app, Some(Offer { auto: on, ..offer.clone() }));
            if on && offer.state == Stage::Available {
                download(&app);
            }
            Ok(said(&app))
        }
        None => Ok(said(&app)),
    }
}

/// Settings' Check for new updates daily.
#[tauri::command]
pub fn set_update_daily(app: AppHandle, webview: Webview, on: bool) -> Result<Value, String> {
    asked_by_page(&app, &webview)?;
    keep_setting(&app, "daily", on).map_err(|e| format!("{e:#}"))?;
    if let Some(engine) = &app.state::<Shell>().engine {
        engine.set_looks(on);
    }
    Ok(said(&app))
}

fn asked_by_page(app: &AppHandle, webview: &Webview) -> Result<(), String> {
    if app.state::<Shell>().shows_its_page(webview) { Ok(()) } else { Err("Only Fren's own page can ask.".into()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn updates_download_by_themselves_until_settings_turns_it_off() {
        assert!(on_unless_off(&json!({}), "auto"), "a new install, or one from before Auto update was on by default");
        assert!(on_unless_off(&json!({ "daily": false }), "auto"));
        assert!(!on_unless_off(&json!({ "auto": false }), "auto"));
        assert!(on_unless_off(&json!({ "auto": true }), "auto"));
    }

    #[test]
    fn an_offer_carries_its_release_notes_to_the_page() {
        let offer = Offer {
            version: "0.0.5".into(),
            size: Some(44_243_355),
            state: Stage::Available,
            percent: None,
            auto: false,
            notes: notes_in(Some("  Fren keeps up on slower computers\n")),
            install: false,
        };
        assert_eq!(
            json!(offer),
            json!({ "version": "0.0.5", "size": 44_243_355, "state": "available", "auto": false, "notes": "Fren keeps up on slower computers" })
        );
        assert_eq!(notes_in(Some(" \n ")), None, "a release with no notes shows none");
        assert_eq!(notes_in(None), None);
    }

    #[test]
    fn a_package_s_size_is_its_own() {
        let feed = json!({ "platforms": {
            "linux-x86_64": { "url": "https://example.com/Ukoo-linux.AppImage", "size": 90 },
            "linux-x86_64-deb": { "url": "https://example.com/Ukoo-linux.deb", "size": 40 },
        } });
        assert_eq!(size_in(&feed, "https://example.com/Ukoo-linux.deb"), Some(40));
        assert_eq!(size_in(&feed, "https://example.com/Ukoo-mac.app.tar.gz"), None);
    }

    #[cfg(target_os = "macos")]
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
