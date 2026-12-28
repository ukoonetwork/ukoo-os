//! The memory at rest: the key that encrypts it, kept in the system's keychain (a private file on Linux); sealing the
//! files kept beside it; encrypting a memory written before there was a key; and forgetting everything.

use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Read, Write};
#[cfg(unix)]
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
#[cfg(target_os = "macos")]
use std::process::{Command, Stdio};
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail, ensure};
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{Key, XChaCha20Poly1305, XNonce};
use rusqlite::{Connection, params};
use ukoo_core::contract;
use zeroize::{Zeroize, Zeroizing};

use crate::memory::speech;
use crate::memory::store::Store;
use crate::talk::chat;

/// The setting that says every file beside the memory is sealed; a migration cut short leaves it unset.
const SEALED: &str = "files_sealed";
/// Long enough to ride out a lock a just-started process still holds; a running chat holds it for good.
const LOCK_WAIT: Duration = Duration::from_secs(1);
/// What forgetting everything deletes beside the memory file. `evals/` is developer data and stays.
const BESIDE: [&str; 4] = ["keywords", "speech", "sessions", "library"];
/// The suffix of what an import builds before swapping it in.
pub const STAGING: &str = "importing";

/// The memory's key: 64 random bytes. The first half encrypts the database and the second seals files, so no key does
/// two jobs.
pub struct MemoryKey([u8; 64]);

impl MemoryKey {
    pub fn new() -> MemoryKey {
        let mut bytes = [0; 64];
        random(&mut bytes);
        MemoryKey(bytes)
    }

    fn from_hex(text: &str) -> Result<MemoryKey> {
        let text = text.trim();
        ensure!(text.len() == 128 && text.is_ascii(), "the memory's key isn't 64 bytes of hex");
        let mut bytes = [0; 64];
        for (i, byte) in bytes.iter_mut().enumerate() {
            *byte = u8::from_str_radix(&text[2 * i..2 * i + 2], 16).context("the memory's key isn't hex")?;
        }
        Ok(MemoryKey(bytes))
    }

    fn hex(&self) -> Zeroizing<String> {
        Zeroizing::new(hex(&self.0))
    }

    /// The database's half in SQLCipher's form for a raw key, which skips its slow passphrase step.
    pub fn database(&self) -> Zeroizing<String> {
        Zeroizing::new(format!("x'{}'", hex(&self.0[..32])))
    }

    pub fn sealer(&self) -> Sealer {
        Sealer(XChaCha20Poly1305::new(Key::from_slice(&self.0[32..])))
    }

    fn same(&self, other: &MemoryKey) -> bool {
        self.0 == other.0
    }
}

impl Drop for MemoryKey {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Bytes from macOS's random generator, the one its own keys come from.
#[cfg(target_os = "macos")]
pub(crate) fn random(bytes: &mut [u8]) {
    // SAFETY: arc4random_buf fills exactly the `bytes.len()` bytes it's given, and can't fail.
    unsafe { libc::arc4random_buf(bytes.as_mut_ptr().cast(), bytes.len()) }
}

/// Bytes from Windows' random generator.
#[cfg(windows)]
pub(crate) fn random(bytes: &mut [u8]) {
    crate::windows::random(bytes)
}

/// Bytes from Linux's random generator.
#[cfg(all(unix, not(target_os = "macos")))]
pub(crate) fn random(bytes: &mut [u8]) {
    use std::io::Read;
    std::fs::File::open("/dev/urandom").and_then(|mut random| random.read_exact(bytes)).expect("Linux's /dev/urandom answers");
}

const HEADER: [u8; 5] = *b"UKOO\x01";
const NONCE: usize = 24;
/// What sealing adds to a file: the header, the nonce and the tag.
pub const OVERHEAD: u64 = (HEADER.len() + NONCE + 16) as u64;

/// Seals files with XChaCha20-Poly1305: a header, a random nonce, then the encrypted bytes and their tag. The header and
/// the file's name are sealed in too, so a sealed file can't be swapped for another or changed unnoticed.
#[derive(Clone)]
pub struct Sealer(XChaCha20Poly1305);

impl Sealer {
    pub fn seal(&self, name: &str, plain: &[u8]) -> Result<Vec<u8>> {
        let mut nonce = [0; NONCE];
        random(&mut nonce);
        let aad = [&HEADER[..], name.as_bytes()].concat();
        let sealed = self
            .0
            .encrypt(XNonce::from_slice(&nonce), Payload { msg: plain, aad: &aad })
            .map_err(|_| anyhow!("{name} couldn't be sealed"))?;
        Ok([&HEADER[..], &nonce, &sealed].concat())
    }

    pub fn open(&self, name: &str, sealed: &[u8]) -> Result<Vec<u8>> {
        ensure!(sealed.len() as u64 >= OVERHEAD && sealed.starts_with(&HEADER), "{name} isn't sealed, or was sealed by a newer ukoo");
        let (nonce, body) = sealed[HEADER.len()..].split_at(NONCE);
        let aad = [&HEADER[..], name.as_bytes()].concat();
        self.0
            .decrypt(XNonce::from_slice(nonce), Payload { msg: body, aad: &aad })
            .map_err(|_| anyhow!("{name} doesn't open with this memory's key, or has been changed"))
    }
}

/// Whether a file's bytes are sealed: sealed files start with UKOO, plain WAVs with RIFF.
pub fn is_sealed(bytes: &[u8]) -> bool {
    bytes.starts_with(&HEADER[..4])
}

/// The memory's folder and how the files kept in it are sealed: what speech and its labels are read and written through.
#[derive(Clone)]
pub struct Files {
    folder: PathBuf,
    sealer: Option<Sealer>,
}

impl Files {
    pub fn new(folder: PathBuf, sealer: Option<Sealer>) -> Files {
        Files { folder, sealer }
    }

