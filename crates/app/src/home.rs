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

/// What asks an app for its window. On Linux the window's own engine, WebKitGTK, takes SIGUSR1 for itself.
#[cfg(unix)]
const WAKE: libc::c_int = if cfg!(target_os = "linux") { libc::SIGUSR2 } else { libc::SIGUSR1 };

/// Asks the folder's app to show its window.
#[cfg(unix)]
pub fn wake(pid: Option<i32>) {
    if let Some(pid) = pid {
        // SAFETY: kill only sends a signal; the pid is the lock holder's, alive while the lock is held.
        unsafe { libc::kill(pid, WAKE) };
    }
}

/// Windows' file locks are mandatory, so the lock's pid can't be read there: the folder's app waits on a named event.
#[cfg(windows)]
pub fn wake(_pid: Option<i32>) {
    let name = win::wake_name(&ukoo_folder());
    // SAFETY: the name is a NUL-ended UTF-16 string; the handle, when there is one, is closed here.
    unsafe {
        let event = win::OpenEventW(win::EVENT_MODIFY_STATE, 0, name.as_ptr());
        if event != 0 {
            win::SetEvent(event);
            win::CloseHandle(event);
        }
    }
}

/// Before the lock is taken, so a second app's signal can't end this one while it starts; `woken` replaces this.
#[cfg(unix)]
pub fn ignore_wakes() {
    // SAFETY: setting a signal to be ignored runs no code in the handler's place.
    unsafe { libc::signal(WAKE, libc::SIG_IGN) };
}

#[cfg(not(unix))]
pub fn ignore_wakes() {}

/// Calls `show` each time a second app asks.
#[cfg(unix)]
pub async fn woken(show: impl Fn()) {
    let Ok(mut wakes) = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::from_raw(WAKE)) else { return };
    while wakes.recv().await.is_some() {
        show();
    }
}

#[cfg(windows)]
pub async fn woken(show: impl Fn()) {
    let name = win::wake_name(&ukoo_folder());
    // SAFETY: the name is a NUL-ended UTF-16 string. The event is auto-reset and lives as long as the app.
    let event = unsafe { win::CreateEventW(std::ptr::null(), 0, 0, name.as_ptr()) };
    if event == 0 {
        return;
    }
    let (tx, mut wakes) = tokio::sync::mpsc::unbounded_channel();
    std::thread::spawn(move || {
        // SAFETY: the handle is never closed, so it stays valid for this thread.
        while unsafe { win::WaitForSingleObject(event, u32::MAX) } == 0 && tx.send(()).is_ok() {}
    });
    while wakes.recv().await.is_some() {
        show();
    }
}

#[cfg(windows)]
mod win {
    use std::ffi::c_void;
    use std::path::Path;

    pub const EVENT_MODIFY_STATE: u32 = 0x0002;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        pub fn CreateEventW(attributes: *const c_void, manual_reset: i32, initial: i32, name: *const u16) -> isize;
        pub fn OpenEventW(access: u32, inherit: i32, name: *const u16) -> isize;
        pub fn SetEvent(event: isize) -> i32;
        pub fn WaitForSingleObject(handle: isize, milliseconds: u32) -> u32;
        pub fn CloseHandle(handle: isize) -> i32;
    }

    /// The event's name, one per Ukoo folder as the lock is, so apps on other folders (`--home`) don't wake each other.
    pub fn wake_name(folder: &Path) -> Vec<u16> {
        format!("Local\\Ukoo-wake-{:016x}", super::folder_hash(folder)).encode_utf16().chain([0]).collect()
    }
}

/// FNV-1a of the folder's lowercased path: the same in every build, unlike std's hasher.
#[cfg_attr(not(windows), allow(dead_code))]
fn folder_hash(folder: &std::path::Path) -> u64 {
    folder
        .to_string_lossy()
        .to_lowercase()
        .bytes()
        .fold(0xcbf2_9ce4_8422_2325, |hash, byte| (hash ^ u64::from(byte)).wrapping_mul(0x100_0000_01b3))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_folder_has_its_own_wake_and_case_doesnt_change_it() {
        let (a, b) = (std::path::Path::new(r"C:\Users\Amara\AppData\Local\Ukoo"), std::path::Path::new(r"D:\Ukoo"));
        assert_ne!(folder_hash(a), folder_hash(b));
        assert_eq!(folder_hash(a), folder_hash(std::path::Path::new(r"c:\users\amara\appdata\local\ukoo")));
    }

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
