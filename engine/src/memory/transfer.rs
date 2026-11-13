//! Moving a mind between Macs (MEMORY-PRIVACY.md, section 6): `export` writes the whole memory to one file, and `import`
//! fills an empty memory from one. Both run only while Fren is stopped.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail, ensure};
use jiff::Timestamp;
use rusqlite::{Connection, params};
use ukoo_core::contract;

use crate::memory::speech;
use crate::memory::store::Store;
use crate::memory::vault::{self, Files, MemoryKey, STAGING};

/// An export's layout. A newer one is refused rather than guessed at.
const FORMAT: &str = "1";
/// The folder beside the memory with the keyword recordings and the detector trained on them.
pub const KEYWORDS: &str = "keywords";
const SPEECH: &str = "speech";

/// What a memory holds, as an export or import counts it.
#[derive(Debug, PartialEq)]
pub struct Summary {
    pub conversations: i64,
    pub facts: i64,
    /// Kept turns of speech.
    pub speech: usize,
    pub keyword_files: usize,
}

/// Writes the whole memory to a new file: its tables, the files kept beside it in a `files` table (unsealed, each marked
/// if it was sealed, so an import seals it again), and what the file is in an `export` table. With a passphrase
/// SQLCipher encrypts it; without one it's plain SQLite.
pub fn export(store: &Store, to: &Path, passphrase: Option<&str>) -> Result<Summary> {
    ensure!(!to.exists(), "{} is already there; export to a new file", to.display());
    let files = store.files().context("this memory isn't kept in a folder")?;
    let conn = store.conn();
    conn.execute("ATTACH DATABASE ?1 AS out KEY ?2", params![to.to_string_lossy(), passphrase.unwrap_or("")])?;
    let written = write_export(store, &files).and_then(|summary| {
        conn.execute("DETACH DATABASE out", [])?;
        Ok(summary)
    });
    if written.is_err() {
        conn.execute("DETACH DATABASE out", []).ok();
        vault::remove_database(to)?;
    } else {
        vault::set_mode(to, 0o600)?;
    }
    written.context("the export failed, and nothing was written")
}

fn write_export(store: &Store, files: &Files) -> Result<Summary> {
    let conn = store.conn();
    conn.query_row("SELECT sqlcipher_export('out')", [], |_| Ok(()))?;
    let version: i64 = conn.query_row("PRAGMA main.user_version", [], |r| r.get(0))?;
    conn.pragma_update(Some("out"), "user_version", version)?;
    conn.execute_batch(
        "CREATE TABLE out.files (path TEXT PRIMARY KEY, bytes BLOB NOT NULL, sealed INTEGER NOT NULL);
         CREATE TABLE out.export (name TEXT PRIMARY KEY, value TEXT NOT NULL);",
    )?;
    let speech = speech::kept_files(store)?;
    let keywords = keyword_files(files.folder())?;
    let (conversations, facts) = store.counts()?;
    store.atomically(|| {
        for path in speech.iter().chain(&keywords) {
            let (bytes, sealed) = files.read_any(path)?;
            let name = path.strip_prefix(files.folder())?.to_string_lossy();
            conn.execute("INSERT INTO out.files (path, bytes, sealed) VALUES (?1, ?2, ?3)", params![name, bytes, sealed])?;
        }
        let about = [
            ("format", FORMAT.to_string()),
            ("robot", contract::NAME.to_lowercase()),
            ("exported_at", Timestamp::now().as_second().to_string()),
            ("ukoo", env!("CARGO_PKG_VERSION").to_string()),
            ("conversations", conversations.to_string()),
            ("facts", facts.to_string()),
        ];
        for (name, value) in about {
            conn.execute("INSERT INTO out.export (name, value) VALUES (?1, ?2)", params![name, value])?;
        }
        Ok(())
    })?;
    let speech = speech.iter().filter(|path| path.extension().is_some_and(|e| e == "wav")).count();
    Ok(Summary { conversations, facts, speech, keyword_files: keywords.len() })
}

/// The keyword recordings, the detectors and the examples heard since (keywords/heard/call/…), by the names an import
/// accepts.
pub fn keyword_files(folder: &Path) -> Result<Vec<PathBuf>> {
    let mut found = Vec::new();
    let mut folders = vec![folder.join(KEYWORDS)];
    while let Some(next) = folders.pop() {
        let Ok(entries) = fs::read_dir(&next) else {
            continue;
        };
        for entry in entries {
            let path = entry?.path();
            if path.is_dir() {
                folders.push(path);
            } else if allowed(&path.strip_prefix(folder)?.to_string_lossy()) {
                found.push(path);
            }
        }
    }
    found.sort();
    Ok(found)
}