    pub fn folder(&self) -> &Path {
        &self.folder
    }

    pub fn sealed(&self) -> bool {
        self.sealer.is_some()
    }

    /// Writes one of the memory's files, sealed when the memory is encrypted.
    pub fn write(&self, path: &Path, bytes: &[u8]) -> Result<()> {
        self.write_as(path, &self.name(path)?, bytes, false)
    }

    /// Writes a file under the name it will have in the memory's folder; `synced` waits until it's on the disk.
    pub fn write_as(&self, path: &Path, name: &str, bytes: &[u8], synced: bool) -> Result<()> {
        match &self.sealer {
            Some(sealer) => write_whole(path, &sealer.seal(name, bytes)?, synced),
            None => write_whole(path, bytes, synced),
        }
    }

    /// A file's plain bytes, whether it's sealed or not, and whether it was.
    pub fn read_any(&self, path: &Path) -> Result<(Vec<u8>, bool)> {
        let bytes = fs::read(path).with_context(|| format!("reading {}", path.display()))?;
        if !is_sealed(&bytes) {
            return Ok((bytes, false));
        }
        let sealer = self.sealer.as_ref().with_context(|| format!("{} is sealed, and this memory has no key", path.display()))?;
        Ok((sealer.open(&self.name(path)?, &bytes)?, true))
    }

    /// Reads one of the memory's files; an encrypted memory's must be sealed.
    pub fn read(&self, path: &Path) -> Result<Vec<u8>> {
        let bytes = fs::read(path).with_context(|| format!("reading {}", path.display()))?;
        match &self.sealer {
            Some(sealer) => sealer.open(&self.name(path)?, &bytes),
            None => Ok(bytes),
        }
    }

