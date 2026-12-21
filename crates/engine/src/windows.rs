//! The Windows calls the engine makes itself, where macOS has a tool (`security`, `sysctl`) or libc: random bytes,
//! the Credential Manager for the memory's key, memory and disk, typing without echo, and the job that ends the Minds'
//! servers with the engine. Declared here rather than through the `windows` crate, which would add hundreds of
//! thousands of lines for a dozen functions.

use std::ffi::{OsStr, c_void};
use std::os::windows::ffi::OsStrExt;
use std::path::Path;

use anyhow::{Result, bail, ensure};
use zeroize::Zeroizing;

type Bool = i32;

#[repr(C)]
struct MemoryStatusEx {
    length: u32,
    memory_load: u32,
    total_phys: u64,
    avail_phys: u64,
    total_page_file: u64,
    avail_page_file: u64,
    total_virtual: u64,
    avail_virtual: u64,
    avail_extended_virtual: u64,
}

#[repr(C)]
struct FileTime {
    low: u32,
    high: u32,
}

// CREDENTIALW, field for field.
#[repr(C)]
struct Credential {
    flags: u32,
    kind: u32,
    target_name: *mut u16,
    comment: *mut u16,
    last_written: FileTime,
    blob_size: u32,
    blob: *mut u8,
    persist: u32,
    attribute_count: u32,
    attributes: *mut c_void,
    target_alias: *mut u16,
    user_name: *mut u16,
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GlobalMemoryStatusEx(status: *mut MemoryStatusEx) -> Bool;
    fn GetDiskFreeSpaceExW(folder: *const u16, free_to_caller: *mut u64, total: *mut u64, total_free: *mut u64) -> Bool;
    fn GetStdHandle(which: u32) -> isize;
    fn GetConsoleMode(console: isize, mode: *mut u32) -> Bool;
    fn SetConsoleMode(console: isize, mode: u32) -> Bool;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateJobObjectW(attributes: *const c_void, name: *const u16) -> isize;
    fn SetInformationJobObject(job: isize, class: u32, info: *const c_void, length: u32) -> Bool;
    fn AssignProcessToJobObject(job: isize, process: isize) -> Bool;
}

// JOBOBJECT_EXTENDED_LIMIT_INFORMATION, field for field.
#[repr(C)]
#[derive(Default)]
struct JobLimits {
    per_process_user_time: i64,
    per_job_user_time: i64,
    limit_flags: u32,
    minimum_working_set: usize,
    maximum_working_set: usize,
    active_process_limit: u32,
    affinity: usize,
    priority_class: u32,
    scheduling_class: u32,
    io_counters: [u64; 6],
    process_memory_limit: usize,
    job_memory_limit: usize,
    peak_process_memory: usize,
    peak_job_memory: usize,
}

const JOB_OBJECT_EXTENDED_LIMIT_INFORMATION: u32 = 9;
const JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE: u32 = 0x2000;

/// Puts `process` in a job that Windows closes when the engine ends, however it ends (a crash, Task Manager), and
/// closing it ends the process: so a Mind's server never outlives the engine holding its memory.
pub fn ends_with_the_engine(process: std::os::windows::io::RawHandle) -> Result<()> {
    static JOB: std::sync::OnceLock<Option<isize>> = std::sync::OnceLock::new();
    let job = JOB.get_or_init(|| {
        // SAFETY: a job with no name or attributes; the limits struct is JOBOBJECT_EXTENDED_LIMIT_INFORMATION's layout.
        // The handle is never closed, so the job lasts exactly as long as this process.
        unsafe {
            let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            let limits = JobLimits { limit_flags: JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, ..JobLimits::default() };
            let size = std::mem::size_of::<JobLimits>() as u32;
            (job != 0 && SetInformationJobObject(job, JOB_OBJECT_EXTENDED_LIMIT_INFORMATION, (&raw const limits).cast(), size) != 0)
                .then_some(job)
        }
    });
    let Some(job) = *job else { bail!("Windows didn't make a job for the Minds' servers") };
    // SAFETY: the process handle is a live child's, owned by its tokio Child.
    ensure!(unsafe { AssignProcessToJobObject(job, process as isize) } != 0, "Windows didn't put the server in the engine's job");
    Ok(())
}