/// Whether a name is one Fren gives the files beside its memory: speech/c12/t34.wav or .json, and keyword recordings,
/// detectors with the weights a retrain starts from, and examples, such as keywords/stop.wav, keywords/detector.pt or
/// keywords/heard/call/1.wav. An import writes nothing else, so a crafted export can't write elsewhere.
fn allowed(name: &str) -> bool {
    let numbered =
        |part: &str, prefix: char| part.strip_prefix(prefix).is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
    // Never "..", nor hidden.
    let plain = |part: &str| {
        part.bytes().next().is_some_and(|b| b.is_ascii_alphanumeric())
            && part.bytes().all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b))
    };
    match name.split('/').collect::<Vec<_>>().as_slice() {
        [SPEECH, conversation, file] => {
            numbered(conversation, 'c')
                && file.rsplit_once('.').is_some_and(|(stem, kind)| numbered(stem, 't') && (kind == "wav" || kind == "json"))
        }
        [KEYWORDS, folders @ .., file] if folders.len() <= 2 => {
            folders.iter().all(|folder| plain(folder)) && plain(file) && [".wav", ".onnx", ".pt"].iter().any(|kind| file.ends_with(kind))
        }
        _ => false,
    }
}

/// Whether a memory holds nothing yet: no conversations, facts, kept speech or keyword files.
pub fn is_empty(store: &Store) -> Result<bool> {
    let keywords = match store.files() {
        Some(files) => keyword_files(files.folder())?.len(),
        None => 0,
    };
    Ok(store.counts()? == (0, 0) && speech::kept(store)?.0 == 0 && keywords == 0)
}

/// Whether an export is plain SQLite, needing no passphrase.
pub fn is_plain(from: &Path) -> Result<bool> {
    match vault::encrypted(from)? {
        Some(encrypted) => Ok(!encrypted),
        None => bail!("{} isn't there, or is empty", from.display()),
    }
}

/// Fills an empty memory from an export, under `key`, this Mac's. The new memory and its files are built beside the old
/// ones and swapped in once all of it is written, so a failed import leaves nothing behind. Fren mustn't be running,
/// and the memory must be closed.
pub fn import(db: &Path, from: &Path, passphrase: Option<&str>, key: Option<&MemoryKey>) -> Result<Summary> {
    let folder = db.parent().context("the memory file has no folder")?;
    if db.exists() {
        ensure!(
            is_empty(&Store::open_with(db, key)?)?,
            "{} already remembers things here, and an import fills an empty memory: export this one first if it's wanted, \
             then `ukoo memory forget everything`",
            contract::NAME
        );
    }
    clear_staging(db, folder)?;
    match build(&vault::beside(db, STAGING), folder, from, passphrase, key) {
        Ok(summary) => {
            swap_in(db, folder)?;
            Ok(summary)
        }
        Err(e) => {
            clear_staging(db, folder)?;
            Err(e.context("nothing was imported"))
        }
    }
}

fn clear_staging(db: &Path, folder: &Path) -> Result<()> {
    vault::remove_database(&vault::beside(db, STAGING))?;
    for name in [SPEECH, KEYWORDS] {
        vault::remove_folder(&vault::beside(&folder.join(name), STAGING))?;
    }
    Ok(())
}

