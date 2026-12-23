//! llama.cpp's server, one for each model in use. The engine starts a model's server the first time it's asked for,
//! and stops it to free its memory. A server whose engine died is stopped when the next engine starts (`stop_strays`).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};
use tokio::process::{Child, Command};
use tokio::sync::{OwnedRwLockReadGuard, RwLock};

use super::wire::{self, Files, Kind};

/// Where setup unpacks llama.cpp, under ~/.ukoo, and its server there.
pub const FOLDER: &str = "models/llama.cpp/llama-b12887";
#[cfg(not(windows))]
const PROGRAM: &str = "llama-server";
#[cfg(windows)]
const PROGRAM: &str = "llama-server.exe";

// A server still running is still loading: on an 8 GB PC, beside hearing and voice, the Mind took over 120 s and was
// killed every time, so this only catches one that's stuck.
const STARTS_WITHIN: Duration = Duration::from_secs(600);
const STOPS_WITHIN: Duration = Duration::from_secs(10);
const LOOK_EVERY: Duration = Duration::from_millis(100);

type Slot = Arc<RwLock<Option<Server>>>;

pub struct Servers {
    program: PathBuf,
    /// The files that say which servers each engine started, so the next can stop those a dead one left.
    run: PathBuf,
    logs: PathBuf,
    slots: Mutex<HashMap<String, Slot>>,
    sizes: Mutex<HashMap<String, u64>>,
}

struct Server {
    // Locked only to ask whether it has stopped, which needs the handle mutable.
    child: std::sync::Mutex<Child>,
    base: String,
    key: String,
    note: PathBuf,
}

impl Drop for Server {
    fn drop(&mut self) {
        // The child itself is stopped as its handle goes (`kill_on_drop`).
        std::fs::remove_file(&self.note).ok();
    }
}

/// A running server, held while a request uses it, so stopping it waits for the request to finish.
pub struct Lease {
    server: OwnedRwLockReadGuard<Option<Server>, Server>,
}

impl Lease {
    pub fn url(&self, path: &str) -> String {
        format!("{}{path}", self.server.base)
    }

    pub fn key(&self) -> &str {
        &self.server.key
    }
}

impl Servers {
    /// Servers started from `ukoo_folder`'s llama.cpp, after stopping any a dead engine left running.
    pub fn new(ukoo_folder: &Path) -> Servers {
        let run = ukoo_folder.join("run");
        stop_strays(&run);
        Servers {
            program: ukoo_folder.join(FOLDER).join(PROGRAM),
            run,
            logs: ukoo_folder.join("logs"),
            slots: Mutex::default(),
            sizes: Mutex::default(),
        }
    }

    /// The server for `name`, started on its files if none is running.
    pub async fn ready(&self, http: &reqwest::Client, name: &str, kind: Kind, files: &Files) -> Result<Lease> {
        let slot = self.slots.lock().unwrap().entry(name.to_string()).or_default().clone();
        {
            let server = slot.clone().read_owned().await;
            if let Ok(server) = OwnedRwLockReadGuard::try_map(server, Option::as_ref)
                && !server.exited()
            {
                return Ok(Lease { server });
            }
        }
        let mut server = slot.write_owned().await;
        if server.as_ref().is_none_or(Server::exited) {
            *server = None;
            *server = Some(self.start(http, name, kind, files).await?);
            let bytes =
                [Some(&files.model), files.projector.as_ref()].into_iter().flatten().filter_map(|f| f.metadata().ok()).map(|m| m.len());
            self.sizes.lock().unwrap().insert(name.to_string(), bytes.sum());
        }
        let server = OwnedRwLockReadGuard::map(server.downgrade(), |server| server.as_ref().expect("just started"));
        Ok(Lease { server })
    }

