//! Fren's engine, `ukoo serve`, run beside the app: started at launch, started again when it dies, stopped at Quit.

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant, SystemTime};

use anyhow::{Context, Result, ensure};
use tauri::Url;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::{ChildStdin, Command};
use tokio::sync::{Notify, watch};

/// How long Quit waits for Fren to finish before its whole process group is killed.
const QUIT_WAIT: Duration = Duration::from_secs(5);
/// How long Uninstall waits for the app to stop watching over a Fren that has stopped, which closes its log.
const OVER_WITHIN: Duration = Duration::from_secs(15);
/// How often the app asks again whether setup is done, while its window is open.
const SETUP_CHECK_EVERY: Duration = Duration::from_secs(5);
/// What `ukoo setup --check` exits with when something is missing (setup::NEEDS_SETUP in the engine).
const NEEDS_SETUP: i32 = 2;
/// How long a log is kept, for support.
const KEPT: Duration = Duration::from_secs(7 * 24 * 60 * 60);

pub struct Engine {
    program: PathBuf,
    /// Given to the app and passed on, such as `--db` for a copy of a memory.
    args: Vec<String>,
    state: Mutex<State>,
    ended: Condvar,
    /// Open Ukoo, after Fren stopped for good.
    again: Notify,
    /// Set once `keep_running` has returned, with its log closed.
    over: watch::Sender<bool>,
}

#[derive(Default)]
struct State {
    pid: Option<u32>,
    /// Fren's input, held open while it runs: `ukoo serve` stops when it closes, so an app that's force-quit or crashes
    /// takes Fren with it instead of leaving it holding the microphone and the memory.
    input: Option<ChildStdin>,
    quitting: bool,
    stopped: bool,
}

impl Engine {
    /// `ukoo`, beside the app's own program in Contents/MacOS.
    pub fn new(args: Vec<String>) -> Result<Self> {
        let program = std::env::current_exe()?.with_file_name(format!("ukoo{}", std::env::consts::EXE_SUFFIX));
        Ok(Self { program, args, state: Mutex::default(), ended: Condvar::new(), again: Notify::new(), over: watch::Sender::new(false) })
    }

    /// Runs Fren until Quit, handing each start's page address to `show`.
    pub async fn keep_running(&self, show: impl Fn(Url)) {
        self.run_until_quit(show).await;
        self.over.send_replace(true);
    }

    async fn run_until_quit(&self, show: impl Fn(Url)) {
        let mut log = Log::open();
        self.set_up(&mut log).await;
        let mut restarts = Restarts::default();
        loop {
            if self.state.lock().unwrap().quitting {
                return;
            }
            if let Err(e) = self.run(&mut log, &show).await {
                log.line(&format!("Fren didn't start: {e:#}"));
            }
            if self.state.lock().unwrap().quitting {
                return;
            }
            match restarts.after_stop(Instant::now()) {
                Some(wait) => tokio::time::sleep(wait).await,
                None => {
                    log.line("Fren stopped three times in ten minutes; it starts again from Open Ukoo.");
                    self.state.lock().unwrap().stopped = true;
                    self.again.notified().await;
                    self.state.lock().unwrap().stopped = false;
                    restarts = Restarts::default();
                }
            }
        }
    }

    /// On a computer that doesn't have what Fren needs yet, opens `ukoo setup` in a window of its own, where it says what
    /// it will download and asks first, and waits until it's done: a person never needs a terminal for it.
    async fn set_up(&self, log: &mut Log) {
        match self.checked().await {
            Some(true) => return,
            Some(false) => log.line("Fren needs downloads first: opening ukoo setup"),
            None => log.line("ukoo setup --check didn't answer: opening ukoo setup, which says why"),
        }
        if let Err(e) = self.open_setup() {
            log.line(&format!("Couldn't open ukoo setup: {e:#}"));
            return;
        }
        while self.checked().await != Some(true) {
            if self.state.lock().unwrap().quitting {
                return;
            }
            tokio::time::sleep(SETUP_CHECK_EVERY).await;
        }
        log.line("Setup is done");
    }