/// The new memory in `staging`, and its files in staging folders beside the memory's own.
fn build(staging: &Path, folder: &Path, from: &Path, passphrase: Option<&str>, key: Option<&MemoryKey>) -> Result<Summary> {
    let conn = Connection::open(staging)?;
    if let Some(key) = key {
        conn.pragma_update(None, "key", key.database().as_str())?;
    }
    // SQLCipher turns a wrong passphrase away when it attaches the file, or at the first read.
    let format: String = conn
        .execute("ATTACH DATABASE ?1 AS import KEY ?2", params![from.to_string_lossy(), passphrase.unwrap_or("")])
        .and_then(|_| conn.query_row("SELECT value FROM import.export WHERE name = 'format'", [], |r| r.get(0)))
        .map_err(|_| anyhow!("{} doesn't open as an export: the passphrase is wrong, or it isn't one", from.display()))?;
    ensure!(format == FORMAT, "{} was exported by a newer ukoo (format {format}); update ukoo-engine", from.display());
    let names: Vec<String> =
        conn.prepare("SELECT path FROM import.files")?.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
    if let Some(name) = names.iter().find(|name| !allowed(name)) {
        bail!("{} holds a file Fren wouldn't make, {name:?}", from.display());
    }

    conn.query_row("SELECT sqlcipher_export('main', 'import')", [], |_| Ok(()))?;
    let version: i64 = conn.query_row("PRAGMA import.user_version", [], |r| r.get(0))?;
    conn.pragma_update(Some("main"), "user_version", version)?;
    let files = Files::new(folder.to_path_buf(), key.map(MemoryKey::sealer));
    let (mut speech, mut keyword_files) = (0, 0);
    let mut statement = conn.prepare("SELECT path, bytes, sealed FROM import.files")?;
    let mut rows = statement.query([])?;
    while let Some(row) = rows.next()? {
        let (name, bytes, sealed): (String, Vec<u8>, bool) = (row.get(0)?, row.get(1)?, row.get(2)?);
        let (top, rest) = name.split_once('/').context("a file outside a folder")?;
        let path = vault::beside(&folder.join(top), STAGING).join(rest);
        fs::create_dir_all(path.parent().context("a file outside a folder")?)?;
        vault::set_mode(&vault::beside(&folder.join(top), STAGING), 0o700)?;
        // Kept speech is always sealed. A keyword file is sealed again only if it was: learn/keywords.py and the
        // detector's loader read the others straight from the disk (MEMORY-PRIVACY.md, section 3).
        if top == SPEECH || sealed {
            files.write_as(&path, &name, &bytes, true)?;
        } else {
            vault::write_whole(&path, &bytes, true)?;
        }
        match top {
            KEYWORDS => keyword_files += 1,
            _ => speech += usize::from(name.ends_with(".wav")),
        }
    }
    drop(rows);
    drop(statement);
    conn.execute_batch("DROP TABLE main.files; DROP TABLE main.export;")?;
    conn.execute("DETACH DATABASE import", [])?;
    // Takes the dropped files' pages out of the file.
    conn.execute_batch("VACUUM")?;
    conn.close().map_err(|(_, e)| e)?;

    // Brought up to this ukoo's schema.
    let store = Store::open_with(staging, key)?;
    let (conversations, facts) = store.counts()?;
    Ok(Summary { conversations, facts, speech, keyword_files })
}

