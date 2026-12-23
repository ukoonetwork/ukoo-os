//! Fren's engine, `ukoo serve`, run beside the app: started at launch, after `ukoo setup --serve` on a computer that
//! hasn't got what Fren needs yet; started again when it dies or once a memory job it stopped for is done, stopped at Quit.

use std::ffi::OsStr;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime};

use anyhow::{Context, Result, ensure};
use tauri::Url;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{ChildStdin, Command};
use tokio::sync::{Notify, watch};

/// How long Quit waits for Fren to finish before its whole process group is killed.
const QUIT_WAIT: Duration = Duration::from_secs(5);
/// How long Uninstall waits for the app to stop watching over a Fren that has stopped, which closes its log.
const OVER_WITHIN: Duration = Duration::from_secs(15);
/// What `ukoo setup --check` exits with when something is missing (setup::NEEDS_SETUP in the engine).
const NEEDS_SETUP: i32 = 2;
/// How long a log is kept, for support.
const KEPT: Duration = Duration::from_secs(7 * 24 * 60 * 60);
/// Why a memory job or Uninstall can't stop Fren while another memory job has it stopped.
const BUSY: &str = "Fren is stopped for Forget everything or Export: try again once it's back";

/// What `keep_running` tells the app.
#[derive(Debug, PartialEq)]
pub enum News {
    /// A page to show: setup's, then Fren's at each start.
    Page(Url),
    /// How much of what Fren needs is downloaded, in percent, while setup runs.
    Downloaded(u8),
    /// Setup is through and Fren is starting: the window comes back for it if it was closed.
    SetUp,
}

/// What a run of the engine is: setup's page, or Fren.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Job {
    Setup,
    Fren,
}

pub struct Engine {
    program: PathBuf,
    /// Given to the app and passed on, such as `--db` for a copy of a memory.
    args: Vec<String>,
    /// Where its logs go.
    logs: PathBuf,
    state: Mutex<State>,
    ended: Condvar,
    /// Open Ukoo, after Fren stopped for good.
    again: Notify,
    /// A memory job Fren was stopped for is done, or Quit.
    released: Notify,
    /// Set once `keep_running` has returned, with its log closed.
    over: watch::Sender<bool>,
    /// Whether Fren may look for the Minds list once a day, as Settings lets Ukoo look for updates.
    looks: AtomicBool,
}

#[derive(Default)]
struct State {
    pid: Option<u32>,
    /// Fren's input, held open while it runs: `ukoo serve` stops when it closes, so an app that's force-quit or crashes
    /// takes Fren with it instead of leaving it holding the microphone and the memory.
    input: Option<ChildStdin>,
    quitting: bool,
    stopped: bool,
    /// Stopped while a memory job runs: it starts again once that's done.
    held: bool,
}

impl Engine {
    /// `ukoo`, beside the app's own program in Contents/MacOS.
    pub fn new(args: Vec<String>) -> Result<Self> {
        let program = std::env::current_exe()?.with_file_name(format!("ukoo{}", std::env::consts::EXE_SUFFIX));
        Ok(Self::at(program, args, logs_folder()))
    }

    fn at(program: PathBuf, args: Vec<String>, logs: PathBuf) -> Self {
        let (state, ended, over) = (Mutex::default(), Condvar::new(), watch::Sender::new(false));
        Self { program, args, logs, state, ended, again: Notify::new(), released: Notify::new(), over, looks: AtomicBool::new(true) }
    }

    /// Whether Fren may look for new Minds, from its next start.
    pub fn set_looks(&self, on: bool) {
        self.looks.store(on, Ordering::SeqCst);
    }

    /// Sets up and runs Fren until Quit, telling the app each page to show and how setup goes.
    pub async fn keep_running(&self, tell: impl Fn(News)) {
        self.run_until_quit(tell).await;
        self.over.send_replace(true);
    }

    async fn run_until_quit(&self, tell: impl Fn(News)) {
        let mut log = Log::open(&self.logs);
        place_detector(&mut log);
        self.set_up(&mut log, &tell).await;
        let mut restarts = Restarts::default();
        loop {
            if self.state.lock().unwrap().quitting {
                return;
            }
            if let Err(e) = self.run(&mut log, &tell, Job::Fren).await {
                log.line(&format!("Fren didn't start: {e:#}"));
            }
            let (quitting, held) = {
                let state = self.state.lock().unwrap();
                (state.quitting, state.held)
            };
            if quitting {
                return;
            }
            // Stopped for a memory job, which isn't dying.
            if held {
                self.while_held().await;
                continue;
            }
            if !self.rest_after_stop(&mut restarts, log_for(&mut log, "Fren")).await {
                return;
            }
        }
    }

