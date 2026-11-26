//! `ukoo setup`: gets this Mac what Fren needs, each download checked against its fingerprint (INSTALL.md). Run again,
//! it gets only what's missing or changed, so it also repairs an install.

mod fetch;
pub mod plan;

use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};

use crate::audio::{examples, keywords};
use crate::body::eyes;
use crate::mind::ollama::Client;
use plan::{DOWNLOADS, Download, Found, Have, MINDS, MindFound, Part, size};

#[derive(clap::Args)]
pub struct Args {
    /// Go ahead without asking
    #[arg(long)]
    yes: bool,
}

const OLLAMA_STARTS_WITHIN: Duration = Duration::from_secs(60);
// Long enough to answer macOS's question about the microphone.
const MICROPHONE_WAIT: Duration = Duration::from_secs(30);
const SHOW_EVERY: Duration = Duration::from_millis(250);

pub async fn run(ollama: &Client, args: Args) -> Result<()> {
    let root = crate::ukoo_folder();
    std::fs::create_dir_all(&root)?;
    let memory: u64 = sysctl("hw.memsize")?.parse().context("can't tell how much memory this Mac has")?;
    if let Some(stop) = plan::check_mac(std::env::consts::ARCH, &sysctl("kern.osproductversion")?, memory).first() {
        bail!("{stop}");
    }

    println!("Looking at what's here…");
    let found = {
        let root = root.clone();
        tokio::task::spawn_blocking(move || DOWNLOADS.iter().map(|d| Ok((d, fetch::found(&root, d)?))).collect::<Result<Vec<_>>>())
            .await??
    };
    let running = ollama.version().await.is_ok();
    let app = ollama_app();
    let installed = if running { ollama.installed().await? } else { Vec::new() };
    let minds: Vec<_> = MINDS.iter().map(|mind| (mind, plan::mind_found(&installed, mind))).collect();
    let learn = crate::learn_folder();
    let script = learn.join("keywords.py").is_file() && learn.join("requirements.txt").is_file();
    if !script {
        println!("The training script isn't in {}: install.sh puts it there. Until it is, Fren can't learn your voice.", learn.display());
    }
    let any_voice = crate::models_folder().join(keywords::ANY_VOICE);
    if !any_voice.is_file() {
        println!(
            "The detector for any voice isn't at {}: install.sh puts it there. Until it is, a new user wakes Fren by hand.",
            any_voice.display()
        );
    }
    let have = Have {
        ollama: running || app.is_some(),
        ffmpeg: runs(&eyes::ffmpeg(), "-version").await,
        python: !script || python_runs(&learn).await,
        examples: !script || examples::made(&learn.join("made")),
    };
    let plan = plan::plan(&found, &minds, have);

    if plan.is_empty() {
        println!("Everything Fren needs is here.");
    } else {
        println!("Fren needs these, downloaded once and checked:");
        for line in plan.listing() {
            println!("  {line}");
        }
        if !running {
            println!("Ollama isn't running, so its models are counted whole; it's asked what it has once it's up.");
        }
        let (need, free) = (plan.disk_needed(), free_disk(&root)?);
        println!("{} to download, {} of disk needed, {} free.", size(plan.to_download()), size(need), size(free));
        ensure!(free >= need, "there isn't room: free {} more and run `ukoo setup` again", size(need - free));
        if !args.yes && !ask("Go ahead?")? {
            println!("Nothing was downloaded.");
            return Ok(());
        }
        get(&root, ollama, &plan, running, app).await?;
    }
    // The program runs its models: ONNX Runtime from beside it, and the end-of-turn model on it.
    tokio::task::spawn_blocking(|| crate::audio::turn::Turn::load(&crate::models_folder()))
        .await?
        .context("the voice models don't load")?;
    println!("The voice models load.");
    if std::io::stdin().is_terminal() {
        hear_the_room().await;
    }
    println!("Fren is ready: `ukoo talk` starts it.");
    Ok(())
}

