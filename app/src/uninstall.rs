//! Settings' Uninstall, which the page asks the app for: Fren stops for good, `ukoo uninstall` takes off what setup put on
//! this computer (the memory too, when nothing is kept), and a helper removes the app itself once it has quit.

#[cfg(any(target_os = "macos", windows))]
use std::path::PathBuf;
#[cfg(any(target_os = "macos", windows))]
use std::process::Stdio;
use std::sync::atomic::Ordering;
use std::time::Duration;

use serde::Deserialize;
use tauri::{AppHandle, Manager, Webview};

use crate::Shell;

/// How long a finished uninstall waits for Done before the app quits by itself.
const QUIT_AFTER: Duration = Duration::from_secs(120);

/// What uninstalling keeps, as the page names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Keep {
    /// The memory and its key, for when Ukoo is installed again.
    Memory,
    Nothing,
}

/// The page's Uninstall: once Fren has stopped and all but the app is gone, what couldn't be removed, a line each; or why
/// nothing was. Closing the window then quits the app (main.rs), and the app goes after it.
#[tauri::command]
pub async fn uninstall(app: AppHandle, webview: Webview, keep: Keep) -> Result<Vec<String>, String> {
    let shell = app.state::<Shell>();
    let engine = shell.engine.clone().ok_or("This window shows `ukoo talk`'s Fren: `ukoo uninstall` in a terminal takes it off.")?;
    let page = shell.address.borrow().clone();
    let asking = webview.url().map_err(|e| e.to_string())?;
    if page.is_none_or(|page| page.origin() != asking.origin()) {
        return Err("Only Fren's own page can uninstall Ukoo.".into());
    }
    if shell.uninstalling.swap(true, Ordering::SeqCst) {
        return Err("Ukoo is being uninstalled already.".into());
    }
    engine.clone().stop_for_good().await;
    let mut left = match engine.uninstall(keep == Keep::Nothing).await {
        Ok(left) => left,
        Err(e) => {
            shell.uninstalling.store(false, Ordering::SeqCst);
            return Err(format!("{e:#}. Fren has stopped: quit Ukoo and open it again to talk."));
        }
    };
    left.extend(remove_app(&app));
    shell.uninstalled.store(true, Ordering::SeqCst);
    let quitting = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(QUIT_AFTER).await;
        quitting.exit(0);
    });
    Ok(left)
}

/// What the helper does once the app has ended: removes Ukoo.app, what macOS kept for its window, and its permissions.
/// $1 is the app's process, $2 its identifier and $3 Ukoo.app, or nothing when it stays.
#[cfg(target_os = "macos")]
const HELPER: &str = r#"[ -n "$HOME" ] && [ -n "$2" ] || exit 1
while kill -0 "$1" 2>/dev/null; do sleep 0.2; done
[ -n "$3" ] && rm -rf -- "$3"
for kept in "WebKit/$2" "Caches/$2" "HTTPStorages/$2" "HTTPStorages/$2.binarycookies" "Application Support/$2" "Saved Application State/$2.savedState"; do
  rm -rf -- "$HOME/Library/$kept"
done
defaults delete "$2" >/dev/null 2>&1
rm -f -- "$HOME/Library/Preferences/$2.plist"
tccutil reset All "$2" >/dev/null 2>&1
exit 0"#;

/// The app's own part, which can only go once it has quit. The helper starts now, so the app goes even if it's
/// force-quit. What stays, a line each.
#[cfg(target_os = "macos")]
fn remove_app(app: &AppHandle) -> Vec<String> {
    use std::os::unix::process::CommandExt;
    let identifier = app.config().identifier.clone();
    // The helper removes folders named after it in the person's Library.
    if !identifier.starts_with("network.ukoo.") || identifier.contains('/') {
        return vec![format!("The app stays: {identifier} isn't the name Ukoo gives it.")];
    }
    let mut left = Vec::new();
    let bundle = bundle().unwrap_or_else(|why| {
        left.push(why);
        PathBuf::new()
    });
    let spawned = std::process::Command::new("/bin/sh")
        .args(["-c", HELPER, "sh"])
        .arg(std::process::id().to_string())
        .arg(&identifier)
        .arg(&bundle)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn();
    if let Err(e) = spawned {
        left.push(format!("The app and what its window kept stay: {e}"));
    }
    std::fs::remove_file(std::env::temp_dir().join("ukoo-setup.command")).ok();
    left
}

/// Ukoo.app, which the running program is inside, when this account can remove it; or why it stays.
#[cfg(target_os = "macos")]
fn bundle() -> Result<PathBuf, String> {
    let program = std::env::current_exe().map_err(|e| format!("The app stays: {e}"))?;
    let bundle = program
        .ancestors()
        .nth(3)
        .filter(|bundle| bundle.extension().is_some_and(|ext| ext == "app") && bundle.join("Contents/Info.plist").is_file())
        .ok_or_else(|| format!("The app stays: {} isn't inside an app.", program.display()))?;
    let name = bundle.file_name().map_or_else(String::new, |name| name.to_string_lossy().into_owned());
    // Opened where it was downloaded, macOS runs a copy from a place it keeps to itself, which can't be removed.
    if bundle.components().any(|part| part.as_os_str() == "AppTranslocation") {
        return Err(format!("{name} stays: macOS opened it where it was downloaded. Drag it to the Trash."));
    }
    let parent = bundle.parent().unwrap_or(std::path::Path::new("/"));
    if !writable(parent) {
        return Err(format!("{name} stays: this account can't remove it from {}. Drag it to the Trash.", parent.display()));
    }
    Ok(bundle.to_path_buf())
}