    /// After the engine stopped: a short wait, or after a third stop in ten minutes, until Open Ukoo. False at Quit.
    async fn rest_after_stop(&self, restarts: &mut Restarts, said: impl FnOnce()) -> bool {
        match restarts.after_stop(Instant::now()) {
            Some(wait) => tokio::time::sleep(wait).await,
            None => {
                said();
                self.state.lock().unwrap().stopped = true;
                self.again.notified().await;
                self.state.lock().unwrap().stopped = false;
                *restarts = Restarts::default();
            }
        }
        !self.state.lock().unwrap().quitting
    }

    /// On a computer that hasn't got what Fren needs yet, runs `ukoo setup --serve`, whose page the window shows: it says
    /// what it will download and asks first, so a person never needs a terminal. It runs until what Fren needs is in
    /// place, started again, as Fren is, when it stops short.
    async fn set_up(&self, log: &mut Log, tell: &impl Fn(News)) {
        match self.checked().await {
            Some(true) => return,
            Some(false) => log.line("Fren needs downloads first: setting up in the window"),
            None => log.line("ukoo setup --check didn't answer: setting up in the window, which says why"),
        }
        let mut restarts = Restarts::default();
        loop {
            if let Err(e) = self.run(log, tell, Job::Setup).await {
                log.line(&format!("Setup didn't start: {e:#}"));
            }
            if self.state.lock().unwrap().quitting {
                return;
            }
            if self.checked().await == Some(true) {
                log.line("Setup is done");
                tell(News::SetUp);
                return;
            }
            if !self.rest_after_stop(&mut restarts, log_for(log, "Setup")).await {
                return;
            }
        }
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

    /// Waits while a memory job has Fren stopped, or until Quit.
    async fn while_held(&self) {
        loop {
            let released = self.released.notified();
            {
                let state = self.state.lock().unwrap();
                if !state.held || state.quitting {
                    return;
                }
            }
            released.await;
        }
    }

    /// One run of `ukoo serve`, or of setup's page, from its start to its end; none when Quit or a memory job came first.
    async fn run(&self, log: &mut Log, tell: &impl Fn(News), job: Job) -> Result<()> {
        let args: Vec<String> = match job {
            Job::Fren => ["serve"].into_iter().map(String::from).chain(self.args.iter().cloned()).collect(),
            Job::Setup => ["setup", "--serve"].into_iter().map(String::from).chain(shared(&self.args)).collect(),
        };
        let mut command = Command::new(&self.program);
        command.args(&args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(log.file()?);
        if !self.looks.load(Ordering::SeqCst) {
            command.env("UKOO_LOOK", "off");
        }
        #[cfg(target_os = "linux")]
        crate::linux::outside(command.as_std_mut());
        // Its own process group, so Quit reaches whatever it started too.
        #[cfg(unix)]
        command.process_group(0);
        // And on Windows no console window of its own.
        #[cfg(windows)]
        command.creation_flags(CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW);
        let mut child = {
            let mut state = self.state.lock().unwrap();
            // Started under the lock, so a memory job that finds Fren stopped can't have it start under its feet.
            if state.quitting || state.held {
                return Ok(());
            }
            log.line(&format!("Starting {} {}", self.program.display(), args.join(" ")));
            let mut child = command.spawn().with_context(|| format!("can't run {}", self.program.display()))?;
            (state.pid, state.input) = (child.id(), child.stdin.take());
            child
        };
        let mut output = BufReader::new(child.stdout.take().context("its output isn't piped")?);
        // The first line is the page's address, with its token: shown, never logged.
        let mut first = String::new();
        output.read_line(&mut first).await?;
        match Url::parse(first.trim()) {
            Ok(address) => tell(News::Page(address)),
            Err(_) => log.line(&format!("Its first line wasn't an address: {first}")),
        }
        let status = match job {
            // Setup says how far its download is, a line at a time.
            Job::Setup => {
                let mut lines = output.lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    if let Some(percent) = downloaded(&line) {
                        tell(News::Downloaded(percent));
                    }
                }
                child.wait().await
            }
            // The rest of what Fren prints is the conversation, which stays sealed in the memory, so it's read and
            // dropped; the log keeps its errors (its stderr) and the app's own lines.
            Job::Fren => {
                let draining = tokio::spawn(async move { tokio::io::copy_buf(&mut output, &mut tokio::io::sink()).await });
                let status = child.wait().await;
                draining.await.ok();
                status
            }
        };
        let mut state = self.state.lock().unwrap();
        (state.pid, state.input) = (None, None);
        self.ended.notify_all();
        let what = if job == Job::Setup { "Setup" } else { "Fren" };
        log.line(&format!("{what} ended: {}", status.map_or_else(|e| e.to_string(), |status| status.to_string())));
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
        self.quit(self.state.lock().unwrap());
    }

    /// Quit, with the state already locked.
    fn quit(&self, mut state: MutexGuard<'_, State>) {
        state.quitting = true;
        // A Fren that stopped for good waits for Open Ukoo no more, nor one stopped for a memory job for the job.
        self.again.notify_one();
        self.released.notify_one();
        self.end(state);
    }

    /// Closes Fren's input, so it ends as at Ctrl-D, and kills what's left of it after QUIT_WAIT.
    fn end(&self, mut state: MutexGuard<'_, State>) {
        state.input = None;
        let Some(pid) = state.pid else { return };
        let (state, waited) = self.ended.wait_timeout_while(state, QUIT_WAIT, |state| state.pid.is_some()).unwrap();
        drop(state);
        // A Fren that ended on its own is gone, and its id may already be another program's.
        if !waited.timed_out() {
            return;
        }
        #[cfg(unix)]
        // SAFETY: killpg only sends a signal; the group is the one Fren leads, and no group at all is harmless.
        unsafe {
            libc::killpg(pid as libc::pid_t, libc::SIGKILL)
        };
        // Windows' own tool ends Fren and everything it started.
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            std::process::Command::new("taskkill.exe")
                .args(["/T", "/F", "/PID", &pid.to_string()])
                .creation_flags(CREATE_NO_WINDOW)
                .output()
                .ok();
        }
    }

