//! Settings' Export logs: the logs folder zipped into Downloads for a tester to send, and shown in the file manager. Fren
//! keeps running: each file is read whole, which on Windows shares it with the engine and llama-server still writing it.

use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

use jiff::Zoned;
use serde::Serialize;
use tauri::{AppHandle, Manager, Webview};
use zip::write::SimpleFileOptions;

use crate::Shell;

/// The zip made, for the page to say where it went.
#[derive(Debug, PartialEq, Serialize)]
pub struct Made {
    name: String,
    folder: String,
    bytes: u64,
}

#[tauri::command]
pub async fn export_logs(app: AppHandle, webview: Webview) -> Result<Made, String> {
    if !app.state::<Shell>().shows_its_page(&webview) {
        return Err("Only Fren's own page can export the logs.".into());
    }
    let paths = app.path();
    let to = paths.download_dir().or_else(|_| paths.desktop_dir()).map_err(|e| format!("There's no Downloads folder to save to: {e}"))?;
    let home = paths.home_dir().ok();
    let date = Zoned::now().strftime("%Y-%m-%d").to_string();
    let made = tauri::async_runtime::spawn_blocking(move || export(&crate::engine::logs_folder(), &to, &date, home.as_deref()))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("{e:#}."))?;
    reveal(&made);
    let bytes = fs::metadata(&made).map(|meta| meta.len()).unwrap_or(0);
    let name = |path: &Path| path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
    Ok(Made { name: name(&made), folder: made.parent().map(name).unwrap_or_default(), bytes })
}

/// Zips every log in `logs` into a new file in `to`, the account's home folder written as `~`; the zip's path.
fn export(logs: &Path, to: &Path, date: &str, home: Option<&Path>) -> anyhow::Result<PathBuf> {
    let mut names: Vec<String> = fs::read_dir(logs)?
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| is_log(name))
        .collect();
    anyhow::ensure!(!names.is_empty(), "There are no logs in {} yet", logs.display());
    names.sort();
    let zip = crate::memory::new_file(to, &format!("ukoo-logs-{date}"), "zip", |file| file.exists());
    // Written beside it first, so a zip cut short is never taken for a whole one.
    let part = zip.with_extension("zip.part");
    let mut writer = zip::ZipWriter::new(File::create(&part)?);
    let inside = zip.file_stem().map(|stem| stem.to_string_lossy().into_owned()).unwrap_or_default();
    for name in &names {
        let Ok(bytes) = fs::read(logs.join(name)) else { continue };
        writer.start_file(format!("{inside}/{name}"), SimpleFileOptions::default())?;
        writer.write_all(scrub(&String::from_utf8_lossy(&bytes), home).as_bytes())?;
    }
    writer.finish()?;
    fs::rename(&part, &zip)?;
    Ok(zip)
}

/// Fren's own logs and the Minds' servers': `fren-<seconds>.log` and `llama-<Mind>.log`.
fn is_log(name: &str) -> bool {
    name.ends_with(".log")
}

/// `text` with the account's home folder written as `~`, so the zip doesn't carry the account's name.
fn scrub(text: &str, home: Option<&Path>) -> String {
    match home.map(|home| home.to_string_lossy()) {
        Some(home) if home.trim_end_matches(['/', '\\']).len() > 1 => text.replace(home.trim_end_matches(['/', '\\']), "~"),
        _ => text.to_string(),
    }
}

