//! What only Linux needs: which of the two packages this copy came in (an AppImage, one file its owner can replace, or
//! the .deb, which the system installs and removes with an admin password), and programs of the system's run as if from
//! outside the AppImage.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context, Result};
use tauri::utils::config::BundleType;
use tauri::utils::platform::bundle_type;

/// The .deb's name to dpkg, from productName in tauri.conf.json.
const DEB: &str = "ukoo";

#[derive(Clone, Debug, PartialEq)]
pub enum Package {
    AppImage(PathBuf),
    Deb,
}

/// None for a build run from its build folder.
pub fn package() -> Option<Package> {
    packaged(bundle_type(), std::env::var_os("APPIMAGE").map(PathBuf::from))
}

fn packaged(kind: Option<BundleType>, file: Option<PathBuf>) -> Option<Package> {
    match kind? {
        BundleType::AppImage => file.filter(|file| file.is_absolute()).map(Package::AppImage),
        BundleType::Deb => Some(Package::Deb),
        _ => None,
    }
}

/// What starts Ukoo again: the AppImage, or the program the .deb installed, which an update may have replaced.
pub fn program() -> Result<PathBuf> {
    match package() {
        Some(Package::AppImage(file)) => Ok(file),
        Some(Package::Deb) => Ok(PathBuf::from("/usr/bin/ukoo-app")),
        None => Ok(std::env::current_exe()?),
    }
}

pub fn writable(path: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let Ok(path) = std::ffi::CString::new(path.as_os_str().as_bytes()) else { return false };
    // SAFETY: access only reads the path, which ends in NUL.
    unsafe { libc::access(path.as_ptr(), libc::W_OK) == 0 }
}

/// Whether an update can replace this copy.
pub fn replaceable() -> bool {
    match package() {
        Some(Package::AppImage(file)) => writable(&file) && file.parent().is_some_and(writable),
        Some(Package::Deb) => true,
        None => false,
    }
}

/// `command` without what the AppImage set for the app's own window: with it, a system program would load the
/// AppImage's libraries in place of its own.
pub fn outside(command: &mut Command) -> &mut Command {
    if let Some(mount) = std::env::var_os("APPDIR").and_then(|mount| mount.into_string().ok()).filter(|mount| !mount.is_empty()) {
        for (name, value) in std::env::vars_os() {
            let Some(value) = value.to_str() else { continue };
            match without(&mount, value) {
                None => {}
                Some(left) if left.is_empty() => drop(command.env_remove(&name)),
                Some(left) => drop(command.env(&name, left)),
            }
        }
        for name in ["APPDIR", "APPIMAGE", "ARGV0", "OWD", "GTK_THEME", "GSETTINGS_SCHEMA_DIR"] {
            command.env_remove(name);
        }
    }
    command
}

/// `value`, a list of paths, without those inside `mount`; none when there are none.
fn without(mount: &str, value: &str) -> Option<String> {
    let inside = |path: &str| path.strip_prefix(mount).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'));
    value.split(':').any(inside).then(|| value.split(':').filter(|path| !path.is_empty() && !inside(path)).collect::<Vec<_>>().join(":"))
}

/// Installs a .deb already checked, asking for the admin password once, in the system's own prompt.
pub fn install_deb(package: &[u8]) -> Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    let folder = std::env::temp_dir().join(format!("ukoo-update-{}", std::process::id()));
    std::fs::remove_dir_all(&folder).ok();
    // Made new and closed to others, so no one else on the computer can swap what gets installed.
    std::fs::DirBuilder::new().mode(0o700).create(&folder)?;
    let file = folder.join("ukoo.deb");
    let done = std::fs::write(&file, package)
        .map_err(anyhow::Error::from)
        .and_then(|()| as_admin(Command::new("pkexec").args(["dpkg", "-i"]).arg(&file)));
    std::fs::remove_dir_all(&folder).ok();
    done
}

/// Runs a pkexec command; an error when it was cancelled or failed.
fn as_admin(command: &mut Command) -> Result<()> {
    let status = outside(command).stdin(Stdio::null()).status().context("can't ask for the admin password")?;
    // 126 and 127 are pkexec's own: the prompt was cancelled, or the password wasn't given.
    anyhow::ensure!(!matches!(status.code(), Some(126 | 127)), "the admin password wasn't given");
    anyhow::ensure!(status.success(), "dpkg stopped with {status}");
    Ok(())
}

