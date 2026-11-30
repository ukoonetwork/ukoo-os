//! `ukoo uninstall`: takes Ukoo off this computer. What setup downloaded goes, with the Minds it pulled into Ollama, and
//! the memory stays unless `--everything`. Settings' Uninstall runs it, then the app removes itself once it has quit
//! (app/src/uninstall.rs); on Windows the program's own files wait for its uninstaller.

use std::ffi::OsString;
use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use anyhow::{Context, Result, ensure};
use ukoo_core::contract;

use super::plan::MINDS;
use crate::body::web;
use crate::memory::cli;
use crate::memory::vault::{self, KEY_STORE, Keychain};
use crate::mind::ollama::{Client, same};
use crate::talk::chat;

#[derive(clap::Args)]
pub struct Args {
    /// The memory too: every conversation, the kept speech, the Library and the settings, with its key and the web
    /// search's keys, for good
    #[arg(long)]
    everything: bool,
    /// Go ahead without asking
    #[arg(long)]
    yes: bool,
}

/// The memory's folder, inside the Ukoo folder (main.rs).
const MEMORY: &str = "memory";
/// What main.rs calls the Ukoo folder: one named anything else is never emptied.
const FOLDER: &str = if cfg!(windows) { "Ukoo" } else { ".ukoo" };
/// What says where the Ukoo folder is.
const HOME: &str = if cfg!(windows) { "LOCALAPPDATA" } else { "HOME" };

/// One thing at the top of the Ukoo folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub name: OsString,
    /// A file, rather than a folder or a link.
    pub file: bool,
}

/// What goes from the top of the Ukoo folder: all of it but the memory, unless `everything`, and on Windows but the
/// files the installer put there, which its own uninstaller removes once the app has quit.
pub fn to_remove(entries: &[Entry], everything: bool, windows: bool) -> Vec<&Entry> {
    entries.iter().filter(|entry| (everything || entry.name.to_str() != Some(MEMORY)) && !(windows && installed(entry))).collect()
}

/// The installer's own files: the app, the engine, the libraries they run on, the uninstaller and the licences.
fn installed(entry: &Entry) -> bool {
    let name = entry.name.to_string_lossy().to_ascii_lowercase();
    entry.file && (name.ends_with(".exe") || name.ends_with(".dll") || name == "notices.md")
}

/// The names setup gives the Minds it pulls, once each: each under its own name and the one it was pulled as.
fn ours() -> Vec<&'static str> {
    let mut names = Vec::new();
    for name in MINDS.iter().flat_map(|mind| [mind.name, mind.from]) {
        if !names.contains(&name) {
            names.push(name);
        }
    }
    names
}

/// The Minds setup pulled, by the names Ollama lists.
pub fn pulled(installed: &[(String, String)]) -> Vec<String> {
    let ours = ours();
    installed.iter().map(|(name, _)| name).filter(|name| ours.iter().any(|our| same(name, our))).cloned().collect()
}

pub async fn run(ollama: &Client, db: &Path, args: Args) -> Result<()> {
    ensure!(db == crate::default_db(), "ukoo uninstall takes off Ukoo's own memory, not one named with --db; nothing was removed");
    let folder = crate::ukoo_folder();
    checked(&folder)?;
    // On Windows Ollama is Ukoo's own, started when something needs it, and the Minds go through it.
    #[cfg(windows)]
    super::serve_ollama(ollama).await.ok();
    let memory = folder.join(MEMORY);
    // No Fren may be running on the memory while it goes, or while what Fren runs on goes.
    let held = if memory.is_dir() { Some(chat::lock(db).context("Fren is running: quit it first")?) } else { None };
    let entries = listing(&folder)?;
    let going = to_remove(&entries, args.everything, cfg!(windows));
    let minds = ollama.installed().await.map(|installed| pulled(&installed)).ok();
    if !args.yes && !asked(&folder, &going, minds.as_deref(), args.everything, db)? {
        println!("Nothing was removed.");
        return Ok(());
    }

    let mut left = Vec::new();
    match minds {
        Some(minds) => {
            for mind in minds {
                match ollama.delete(&mind).await {
                    Ok(()) => println!("Deleted {mind} from Ollama."),
                    Err(e) => left.push(format!("{mind} stays in Ollama: {e:#}")),
                }
            }
        }
        None => left.push(format!("Ukoo's AI models stay in Ollama, which didn't answer: `ollama rm {}` deletes them.", ours().join(" "))),
    }
    #[cfg(windows)]
    if let Err(e) = super::stop_ollama() {
        left.push(format!("Ukoo's Ollama may still be running, holding its folder: {e:#}"));
    }
    if args.everything {
        // As `ukoo memory forget everything` does it: the recordings still plain before the key, and the key before the
        // rest, so a file that won't go is left unreadable.
        if let Err(e) = vault::forget_everything(db, Some(&Keychain::new())) {
            left.push(format!("Some of the memory stays: {e:#}"));
        }
        if let Err(e) = web::forget_keys() {
            left.push(format!("The web search's keys stay in {KEY_STORE}: {e:#}"));
        }
    }
    drop(held);
    for entry in going {
        let path = folder.join(&entry.name);
        match remove(&path) {
            Ok(()) => println!("Removed {}.", path.display()),
            Err(e) => left.push(format!("{e:#}")),
        }
    }
    // Empty now, except on Windows, where the program's files wait for its uninstaller.
    if args.everything {
        fs::remove_dir(&folder).ok();
    }

    // What couldn't go, a line each: the app shows these.
    for line in &left {
        eprintln!("{line}");
    }
    if args.everything {
        println!("Ukoo is off this computer, and so is everything {} remembered.", contract::NAME);
    } else {
        println!("Ukoo is off this computer. {}'s memory stays in {}, for when it's installed again.", contract::NAME, memory.display());
    }
    if cfg!(windows) {
        println!("The program itself goes with its uninstaller: Settings › Apps, or Uninstall in Ukoo's own Settings.");
    }
    #[cfg(not(windows))]
    path_line();
    Ok(())
}