    /// A file's name in the memory's folder, as it's sealed in: speech/c12/t34.wav.
    fn name(&self, path: &Path) -> Result<String> {
        let name = path.strip_prefix(&self.folder).with_context(|| format!("{} isn't in the memory's folder", path.display()))?;
        Ok(slashed(name))
    }
}

/// A file's name below the memory's folder with `/` between its parts on every system, so a memory sealed on one system
/// opens on another.
pub(crate) fn slashed(path: &Path) -> String {
    path.components().map(|part| part.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/")
}

/// Writes a file under a temporary name and renames it into place, so a crash leaves the old file or the new one, never
/// half of one. Only this account can read it.
pub fn write_whole(path: &Path, bytes: &[u8], synced: bool) -> Result<()> {
    let temporary = beside(path, "tmp");
    remove_file(&temporary)?;
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    options.mode(0o600);
    let mut file = options.open(&temporary).with_context(|| format!("writing {}", temporary.display()))?;
    file.write_all(bytes)?;
    if synced {
        file.sync_all()?;
    }
    fs::rename(&temporary, path).with_context(|| format!("writing {}", path.display()))?;
    Ok(())
}

/// Where the memory's key is kept.
pub trait Keys {
    fn get(&self) -> Result<Option<MemoryKey>>;
    fn put(&self, key: &MemoryKey) -> Result<()>;
    /// Deleting a key that isn't there isn't an error.
    fn delete(&self) -> Result<()>;
}

const SERVICE: &str = "Ukoo OS memory";
#[cfg(target_os = "macos")]
const SECURITY: &str = "/usr/bin/security";
// What `security` exits with when the keychain has no such entry.
#[cfg(target_os = "macos")]
const NOT_FOUND: i32 = 44;
/// Where the key is kept, as the person is told.
#[cfg(target_os = "macos")]
pub const KEY_STORE: &str = "this Mac's keychain";
#[cfg(windows)]
pub const KEY_STORE: &str = "this computer's Credential Manager";
#[cfg(target_os = "linux")]
pub const KEY_STORE: &str = "~/.ukoo/keys";

/// The memory's key in the macOS keychain, Windows' Credential Manager or, on Linux, a file in ~/.ukoo/keys. On the Mac
/// it's read and written through Apple's `security` tool rather than by ukoo itself, so a rebuilt ukoo isn't a stranger
/// to the keychain. `UKOO_KEYCHAIN` names another keychain file (on Linux, another folder), to try ukoo out without
/// touching the real key.
pub struct Keychain {
    account: String,
    file: Option<PathBuf>,
}

impl Keychain {
    pub fn new() -> Keychain {
        // Linux keeps the keys in the home's own folder, so another home's key is apart already.
        let home = if cfg!(target_os = "linux") { None } else { crate::own_home() };
        Keychain { account: account(home.as_deref()), file: std::env::var_os("UKOO_KEYCHAIN").map(PathBuf::from) }
    }

    #[cfg(target_os = "macos")]
    fn security(&self, verb: &str) -> Command {
        let mut command = Command::new(SECURITY);
        command.args([verb, "-s", SERVICE, "-a", &self.account]);
        command
    }

    /// Adds or replaces an entry, and gives what `security` said against it: it exits 0 when a command it was given fails,
    /// so the caller reads the entry back.
    #[cfg(target_os = "macos")]
    fn add(&self, service: &str, account: &str, comment: &str, secret: &str) -> Result<String> {
        let file = self.file.as_ref().map(|file| file.to_string_lossy().into_owned());
        ensure!(
            [service, account, comment, secret].into_iter().chain(file.as_deref()).all(|word| !word.contains(['\'', '\n'])),
            "a keychain entry can't hold a quotation mark or a line break"
        );
        let file = file.map_or(String::new(), |file| format!(" '{file}'"));
        // security reads the command from its input rather than its arguments, so the secret never shows in the list of
        // running processes.
        let line = Zeroizing::new(format!("add-generic-password -U -s '{service}' -a '{account}' -j '{comment}' -w '{secret}'{file}\n"));
        let mut child = Command::new(SECURITY)
            .arg("-i")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .context("running security")?;
        child.stdin.take().context("security's input")?.write_all(line.as_bytes())?;
        Ok(String::from_utf8_lossy(&child.wait_with_output()?.stderr).trim().to_string())
    }

    /// Keeps another secret where the memory's key is, such as the web search's key, replacing what was there.
    pub fn keep(&self, service: &str, account: &str, comment: &str, secret: &str) -> Result<()> {
        #[cfg(target_os = "macos")]
        self.add(service, account, comment, secret)?;
        #[cfg(windows)]
        crate::windows::keep_credential(&self.target_for(service, account), account, comment, secret.as_bytes())?;
        #[cfg(target_os = "linux")]
        {
            let _ = comment;
            self.write(account, secret)?;
        }
        ensure!(self.secret(service, account)?.is_some_and(|kept| *kept == secret), "{KEY_STORE} didn't keep \"{service}\"");
        Ok(())
    }

    /// Whether a Ukoo in a home of its own would change the person's real secrets here: only Linux gives each home its own.
    pub fn shared(&self) -> bool {
        !cfg!(target_os = "linux") && self.file.is_none() && crate::own_home().is_some()
    }

    /// Deletes another secret Ukoo OS keeps where the memory's key is, such as the web search's key; one that isn't there
    /// isn't an error. `UKOO_KEYCHAIN` keeps it off the real ones, as it does the memory's key.
    #[cfg(target_os = "macos")]
    pub fn forget(&self, service: &str, account: &str) -> Result<()> {
        let output = Command::new(SECURITY)
            .args(["delete-generic-password", "-s", service, "-a", account])
            .args(&self.file)
            .output()
            .context("running security")?;
        match output.status.code() {
            Some(0 | NOT_FOUND) => Ok(()),
            _ => bail!("the keychain didn't delete \"{service}\": {}", String::from_utf8_lossy(&output.stderr).trim()),
        }
    }

    /// Another secret Ukoo OS keeps where the memory's key is; none when there's no such entry.
    #[cfg(target_os = "macos")]
    pub fn secret(&self, service: &str, account: &str) -> Result<Option<Zeroizing<String>>> {
        let output = Command::new(SECURITY)
            .args(["find-generic-password", "-s", service, "-a", account, "-w"])
            .args(&self.file)
            .output()
            .context("running security")?;
        match output.status.code() {
            Some(0) => {
                let text =
                    Zeroizing::new(String::from_utf8(output.stdout).with_context(|| format!("\"{service}\" in the keychain isn't text"))?);
                Ok(Some(Zeroizing::new(text.trim().to_string())))
            }
            Some(NOT_FOUND) => Ok(None),
            _ => bail!("the keychain didn't give \"{service}\": {}", String::from_utf8_lossy(&output.stderr).trim()),
        }
    }

    #[cfg(windows)]
    pub fn secret(&self, service: &str, account: &str) -> Result<Option<Zeroizing<String>>> {
        let Some(secret) = crate::windows::credential(&self.target_for(service, account))? else { return Ok(None) };
        let text = String::from_utf8(secret.to_vec()).with_context(|| format!("\"{service}\" in the Credential Manager isn't text"))?;
        Ok(Some(Zeroizing::new(text.trim().to_string())))
    }

    #[cfg(windows)]
    pub fn forget(&self, service: &str, account: &str) -> Result<()> {
        crate::windows::delete_credential(&self.target_for(service, account))
    }
}

#[cfg(target_os = "macos")]
impl Keys for Keychain {
    fn get(&self) -> Result<Option<MemoryKey>> {
        let output = self.security("find-generic-password").arg("-w").args(&self.file).output().context("running security")?;
        match output.status.code() {
            Some(0) => {
                let text = Zeroizing::new(String::from_utf8(output.stdout).context("the memory's key in the keychain isn't text")?);
                Ok(Some(MemoryKey::from_hex(&text)?))
            }
            Some(NOT_FOUND) => Ok(None),
            _ => bail!("the keychain didn't give the memory's key: {}", String::from_utf8_lossy(&output.stderr).trim()),
        }
    }

    fn put(&self, key: &MemoryKey) -> Result<()> {
        let comment = format!("Encrypts the memory of {}. Without it, the memory cannot be read.", contract::NAME);
        let trouble = self.add(SERVICE, &self.account, &comment, &key.hex())?;
        match self.get()? {
            Some(kept) if kept.same(key) => Ok(()),
            _ => bail!("the keychain didn't keep the memory's key: {trouble}"),
        }
    }

    fn delete(&self) -> Result<()> {
        let output = self.security("delete-generic-password").args(&self.file).output().context("running security")?;
        match output.status.code() {
            Some(0 | NOT_FOUND) => Ok(()),
            _ => bail!("the keychain didn't delete the memory's key: {}", String::from_utf8_lossy(&output.stderr).trim()),
        }
    }
}

/// The key's entry in the Credential Manager; `UKOO_KEYCHAIN` makes another, to try ukoo out without touching the real key.
#[cfg(windows)]
impl Keychain {
    fn target(&self) -> String {
        self.target_for(SERVICE, &self.account)
    }

    /// "<service>:<account>", with the trial's file after it when `UKOO_KEYCHAIN` names one.
    fn target_for(&self, service: &str, account: &str) -> String {
        let trial = self.file.as_ref().map_or(String::new(), |file| format!(":{}", file.display()));
        format!("{service}:{account}{trial}")
    }
}

#[cfg(windows)]
impl Keys for Keychain {
    fn get(&self) -> Result<Option<MemoryKey>> {
        let Some(secret) = crate::windows::credential(&self.target())? else { return Ok(None) };
        let text = Zeroizing::new(String::from_utf8(secret.to_vec()).context("the memory's key in the Credential Manager isn't text")?);
        Ok(Some(MemoryKey::from_hex(&text)?))
    }

    fn put(&self, key: &MemoryKey) -> Result<()> {
        let comment = format!("Encrypts the memory of {}. Without it, the memory cannot be read.", contract::NAME);
        crate::windows::keep_credential(&self.target(), &self.account, &comment, key.hex().as_bytes())?;
        match self.get()? {
            Some(kept) if kept.same(key) => Ok(()),
            _ => bail!("the Credential Manager didn't keep the memory's key"),
        }
    }

    fn delete(&self) -> Result<()> {
        crate::windows::delete_credential(&self.target())
    }
}

/// A desktop's keyring needs someone logged in, which a robot that starts at boot hasn't, so on Linux each key is a file
/// only its user can read, named after its account, as an SSH key is kept. It guards against the computer's other users,
/// not against someone who takes its disk.
#[cfg(target_os = "linux")]
impl Keychain {
    fn folder(&self) -> PathBuf {
        self.file.clone().unwrap_or_else(|| crate::ukoo_folder().join("keys"))
    }

    pub fn secret(&self, _service: &str, account: &str) -> Result<Option<Zeroizing<String>>> {
        read_secret(&self.folder().join(account))
    }

    pub fn forget(&self, _service: &str, account: &str) -> Result<()> {
        remove_file(&self.folder().join(account))
    }

    fn write(&self, account: &str, secret: &str) -> Result<()> {
        let folder = self.folder();
        fs::create_dir_all(&folder).with_context(|| format!("making {}", folder.display()))?;
        set_mode(&folder, 0o700)?;
        write_whole(&folder.join(account), secret.as_bytes(), true)
    }
}

#[cfg(target_os = "linux")]
impl Keys for Keychain {
    fn get(&self) -> Result<Option<MemoryKey>> {
        let Some(text) = read_secret(&self.folder().join(&self.account))? else { return Ok(None) };
        Ok(Some(MemoryKey::from_hex(&text)?))
    }

    fn put(&self, key: &MemoryKey) -> Result<()> {
        self.write(&self.account, &key.hex())?;
        match self.get()? {
            Some(kept) if kept.same(key) => Ok(()),
            _ => bail!("{} didn't keep the memory's key", self.folder().display()),
        }
    }

    fn delete(&self) -> Result<()> {
        remove_file(&self.folder().join(&self.account))
    }
}

#[cfg(target_os = "linux")]
fn read_secret(path: &Path) -> Result<Option<Zeroizing<String>>> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(Zeroizing::new(Zeroizing::new(text).trim().to_string()))),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e).with_context(|| format!("reading {}", path.display())),
    }
}