    /// Uninstall: Fren stops as at Quit, unless a memory job has it stopped, and this returns once the app has stopped
    /// watching over it, so the app's log is closed too and Windows lets its folder go.
    pub async fn stop_for_good(self: Arc<Self>) -> Result<()> {
        let engine = self.clone();
        tauri::async_runtime::spawn_blocking(move || -> Result<()> {
            let state = engine.state.lock().unwrap();
            ensure!(!state.held, "{BUSY}");
            engine.quit(state);
            Ok(())
        })
        .await??;
        let mut over = self.over.subscribe();
        tokio::time::timeout(OVER_WITHIN, over.wait_for(|over| *over)).await.ok();
        Ok(())
    }

    /// Forget everything and Export: Fren stops as at Quit while `job` runs, then starts again as at launch, even when the
    /// job fails.
    pub async fn while_stopped<T>(self: Arc<Self>, job: impl Future<Output = Result<T>>) -> Result<T> {
        let engine = self.clone();
        tauri::async_runtime::spawn_blocking(move || -> Result<()> {
            let mut state = engine.state.lock().unwrap();
            ensure!(!state.quitting, "Ukoo is quitting or being uninstalled");
            ensure!(!state.held, "{BUSY}");
            state.held = true;
            engine.end(state);
            Ok(())
        })
        .await??;
        let done = job.await;
        self.state.lock().unwrap().held = false;
        self.released.notify_one();
        self.start_if_stopped();
        done
    }

    /// `ukoo uninstall`, without asking: what it couldn't remove, a line each, or why it removed nothing.
    pub async fn uninstall(&self, everything: bool) -> Result<Vec<String>> {
        self.ukoo(["uninstall", "--yes"].into_iter().chain(everything.then_some("--everything")), None).await
    }

    /// `ukoo memory forget everything`, without asking: the page has asked.
    pub async fn forget_everything(&self) -> Result<()> {
        self.ukoo(["memory", "forget", "everything", "--yes"], None).await.map(drop)
    }