/// Opens a folder or a link as a click would.
pub fn open(what: impl AsRef<std::ffi::OsStr>) -> std::io::Result<()> {
    let mut child = outside(Command::new("xdg-open").arg(what)).stdin(Stdio::null()).spawn()?;
    // Waited for, so it doesn't stay behind as a zombie.
    std::thread::spawn(move || child.wait());
    Ok(())
}

/// Whether the desktop shows tray icons: GNOME does only with an extension, which Ubuntu has and Fedora hasn't.
pub fn has_tray() -> bool {
    use gio::prelude::*;
    let asked = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE).and_then(|bus| {
        bus.call_sync(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
            "NameHasOwner",
            Some(&("org.kde.StatusNotifierWatcher",).to_variant()),
            None,
            gio::DBusCallFlags::NONE,
            1000,
            gio::Cancellable::NONE,
        )
    });
    asked.ok().and_then(|answer| answer.get::<(bool,)>()).is_some_and(|(has,)| has)
}

/// Before the window's toolkit starts: WebKitGTK draws an empty window on many of NVIDIA's own drivers unless it's kept
/// from sharing buffers with them; and the AppImage's own desktop defaults would hide the computer's, such as Ubuntu's
/// minimise and maximise buttons, so the computer's come first and the AppImage's fill in what it hasn't.
pub fn before_window() {
    const SCHEMAS: &str = "/usr/share/glib-2.0/schemas";
    if matches!(package(), Some(Package::AppImage(_))) && Path::new(SCHEMAS).join("gschemas.compiled").exists() {
        // SAFETY: called first in main, before any thread starts.
        unsafe { std::env::set_var("GSETTINGS_SCHEMA_DIR", SCHEMAS) };
    }
    const RENDERER: &str = "WEBKIT_DISABLE_DMABUF_RENDERER";
    if Path::new("/proc/driver/nvidia/version").exists() && std::env::var_os(RENDERER).is_none() {
        // SAFETY: called first in main, before any thread starts.
        unsafe { std::env::set_var(RENDERER, "1") };
    }
}

/// Quits as from the tray when the system ends Ukoo, as at log out, or install.sh does to update it: ended outright, it
/// would leave Fren running on the memory.
pub async fn quit_when_told(app: tauri::AppHandle) {
    use tokio::signal::unix::{SignalKind, signal};
    let Ok(mut told) = signal(SignalKind::terminate()) else { return };
    if told.recv().await.is_some() {
        app.exit(0);
    }
}

/// What the helper does: waits for the app ($1) to end, since a second app can't start while it holds the Ukoo folder,
/// then runs the rest.
const REOPEN: &str = r#"while kill -0 "$1" 2>/dev/null; do sleep 0.2; done
shift
exec "$@""#;

/// Opens Ukoo again once this app has ended, as it was started.
pub fn reopen() -> Result<()> {
    after_this_ends(REOPEN).arg(program()?).args(std::env::args_os().skip(1)).spawn().context("can't start what opens Ukoo again")?;
    Ok(())
}

/// `script`, given this app's process id and then the arguments added, in a group of its own so it outlives the app.
fn after_this_ends(script: &str) -> Command {
    use std::os::unix::process::CommandExt;
    let mut command = Command::new("/bin/sh");
    outside(&mut command).args(["-c", script, "sh"]).arg(std::process::id().to_string());
    command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).process_group(0);
    command
}

/// What the helper does once the app has ended: removes the folders its window kept.
const FORGET: &str = r#"while kill -0 "$1" 2>/dev/null; do sleep 0.2; done
shift
rm -rf -- "$@""#;