// The key's keychain account, named after no one as the memory's folder is (once "pebble", Fren's former name).
const ACCOUNT: &str = "memory";

/// The key's account: a Ukoo with a home of its own (`UKOO_HOME`) keeps a key of its own, never the real one.
fn account(home: Option<&Path>) -> String {
    home.map_or(ACCOUNT.to_string(), |home| format!("{ACCOUNT} {}", home.display()))
}

fn missing_key(db: &Path) -> anyhow::Error {
    anyhow!(
        "{} is encrypted, and its key isn't in {KEY_STORE} (\"{SERVICE}\"). A memory moves between computers with `ukoo \
         memory export` and `import`; without its key it can't be read, and `ukoo memory forget everything` starts again",
        db.display()
    )
}

/// Whether a memory file is encrypted: SQLite's files start with its name, SQLCipher's with random bytes. None when
/// there's no memory there yet.
pub fn encrypted(db: &Path) -> Result<Option<bool>> {
    let mut start = Vec::with_capacity(16);
    match File::open(db) {
        Ok(file) => file.take(16).read_to_end(&mut start).with_context(|| format!("reading {}", db.display()))?,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e).with_context(|| format!("reading {}", db.display())),
    };
    Ok((!start.is_empty()).then(|| start != b"SQLite format 3\0"))
}

/// The key a memory file needs to open: none for a plain or new one, the keychain's for an encrypted one.
pub fn stored_key(db: &Path) -> Result<Option<MemoryKey>> {
    match encrypted(db)? {
        Some(true) => Ok(Some(Keychain::new().get()?.ok_or_else(|| missing_key(db))?)),
        _ => Ok(None),
    }
}

/// Opens the robot's memory, encrypted: a new memory starts encrypted, and one written before encryption is encrypted
/// first, unless Fren is running, when it opens as it is until the next time.
pub fn open(db: &Path) -> Result<Store> {
    open_with(db, &Keychain::new(), db == crate::default_db())
}