    /// Stops `name`'s server, once the requests using it are done, so its memory is free.
    pub async fn stop(&self, name: &str) {
        let slot = self.slots.lock().unwrap().get(name).cloned();
        if let Some(slot) = slot
            && let Some(server) = slot.write().await.take()
        {
            server.child.lock().unwrap().start_kill().ok();
            // Until it has gone, its memory isn't free.
            let until = Instant::now() + STOPS_WITHIN;
            while !server.exited() && Instant::now() < until {
                tokio::time::sleep(LOOK_EVERY).await;
            }
        }
        self.sizes.lock().unwrap().remove(name);
    }

    /// The models with a server running, each with the size of its files.
    pub fn running(&self) -> Vec<(String, u64)> {
        self.sizes.lock().unwrap().iter().map(|(name, bytes)| (name.clone(), *bytes)).collect()
    }

    async fn start(&self, http: &reqwest::Client, name: &str, kind: Kind, files: &Files) -> Result<Server> {
        ensure!(self.program.is_file(), "llama.cpp's server isn't at {}: `ukoo setup` gets it", self.program.display());
        for file in [Some(&files.model), files.projector.as_ref()].into_iter().flatten() {
            ensure!(file.is_file(), "{name} isn't here ({}): `ukoo setup` gets it", file.display());
        }
        std::fs::create_dir_all(&self.run)?;
        std::fs::create_dir_all(&self.logs)?;
        if cfg!(windows) {
            runtime_beside(&self.program);
        }
        let log_path = self.logs.join(format!("llama-{}.log", file_safe(name)));
        // The Mind's log starts with the graphics llama.cpp found, so a slow PC's log says whether it could use them.
        let mut found = Vec::new();
        if kind == Kind::Talk {
            let mut list = Command::new(&self.program);
            list.arg("--list-devices").stdin(std::process::Stdio::null()).kill_on_drop(true);
            #[cfg(windows)]
            list.creation_flags(CREATE_NO_WINDOW);
            if let Ok(Ok(devices)) = tokio::time::timeout(Duration::from_secs(10), list.output()).await {
                found = [devices.stdout, devices.stderr].concat();
            }
        }
        std::fs::write(&log_path, found)?;
        let budget = super::budget::Budget::here();
        let locked = budget.mind_locked(files.model.metadata()?.len(), cfg!(windows));
        // A port is free when it's chosen, but another program can take it before the server does: once more then.
        let mut tries = 2;
        loop {
            tries -= 1;
            let port = free_port()?;
            let key = crate::body::page::token();
            let log = std::fs::OpenOptions::new().create(true).append(true).open(&log_path)?;
            let mut command = Command::new(&self.program);
            command
                .args(wire::args(kind, files, port, &key, budget, locked))
                .stdin(std::process::Stdio::null())
                .stdout(log.try_clone()?)
                .stderr(log)
                .kill_on_drop(true);
            #[cfg(windows)]
            command.creation_flags(CREATE_NO_WINDOW);
            let mut child = command.spawn().with_context(|| format!("starting {}", self.program.display()))?;
            #[cfg(windows)]
            if let Some(handle) = child.raw_handle()
                && let Err(e) = crate::windows::ends_with_the_engine(handle)
            {
                eprintln!("{e:#}: it may outlive Fren if Fren is ended");
            }
            let note = self.run.join(format!("{}-{}", std::process::id(), child.id().unwrap_or_default()));
            std::fs::write(&note, name)?;
            let base = format!("http://127.0.0.1:{port}");
            match up(http, &base, &mut child).await {
                Ok(()) => return Ok(Server { child: std::sync::Mutex::new(child), base, key, note }),
                Err(e) => {
                    std::fs::remove_file(&note).ok();
                    child.kill().await.ok();
                    if tries == 0 {
                        return Err(e.context(format!("{name}'s server didn't start; see {}", log_path.display())));
                    }
                }
            }
        }
    }
}

