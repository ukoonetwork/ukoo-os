//! One app per Ukoo folder. Opened again on a folder whose app is running, Ukoo brings that one's window up and quits,
//! as macOS does for any app opened twice; apps on different folders (`--home`) run side by side.

use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{Read, Write};
use std::path::PathBuf;

/// Where Ukoo keeps everything, as the engine finds it: ~/.ukoo on the Mac, the person's AppData on Windows, which sets
/// no HOME; inside `--home`'s folder when it names one.
pub fn ukoo_folder() -> PathBuf {
    let (home, folder) = if cfg!(windows) { ("LOCALAPPDATA", "Ukoo") } else { ("HOME", ".ukoo") };
    let home = std::env::var_os("UKOO_HOME").filter(|home| !home.is_empty()).or_else(|| std::env::var_os(home));
    PathBuf::from(home.unwrap_or_default()).join(folder)
}

/// What a second app on the folder found.
pub enum Held {
    /// This app is the folder's: the lock goes when it quits.
    Ours(File),
    /// Another app has it, with this process id when it wrote one.
    Theirs(Option<i32>),
    /// The lock couldn't be taken or read, so nothing stops this app.
    Unknown,
}

/// Takes the folder's app lock, holding this app's process id.
pub fn hold() -> Held {
    let folder = ukoo_folder();
    if fs::create_dir_all(&folder).is_err() {
        return Held::Unknown;
    }
    let Ok(mut file) = OpenOptions::new().create(true).truncate(false).read(true).write(true).open(folder.join("app.lock")) else {
        return Held::Unknown;
    };
    match file.try_lock() {
        Ok(()) => {
            file.set_len(0).ok();
            write!(file, "{}", std::process::id()).ok();
            Held::Ours(file)
        }
        Err(TryLockError::WouldBlock) => {
            let mut pid = String::new();
            file.read_to_string(&mut pid).ok();
            Held::Theirs(pid.trim().parse().ok())
        }
        Err(TryLockError::Error(_)) => Held::Unknown,
    }
}

/// Asks the folder's app to show its window.
#[cfg(unix)]
pub fn wake(pid: i32) {
    // SAFETY: kill only sends a signal; the pid is the lock holder's, alive while the lock is held.
    unsafe { libc::kill(pid, libc::SIGUSR1) };
}

/// On Windows the second app quits without a word for now.
#[cfg(not(unix))]
pub fn wake(_pid: i32) {}

/// Before the lock is taken, so a second app's signal can't end this one while it starts; `woken` replaces this.
#[cfg(unix)]
pub fn ignore_wakes() {
    // SAFETY: setting a signal to be ignored runs no code in the handler's place.
    unsafe { libc::signal(libc::SIGUSR1, libc::SIG_IGN) };
}

#[cfg(not(unix))]
pub fn ignore_wakes() {}

/// Calls `show` each time a second app asks.
#[cfg(unix)]
pub async fn woken(show: impl Fn()) {
    let Ok(mut wakes) = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::user_defined1()) else { return };
    while wakes.recv().await.is_some() {
        show();
    }
}

#[cfg(not(unix))]
pub async fn woken(_show: impl Fn()) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_app_on_the_same_folder_finds_the_first() {
        let home = std::env::temp_dir().join(format!("ukoo-home-test-{}", std::process::id()));
        // SAFETY: this crate's only test that sets the environment, and no other reads UKOO_HOME.
        unsafe { std::env::set_var("UKOO_HOME", &home) };
        let Held::Ours(first) = hold() else { panic!("the first app holds the folder") };
        let Held::Theirs(pid) = hold() else { panic!("a second app finds the first") };
        // Only unix wakes the first app by its pid; Windows' file locks are mandatory, so there it can't be read.
        if cfg!(unix) {
            assert_eq!(pid, Some(std::process::id() as i32));
        }
        drop(first);
        // A process another test is starting can hold a copy of the lock's descriptor until it runs its program.
        let freed = (0..100).any(|_| {
            let ours = matches!(hold(), Held::Ours(_));
            if !ours {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            ours
        });
        assert!(freed, "free again once the first has quit");
        fs::remove_dir_all(&home).ok();
    }
}