#[cfg(target_os = "macos")]
fn writable(folder: &std::path::Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let Ok(path) = std::ffi::CString::new(folder.as_os_str().as_bytes()) else { return false };
    // SAFETY: access only reads the path, which ends in NUL.
    unsafe { libc::access(path.as_ptr(), libc::W_OK) == 0 }
}

/// What the helper does once the app has ended: starts Ukoo's own uninstaller, which removes the program, its Start menu
/// entry and its place in Settings › Apps, and removes what the window kept.
#[cfg(windows)]
const HELPER: &str = r#"param([int]$App, [string]$Uninstaller, [string]$Local, [string]$Roaming)
$ErrorActionPreference = 'SilentlyContinue'
Wait-Process -Id $App
if ($Uninstaller) { Start-Process -FilePath $Uninstaller -ArgumentList '/P' }
foreach ($kept in @($Local, $Roaming)) {
  for ($try = 0; $kept -and (Test-Path -LiteralPath $kept) -and $try -lt 20; $try++) {
    Remove-Item -LiteralPath $kept -Recurse -Force
    Start-Sleep -Milliseconds 500
  }
}
Remove-Item -LiteralPath $PSCommandPath -Force
"#;

/// The app's own part, which can only go once it has quit: Windows won't delete a running program. The helper starts
/// now, so the app goes even if it's ended another way. What stays, a line each.
#[cfg(windows)]
fn remove_app(app: &AppHandle) -> Vec<String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let mut left = Vec::new();
    let uninstaller = std::env::current_exe()
        .ok()
        .and_then(|program| Some(program.parent()?.join("uninstall.exe")))
        .filter(|uninstaller| uninstaller.is_file());
    if uninstaller.is_none() {
        left.push("The program stays: its uninstaller isn't beside it. Settings › Apps removes it.".to_string());
    }
    // The window's data, in folders Tauri names after the app.
    let identifier = app.config().identifier.clone();
    let kept = |folder: tauri::Result<PathBuf>| folder.ok().filter(|folder| folder.ends_with(&identifier)).unwrap_or_default();
    let (local, roaming) = (kept(app.path().app_local_data_dir()), kept(app.path().app_data_dir()));
    let script = std::env::temp_dir().join("ukoo-uninstall.ps1");
    let spawned = std::fs::write(&script, HELPER).and_then(|()| {
        std::process::Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-WindowStyle", "Hidden", "-File"])
            .arg(&script)
            .arg("-App")
            .arg(std::process::id().to_string())
            .arg("-Uninstaller")
            .arg(uninstaller.unwrap_or_default())
            .arg("-Local")
            .arg(local)
            .arg("-Roaming")
            .arg(roaming)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map(drop)
    });
    if let Err(e) = spawned {
        left.push(format!("The program and what its window kept stay: {e}"));
    }
    left
}

#[cfg(not(any(target_os = "macos", windows)))]
fn remove_app(_: &AppHandle) -> Vec<String> {
    vec!["The app stays: remove it the way it was installed.".to_string()]
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    #[test]
    fn the_helper_waits_for_the_app_to_end_then_removes_it() {
        let home = std::env::temp_dir().join(format!("ukoo-app-uninstall-{}", std::process::id()));
        std::fs::remove_dir_all(&home).ok();
        let identifier = "network.ukoo.Ukoo.helper-test";
        let (bundle, library) = (home.join("Applications/Ukoo test.app"), home.join("Library"));
        let kept = [
            library.join("WebKit").join(identifier),
            library.join("Caches").join(identifier),
            library.join("Saved Application State").join(format!("{identifier}.savedState")),
        ];
        let others = library.join("WebKit/network.ukoo.Ukoo");
        for folder in kept.iter().chain([&bundle.join("Contents/MacOS"), &others]) {
            std::fs::create_dir_all(folder).unwrap();
        }
        // The app: a process that ends in half a second.
        let mut app = std::process::Command::new("/bin/sleep").arg("0.5").spawn().unwrap();
        let mut helper = std::process::Command::new("/bin/sh")
            .args(["-c", HELPER, "sh"])
            .arg(app.id().to_string())
            .arg(identifier)
            .arg(&bundle)
            .env("HOME", &home)
            .spawn()
            .unwrap();
        std::thread::sleep(Duration::from_millis(200));
        assert!(bundle.exists(), "nothing goes while the app runs");
        app.wait().unwrap();
        assert!(helper.wait().unwrap().success());
        assert!(!bundle.exists() && kept.iter().all(|folder| !folder.exists()));
        assert!(others.exists(), "another app's data stays");
        std::fs::remove_dir_all(&home).unwrap();
    }
}