#[link(name = "bcrypt")]
unsafe extern "system" {
    fn BCryptGenRandom(algorithm: *mut c_void, buffer: *mut u8, length: u32, flags: u32) -> i32;
}

#[link(name = "advapi32")]
unsafe extern "system" {
    fn CredReadW(target: *const u16, kind: u32, flags: u32, credential: *mut *mut Credential) -> Bool;
    fn CredWriteW(credential: *const Credential, flags: u32) -> Bool;
    fn CredDeleteW(target: *const u16, kind: u32, flags: u32) -> Bool;
    fn CredFree(buffer: *mut c_void);
}

const BCRYPT_USE_SYSTEM_PREFERRED_RNG: u32 = 2;
const CRED_TYPE_GENERIC: u32 = 1;
const CRED_PERSIST_LOCAL_MACHINE: u32 = 2;
const ERROR_NOT_FOUND: i32 = 1168;
const STD_INPUT_HANDLE: u32 = -10i32 as u32;
const ENABLE_ECHO_INPUT: u32 = 0x4;

fn wide(text: impl AsRef<OsStr>) -> Vec<u16> {
    text.as_ref().encode_wide().chain([0]).collect()
}

/// Bytes from Windows' own random generator, the one its keys come from.
pub fn random(bytes: &mut [u8]) {
    for chunk in bytes.chunks_mut(u32::MAX as usize) {
        // SAFETY: BCryptGenRandom writes exactly `chunk.len()` bytes into the chunk it's given.
        let status =
            unsafe { BCryptGenRandom(std::ptr::null_mut(), chunk.as_mut_ptr(), chunk.len() as u32, BCRYPT_USE_SYSTEM_PREFERRED_RNG) };
        assert_eq!(status, 0, "Windows' random generator answers");
    }
}

/// The computer's memory: all of it in bytes, and the share free in percent, as Task Manager counts it.
pub fn memory() -> Result<(u64, u32)> {
    let mut status = MemoryStatusEx {
        length: size_of::<MemoryStatusEx>() as u32,
        memory_load: 0,
        total_phys: 0,
        avail_phys: 0,
        total_page_file: 0,
        avail_page_file: 0,
        total_virtual: 0,
        avail_virtual: 0,
        avail_extended_virtual: 0,
    };
    // SAFETY: the struct is MEMORYSTATUSEX's layout with its length set, as the call requires.
    ensure!(unsafe { GlobalMemoryStatusEx(&mut status) } != 0, "can't tell how much memory this computer has");
    Ok((status.total_phys, 100 - status.memory_load))
}

/// Bytes free to the person on the disk that holds `path`.
pub fn free_disk(path: &Path) -> Result<u64> {
    let folder = wide(path);
    let mut free = 0;
    // SAFETY: the folder ends in NUL, and the two totals it may skip are null.
    let done = unsafe { GetDiskFreeSpaceExW(folder.as_ptr(), &mut free, std::ptr::null_mut(), std::ptr::null_mut()) };
    ensure!(done != 0, "can't tell how much disk is free");
    Ok(free)
}

/// A secret in the Credential Manager, under `target`; none when there's no such entry.
pub fn credential(target: &str) -> Result<Option<Zeroizing<Vec<u8>>>> {
    let target = wide(target);
    let mut found: *mut Credential = std::ptr::null_mut();
    // SAFETY: the target ends in NUL; on success Windows hands back a credential that CredFree releases.
    if unsafe { CredReadW(target.as_ptr(), CRED_TYPE_GENERIC, 0, &mut found) } == 0 {
        let error = std::io::Error::last_os_error();
        return if error.raw_os_error() == Some(ERROR_NOT_FOUND) {
            Ok(None)
        } else {
            bail!("the Credential Manager didn't answer: {error}")
        };
    }
    // SAFETY: CredReadW succeeded, so `found` points at a credential whose blob holds `blob_size` bytes.
    let secret = unsafe {
        let blob = std::slice::from_raw_parts((*found).blob, (*found).blob_size as usize);
        let secret = Zeroizing::new(blob.to_vec());
        CredFree(found.cast());
        secret
    };
    Ok(Some(secret))
}