    /// Whether this computer has what Fren needs to talk; none when the check itself failed, such as on a computer too
    /// small for Fren.
    async fn checked(&self) -> Option<bool> {
        let mut command = Command::new(&self.program);
        command.args(["setup", "--check"]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        #[cfg(windows)]
        command.creation_flags(CREATE_NO_WINDOW);
        match command.status().await.ok()?.code()? {
            0 => Some(true),
            NEEDS_SETUP => Some(false),
            _ => None,
        }
    }

    /// `ukoo setup` in a console window of its own.
    #[cfg(windows)]
    fn open_setup(&self) -> Result<()> {
        use std::os::windows::process::CommandExt;
        const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;
        std::process::Command::new(&self.program).arg("setup").creation_flags(CREATE_NEW_CONSOLE).spawn()?;
        Ok(())
    }

    /// `ukoo setup` in Terminal, through a script Terminal opens.
    #[cfg(not(windows))]
    fn open_setup(&self) -> Result<()> {
        use std::os::unix::fs::PermissionsExt;
        let program = self.program.display().to_string();
        anyhow::ensure!(!program.contains('\''), "the app's folder has a quotation mark in its name");
        let script = std::env::temp_dir().join("ukoo-setup.command");
        fs::write(
            &script,
            format!("#!/bin/sh\n'{program}' setup\necho\necho 'Ukoo starts by itself once this is done. This window can close.'\n"),
        )?;
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755))?;
        std::process::Command::new("/usr/bin/open").args(["-a", "Terminal"]).arg(&script).spawn()?;
        Ok(())
    }

    /// One run of `ukoo serve`, from its start to its end.
    async fn run(&self, log: &mut Log, show: &impl Fn(Url)) -> Result<()> {
        log.line(&format!("Starting {} serve {}", self.program.display(), self.args.join(" ")));
        let mut command = Command::new(&self.program);
        command.arg("serve").args(&self.args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(log.file()?);
        // Its own process group, so Quit reaches whatever it started too.
        #[cfg(unix)]
        command.process_group(0);
        // And on Windows no console window of its own.
        #[cfg(windows)]
        command.creation_flags(CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW);
        let mut child = command.spawn().with_context(|| format!("can't run {}", self.program.display()))?;
        {
            let mut state = self.state.lock().unwrap();
            (state.pid, state.input) = (child.id(), child.stdin.take());
        }
        let mut output = BufReader::new(child.stdout.take().context("its output isn't piped")?);
        // The first line is the page's address, with its token: shown, never logged.
        let mut first = String::new();
        output.read_line(&mut first).await?;
        match Url::parse(first.trim()) {
            Ok(address) => show(address),
            Err(_) => log.line(&format!("Its first line wasn't an address: {first}")),
        }
        // The rest of what it prints is the conversation, which stays sealed in the memory, so it's read and dropped;
        // the log keeps its errors (its stderr) and the app's own lines.
        let draining = tokio::spawn(async move { tokio::io::copy_buf(&mut output, &mut tokio::io::sink()).await });
        let status = child.wait().await;
        draining.await.ok();
        let mut state = self.state.lock().unwrap();
        (state.pid, state.input) = (None, None);
        self.ended.notify_all();
        log.line(&format!("Fren ended: {}", status.map_or_else(|e| e.to_string(), |status| status.to_string())));
        Ok(())
    }

    /// Open Ukoo starts Fren again once it has stopped for good.
    pub fn start_if_stopped(&self) {
        if self.state.lock().unwrap().stopped {
            self.again.notify_one();
        }
    }

    /// Quit: Fren's input closes, so it ends as `ukoo talk` ends at Ctrl-D, and what's left of it goes after 5 s.
    pub fn stop(&self) {
        let mut state = self.state.lock().unwrap();
        state.quitting = true;
        state.input = None;
        // A Fren that stopped for good waits for Open Ukoo no more.
        self.again.notify_one();
        let Some(pid) = state.pid else { return };
        drop(self.ended.wait_timeout_while(state, QUIT_WAIT, |state| state.pid.is_some()).unwrap());
        #[cfg(unix)]
        // SAFETY: killpg only sends a signal; the group is the one Fren leads, and no group at all is harmless.
        unsafe {
            libc::killpg(pid as libc::pid_t, libc::SIGKILL)
        };
        // Windows' own tool ends Fren and everything it started.
        #[cfg(windows)]
        std::process::Command::new("taskkill.exe").args(["/T", "/F", "/PID", &pid.to_string()]).output().ok();
    }

    /// Uninstall: Fren stops as at Quit, and this returns once the app has stopped watching over it, so the app's log is
    /// closed too and Windows lets its folder go.
    pub async fn stop_for_good(self: Arc<Self>) {
        let engine = self.clone();
        tauri::async_runtime::spawn_blocking(move || engine.stop()).await.ok();
        let mut over = self.over.subscribe();
        tokio::time::timeout(OVER_WITHIN, over.wait_for(|over| *over)).await.ok();
    }

    /// `ukoo uninstall`, without asking: what it couldn't remove, a line each, or why it removed nothing.
    pub async fn uninstall(&self, everything: bool) -> Result<Vec<String>> {
        let mut command = Command::new(&self.program);
        command.args(["uninstall", "--yes"]).args(everything.then_some("--everything")).args(shared(&self.args)).stdin(Stdio::null());
        #[cfg(windows)]
        command.creation_flags(CREATE_NO_WINDOW);
        let output = command.output().await.with_context(|| format!("can't run {}", self.program.display()))?;
        let said = String::from_utf8_lossy(&output.stderr);
        let lines: Vec<String> = said.lines().map(str::trim).filter(|line| !line.is_empty()).map(String::from).collect();
        // A command that fails says why in its first line, after "Error: ".
        ensure!(
            output.status.success(),
            "{}",
            lines.first().map_or("it stopped without saying why", |line| line.trim_start_matches("Error: "))
        );
        Ok(lines)
    }
}