/// Puts what an import built in place of the empty memory.
fn swap_in(db: &Path, folder: &Path) -> Result<()> {
    let staging = vault::beside(db, STAGING);
    vault::remove_database(db)?;
    fs::rename(&staging, db)?;
    vault::remove_database(&staging)?;
    for name in [SPEECH, KEYWORDS] {
        let built = vault::beside(&folder.join(name), STAGING);
        if built.exists() {
            vault::remove_folder(&folder.join(name))?;
            fs::rename(&built, folder.join(name))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::memory::store::Speaker;
    use crate::memory::vault::{FakeKeys, Keys, holds, test_folder};

    /// A memory with a conversation, a fact, a setting, a turn's sound and label, a keyword recording, and a sealed
    /// keyword example heard since.
    fn memory(name: &str) -> (PathBuf, Store) {
        let folder = test_folder(name);
        let db = folder.join("memory.sqlite");
        let store = vault::open_with(&db, &FakeKeys::default(), false).unwrap();
        let c = store.start_conversation(0).unwrap();
        let turn = store.add_turn(c, 1, Speaker::Person, "Baraka's birthday is on the ninth.", None).unwrap();
        store.add_fact("fact", "Baraka's birthday is on 9 May.", "birthday is on the ninth", c, 1, &[1.0]).unwrap();
        store.set_setting("voice_speed", "0.8").unwrap();
        speech::switch(&store, true).unwrap();
        speech::keep(&store, c, turn, &[0.25; 16_000]).unwrap();
        let sound = store.speech_of(c).unwrap().join(format!("t{turn}.wav"));
        store.files().unwrap().write(&sound.with_extension("json"), br#"{"label": "Baraka's birthday is on the ninth."}"#).unwrap();
        fs::create_dir_all(folder.join(KEYWORDS).join("heard/call")).unwrap();
        fs::write(folder.join(KEYWORDS).join("stop.wav"), b"RIFF stop").unwrap();
        store.files().unwrap().write(&folder.join(KEYWORDS).join("heard/call/1.wav"), b"RIFF call").unwrap();
        (db, store)
    }

    /// A new Mac's memory: empty, under its own key.
    fn empty(name: &str) -> (PathBuf, FakeKeys) {
        let db = test_folder(name).join("memory.sqlite");
        let keys = FakeKeys::default();
        drop(vault::open_with(&db, &keys, false).unwrap());
        (db, keys)
    }

    #[test]
    fn a_mind_moves_through_an_export() {
        let (from, store) = memory("export-from");
        let file = from.with_file_name("export.ukoo");
        let exported = export(&store, &file, Some("four random words here")).unwrap();
        assert_eq!(exported, Summary { conversations: 1, facts: 1, speech: 1, keyword_files: 2 });
        assert!(export(&store, &file, None).is_err(), "never over a file that's there");
        drop(store);
        assert!(!is_plain(&file).unwrap() && !holds(&file, "Baraka"));

        let (db, keys) = empty("export-to");
        let key = keys.get().unwrap();
        assert!(import(&db, &file, Some("the wrong words"), key.as_ref()).is_err());
        assert!(!vault::beside(&db, STAGING).exists() && !vault::beside(&db.with_file_name(SPEECH), STAGING).exists());
        assert_eq!(import(&db, &file, Some("four random words here"), key.as_ref()).unwrap(), exported);
        let store = vault::open_with(&db, &keys, false).unwrap();
        assert_eq!(store.turns(1).unwrap()[0].text, "Baraka's birthday is on the ninth.");
        assert_eq!(store.setting("voice_speed").unwrap().as_deref(), Some("0.8"));
        let kept = speech::newest_first(&store).unwrap();
        assert!(kept[0].sound().unwrap().iter().all(|&x| (x - 0.25).abs() < 1e-3), "sealed again under this Mac's key");
        assert_eq!(fs::read(db.with_file_name(KEYWORDS).join("stop.wav")).unwrap(), b"RIFF stop", "plain as it was");
        let heard = db.with_file_name(KEYWORDS).join("heard/call/1.wav");
        assert!(vault::is_sealed(&fs::read(&heard).unwrap()), "sealed as it was, under this Mac's key");
        assert_eq!(store.files().unwrap().read(&heard).unwrap(), b"RIFF call");
        drop(store);
        assert!(import(&db, &file, Some("four random words here"), key.as_ref()).is_err(), "only into an empty memory");
        fs::remove_dir_all(from.parent().unwrap()).ok();
        fs::remove_dir_all(db.parent().unwrap()).ok();
    }

    #[test]
    fn a_plain_export_opens_in_any_sqlite_tool() {
        let (from, store) = memory("plain-from");
        let file = from.with_file_name("export.sqlite");
        export(&store, &file, None).unwrap();
        drop(store);
        assert!(is_plain(&file).unwrap());
        let conn = Connection::open(&file).unwrap();
        let files: i64 = conn.query_row("SELECT COUNT(*) FROM files", [], |r| r.get(0)).unwrap();
        assert_eq!(files, 4, "the sound, its label, the keyword recording and an example heard since");
        let sealed: i64 = conn.query_row("SELECT SUM(sealed) FROM files", [], |r| r.get(0)).unwrap();
        assert_eq!(sealed, 3, "all but the keyword recording were sealed");
        assert!(holds(&file, "RIFF call"), "unsealed in the export");
        let format: String = conn.query_row("SELECT value FROM export WHERE name = 'format'", [], |r| r.get(0)).unwrap();
        assert_eq!(format, FORMAT);
        drop(conn);
        let (db, keys) = empty("plain-to");
        assert_eq!(import(&db, &file, None, keys.get().unwrap().as_ref()).unwrap().conversations, 1);
        fs::remove_dir_all(from.parent().unwrap()).ok();
        fs::remove_dir_all(db.parent().unwrap()).ok();
    }

    #[test]
    fn an_import_writes_only_the_files_ukoo_makes() {
        for name in [
            "speech/c12/t34.wav",
            "speech/c12/t34.json",
            "keywords/detector.onnx",
            "keywords/detector.previous.onnx",
            "keywords/detector.pt",
            "keywords/detector.previous.pt",
            "keywords/heard/neither/1762828800123-near.wav",
        ] {
            assert!(allowed(name), "{name}");
        }
        for name in [
            "../evil.wav",
            "speech/../../evil.wav",
            "speech/c1/t2.wav/../x",
            "/etc/passwd",
            "keywords/.hidden.wav",
            "keywords/../../evil.wav",
            "keywords/heard/../../../evil.wav",
            "keywords/a/b/c/deep.wav",
            "speech/c1/x.wav",
            "speech/c1/t2.sh",
        ] {
            assert!(!allowed(name), "{name}");
        }
        let (from, store) = memory("crafted-from");
        let file = from.with_file_name("crafted.sqlite");
        export(&store, &file, None).unwrap();
        drop(store);
        Connection::open(&file)
            .unwrap()
            .execute("INSERT INTO files (path, bytes, sealed) VALUES ('../escaped.wav', x'00', 0)", [])
            .unwrap();
        let (db, keys) = empty("crafted-to");
        assert!(format!("{:#}", import(&db, &file, None, keys.get().unwrap().as_ref()).unwrap_err()).contains("escaped"));
        assert!(!db.parent().unwrap().parent().unwrap().join("escaped.wav").exists());
        assert!(is_empty(&vault::open_with(&db, &keys, false).unwrap()).unwrap(), "nothing was imported");
        fs::remove_dir_all(from.parent().unwrap()).ok();
        fs::remove_dir_all(db.parent().unwrap()).ok();
    }
}