    /// `ukoo memory export` to a new `file`, locked with `passphrase`, which goes in through the command's input: any
    /// process on the computer can read a command's arguments.
    pub async fn export(&self, file: &Path, passphrase: &str) -> Result<()> {
        let args = [OsStr::new("memory"), OsStr::new("export"), file.as_os_str()];
        self.ukoo(args, Some(&format!("{passphrase}\n"))).await.map(drop)
    }

    /// `ukoo` with `args` and those every command takes, `input` written to it: what it said on its error output, a line
    /// each, or why it failed.
    async fn ukoo(&self, args: impl IntoIterator<Item = impl AsRef<OsStr>>, input: Option<&str>) -> Result<Vec<String>> {
        let mut command = Command::new(&self.program);
        command.args(args).args(shared(&self.args)).stdout(Stdio::null()).stderr(Stdio::piped());
        command.stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() });
        #[cfg(target_os = "linux")]
        crate::linux::outside(command.as_std_mut());
        #[cfg(windows)]
        command.creation_flags(CREATE_NO_WINDOW);
        let mut child = command.spawn().with_context(|| format!("can't run {}", self.program.display()))?;
        if let (Some(input), Some(mut stdin)) = (input, child.stdin.take()) {
            // A command that ends before reading it says why on its error output.
            stdin.write_all(input.as_bytes()).await.ok();
        }
        let output = child.wait_with_output().await?;
        let said = String::from_utf8_lossy(&output.stderr);
        let lines = said_by_ukoo(&said);
        // A command that fails says why after "Error: ".
        let why = lines.iter().find_map(|line| line.strip_prefix("Error: ")).or_else(|| lines.first().map(String::as_str));
        ensure!(output.status.success(), "{}", why.unwrap_or("it stopped without saying why"));
        Ok(lines)
    }
}

/// The lines a command said itself. ONNX Runtime warns of a processor it doesn't know as it loads, before any command runs.
fn said_by_ukoo(said: &str) -> Vec<String> {
    said.lines().map(str::trim).filter(|line| !line.is_empty() && !line.starts_with("onnxruntime ")).map(String::from).collect()
}