/// Keeps `secret` in the Credential Manager under `target`, for this person on this computer, replacing what was there.
pub fn keep_credential(target: &str, user: &str, comment: &str, secret: &[u8]) -> Result<()> {
    let (mut target, mut user, mut comment) = (wide(target), wide(user), wide(comment));
    let mut blob = Zeroizing::new(secret.to_vec());
    let credential = Credential {
        flags: 0,
        kind: CRED_TYPE_GENERIC,
        target_name: target.as_mut_ptr(),
        comment: comment.as_mut_ptr(),
        last_written: FileTime { low: 0, high: 0 },
        blob_size: blob.len() as u32,
        blob: blob.as_mut_ptr(),
        persist: CRED_PERSIST_LOCAL_MACHINE,
        attribute_count: 0,
        attributes: std::ptr::null_mut(),
        target_alias: std::ptr::null_mut(),
        user_name: user.as_mut_ptr(),
    };
    // SAFETY: every pointer in the credential points at a live buffer that outlives the call.
    ensure!(unsafe { CredWriteW(&credential, 0) } != 0, "the Credential Manager didn't keep it: {}", std::io::Error::last_os_error());
    Ok(())
}

/// Deletes the secret under `target`; one that isn't there isn't an error.
pub fn delete_credential(target: &str) -> Result<()> {
    let target = wide(target);
    // SAFETY: the target ends in NUL.
    if unsafe { CredDeleteW(target.as_ptr(), CRED_TYPE_GENERIC, 0) } == 0 {
        let error = std::io::Error::last_os_error();
        ensure!(error.raw_os_error() == Some(ERROR_NOT_FOUND), "the Credential Manager didn't delete it: {error}");
    }
    Ok(())
}

/// The console stops showing what's typed until this is dropped.
pub struct EchoOff(Option<(isize, u32)>);

impl EchoOff {
    pub fn new() -> EchoOff {
        let mut mode = 0;
        // SAFETY: GetStdHandle can't fail in a way that matters here; GetConsoleMode refuses a handle that isn't a
        // console, and then nothing is changed.
        unsafe {
            let input = GetStdHandle(STD_INPUT_HANDLE);
            if GetConsoleMode(input, &mut mode) != 0 && SetConsoleMode(input, mode & !ENABLE_ECHO_INPUT) != 0 {
                return EchoOff(Some((input, mode)));
            }
        }
        EchoOff(None)
    }
}

impl Drop for EchoOff {
    fn drop(&mut self) {
        if let Some((input, mode)) = self.0 {
            // SAFETY: the handle and mode are the ones read when echo was turned off.
            unsafe { SetConsoleMode(input, mode) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn random_bytes_differ() {
        let (mut a, mut b) = ([0u8; 32], [0u8; 32]);
        random(&mut a);
        random(&mut b);
        assert_ne!(a, b);
    }

    #[test]
    fn memory_and_disk_answer() {
        let (total, free) = memory().unwrap();
        assert!(total > 1 << 30 && free <= 100);
        assert!(free_disk(&std::env::temp_dir()).unwrap() > 0);
    }

    #[test]
    fn the_job_limits_are_windows_size() {
        assert_eq!(std::mem::size_of::<JobLimits>(), 144, "JOBOBJECT_EXTENDED_LIMIT_INFORMATION on 64-bit Windows");
    }

    #[test]
    fn a_child_put_in_the_engines_job_is_still_running() {
        use std::os::windows::io::AsRawHandle;
        let mut child = std::process::Command::new("cmd.exe").args(["/C", "ping -n 3 127.0.0.1 >NUL"]).spawn().unwrap();
        ends_with_the_engine(child.as_raw_handle()).unwrap();
        assert!(child.try_wait().unwrap().is_none());
        child.kill().ok();
    }

    #[test]
    fn a_credential_is_kept_read_and_deleted() {
        let target = format!("Ukoo OS test:{}", std::process::id());
        assert!(credential(&target).unwrap().is_none());
        keep_credential(&target, "test", "a test", b"secret").unwrap();
        assert_eq!(credential(&target).unwrap().as_deref().map(Vec::as_slice), Some(&b"secret"[..]));
        delete_credential(&target).unwrap();
        assert!(credential(&target).unwrap().is_none());
        delete_credential(&target).unwrap();
    }
}