/// Takes the app off: the AppImage with the menu entry install.sh gave it, or the .deb, asking for the admin password.
/// What `kept` names goes once the app has quit. What stays, a line each.
pub fn remove(kept: &[PathBuf]) -> Vec<String> {
    let mut left = Vec::new();
    match package() {
        Some(Package::AppImage(file)) => {
            if let Err(e) = std::fs::remove_file(&file) {
                left.push(format!("{} stays: {e}", file.display()));
            }
            if let Some(data) = data_folder() {
                for entry in menu_entries(&data) {
                    std::fs::remove_file(entry).ok();
                }
                // install.sh's own folder, once it's empty.
                std::fs::remove_dir(data.join("ukoo")).ok();
            }
        }
        Some(Package::Deb) => {
            if as_admin(Command::new("pkexec").args(["dpkg", "-r", DEB])).is_err() {
                left.push(format!("The app stays: `sudo apt remove {DEB}` in a terminal takes it off."));
            }
        }
        None => left.push("The app stays: it runs from its build folder.".to_string()),
    }
    if !kept.is_empty()
        && let Err(e) = after_this_ends(FORGET).args(kept).spawn()
    {
        left.push(format!("What the window kept stays: {e}"));
    }
    left
}

fn data_folder() -> Option<PathBuf> {
    let named = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).filter(|folder| folder.is_absolute());
    named.or_else(|| Some(PathBuf::from(std::env::var_os("HOME").filter(|home| !home.is_empty())?).join(".local/share")))
}

/// Where install.sh puts Ukoo's place in the apps menu, and its icon.
fn menu_entries(data: &Path) -> [PathBuf; 2] {
    [data.join("applications/network.ukoo.Ukoo.desktop"), data.join("icons/hicolor/256x256/apps/network.ukoo.Ukoo.png")]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_copy_knows_its_package() {
        let file = PathBuf::from("/home/amara/Ukoo.AppImage");
        assert_eq!(packaged(Some(BundleType::AppImage), Some(file.clone())), Some(Package::AppImage(file.clone())));
        assert_eq!(packaged(Some(BundleType::AppImage), None), None, "unpacked, there's no file to replace");
        assert_eq!(packaged(Some(BundleType::Deb), Some(file.clone())), Some(Package::Deb), "started from another app's AppImage");
        assert_eq!(packaged(None, Some(file)), None);
    }

    #[test]
    fn a_cancelled_password_is_an_error() {
        let ended = |code: &str| as_admin(Command::new("/bin/sh").args(["-c", code]));
        assert!(ended("exit 0").is_ok());
        assert_eq!(ended("exit 126").unwrap_err().to_string(), "the admin password wasn't given");
        assert!(ended("exit 1").is_err());
    }

    #[test]
    fn only_the_appimages_own_paths_leave_a_list() {
        let mount = "/tmp/.mount_UkooAb";
        assert_eq!(without(mount, "/tmp/.mount_UkooAb/usr/lib:/opt/lib").as_deref(), Some("/opt/lib"));
        assert_eq!(without(mount, "/tmp/.mount_UkooAb/usr/share").as_deref(), Some(""));
        assert_eq!(without(mount, "/usr/share:/usr/local/share"), None);
        assert_eq!(without(mount, "/tmp/.mount_UkooAbc/usr"), None, "another app's");
    }

    #[test]
    fn the_helpers_wait_for_the_app_to_end() {
        let folder = std::env::temp_dir().join(format!("ukoo-linux-test-{}", std::process::id()));
        let (kept, opened) = (folder.join("kept"), folder.join("opened"));
        std::fs::create_dir_all(&kept).unwrap();
        let mut app = Command::new("/bin/sleep").arg("0.5").spawn().unwrap();
        let start = |script: &str, args: &[&str]| {
            Command::new("/bin/sh").args(["-c", script, "sh"]).arg(app.id().to_string()).args(args).spawn().unwrap()
        };
        let mut forget = start(FORGET, &[kept.to_str().unwrap()]);
        let mut reopen = start(REOPEN, &["/bin/sh", "-c", "echo \"$2\" >\"$1\"", "sh", opened.to_str().unwrap(), "/tmp/a home"]);
        std::thread::sleep(std::time::Duration::from_millis(200));
        assert!(kept.exists() && !opened.exists(), "nothing happens while the app runs");
        app.wait().unwrap();
        assert!(forget.wait().unwrap().success() && reopen.wait().unwrap().success());
        assert!(!kept.exists());
        assert_eq!(std::fs::read_to_string(&opened).unwrap().trim(), "/tmp/a home");
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