/// `own`: this is the robot's own memory, whose folder is made private too; a folder `--db` points into may be shared,
/// like /tmp.
pub fn open_with(db: &Path, keys: &dyn Keys, own: bool) -> Result<Store> {
    let store = match encrypted(db)? {
        Some(true) => Store::open_with(db, Some(&keys.get()?.ok_or_else(|| missing_key(db))?))?,
        None => Store::open_with(db, Some(&kept_key(keys)?))?,
        Some(false) => match chat::lock_within(db, LOCK_WAIT) {
            Ok(_held) => {
                let key = kept_key(keys)?;
                eprintln!("Encrypting {}'s memory (once)…", contract::NAME);
                encrypt(db, &key)?;
                Store::open_with(db, Some(&key))?
            }
            Err(_) => {
                eprintln!("{0}'s memory isn't encrypted yet: it will be, the next time ukoo starts while {0} is stopped.", contract::NAME);
                Store::open_with(db, None)?
            }
        },
    };
    if store.files().is_some_and(|files| files.sealed())
        && store.setting(SEALED)?.is_none()
        && let Ok(_held) = chat::lock_within(db, LOCK_WAIT)
    {
        seal_plain_files(&store)?;
        store.set_setting(SEALED, "yes")?;
    }
    make_private(db, own)?;
    Ok(store)
}

/// The robot's key, made and put in the keychain if there's none yet.
fn kept_key(keys: &dyn Keys) -> Result<MemoryKey> {
    if let Some(key) = keys.get()? {
        return Ok(key);
    }
    let key = MemoryKey::new();
    keys.put(&key)?;
    Ok(key)
}

/// Rewrites a plain memory file encrypted: SQLCipher copies its live rows into a new file beside it, every table's rows
/// are counted on both sides, and the new file replaces the old one in a single rename.
fn encrypt(db: &Path, key: &MemoryKey) -> Result<()> {
    let staging = beside(db, "encrypting");
    remove_database(&staging)?;
    let copied = (|| {
        let conn = Connection::open(db)?;
        conn.execute("ATTACH DATABASE ?1 AS encrypted KEY ?2", params![staging.to_string_lossy(), key.database().as_str()])?;
        conn.query_row("SELECT sqlcipher_export('encrypted')", [], |_| Ok(()))?;
        let version: i64 = conn.query_row("PRAGMA main.user_version", [], |r| r.get(0))?;
        conn.pragma_update(Some("encrypted"), "user_version", version)?;
        for table in tables(&conn)? {
            let rows = |schema: &str| conn.query_row(&format!("SELECT COUNT(*) FROM {schema}.\"{table}\""), [], |r| r.get::<_, i64>(0));
            ensure!(rows("main")? == rows("encrypted")?, "rows of {table} went missing");
        }
        conn.execute("DETACH DATABASE encrypted", [])?;
        conn.close().map_err(|(_, e)| e)?;
        Ok(())
    })();
    if let Err(e) = copied {
        remove_database(&staging)?;
        return Err(e.context("encrypting the memory failed; it's left as it was"));
    }
    fs::rename(&staging, db).with_context(|| format!("replacing {}", db.display()))?;
    for end in ["-wal", "-shm"] {
        remove_file(&beside(db, end))?;
    }
    Ok(())
}

/// The memory's tables, apart from SQLite's own.
pub(super) fn tables(conn: &Connection) -> Result<Vec<String>> {
    let mut statement = conn.prepare("SELECT name FROM main.sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%'")?;
    let names = statement.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<Vec<String>>>()?;
    Ok(names)
}

/// Seals what an encryption cut short left plain beside the memory.
fn seal_plain_files(store: &Store) -> Result<usize> {
    let Some(files) = store.files() else {
        return Ok(0);
    };
    let mut sealed = 0;
    for path in speech::kept_files(store)? {
        let bytes = fs::read(&path)?;
        if !is_sealed(&bytes) {
            files.write_as(&path, &files.name(&path)?, &bytes, true)?;
            sealed += 1;
        }
    }
    Ok(sealed)
}

/// Only this account can read the memory: its files and, for the robot's own memory, its folder.
fn make_private(db: &Path, own: bool) -> Result<()> {
    for end in ["", "-wal", "-shm"] {
        set_mode(&beside(db, end), 0o600)?;
    }
    let Some(folder) = db.parent().filter(|_| own) else {
        return Ok(());
    };
    set_mode(folder, 0o700)?;
    for name in BESIDE.iter().chain(&["evals"]) {
        set_mode(&folder.join(name), 0o700)?;
    }
    // The keyword recordings are the owner's voice, and plain until they're sealed.
    for entry in fs::read_dir(folder.join("keywords")).into_iter().flatten().flatten() {
        let is_folder = entry.file_type().is_ok_and(|kind| kind.is_dir());
        set_mode(&entry.path(), if is_folder { 0o700 } else { 0o600 })?;
    }
    Ok(())
}

#[cfg(unix)]
pub fn set_mode(path: &Path, mode: u32) -> Result<()> {
    match fs::set_permissions(path, fs::Permissions::from_mode(mode)) {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        done => done.with_context(|| format!("making {} private", path.display())),
    }
}

/// Nothing to do on Windows: the memory's folder is in the person's own AppData, which only they and the system can read.
#[cfg(windows)]
pub fn set_mode(_path: &Path, _mode: u32) -> Result<()> {
    Ok(())
}