/// Gets everything `plan` lists, in order: the voice and Library models, the Mind, the training tools, Kokoro's examples,
/// ffmpeg.
async fn get(root: &Path, ollama: &Client, plan: &plan::Plan<'_>, running: bool, app: Option<PathBuf>) -> Result<()> {
    let http = fetch::client()?;
    for download in plan.downloads.iter().filter(|d| matches!(d.part, Part::Voice | Part::Learning | Part::Library)) {
        if download.is_archive() {
            let archive = fetch::archive(root, download);
            if !archive.is_file() {
                fetch::fetch(&http, download, &archive, shown(download.what)).await?;
            }
            println!("  Unpacking {}…", download.what);
            fetch::unpack(&archive, download, &root.join(download.to)).await?;
        } else {
            fetch::fetch(&http, download, &root.join(download.to), shown(download.what)).await?;
        }
    }

    if !running {
        let app = match app {
            Some(app) => app,
            None => install_ollama(root, &http).await?,
        };
        start_ollama(ollama, &app).await?;
    }
    let installed = ollama.installed().await?;
    for mind in &plan.minds {
        if plan::mind_found(&installed, mind) == MindFound::Tested {
            continue;
        }
        let mut show = shown(mind.name);
        // Only the model's big files: its small ones would each print a line.
        ollama
            .pull(mind.from, |_, done, total| {
                if total >= 1_000_000 {
                    show(done, total);
                }
            })
            .await?;
        if mind.from != mind.name {
            ollama.copy(mind.from, mind.name).await?;
        }
        if let MindFound::Other(digest) = plan::mind_found(&ollama.installed().await?, mind) {
            println!(
                "  {} on ollama.com has changed since Fren was tested on it ({}… then, {}… now): Fren may talk a little differently.",
                mind.from,
                &mind.digest[..12],
                &digest[..digest.len().min(12)]
            );
        }
    }

    let learn = crate::learn_folder();
    if plan.python {
        install_python(root, &learn, &http).await?;
    }
    if plan.examples {
        println!("  Making Kokoro's examples of \"Hey Fren\" and \"stop\" (about 9 minutes)…");
        let (models, made) = (crate::models_folder(), learn.join("made"));
        let started = Instant::now();
        tokio::task::spawn_blocking(move || {
            examples::make(&models, &made, |set, minutes| {
                println!("  {set}: {minutes:.1} minutes of speech, {:.0} s in", started.elapsed().as_secs_f64());
            })
        })
        .await??;
    }
    if let Some(ffmpeg) = plan.downloads.iter().find(|d| d.part == Part::Camera) {
        install_ffmpeg(root, &http, ffmpeg).await?;
    }
    Ok(())
}

/// The Ollama app, where macOS keeps apps.
fn ollama_app() -> Option<PathBuf> {
    [PathBuf::from("/Applications"), home().join("Applications")].into_iter().map(|apps| apps.join("Ollama.app")).find(|app| app.is_dir())
}

/// Downloads the Ollama app into /Applications, or ~/Applications when that isn't the person's to write to.
async fn install_ollama(root: &Path, http: &reqwest::Client) -> Result<PathBuf> {
    let download = tool(Part::Ollama);
    let zip = root.join(download.to);
    if fetch::found(root, download)? != Found::InPlace {
        fetch::fetch(http, download, &zip, shown(download.what)).await?;
    }
    let system = PathBuf::from("/Applications");
    let apps = if writable(&system) { system } else { home().join("Applications") };
    let unzipping = apps.join(".ukoo-unzipping");
    std::fs::remove_dir_all(&unzipping).ok();
    fetch::unzip(&zip, &unzipping).await?;
    let app = apps.join("Ollama.app");
    std::fs::rename(unzipping.join("Ollama.app"), &app).context("the Ollama download held no Ollama.app")?;
    std::fs::remove_dir_all(&unzipping).ok();
    std::fs::remove_file(&zip).ok();
    println!("  Ollama is in {}.", apps.display());
    Ok(app)
}