/// What every `ukoo` command takes of the arguments given to the app, such as `--db`: the commands the app runs need
/// them as `ukoo serve` does, and would refuse the rest, which are `ukoo serve`'s own.
fn shared(args: &[String]) -> Vec<String> {
    const SHARED: [&str; 2] = ["--db", "--embedder"];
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

/// A percent from setup's "downloaded 62" line.
fn downloaded(line: &str) -> Option<u8> {
    line.strip_prefix("downloaded ")?.trim().parse::<u8>().ok().filter(|&percent| percent <= 100)
}

/// What the log says when `what` stopped three times in ten minutes.
fn log_for<'a>(log: &'a mut Log, what: &'a str) -> impl FnOnce() + 'a {
    move || log.line(&format!("{what} stopped three times in ten minutes; it starts again from Open Ukoo."))
}

/// Where the app carries it, from the folder its program is in.
const CARRIED: &str = if cfg!(windows) {
    "any-voice.onnx"
} else if cfg!(target_os = "macos") {
    "../Resources/any-voice.onnx"
} else {
    "../lib/Ukoo/any-voice.onnx"
};

/// The "Hey Fren" detector the app carries, put where Fren
/// looks for it when it isn't there yet: without it a new person can't wake Fren by voice. Carried apart from models, so
/// an app installed in another folder, a `--home`, or a setup after `ukoo uninstall` still gets it.
fn place_detector(log: &mut Log) {
    let carried = std::env::current_exe().ok().and_then(|exe| Some(exe.parent()?.join(CARRIED)));
    let Some(carried) = carried else { return };
    match place(&carried, &crate::home::ukoo_folder().join("models/keywords/any-voice.onnx")) {
        Ok(true) => log.line("Put the \"Hey Fren\" detector in place"),
        Ok(false) => {}
        Err(e) => log.line(&format!("Couldn't put the \"Hey Fren\" detector in place: {e:#}")),
    }
}

/// Copies `carried` to `to` when `to` is missing, through a file beside it so a stopped copy is never taken for the
/// detector; whether it copied.
fn place(carried: &Path, to: &Path) -> Result<bool> {
    if to.exists() || !carried.is_file() {
        return Ok(false);
    }
    let folder = to.parent().context("the detector's folder")?;
    fs::create_dir_all(folder)?;
    let part = to.with_extension("onnx.part");
    fs::copy(carried, &part).with_context(|| format!("copying {}", carried.display()))?;
    fs::rename(&part, to)?;
    Ok(true)
}

/// Where the logs go: beside the rest of Ukoo.
pub(crate) fn logs_folder() -> PathBuf {
    crate::home::ukoo_folder().join("logs")
}

/// Fren's errors and the app's own lines, for support: a file each time the app opens, in `~/.ukoo/logs/` (on Windows
/// `%LOCALAPPDATA%\\Ukoo\\logs`); kept a week.
struct Log {
    file: Option<File>,
}

impl Log {
    fn open(folder: &Path) -> Self {
        fs::create_dir_all(folder).ok();
        forget_old(folder);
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
    fn only_a_commands_own_lines_are_what_a_command_said() {
        let said = "onnxruntime cpuid_info warning: Unknown CPU vendor. cpuinfo_vendor value: 0\n\ncan't remove /a: denied\n";
        assert_eq!(said_by_ukoo(said), ["can't remove /a: denied"]);
    }

    #[test]
    fn the_detector_goes_in_place_once_and_never_over_one_there() {
        let dir = std::env::temp_dir().join(format!("ukoo-detector-test-{}", std::process::id()));
        let (carried, to) = (dir.join("Resources/any-voice.onnx"), dir.join(".ukoo/models/keywords/any-voice.onnx"));
        fs::create_dir_all(carried.parent().unwrap()).unwrap();
        fs::write(&carried, b"detector").unwrap();
        assert!(place(&carried, &to).unwrap(), "put in place on a new home");
        assert_eq!(fs::read(&to).unwrap(), b"detector");
        fs::write(&to, b"the person's own").unwrap();
        assert!(!place(&carried, &to).unwrap(), "one already there stays");
        assert_eq!(fs::read(&to).unwrap(), b"the person's own");
        assert!(!place(&dir.join("missing.onnx"), &dir.join("elsewhere.onnx")).unwrap(), "an app that carries none does nothing");
        fs::remove_dir_all(&dir).ok();
    }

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

    /// A stand-in for `ukoo`: setup finds everything once `$0.set` is there, as setup's page leaves it; serve shows an
    /// address and runs until its input closes; and any other command keeps its arguments and what it read beside it,
    /// failing as `ukoo` does when told to export to full.ukoo.
    #[cfg(unix)]
    const FAKE: &str = r#"#!/bin/sh
case "$1 $2" in
  "setup --check") [ -e "$0.set" ] && exit 0; exit 2 ;;
  "setup --serve") echo "http://127.0.0.1:8/"; echo "downloaded 40"; echo "said nothing"; echo "downloaded 100"; touch "$0.set"; exit 0 ;;
esac
case "$1" in
  serve) echo "http://127.0.0.1:9/"; cat >/dev/null; touch "$0.ended"; exit 0 ;;
esac
printf '%s\n' "$@" >"$0.args"
cat >"$0.input"
case "$3" in
  */full.ukoo) echo "Exporting 2 conversations" >&2; echo "Error: the disk is full" >&2; exit 1 ;;