/// Shows the zip, selected, in Finder or Explorer; on Linux, its folder.
fn reveal(file: &Path) {
    #[cfg(target_os = "macos")]
    let shown = std::process::Command::new("/usr/bin/open").arg("-R").arg(file).spawn();
    #[cfg(windows)]
    let shown = {
        use std::os::windows::process::CommandExt;
        // Explorer reads `/select,` and the path as one argument, so it's passed as written.
        std::process::Command::new("explorer.exe").raw_arg(format!("/select,\"{}\"", file.display())).spawn()
    };
    #[cfg(all(unix, not(target_os = "macos")))]
    let shown = std::process::Command::new("xdg-open").arg(file.parent().unwrap_or(file)).spawn();
    if let Err(e) = shown {
        eprintln!("Ukoo: couldn't show the logs' zip: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    #[test]
    fn only_log_files_go_in() {
        assert!(is_log("fren-1796839122.log") && is_log("llama-ufren-0.3-4b.log"));
        assert!(!is_log("app.lock") && !is_log("memory.sqlite") && !is_log("fren.log.part"));
    }

    #[test]
    fn the_account_name_becomes_a_tilde() {
        let mac = "Starting /Users/amara/.ukoo/bin/ukoo serve";
        assert_eq!(scrub(mac, Some(Path::new("/Users/amara"))), "Starting ~/.ukoo/bin/ukoo serve");
        let pc = r"loading model 'C:\Users\Amara\AppData\Local\Ukoo\models\minds\a.gguf'";
        assert_eq!(scrub(pc, Some(Path::new(r"C:\Users\Amara\"))), r"loading model '~\AppData\Local\Ukoo\models\minds\a.gguf'");
        assert_eq!(scrub("/ stays", Some(Path::new("/"))), "/ stays", "a home of / would empty every path");
        assert_eq!(scrub("no home", None), "no home");
    }

    #[test]
    fn a_zip_holds_each_log_in_one_folder_with_forward_slashes() {
        let dir = std::env::temp_dir().join(format!("ukoo-logs-test-{}", std::process::id()));
        let (logs, downloads) = (dir.join("home/.ukoo/logs"), dir.join("Downloads"));
        fs::create_dir_all(&logs).unwrap();
        fs::create_dir_all(&downloads).unwrap();
        let home = dir.join("home");
        fs::write(logs.join("fren-1.log"), format!("Starting {}/.ukoo/bin/ukoo serve\nturn: 120 ms\n", home.display())).unwrap();
        fs::write(logs.join("llama-a.log"), "model loaded\n").unwrap();
        fs::write(logs.join("app.lock"), "123").unwrap();
        // Held open for writing, as the engine holds its log.
        let mut open = fs::OpenOptions::new().append(true).open(logs.join("llama-a.log")).unwrap();
        writeln!(open, "slot release").unwrap();

        let zip = export(&logs, &downloads, "2026-12-09", Some(&home)).unwrap();
        assert_eq!(zip, downloads.join("ukoo-logs-2026-12-09.zip"));
        let again = export(&logs, &downloads, "2026-12-09", Some(&home)).unwrap();
        assert_eq!(again, downloads.join("ukoo-logs-2026-12-09-2.zip"), "never over the last one");

        let mut archive = zip::ZipArchive::new(File::open(&zip).unwrap()).unwrap();
        let mut names: Vec<String> = archive.file_names().map(String::from).collect();
        names.sort();
        assert_eq!(names, ["ukoo-logs-2026-12-09/fren-1.log", "ukoo-logs-2026-12-09/llama-a.log"]);
        let mut fren = String::new();
        archive.by_name("ukoo-logs-2026-12-09/fren-1.log").unwrap().read_to_string(&mut fren).unwrap();
        assert_eq!(fren, "Starting ~/.ukoo/bin/ukoo serve\nturn: 120 ms\n");
        let mut llama = String::new();
        archive.by_name("ukoo-logs-2026-12-09/llama-a.log").unwrap().read_to_string(&mut llama).unwrap();
        assert_eq!(llama, "model loaded\nslot release\n");
        assert!(!downloads.join("ukoo-logs-2026-12-09.zip.part").exists());
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn an_empty_logs_folder_makes_no_zip() {
        let dir = std::env::temp_dir().join(format!("ukoo-logs-empty-test-{}", std::process::id()));
        fs::create_dir_all(dir.join("logs")).unwrap();
        assert!(export(&dir.join("logs"), &dir, "2026-12-09", None).is_err());
        assert!(fs::read_dir(&dir).unwrap().count() == 1, "only the logs folder");
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn the_page_learns_the_zips_name_folder_and_size() {
        let made = Made { name: "ukoo-logs-2026-12-09.zip".into(), folder: "Downloads".into(), bytes: 2140000 };
        assert_eq!(serde_json::to_string(&made).unwrap(), r#"{"name":"ukoo-logs-2026-12-09.zip","folder":"Downloads","bytes":2140000}"#);
    }
}
