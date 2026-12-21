//! `ukoo setup`: gets this Mac what Fren needs, each download checked against its fingerprint. Run again, it gets only
//! what's missing or changed, so it also repairs an install.

mod fetch;
mod list;
pub mod minds;
pub mod plan;
mod serve;
pub mod uninstall;

use std::io::{IsTerminal, Write};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};

use crate::audio::keywords;
use crate::body::eyes;
use plan::{Download, Found, Have, Part, With, size};

#[derive(clap::Args)]
pub struct Args {
    /// Go ahead without asking
    #[arg(long)]
    yes: bool,
    /// Only say whether anything talking needs is missing: exits with NEEDS_SETUP if so, which the Ukoo app looks for at
    /// start
    #[arg(long)]
    check: bool,
    /// Also get what a feature needs now, rather than the first time it's used
    #[arg(long, value_enum, value_delimiter = ',')]
    with: Vec<Extra>,
    /// Get everything every feature needs
    #[arg(long)]
    all: bool,
    /// Set up on the face page, for the Ukoo app: the first line printed is its address, and it stops when its input
    /// closes
    #[arg(long, conflicts_with_all = ["yes", "check", "with", "all"])]
    serve: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Extra {
    Sight,
    Library,
}

impl Args {
    fn with(&self) -> With {
        let has = |extra| self.all || self.with.contains(&extra);
        With { sight: has(Extra::Sight), library: has(Extra::Library) }
    }
}

/// What `ukoo setup --check` exits with when something is missing.
pub const NEEDS_SETUP: i32 = 2;

// Long enough to answer macOS's question about the microphone.
const MICROPHONE_WAIT: Duration = Duration::from_secs(30);
const SHOW_EVERY: Duration = Duration::from_millis(250);

pub async fn run(args: Args, db: &Path) -> Result<()> {
    if args.serve {
        return serve::serve(db).await;
    }
    let root = crate::ukoo_folder();
    std::fs::create_dir_all(&root)?;
    if let Some(stop) = machine_check()?.first() {
        bail!("{stop}");
    }
    // Quick, with no fingerprints: the app asks at every start. A newer Mind an update brought isn't needed to talk: the
    // page offers it.
    if args.check {
        if !minds::talking_missing(&root) {
            return Ok(());
        }
        std::process::exit(NEEDS_SETUP);
    }

    let with = args.with();
    get_parts(with, args.yes).await?;
    // The program runs its models: ONNX Runtime from beside it, and the end-of-turn model on it.
    tokio::task::spawn_blocking(|| crate::audio::turn::Turn::load(&crate::models_folder()))
        .await?
        .context("the voice models don't load")?;
    println!("The voice models load.");
    if std::io::stdin().is_terminal() {
        hear_the_room().await;
    }
    if with != With::ALL {
        println!("Sight and the Library's PDFs get what they need the first time they're used (`ukoo setup --all` gets it all now).");
    }
    println!("Fren is ready: `ukoo talk` starts it.");
    Ok(())
}

/// Gets what talking and `with` need that this computer lacks, after saying what and asking, unless `yes`. Whether it's
/// all here afterwards.
pub async fn get_parts(with: With, yes: bool) -> Result<bool> {
    let root = crate::ukoo_folder();
    println!("Looking at what's here…");
    minds::look(&root).await;
    let found = {
        let root = root.clone();
        let downloads = plan::downloads(minds::newest_mind(&root));
        tokio::task::spawn_blocking(move || downloads.map(|d| Ok((d, fetch::found(&root, d)?))).collect::<Result<Vec<_>>>()).await??
    };
    let any_voice = crate::models_folder().join(keywords::ANY_VOICE);
    if !any_voice.is_file() {
        println!(
            "The detector for any voice isn't at {}: the Ukoo app puts it there. Until it's there, a new user wakes Fren by hand.",
            any_voice.display()
        );
    }
    let have = Have { ffmpeg: runs(&eyes::ffmpeg(), "-version").await };
    let plan = plan::plan(&found, have, with);

    if plan.is_empty() {
        println!("Everything Fren needs is here.");
    } else {
        println!("Fren needs these, downloaded once and checked:");
        for line in plan.listing() {
            println!("  {line}");
        }
        let (need, free) = (plan.disk_needed(), free_disk(&root)?);
        println!("{} to download, {} of disk needed, {} free.", size(plan.to_download()), size(need), size(free));
        ensure!(free >= need, "there isn't room: free {} more and run `ukoo setup` again", size(need - free));
        println!("Fren is an AI, not a person, and Ukoo is for adults: going ahead says you're 18 or older.");
        if !yes && !ask("Go ahead?")? {
            println!("Nothing was downloaded.");
            return Ok(false);
        }
        get(&root, &plan).await?;
    }
    Ok(true)
}

/// Gets everything `plan` lists, in order: the voice and Library models, llama.cpp and the Minds, sight, ffmpeg.
async fn get(root: &Path, plan: &plan::Plan<'_>) -> Result<()> {
    let http = fetch::client()?;
    for download in plan.downloads.iter().filter(|d| d.part != Part::Camera) {
        get_one(&http, root, download, shown(download.what), || println!("  Unpacking {}…", download.what)).await?;
    }
    if let Some(ffmpeg) = plan.downloads.iter().find(|d| d.part == Part::Camera) {
        install_ffmpeg(root, &http, ffmpeg).await?;
    }
    Ok(())
}

/// Puts one download in place under `root`: an archive is downloaded, then unpacked after `unpacking` is told.
async fn get_one(
    http: &reqwest::Client,
    root: &Path,
    download: &Download,
    progress: impl FnMut(u64, u64),
    unpacking: impl FnOnce(),
) -> Result<()> {
    if !download.is_archive() {
        return fetch::fetch(http, download, &root.join(download.to), progress).await;
    }
    let archive = fetch::archive(root, download);
    if !archive.is_file() {
        fetch::fetch(http, download, &archive, progress).await?;
    }
    unpacking();
    fetch::unpack(&archive, download, &root.join(download.to)).await
}

#[cfg(target_os = "macos")]
fn machine_check() -> Result<Vec<String>> {
    let memory: u64 = sysctl("hw.memsize")?.parse().context("can't tell how much memory this Mac has")?;
    Ok(plan::check_mac(std::env::consts::ARCH, &sysctl("kern.osproductversion")?, memory))
}

#[cfg(target_os = "linux")]
fn machine_check() -> Result<Vec<String>> {
    let memory = crate::mind::budget::total_memory().context("can't tell how much memory this computer has")?;
    let getconf = std::process::Command::new("/usr/bin/getconf").arg("GNU_LIBC_VERSION").output();
    let glibc = getconf.ok().and_then(|output| plan::glibc(&String::from_utf8_lossy(&output.stdout)));
    Ok(plan::check_linux(std::env::consts::ARCH, memory, glibc))
}

#[cfg(windows)]
fn machine_check() -> Result<Vec<String>> {
    Ok(plan::check_windows(std::env::consts::ARCH, crate::windows::memory()?.0))
}

/// ffmpeg into ~/.ukoo/bin, where the engine looks before the PATH.
async fn install_ffmpeg(root: &Path, http: &reqwest::Client, download: &Download) -> Result<()> {
    let zip = root.join(download.to);
    if fetch::found(root, download)? != Found::InPlace {
        fetch::fetch(http, download, &zip, shown(download.what)).await?;
    }
    let unzipping = root.join("downloads/ffmpeg");
    std::fs::remove_dir_all(&unzipping).ok();
    fetch::unzip(&zip, &unzipping).await?;
    let ffmpeg = root.join("bin").join(if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" });
    std::fs::create_dir_all(root.join("bin"))?;
    let unzipped = unzipping.join(plan::FFMPEG_IN_ARCHIVE);
    fetch::patiently(20, std::time::Duration::from_millis(250), || std::fs::rename(&unzipped, &ffmpeg))
        .await
        .context("the ffmpeg download held no ffmpeg")?;
    std::fs::remove_dir_all(&unzipping).ok();
    std::fs::remove_file(&zip).ok();
    ensure!(runs(&ffmpeg, "-version").await, "ffmpeg is in {} but doesn't run", ffmpeg.display());
    Ok(())
}

async fn runs(program: &Path, arg: &str) -> bool {
    tokio::process::Command::new(program)
        .arg(arg)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .await
        .is_ok_and(|status| status.success())
}

/// What setup says as it listens, and when the microphone gives only silence, on `os` (`std::env::consts::OS`): only
/// macOS asks first, and each system turns the microphone on in a setting of its own.
fn microphone_words(os: &str) -> (&'static str, &'static str) {
    match os {
        "macos" => (
            "Listening for a moment: if macOS asks whether this terminal may use the microphone, say OK.",
            "The microphone gives only silence: in System Settings → Privacy & Security → Microphone, turn on this terminal app, \
             then run `ukoo talk`.",
        ),
        "windows" => (
            "Listening for a moment, to check the microphone.",
            "The microphone gives only silence: check it isn't muted, and in Settings → Privacy & security → Microphone, let \
             desktop apps use it. Then run `ukoo talk`.",
        ),
        _ => (
            "Listening for a moment, to check the microphone.",
            "The microphone gives only silence: check it isn't muted, then run `ukoo talk`.",
        ),
    }
}

/// Opens the microphone for a moment, so macOS asks about it now rather than in the first conversation, and says
/// where to turn it on when it gives only silence: what a refused microphone gives.
async fn hear_the_room() {
    let (listening, silent) = microphone_words(std::env::consts::OS);
    println!("{listening}");
    let heard = tokio::task::spawn_blocking(|| -> Result<(bool, String)> {
        let (chunks_in, chunks) = std::sync::mpsc::channel();
        let (_stream, _rate, name) = crate::audio::microphone::open(chunks_in, Arc::new(AtomicU64::new(0)))?;
        let until = Instant::now() + MICROPHONE_WAIT;
        while Instant::now() < until {
            if chunks.recv_timeout(Duration::from_millis(200)).is_ok_and(|chunk: Vec<f32>| chunk.iter().any(|&s| s != 0.0)) {
                return Ok((true, name));
            }
        }
        Ok((false, name))
    })
    .await;
    match heard {
        Ok(Ok((true, name))) => println!("The microphone hears the room ({name})."),
        Ok(Ok((false, _))) => println!("{silent}"),
        Ok(Err(e)) => println!("No microphone to listen with: {e:#}"),
        Err(e) => println!("The microphone check stopped: {e}"),
    }
}

/// A line that shows how far a download has come, at most four times a second, and ends when it's done; written to a
/// file rather than a terminal, only the end.
fn shown(what: &'static str) -> impl FnMut(u64, u64) {
    let (mut last, live) = (None::<Instant>, std::io::stdout().is_terminal());
    move |done, total| {
        let finished = total > 0 && done >= total;
        if finished || (live && last.is_none_or(|at| at.elapsed() >= SHOW_EVERY)) {
            last = Some(Instant::now());
            let percent = (done * 100).checked_div(total).unwrap_or(0);
            print!("\r  {what}: {percent}% of {}  ", size(total));
            if finished {
                println!();
            }
            std::io::stdout().flush().ok();
        }
    }
}

fn ask(question: &str) -> Result<bool> {
    ensure!(std::io::stdin().is_terminal(), "nobody to ask here: `ukoo setup --yes` goes ahead without asking");
    print!("{question} [Y/n] ");
    std::io::stdout().flush()?;
    let mut answer = String::new();
    std::io::stdin().read_line(&mut answer)?;
    Ok(!matches!(answer.trim().to_lowercase().as_str(), "n" | "no"))
}

#[cfg(target_os = "macos")]
fn sysctl(name: &str) -> Result<String> {
    let output = std::process::Command::new("/usr/sbin/sysctl").args(["-n", name]).output().context("running sysctl")?;
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

#[cfg(windows)]
fn free_disk(path: &Path) -> Result<u64> {
    crate::windows::free_disk(path)
}

/// Bytes free to the person on the disk that holds `path`.
#[cfg(not(windows))]
fn free_disk(path: &Path) -> Result<u64> {
    let path = std::ffi::CString::new(path.as_os_str().as_encoded_bytes())?;
    let mut stats: libc::statfs = unsafe { std::mem::zeroed() };
    // statfs only fills in the struct it's given.
    ensure!(unsafe { libc::statfs(path.as_ptr(), &mut stats) } == 0, "can't tell how much disk is free");
    // A u32 on macOS and an i64 on Linux, so `as` rather than `from`.
    Ok(stats.f_bsize as u64 * stats.f_bavail)
}

/// Whether a model file of `part` is missing, by its name alone: quick enough to ask before a feature is used. Not for
/// ffmpeg, whose download setup deletes once it's unpacked.
pub fn missing(part: Part) -> bool {
    let root = crate::ukoo_folder();
    plan::downloads(minds::newest_mind(&root)).filter(|d| d.part == part).any(|d| !root.join(d.to).exists())
}

/// Whether ffmpeg, which sight's photo needs, is neither where setup puts it nor on the PATH.
pub fn ffmpeg_missing() -> bool {
    std::process::Command::new(eyes::ffmpeg())
        .arg("-version")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_err()
}

/// Whether a voice or hearing model `ukoo talk` loads is missing, so it can say that `ukoo setup` gets it.
pub fn voices_missing() -> bool {
    missing(Part::Voice) || missing(Part::Hearing)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_macos_only_on_macos() {
        assert!(microphone_words("macos").0.contains("macOS"));
        for os in ["windows", "linux"] {
            let (listening, silent) = microphone_words(os);
            assert!(!format!("{listening} {silent}").contains("macOS"), "{os}");
            assert!(!silent.contains("System Settings"), "{os}");
        }
        assert!(microphone_words("windows").1.contains("Settings → Privacy & security → Microphone"));
    }
}