/// What every `ukoo` command takes of the arguments given to the app, such as `--ollama`: `ukoo uninstall` needs them as
/// `ukoo serve` does, and would refuse the rest, which are `ukoo serve`'s own.
fn shared(args: &[String]) -> Vec<String> {
    const SHARED: [&str; 3] = ["--db", "--ollama", "--embedder"];
    let (mut kept, mut args) = (Vec::new(), args.iter());
    while let Some(arg) = args.next() {
        if SHARED.contains(&arg.as_str()) {
            kept.push(arg.clone());
            kept.extend(args.next().cloned());
        } else if SHARED.iter().any(|name| arg.strip_prefix(name).is_some_and(|rest| rest.starts_with('='))) {
            kept.push(arg.clone());
        }
    }
    kept
}

#[cfg(windows)]
const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// When Fren dies, it starts again after 2 s, at most three times in ten minutes; then it stays stopped.
#[derive(Default)]
struct Restarts {
    stops: Vec<Instant>,
}

impl Restarts {
    const WAIT: Duration = Duration::from_secs(2);
    const WITHIN: Duration = Duration::from_secs(10 * 60);
    const MOST: usize = 3;

    /// How long to wait before starting again after a stop at `now`; none when it has stopped too often.
    fn after_stop(&mut self, now: Instant) -> Option<Duration> {
        self.stops.retain(|&at| now.duration_since(at) < Self::WITHIN);
        if self.stops.len() >= Self::MOST {
            return None;
        }
        self.stops.push(now);
        Some(Self::WAIT)
    }
}

/// Fren's errors and the app's own lines, for support: a file each time the app opens, in `~/.ukoo/logs/`; kept a week.
struct Log {
    file: Option<File>,
}

impl Log {
    fn open() -> Self {
        let folder = Path::new(&std::env::var_os("HOME").unwrap_or_default()).join(".ukoo/logs");
        fs::create_dir_all(&folder).ok();
        forget_old(&folder);
        let at = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default().as_secs();
        let file = OpenOptions::new().create(true).append(true).open(folder.join(format!("fren-{at}.log"))).ok();
        Self { file }
    }

    fn file(&self) -> Result<File> {
        Ok(self.file.as_ref().context("no log file")?.try_clone()?)
    }

    fn line(&mut self, text: &str) {
        if let Some(file) = &mut self.file {
            writeln!(file, "{text}").ok();
        }
    }
}

fn forget_old(folder: &Path) {
    let Ok(entries) = fs::read_dir(folder) else { return };
    for entry in entries.flatten() {
        let old = entry.metadata().and_then(|meta| meta.modified()).is_ok_and(|at| at.elapsed().unwrap_or_default() > KEPT);
        if old && entry.file_name().to_string_lossy().ends_with(".log") {
            fs::remove_file(entry.path()).ok();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn starts_again_three_times_in_ten_minutes_then_stays_stopped() {
        let (start, mut restarts) = (Instant::now(), Restarts::default());
        let at = |secs| start + Duration::from_secs(secs);
        assert_eq!(restarts.after_stop(at(0)), Some(Restarts::WAIT));
        assert_eq!(restarts.after_stop(at(60)), Some(Restarts::WAIT));
        assert_eq!(restarts.after_stop(at(120)), Some(Restarts::WAIT));
        assert_eq!(restarts.after_stop(at(180)), None, "a fourth stop in ten minutes");
        assert_eq!(restarts.after_stop(at(601)), Some(Restarts::WAIT), "the first stop is over ten minutes ago");
    }

    #[test]
    fn uninstall_gets_the_arguments_every_command_takes_and_no_others() {
        let args = |line: &str| line.split(' ').map(String::from).collect::<Vec<_>>();
        assert_eq!(
            shared(&args("--ollama http://127.0.0.1:11435 --mind qwen3:14b --db=/tmp/copy.sqlite")),
            args("--ollama http://127.0.0.1:11435 --db=/tmp/copy.sqlite")
        );
        assert_eq!(shared(&args("--dbx 1 --mind ufren")), Vec::<String>::new());
        assert_eq!(shared(&args("--embedder")), args("--embedder"), "a name at the end with no value");
    }
}