/// The Ukoo folder, before anything in it goes: a whole path, named as Ukoo names it, and a folder rather than a link to
/// one, so an unset HOME or a folder moved elsewhere empties nothing.
fn checked(folder: &Path) -> Result<()> {
    ensure!(folder.is_absolute(), "Ukoo's folder isn't a whole path ({}), so nothing was removed: is {HOME} set?", folder.display());
    ensure!(
        folder.file_name().and_then(|name| name.to_str()) == Some(FOLDER),
        "{} isn't Ukoo's folder, so nothing was removed",
        folder.display()
    );
    match fs::symlink_metadata(folder) {
        Ok(meta) => ensure!(meta.is_dir(), "{} is a link or a file, not Ukoo's own folder, so nothing was removed", folder.display()),
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(e) => return Err(e).with_context(|| format!("reading {}", folder.display())),
    }
    Ok(())
}

/// What's at the top of the Ukoo folder, by name; nothing when there's no folder.
fn listing(folder: &Path) -> Result<Vec<Entry>> {
    let read = match fs::read_dir(folder) {
        Ok(read) => read,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e).with_context(|| format!("reading {}", folder.display())),
    };
    let mut entries = Vec::new();
    for entry in read {
        let entry = entry?;
        entries.push(Entry { name: entry.file_name(), file: entry.file_type()?.is_file() });
    }
    entries.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(entries)
}

/// Lists what goes and what stays, and asks for "uninstall" to be typed.
fn asked(folder: &Path, going: &[&Entry], minds: Option<&[String]>, everything: bool, db: &Path) -> Result<bool> {
    let memory = folder.join(MEMORY);
    println!("This takes Ukoo off this computer, for good:");
    for entry in going.iter().filter(|entry| entry.name.to_str() != Some(MEMORY)) {
        println!("  - {}", folder.join(&entry.name).display());
    }
    match minds {
        Some([]) => {}
        Some(minds) => println!("  - from Ollama: {}", minds.join(", ")),
        None => println!("  - nothing from Ollama, which doesn't answer: its models stay"),
    }
    if everything {
        for line in cli::everything(db, &memory, true) {
            println!("  - {line}");
        }
        println!("  - the web search's keys in {KEY_STORE}, and the rest of {}", memory.display());
    } else if memory.exists() {
        println!(
            "{}'s memory stays in {}, with its key in {KEY_STORE}, for when Ukoo is installed again.",
            contract::NAME,
            memory.display()
        );
    }
    if cfg!(windows) {
        println!("The program itself goes with its uninstaller, in Settings › Apps.");
    }
    cli::confirmed("Type uninstall to go ahead: ", "uninstall")
}

/// Deletes a folder with everything in it, a file, or a link, and never what a link points at.
fn remove(path: &Path) -> Result<()> {
    let kind = fs::symlink_metadata(path).with_context(|| format!("reading {}", path.display()))?.file_type();
    if kind.is_dir() {
        return vault::remove_folder(path);
    }
    // Windows deletes a link to a folder as a folder.
    #[cfg(windows)]
    if kind.is_symlink() && fs::remove_dir(path).is_ok() {
        return Ok(());
    }
    fs::remove_file(path).with_context(|| format!("deleting {}", path.display()))
}