/// Deletes the memory, everything kept beside it, and, given `keys`, its key, which leaves every encrypted copy
/// unreadable. Fren mustn't be running. Run again, it finishes one that was cut short.
pub fn forget_everything(db: &Path, keys: Option<&dyn Keys>) -> Result<()> {
    let folder = db.parent().context("the memory file has no folder")?;
    // Plain until they're sealed, so they go before the key.
    remove_folder(&folder.join("keywords"))?;
    if let Some(keys) = keys {
        keys.delete()?;
    }
    for leftover in ["encrypting", STAGING] {
        remove_database(&beside(db, leftover))?;
    }
    remove_database(db)?;
    for name in BESIDE {
        remove_folder(&folder.join(name))?;
        remove_folder(&beside(&folder.join(name), STAGING))?;
    }
    Ok(())
}

/// `path` with `.suffix` after its whole name (memory.sqlite.encrypting), or `-wal` as SQLite adds it.
pub fn beside(path: &Path, suffix: &str) -> PathBuf {
    let mut name = OsString::from(path.as_os_str());
    if !suffix.is_empty() && !suffix.starts_with('-') {
        name.push(".");
    }
    name.push(suffix);
    PathBuf::from(name)
}

/// Deletes a database file and SQLite's side files.
pub fn remove_database(db: &Path) -> Result<()> {
    for end in ["", "-wal", "-shm", "-journal"] {
        remove_file(&beside(db, end))?;
    }
    Ok(())
}

fn remove_file(path: &Path) -> Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        done => done.with_context(|| format!("deleting {}", path.display())),
    }
}

pub fn remove_folder(path: &Path) -> Result<()> {
    open_up(path);
    match fs::remove_dir_all(path) {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        done => done.with_context(|| format!("deleting {}", path.display())),
    }
}

/// Gives every folder under `path` back to its owner to enter: an older build left keyword folders 0600, and a folder
/// that can't be entered can't be emptied. Forgetting doesn't open the memory, so it can't count on start-up's repair.
fn open_up(path: &Path) {
    if fs::symlink_metadata(path).is_ok_and(|meta| meta.is_dir()) {
        #[cfg(unix)]
        fs::set_permissions(path, fs::Permissions::from_mode(0o700)).ok();
        for entry in fs::read_dir(path).into_iter().flatten().flatten() {
            open_up(&entry.path());
        }
    }
}

/// A key kept in memory, for tests that mustn't touch the keychain.
#[cfg(test)]
#[derive(Default)]
pub struct FakeKeys(std::cell::RefCell<Option<[u8; 64]>>);

#[cfg(test)]
impl Keys for FakeKeys {
    fn get(&self) -> Result<Option<MemoryKey>> {
        Ok(self.0.borrow().map(MemoryKey))
    }

    fn put(&self, key: &MemoryKey) -> Result<()> {
        *self.0.borrow_mut() = Some(key.0);
        Ok(())
    }

    fn delete(&self) -> Result<()> {
        *self.0.borrow_mut() = None;
        Ok(())
    }
}

/// A fresh folder for a test's memory, named after the test.
#[cfg(test)]
pub fn test_folder(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("ukoo-vault-{name}-{}", std::process::id()));
    fs::remove_dir_all(&folder).ok();
    fs::create_dir_all(&folder).unwrap();
    folder
}