/// Opens the Ollama app in the background and waits for it to answer.
async fn start_ollama(ollama: &Client, app: &Path) -> Result<()> {
    println!("  Starting Ollama…");
    let status = tokio::process::Command::new("/usr/bin/open").arg("-g").arg(app).status().await?;
    ensure!(status.success(), "macOS couldn't open {}", app.display());
    let until = Instant::now() + OLLAMA_STARTS_WITHIN;
    while Instant::now() < until {
        if ollama.version().await.is_ok() {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    bail!("Ollama didn't answer within a minute of opening; open it yourself, then run `ukoo setup` again")
}

/// uv, then Python and the training packages through it, all inside `learn`; uv checks every package's fingerprint.
async fn install_python(root: &Path, learn: &Path, http: &reqwest::Client) -> Result<()> {
    let download = tool(Part::Python);
    let archive = root.join(download.to);
    if fetch::found(root, download)? != Found::InPlace {
        fetch::fetch(http, download, &archive, shown(download.what)).await?;
    }
    let unpacking = root.join("downloads/uv");
    std::fs::remove_dir_all(&unpacking).ok();
    std::fs::create_dir_all(&unpacking)?;
    let status = tokio::process::Command::new("/usr/bin/tar").arg("-xf").arg(&archive).arg("-C").arg(&unpacking).status().await?;
    ensure!(status.success(), "tar couldn't unpack uv");
    let uv = learn.join("uv");
    std::fs::rename(unpacking.join(plan::UV_IN_ARCHIVE), &uv)?;
    std::fs::remove_dir_all(&unpacking).ok();
    std::fs::remove_file(&archive).ok();

    println!("  Installing Python {} and the training packages…", plan::PYTHON);
    let cache = root.join("downloads/uv-cache");
    let uv_command = |args: &[&str]| {
        let mut command = tokio::process::Command::new(&uv);
        command.arg("--no-config").args(args).current_dir(learn);
        // Python and everything uv fetches stay inside learn/; a Python found elsewhere, such as the one macOS offers
        // to install with Xcode's tools, is never asked.
        command.env("UV_PYTHON_INSTALL_DIR", learn.join("python")).env("UV_PYTHON_PREFERENCE", "only-managed").env("UV_CACHE_DIR", &cache);
        command
    };
    let venv = learn.join(".venv");
    let status = uv_command(&["venv", "--clear", "--python", plan::PYTHON]).arg(&venv).status().await?;
    ensure!(status.success(), "uv couldn't make Python {}'s folder", plan::PYTHON);
    let status = uv_command(&["pip", "install", "--require-hashes", "-r", "requirements.txt", "--python"])
        .arg(venv.join("bin/python"))
        .status()
        .await?;
    ensure!(status.success(), "uv couldn't install the training packages");
    std::fs::remove_dir_all(&cache).ok();
    ensure!(python_runs(learn).await, "the training packages are installed but Python can't load them");
    Ok(())
}

/// Whether the training tools run: their Python loads PyTorch and transformers.
async fn python_runs(learn: &Path) -> bool {
    let python = learn.join(".venv/bin/python");
    python.is_file()
        && tokio::process::Command::new(python)
            .args(["-I", "-c", "import torch, transformers, onnx"])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .await
            .is_ok_and(|status| status.success())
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
    let ffmpeg = root.join("bin/ffmpeg");
    std::fs::create_dir_all(root.join("bin"))?;
    std::fs::rename(unzipping.join("ffmpeg"), &ffmpeg).context("the ffmpeg download held no ffmpeg")?;
    std::fs::remove_dir_all(&unzipping).ok();
    std::fs::remove_file(&zip).ok();
    ensure!(runs(&ffmpeg, "-version").await, "ffmpeg is in {} but doesn't run", ffmpeg.display());
    Ok(())
}

fn tool(part: Part) -> &'static Download {
    DOWNLOADS.iter().find(|d| d.part == part).expect("the manifest has each tool")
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

/// Opens the microphone for a moment, so macOS asks about it now rather than in the first conversation, and says
/// where to turn it on when it gives only silence: macOS's answer to a refused microphone.
async fn hear_the_room() {
    println!("Listening for a moment: if macOS asks whether this terminal may use the microphone, say OK.");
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
        Ok(Ok((false, _))) => println!(
            "The microphone gives only silence: in System Settings → Privacy & Security → Microphone, turn on this terminal app, \
             then run `ukoo talk`."
        ),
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

fn sysctl(name: &str) -> Result<String> {
    let output = std::process::Command::new("/usr/sbin/sysctl").args(["-n", name]).output().context("running sysctl")?;
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

/// Bytes free to the person on the disk that holds `path`.
fn free_disk(path: &Path) -> Result<u64> {
    let path = std::ffi::CString::new(path.as_os_str().as_encoded_bytes())?;
    let mut stats: libc::statfs = unsafe { std::mem::zeroed() };
    // statfs only fills in the struct it's given.
    ensure!(unsafe { libc::statfs(path.as_ptr(), &mut stats) } == 0, "can't tell how much disk is free");
    // A u32 on macOS and an i64 on Linux, so `as` rather than `from`.
    Ok(stats.f_bsize as u64 * stats.f_bavail)
}

fn writable(folder: &Path) -> bool {
    let probe = folder.join(format!(".ukoo-{}", std::process::id()));
    let written = std::fs::write(&probe, b"").is_ok();
    std::fs::remove_file(&probe).ok();
    written
}

fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default()
}

/// Whether a voice model `ukoo talk` loads is missing, so it can say that `ukoo setup` gets it.
pub fn voices_missing() -> bool {
    let root = crate::ukoo_folder();
    DOWNLOADS.iter().filter(|d| d.part == Part::Voice).any(|d| !root.join(d.to).exists())
}
