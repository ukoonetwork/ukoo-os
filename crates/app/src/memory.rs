//! Settings' Forget everything and Export, which the page asks the app for: Fren stops while `ukoo memory` deletes the
//! memory or writes it to a file, then starts again.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use jiff::Zoned;
use serde::Serialize;
use tauri::{AppHandle, Manager, Webview};

use crate::Shell;
use crate::engine::Engine;

/// What the last Forget everything or Export came to. Fren comes back on a new address, which loads its page again, so
/// the page that asked is gone before it can say; the one that loads asks for this, once.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "done", rename_all = "snake_case")]
pub enum Done {
    Forgot,
    Exported { file: String },
    NotForgotten { why: String },
    NotExported { why: String },
}

/// The page's Forget everything, which has asked first: everything Fren remembers goes for good.
#[tauri::command]
pub async fn forget_everything(app: AppHandle, webview: Webview) -> Result<(), String> {
    let engine = engine_for(&app, &webview, "forget everything")?;
    let forgot = engine.clone().while_stopped(engine.forget_everything()).await.map_err(|e| format!("{e:#}."));
    keep(
        &app,
        match &forgot {
            Ok(()) => Done::Forgot,
            Err(why) => Done::NotForgotten { why: why.clone() },
        },
    );
    forgot
}

/// How the last Forget everything or Export went, for the page Fren's restart loaded, once.
#[tauri::command]
pub fn memory_done(app: AppHandle, webview: Webview) -> Option<Done> {
    let shell = app.state::<Shell>();
    if !shell.shows_its_page(&webview) {
        return None;
    }
    shell.done.lock().unwrap().take()
}

fn keep(app: &AppHandle, done: Done) {
    *app.state::<Shell>().done.lock().unwrap() = Some(done);
}

/// The page's Export: the whole memory written to a new file in Documents, locked with `passphrase`; the file's path.
#[tauri::command]
pub async fn export_memory(app: AppHandle, webview: Webview, passphrase: String) -> Result<String, String> {
    let engine = engine_for(&app, &webview, "export the memory")?;
    if let Some(why) = refused(&passphrase) {
        return Err(why.into());
    }
    let documents = app.path().document_dir().map_err(|e| format!("There's no Documents folder to export to: {e}"))?;
    // fren-<date>.ukoo, as `ukoo memory export` names it.
    let file = new_file(&documents, &format!("fren-{}", Zoned::now().strftime("%Y-%m-%d")), "ukoo", |file| file.exists());
    let exported = engine
        .clone()
        .while_stopped(engine.export(&file, &passphrase))
        .await
        .map(|()| file.display().to_string())
        .map_err(|e| format!("{e:#}."));
    keep(
        &app,
        match &exported {
            Ok(file) => Done::Exported { file: file.clone() },
            Err(why) => Done::NotExported { why: why.clone() },
        },
    );
    exported
}

/// The Fren this app runs, when `webview` shows its page: only that page may have it `what`.
fn engine_for(app: &AppHandle, webview: &Webview, what: &str) -> Result<Arc<Engine>, String> {
    let shell = app.state::<Shell>();
    let engine =
        shell.engine.clone().ok_or_else(|| format!("This window shows `ukoo talk`'s Fren: stop it, and `ukoo memory` can {what}."))?;
    if !shell.shows_its_page(webview) {
        return Err(format!("Only Fren's own page can {what}."));
    }
    Ok(engine)
}

/// Why `passphrase` can't lock an export, if it can't: refused here, it costs no restart of Fren. `ukoo memory export`
/// holds it to the same rules.
fn refused(passphrase: &str) -> Option<&'static str> {
    if passphrase.chars().count() < 12 {
        return Some("A passphrase needs at least 12 characters; four random words are better.");
    }
    // It goes to `ukoo` as a line.
    passphrase.contains(['\n', '\r']).then_some("A passphrase can't have a line break in it.")
}

/// <stem>.<extension> in `folder`, or with -2, -3 and on when that's `taken`.
pub(crate) fn new_file(folder: &Path, stem: &str, extension: &str, taken: impl Fn(&Path) -> bool) -> PathBuf {
    let mut file = folder.join(format!("{stem}.{extension}"));
    for n in 2.. {
        if !taken(&file) {
            break;
        }
        file = folder.join(format!("{stem}-{n}.{extension}"));
    }
    file
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_export_never_takes_the_name_of_a_file_already_there() {
        let documents = Path::new("/Users/a/Documents");
        let taken = ["fren-2026-11-30.ukoo", "fren-2026-11-30-2.ukoo"].map(|name| documents.join(name));
        assert_eq!(new_file(documents, "fren-2026-11-30", "ukoo", |_| false), documents.join("fren-2026-11-30.ukoo"));
        let third = new_file(documents, "fren-2026-11-30", "ukoo", |file| taken.iter().any(|kept| kept == file));
        assert_eq!(third, documents.join("fren-2026-11-30-3.ukoo"));
    }

    #[test]
    fn an_export_is_locked_with_a_passphrase_of_one_line() {
        assert!(refused("").is_some() && refused("eleven char").is_some(), "none, or shorter than `ukoo` takes");
        assert!(refused("correct horse\nbattery staple").is_some() && refused("correct horse\r").is_some(), "cut short by `ukoo`");
        assert_eq!(refused("correct horse battery staple"), None);
    }

    #[test]
    fn the_page_learns_how_a_job_went_in_its_own_words() {
        let json = |done: Done| serde_json::to_string(&done).unwrap();
        assert_eq!(json(Done::Forgot), r#"{"done":"forgot"}"#);
        assert_eq!(
            json(Done::Exported { file: "/Users/a/Documents/fren-2026-11-30.ukoo".into() }),
            r#"{"done":"exported","file":"/Users/a/Documents/fren-2026-11-30.ukoo"}"#
        );
        assert_eq!(json(Done::NotExported { why: "The disk is full.".into() }), r#"{"done":"not_exported","why":"The disk is full."}"#);
    }
}