/// install.sh's line in the shell's settings, which only the person should take out.
#[cfg(not(windows))]
fn path_line() {
    let profile = Path::new(&std::env::var_os("HOME").unwrap_or_default()).join(".zprofile");
    if fs::read_to_string(&profile).is_ok_and(|text| text.contains("$HOME/.ukoo/bin")) {
        println!("{} still puts ~/.ukoo/bin on the PATH: its \"# Ukoo OS\" lines can go.", profile.display());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, file: bool) -> Entry {
        Entry { name: name.into(), file }
    }

    fn names<'a>(entries: &[&'a Entry]) -> Vec<&'a str> {
        entries.iter().map(|entry| entry.name.to_str().unwrap()).collect()
    }

    #[test]
    fn the_memory_stays_unless_everything_goes() {
        let entries = [entry("bin", false), entry("learn", false), entry("logs", false), entry("memory", false), entry("NOTICES.md", true)];
        assert_eq!(names(&to_remove(&entries, false, false)), ["bin", "learn", "logs", "NOTICES.md"]);
        assert_eq!(names(&to_remove(&entries, true, false)), ["bin", "learn", "logs", "memory", "NOTICES.md"]);
    }

    #[test]
    fn on_windows_the_installers_own_files_wait_for_its_uninstaller() {
        let entries = [
            entry("memory", false),
            entry("models", false),
            entry("NOTICES.md", true),
            entry("ollama", false),
            entry("ollama.log", true),
            entry("onnxruntime.dll", true),
            entry("ukoo-app.exe", true),
            entry("Uninstall.EXE", true),
        ];
        assert_eq!(names(&to_remove(&entries, false, true)), ["models", "ollama", "ollama.log"]);
        assert_eq!(names(&to_remove(&entries, true, true)), ["memory", "models", "ollama", "ollama.log"]);
        assert!(!to_remove(&[entry("ukoo.exe", false)], false, true).is_empty(), "a folder is setup's, whatever its name");
    }

    #[test]
    fn only_the_minds_setup_pulled_go_from_ollama() {
        // As Ollama lists them: once each, with ":latest" on a name without a tag.
        let mut ours: Vec<String> = MINDS.iter().flat_map(|mind| [mind.from, mind.name]).map(crate::mind::ollama::tagged).collect();
        ours.sort();
        ours.dedup();
        let mut installed: Vec<(String, String)> = ours.iter().map(|name| (name.clone(), "d".to_string())).collect();
        installed.extend(["qwen3:14b", "llama3.2:latest", "ufren:0.1-4b-v5"].map(|name| (name.to_string(), "d".to_string())));
        assert_eq!(pulled(&installed), ours);
        assert!(pulled(&[("qwen3:14b".into(), "d".into())]).is_empty());
        let named = super::ours();
        assert!(named.iter().enumerate().all(|(at, name)| !named[..at].contains(name)), "each named once: {named:?}");
    }

    #[test]
    fn the_folders_are_the_ones_main_names() {
        assert_eq!(crate::memory_folder(), crate::ukoo_folder().join(MEMORY));
        assert_eq!(crate::ukoo_folder().file_name().and_then(|name| name.to_str()), Some(FOLDER));
    }

    #[test]
    fn a_folder_that_isnt_ukoos_own_is_never_emptied() {
        let dir = std::env::temp_dir().join(format!("ukoo-uninstall-checked-{}", std::process::id()));
        fs::remove_dir_all(&dir).ok();
        let ukoo = dir.join(FOLDER);
        assert!(checked(Path::new(FOLDER)).is_err(), "not a whole path");
        assert!(checked(&dir.join("elsewhere")).is_err(), "another name");
        checked(&ukoo).unwrap();
        fs::create_dir_all(&ukoo).unwrap();
        checked(&ukoo).unwrap();
        #[cfg(unix)]
        {
            let (real, linked) = (dir.join("real"), dir.join("linked").join(FOLDER));
            fs::create_dir_all(&real).unwrap();
            fs::create_dir_all(linked.parent().unwrap()).unwrap();
            std::os::unix::fs::symlink(&real, &linked).unwrap();
            assert!(checked(&linked).is_err(), "a link to a folder");
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_link_goes_without_what_it_points_at() {
        let dir = std::env::temp_dir().join(format!("ukoo-uninstall-links-{}", std::process::id()));
        fs::remove_dir_all(&dir).ok();
        let (ukoo, source) = (dir.join(FOLDER), dir.join("ukoo-os/models"));
        fs::create_dir_all(source.join("tts")).unwrap();
        fs::write(source.join("tts/voice.onnx"), b"kept").unwrap();
        fs::create_dir_all(ukoo.join("bin")).unwrap();
        fs::write(ukoo.join("bin/ffmpeg"), b"gone").unwrap();
        fs::create_dir_all(ukoo.join("memory")).unwrap();
        fs::write(ukoo.join("memory/memory.sqlite"), b"kept").unwrap();
        fs::write(ukoo.join("pod"), b"gone").unwrap();
        std::os::unix::fs::symlink(&source, ukoo.join("models")).unwrap();
        let entries = listing(&ukoo).unwrap();
        assert_eq!(entries.iter().find(|entry| entry.name == "models").map(|entry| entry.file), Some(false), "a link isn't a file");
        for entry in to_remove(&entries, false, false) {
            remove(&ukoo.join(&entry.name)).unwrap();
        }
        assert_eq!(listing(&ukoo).unwrap(), [entry("memory", false)]);
        assert_eq!(fs::read(source.join("tts/voice.onnx")).unwrap(), b"kept", "what the link pointed at");
        assert_eq!(fs::read(ukoo.join("memory/memory.sqlite")).unwrap(), b"kept");
        fs::remove_dir_all(dir).unwrap();
    }
}