impl Server {
    fn exited(&self) -> bool {
        !matches!(self.child.lock().unwrap().try_wait(), Ok(None))
    }
}

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Waits for the server to answer that its model is loaded.
async fn up(http: &reqwest::Client, base: &str, child: &mut Child) -> Result<()> {
    let until = Instant::now() + STARTS_WITHIN;
    while Instant::now() < until {
        if let Some(status) = child.try_wait()? {
            bail!("it stopped ({status})");
        }
        // 503 while it loads, 200 once it can answer.
        if http.get(format!("{base}/health")).send().await.is_ok_and(|resp| resp.status().is_success()) {
            return Ok(());
        }
        tokio::time::sleep(LOOK_EVERY).await;
    }
    bail!("it didn't answer within {} s", STARTS_WITHIN.as_secs())
}

fn free_port() -> Result<u16> {
    Ok(std::net::TcpListener::bind(("127.0.0.1", 0))?.local_addr()?.port())
}

/// Microsoft's C++ runtime, which llama.cpp's Windows build loads but doesn't carry, copied from beside ukoo.exe (where
/// the installer puts it) to beside the server: Windows looks there before System32, whose copy may be missing or old.
fn runtime_beside(program: &Path) {
    let engine = std::env::current_exe().ok();
    let (Some(from), Some(to)) = (engine.as_deref().and_then(Path::parent), program.parent()) else { return };
    if let Err(e) = copy_runtime(from, to) {
        eprintln!("Couldn't put Microsoft's C++ runtime beside llama.cpp's server: {e:#}");
    }
}

/// Copies the C++ runtime libraries in `from` to `to`, leaving those already the same: Windows won't let a library a
/// running server loaded be overwritten.
fn copy_runtime(from: &Path, to: &Path) -> Result<()> {
    for entry in std::fs::read_dir(from)? {
        let source = entry?.path();
        let Some(name) = source.file_name() else { continue };
        let lower = name.to_string_lossy().to_ascii_lowercase();
        if !(lower.starts_with("msvcp140") || lower.starts_with("vcruntime140")) || !lower.ends_with(".dll") {
            continue;
        }
        let target = to.join(name);
        if std::fs::read(&target).ok() != Some(std::fs::read(&source)?) {
            std::fs::copy(&source, &target).with_context(|| format!("copying {}", source.display()))?;
        }
    }
    Ok(())
}

/// A name as part of a file name: Minds are named like "ufren:0.1-4b", and Windows takes no colon.
pub fn file_safe(name: &str) -> String {
    name.replace([':', '/', '\\'], "-")
}

/// Stops the servers a dead engine left behind, as their notes in `run` name them, and drops those notes; a living
/// engine's are left alone.
pub fn stop_strays(run: &Path) {
    let Ok(notes) = std::fs::read_dir(run) else { return };
    for note in notes.flatten() {
        let name = note.file_name().to_string_lossy().to_string();
        let Some((owner, server)) = name.split_once('-').and_then(|(o, s)| Some((o.parse::<u32>().ok()?, s.parse::<u32>().ok()?))) else {
            continue;
        };
        if alive(owner) {
            continue;
        }
        if is_ours(server) {
            stop(server);
        }
        std::fs::remove_file(note.path()).ok();
    }
}

#[cfg(unix)]
fn alive(pid: u32) -> bool {
    // Signal 0 only asks whether the process is there.
    unsafe { libc::kill(pid as libc::pid_t, 0) == 0 }
}

/// Whether `pid` is still a llama.cpp server, and not a process that took its number since.
#[cfg(unix)]
fn is_ours(pid: u32) -> bool {
    std::process::Command::new("ps")
        .args(["-o", "comm=", "-p", &pid.to_string()])
        .output()
        .is_ok_and(|out| String::from_utf8_lossy(&out.stdout).trim().ends_with(PROGRAM))
}

#[cfg(unix)]
fn stop(pid: u32) {
    unsafe { libc::kill(pid as libc::pid_t, libc::SIGTERM) };
}