/// Whether a file's bytes hold `words` as they were written.
#[cfg(test)]
pub fn holds(path: &Path, words: &str) -> bool {
    fs::read(path).unwrap_or_default().windows(words.len()).any(|w| w == words.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::memory::store::{MemoryId, Speaker};

    #[test]
    fn a_home_of_its_own_keeps_a_key_of_its_own() {
        assert_eq!(account(None), "memory");
        assert_eq!(account(Some(Path::new("/Users/a/ukoo-fresh"))), "memory /Users/a/ukoo-fresh");
    }

    #[test]
    fn a_sealed_file_opens_only_as_itself_with_its_key() {
        let key = MemoryKey::new();
        let sealed = key.sealer().seal("speech/c1/t2.wav", b"RIFF and the rest").unwrap();
        assert!(is_sealed(&sealed) && !is_sealed(b"RIFF and the rest"));
        assert_eq!(sealed.len() as u64, 17 + OVERHEAD);
        assert_eq!(key.sealer().open("speech/c1/t2.wav", &sealed).unwrap(), b"RIFF and the rest");
        assert!(key.sealer().open("speech/c1/t3.wav", &sealed).is_err(), "swapped for another file");
        assert!(MemoryKey::new().sealer().open("speech/c1/t2.wav", &sealed).is_err(), "another memory's key");
        let mut changed = sealed.clone();
        *changed.last_mut().unwrap() ^= 1;
        assert!(key.sealer().open("speech/c1/t2.wav", &changed).is_err(), "changed");
        assert_ne!(
            key.sealer().seal("speech/c1/t2.wav", b"same").unwrap(),
            key.sealer().seal("speech/c1/t2.wav", b"same").unwrap(),
            "a new nonce each time"
        );
    }

    #[test]
    fn a_key_survives_the_keychain_as_hex() {
        let key = MemoryKey::new();
        assert!(MemoryKey::from_hex(&key.hex()).unwrap().same(&key));
        assert!(MemoryKey::from_hex("abc").is_err());
        assert_eq!(key.database().len(), 67, "x'…' around 64 hex digits");
    }

    #[test]
    fn a_new_memory_starts_encrypted() {
        let folder = test_folder("new");
        let db = folder.join("memory.sqlite");
        let keys = FakeKeys::default();
        assert_eq!(encrypted(&db).unwrap(), None);
        let store = open_with(&db, &keys, true).unwrap();
        let c = store.start_conversation(0).unwrap();
        store.add_turn(c, 1, Speaker::Person, "The spare key is under the blue pot.", None).unwrap();
        drop(store);
        assert_eq!(encrypted(&db).unwrap(), Some(true));
        assert!(!holds(&db, "blue pot") && !holds(&beside(&db, "-wal"), "blue pot"));
        #[cfg(unix)]
        {
            assert_eq!(fs::metadata(&db).unwrap().permissions().mode() & 0o777, 0o600);
            assert_eq!(fs::metadata(&folder).unwrap().permissions().mode() & 0o777, 0o700);
        }
        let store = open_with(&db, &keys, true).unwrap();
        assert_eq!(store.turns(c).unwrap()[0].text, "The spare key is under the blue pot.");
        drop(store);
        let missing = open_with(&db, &FakeKeys::default(), true).err().expect("it opened without its key");
        assert!(missing.to_string().contains(KEY_STORE));
        let wrong = FakeKeys::default();
        wrong.put(&MemoryKey::new()).unwrap();
        assert!(open_with(&db, &wrong, true).is_err());
        fs::remove_dir_all(folder).ok();
    }

    #[test]
    fn a_private_memory_can_still_keep_keyword_examples() {
        let folder = test_folder("heard");
        fs::create_dir_all(folder.join("keywords/heard")).unwrap();
        fs::write(folder.join("keywords/stop.wav"), b"").unwrap();
        make_private(&folder.join("memory.sqlite"), true).unwrap();
        #[cfg(unix)]
        {
            let mode = |path: &str| fs::metadata(folder.join(path)).unwrap().permissions().mode() & 0o777;
            assert_eq!((mode("keywords/heard"), mode("keywords/stop.wav")), (0o700, 0o600));
        }
        fs::create_dir_all(folder.join("keywords/heard/call")).expect("a folder for the call's examples");
        fs::remove_dir_all(folder).ok();
    }

    /// A plain memory with a conversation, a fact and a turn's sound and label beside it, as ukoo left them before.
    fn plain_memory(name: &str) -> (PathBuf, PathBuf, Vec<u8>) {
        let folder = test_folder(name);
        let db = folder.join("memory.sqlite");
        let store = Store::open(&db).unwrap();
        let c = store.start_conversation(0).unwrap();
        let turn = store.add_turn(c, 1, Speaker::Person, "My bank PIN is 4471.", None).unwrap();
        store.add_fact("fact", "The PIN is 4471.", "PIN is 4471", c, 1, &[1.0]).unwrap();
        speech::switch(&store, true).unwrap();
        speech::keep(&store, c, turn, &[0.25; 16_000]).unwrap();
        let sound = store.speech_of(c).unwrap().join(format!("t{turn}.wav"));
        fs::write(sound.with_extension("json"), r#"{"label": "My bank PIN is 4471."}"#).unwrap();
        let plain = fs::read(&sound).unwrap();
        (db, sound, plain)
    }

    #[test]
    fn encrypts_a_memory_written_before_encryption() {
        let (db, sound, plain) = plain_memory("migrate");
        let keys = FakeKeys::default();
        let store = open_with(&db, &keys, false).unwrap();
        assert_eq!(store.counts().unwrap(), (1, 1));
        assert_eq!(store.setting(SEALED).unwrap().as_deref(), Some("yes"));
        let files = store.files().unwrap();
        assert_eq!(files.read(&sound).unwrap(), plain);
        assert!(files.read(&sound.with_extension("json")).unwrap().starts_with(b"{\"label\""));
        drop(store);
        assert_eq!(encrypted(&db).unwrap(), Some(true));
        for path in [db.clone(), sound.with_extension("json")] {
            assert!(!holds(&path, "4471"), "{} still holds it", path.display());
        }
        assert!(is_sealed(&fs::read(&sound).unwrap()));
        assert!(!beside(&db, "encrypting").exists());
        let store = open_with(&db, &keys, false).unwrap();
        assert_eq!(store.counts().unwrap(), (1, 1), "opening it again changes nothing");
        drop(store);
        fs::remove_dir_all(db.parent().unwrap()).ok();
    }

    #[test]
    fn a_running_ukoo_keeps_its_memory_plain_until_next_time() {
        let (db, sound, plain) = plain_memory("running");
        let keys = FakeKeys::default();
        let held = chat::lock(&db).unwrap();
        drop(open_with(&db, &keys, false).unwrap());
        assert_eq!(encrypted(&db).unwrap(), Some(false));
        drop(held);
        drop(open_with(&db, &keys, false).unwrap());
        assert_eq!(encrypted(&db).unwrap(), Some(true));
        assert_ne!(fs::read(&sound).unwrap(), plain);
        fs::remove_dir_all(db.parent().unwrap()).ok();
    }

    #[test]
    fn finishes_sealing_that_was_cut_short() {
        let (db, sound, plain) = plain_memory("cut-short");
        let keys = FakeKeys::default();
        let store = open_with(&db, &keys, false).unwrap();
        store.remove_setting(SEALED).unwrap();
        drop(store);
        fs::write(&sound, &plain).unwrap();
        fs::write(beside(&sound, "tmp"), b"half a file").unwrap();
        let store = open_with(&db, &keys, false).unwrap();
        assert!(is_sealed(&fs::read(&sound).unwrap()));
        assert_eq!(store.files().unwrap().read(&sound).unwrap(), plain);
        assert_eq!(speech::kept_files(&store).unwrap().len(), 2, "the sound and its label; a half-written file isn't one");
        drop(store);
        fs::remove_dir_all(db.parent().unwrap()).ok();
    }

    #[test]
    fn forgetting_everything_leaves_only_developer_data() {
        let (db, _, _) = plain_memory("everything");
        let folder = db.parent().unwrap().to_path_buf();
        let keys = FakeKeys::default();
        let store = open_with(&db, &keys, false).unwrap();
        store.forget(MemoryId::Fact(1)).unwrap();
        drop(store);
        for name in ["keywords", "sessions", "evals"] {
            fs::create_dir_all(folder.join(name)).unwrap();
        }
        fs::write(folder.join("keywords/call.wav"), b"RIFF").unwrap();
        // As an older build left it: a folder that can't be entered.
        fs::create_dir_all(folder.join("keywords/heard/stop")).unwrap();
        fs::write(folder.join("keywords/heard/stop/1.wav"), b"RIFF").unwrap();
        set_mode(&folder.join("keywords/heard"), 0o600).unwrap();
        forget_everything(&db, Some(&keys)).unwrap();
        assert!(keys.get().unwrap().is_none(), "the key went");
        let left: Vec<String> = fs::read_dir(&folder).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        assert_eq!(left.iter().filter(|name| !name.ends_with(".lock")).collect::<Vec<_>>(), ["evals"]);
        forget_everything(&db, Some(&keys)).unwrap();
        fs::remove_dir_all(folder).ok();
    }

    /// Puts, reads, replaces and deletes a key with Apple's `security`, in a throwaway keychain file, never the login
    /// keychain.
    #[test]
    #[cfg(target_os = "macos")]
    fn keeps_a_key_in_a_keychain_file() {
        /// Deleted however the test ends.
        struct Throwaway(PathBuf);
        impl Drop for Throwaway {
            fn drop(&mut self) {
                Command::new(SECURITY).arg("delete-keychain").arg(&self.0).status().ok();
                fs::remove_dir_all(self.0.parent().unwrap()).ok();
            }
        }
        let file = Throwaway(test_folder("keychain").join("test.keychain-db"));
        let created = Command::new(SECURITY).args(["create-keychain", "-p", "test"]).arg(&file.0).status().unwrap();
        assert!(created.success());
        let keychain = Keychain { account: "ukoo-test".to_string(), file: Some(file.0.clone()) };
        assert!(keychain.get().unwrap().is_none());
        let (first, second) = (MemoryKey::new(), MemoryKey::new());
        keychain.put(&first).unwrap();
        assert!(keychain.get().unwrap().unwrap().same(&first));
        keychain.put(&second).unwrap();
        assert!(keychain.get().unwrap().unwrap().same(&second), "a new key replaces the old");
        keychain.delete().unwrap();
        assert!(keychain.get().unwrap().is_none());
        keychain.delete().unwrap();
        keeps_another_secret(&keychain);
        let ends_the_quote = keychain.keep("Ukoo trial", "web", "A trial.", "a' -A");
        assert!(ends_the_quote.is_err(), "a key can't end the command's quotes");
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn keeps_a_key_in_a_file_only_its_user_can_read() {
        let folder = test_folder("keys");
        let keys = folder.join("keys");
        let keychain = Keychain { account: ACCOUNT.to_string(), file: Some(keys.clone()) };
        assert!(keychain.get().unwrap().is_none());
        let (first, second) = (MemoryKey::new(), MemoryKey::new());
        keychain.put(&first).unwrap();
        assert!(keychain.get().unwrap().unwrap().same(&first));
        let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!((mode(&keys), mode(&keys.join(ACCOUNT))), (0o700, 0o600));
        keychain.put(&second).unwrap();
        assert!(keychain.get().unwrap().unwrap().same(&second), "a new key replaces the old");
        fs::write(keys.join("web"), "a web key\n").unwrap();
        keychain.forget("Ukoo OS web search", "web").unwrap();
        assert!(!keys.join("web").exists());
        keychain.delete().unwrap();
        assert!(keychain.get().unwrap().is_none());
        keychain.delete().unwrap();
        keeps_another_secret(&keychain);
        fs::remove_dir_all(folder).ok();
    }

    /// Another secret beside the memory's key: kept, replaced, and forgotten.
    #[cfg(unix)]
    fn keeps_another_secret(keychain: &Keychain) {
        assert!(keychain.secret("Ukoo trial", "web").unwrap().is_none());
        for key in ["first-key", "second_key"] {
            keychain.keep("Ukoo trial", "web", "A trial.", key).unwrap();
            assert_eq!(*keychain.secret("Ukoo trial", "web").unwrap().unwrap(), key);
        }
        keychain.forget("Ukoo trial", "web").unwrap();
        assert!(keychain.secret("Ukoo trial", "web").unwrap().is_none());
        // As Settings saves one, note and all: an apostrophe in the note once kept every key out of the Mac's keychain.
        crate::body::web::save(keychain, &ukoo_protocol::Secret("1b2c3d4e-0000".into())).unwrap();
        assert_eq!(*keychain.secret("Ukoo OS web search", "web").unwrap().unwrap(), "1b2c3d4e-0000");
        keychain.forget("Ukoo OS web search", "web").unwrap();
    }
}