esac
"#;

    /// FAKE, as `ukoo` in a new folder of its own for `test`, set up already unless `fresh`.
    #[cfg(unix)]
    fn fake_ukoo(test: &str, fresh: bool) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let folder = std::env::temp_dir().join(format!("ukoo-app-{test}-{}", std::process::id()));
        fs::remove_dir_all(&folder).ok();
        fs::create_dir_all(&folder).unwrap();
        let program = folder.join("ukoo");
        fs::write(&program, FAKE).unwrap();
        fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
        if !fresh {
            fs::write(program.with_extension("set"), "").unwrap();
        }
        program
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn export_sends_the_passphrase_through_the_input_never_the_arguments() {
        let program = fake_ukoo("export", false);
        let args = ["--db", "/tmp/copy.sqlite", "--mind", "qwen3:14b"].map(String::from).to_vec();
        let engine = Engine::at(program.clone(), args, program.with_file_name("logs"));
        let read = |end: &str| fs::read_to_string(program.with_extension(end)).unwrap();
        engine.export(Path::new("/Users/a/Documents/fren-2026-11-30.ukoo"), "correct horse battery staple").await.unwrap();
        assert_eq!(read("args"), "memory\nexport\n/Users/a/Documents/fren-2026-11-30.ukoo\n--db\n/tmp/copy.sqlite\n");
        assert_eq!(read("input"), "correct horse battery staple\n");

        engine.forget_everything().await.unwrap();
        assert_eq!(read("args"), "memory\nforget\neverything\n--yes\n--db\n/tmp/copy.sqlite\n", "without asking");
        assert_eq!(read("input"), "");

        let failed = engine.export(Path::new("/Volumes/a/full.ukoo"), "correct horse battery staple").await.unwrap_err();
        assert_eq!(failed.to_string(), "the disk is full", "why, not what it said before");
        fs::remove_dir_all(program.parent().unwrap()).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_memory_job_runs_with_fren_stopped_then_fren_starts_again() {
        tauri::async_runtime::block_on(async {
            let program = fake_ukoo("job", false);
            let engine = Arc::new(Engine::at(program.clone(), Vec::new(), program.with_file_name("logs")));
            let (shown, mut addresses) = tokio::sync::mpsc::unbounded_channel();
            let running = tauri::async_runtime::spawn({
                let engine = engine.clone();
                async move { engine.keep_running(move |news| drop(shown.send(news))).await }
            });
            assert!(addresses.recv().await.is_some(), "Fren starts");

            let ended = program.with_extension("ended");
            let job = async {
                let another = engine.clone().while_stopped(async { anyhow::Ok(()) }).await;
                let uninstall = engine.clone().stop_for_good().await;
                anyhow::Ok((ended.exists(), another.is_err(), uninstall.is_err()))
            };
            let seen = engine.clone().while_stopped(job).await.unwrap();
            assert_eq!(seen, (true, true, true), "Fren had ended, and nothing else could stop it while the job ran");
            assert!(addresses.recv().await.is_some(), "Fren starts again");

            engine.clone().stop_for_good().await.unwrap();
            running.await.unwrap();
            fs::remove_dir_all(program.parent().unwrap()).unwrap();
        });
    }

    #[cfg(unix)]
    #[test]
    fn a_new_computer_is_set_up_in_the_window_then_fren_starts() {
        tauri::async_runtime::block_on(async {
            let program = fake_ukoo("setup", true);
            let engine = Arc::new(Engine::at(program.clone(), Vec::new(), program.with_file_name("logs")));
            let (told, mut news) = tokio::sync::mpsc::unbounded_channel();
            let running = tauri::async_runtime::spawn({
                let engine = engine.clone();
                async move { engine.keep_running(move |said| drop(told.send(said))).await }
            });
            let page = |address: &str| News::Page(Url::parse(address).unwrap());
            for expected in
                [page("http://127.0.0.1:8/"), News::Downloaded(40), News::Downloaded(100), News::SetUp, page("http://127.0.0.1:9/")]
            {
                assert_eq!(news.recv().await, Some(expected));
            }
            engine.clone().stop_for_good().await.unwrap();
            running.await.unwrap();
            fs::remove_dir_all(program.parent().unwrap()).unwrap();
        });
    }

    #[test]
    fn reads_how_far_setup_is_from_its_lines_alone() {
        assert_eq!(downloaded("downloaded 62"), Some(62));
        assert_eq!(downloaded("downloaded 100"), Some(100));
        assert_eq!(downloaded("downloaded 101"), None);
        assert_eq!(downloaded("http://127.0.0.1:8/"), None);
    }

    #[test]
    fn uninstall_gets_the_arguments_every_command_takes_and_no_others() {
        let args = |line: &str| line.split(' ').map(String::from).collect::<Vec<_>>();
        assert_eq!(
            shared(&args("--embedder embeddinggemma --mind qwen3:14b --db=/tmp/copy.sqlite")),
            args("--embedder embeddinggemma --db=/tmp/copy.sqlite")
        );
        assert_eq!(shared(&args("--dbx 1 --mind ufren")), Vec::<String>::new());
        assert_eq!(shared(&args("--embedder")), args("--embedder"), "a name at the end with no value");
    }
}