#[cfg(windows)]
fn tasklist(pid: u32) -> String {
    use std::os::windows::process::CommandExt;
    std::process::Command::new("tasklist")
        .args(["/FI", &format!("PID eq {pid}"), "/FO", "CSV", "/NH"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map(|out| String::from_utf8_lossy(&out.stdout).to_string())
        .unwrap_or_default()
}

#[cfg(windows)]
fn alive(pid: u32) -> bool {
    tasklist(pid).contains(&format!("\"{pid}\""))
}

#[cfg(windows)]
fn is_ours(pid: u32) -> bool {
    tasklist(pid).to_ascii_lowercase().starts_with(&format!("\"{PROGRAM}\""))
}

#[cfg(windows)]
fn stop(pid: u32) {
    use std::os::windows::process::CommandExt;
    std::process::Command::new("taskkill").args(["/PID", &pid.to_string(), "/F"]).creation_flags(CREATE_NO_WINDOW).status().ok();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_make_file_names_anywhere() {
        assert_eq!(file_safe("ufren:0.1-4b"), "ufren-0.1-4b");
        assert_eq!(file_safe("ukoo/ufren:0.1-4b"), "ukoo-ufren-0.1-4b");
    }

    #[test]
    fn only_the_cpp_runtime_goes_beside_the_server_and_a_same_copy_is_left_alone() {
        let root = std::env::temp_dir().join(format!("ukoo-runtime-{}", std::process::id()));
        std::fs::remove_dir_all(&root).ok();
        let (from, to) = (root.join("Ukoo"), root.join("llama"));
        std::fs::create_dir_all(&from).unwrap();
        std::fs::create_dir_all(&to).unwrap();
        for name in ["msvcp140.dll", "VCRUNTIME140_1.dll", "vcruntime140.dll", "onnxruntime.dll", "ukoo.exe"] {
            std::fs::write(from.join(name), "new").unwrap();
        }
        // A copy already the same, whose time shows whether it was written again, and an old one.
        std::fs::write(to.join("msvcp140.dll"), "new").unwrap();
        let then = std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000);
        std::fs::File::options().write(true).open(to.join("msvcp140.dll")).unwrap().set_modified(then).unwrap();
        std::fs::write(to.join("vcruntime140.dll"), "old").unwrap();

        copy_runtime(&from, &to).unwrap();

        let read = |name: &str| std::fs::read_to_string(to.join(name)).ok();
        assert_eq!(read("VCRUNTIME140_1.dll").as_deref(), Some("new"));
        assert_eq!(read("vcruntime140.dll").as_deref(), Some("new"), "an old copy is replaced");
        assert_eq!(std::fs::metadata(to.join("msvcp140.dll")).unwrap().modified().unwrap(), then, "the same copy isn't written");
        assert_eq!((read("onnxruntime.dll"), read("ukoo.exe")), (None, None), "nothing but the runtime goes");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn only_a_dead_engines_servers_are_stopped() {
        let run = std::env::temp_dir().join(format!("ukoo-run-{}", std::process::id()));
        std::fs::create_dir_all(&run).unwrap();
        // This test's own process stands for a living engine; pid 1's child number is no llama.cpp server.
        let living = run.join(format!("{}-1", std::process::id()));
        std::fs::write(&living, "ufren:0.1-4b").unwrap();
        // No process has pid 0x7ffffffe, so the engine that wrote this note is gone.
        let dead = run.join(format!("{}-1", 0x7fff_fffe_u32));
        std::fs::write(&dead, "ufren:0.1-4b").unwrap();
        std::fs::write(run.join("not-a-note"), "").unwrap();
        stop_strays(&run);
        assert!(living.exists(), "a living engine's note stays");
        assert!(!dead.exists(), "a dead engine's note goes, and pid 1 isn't stopped: it isn't a llama.cpp server");
        assert!(run.join("not-a-note").exists());
        std::fs::remove_dir_all(&run).unwrap();
    }
}
