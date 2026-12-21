//! Getting a manifest file onto the Mac: downloaded beside its place as a part file that a stopped run carries on,
//! checked against its fingerprint, then moved into place. Archives are unpacked with macOS's own tools.

use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use sha2::{Digest, Sha256};

use crate::setup::plan::{Download, Found, Resume, host, resume};

const CONNECT_WITHIN: Duration = Duration::from_secs(15);
// Per read, not per file: a server silent this long has stalled, and running setup again carries on.
const SILENT_FOR_AT_MOST: Duration = Duration::from_secs(60);

/// A download refused for what came rather than how it came: another fingerprint or size than the manifest's. Trying
/// again won't help, as it does when a connection drops.
#[derive(Debug)]
pub struct Refused(String);

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Refused {}

pub fn client() -> Result<reqwest::Client> {
    Ok(reqwest::Client::builder().connect_timeout(CONNECT_WITHIN).read_timeout(SILENT_FOR_AT_MOST).user_agent("ukoo-setup").build()?)
}

/// The file's SHA-256, in lowercase hex.
pub fn sha256(path: &Path) -> Result<String> {
    let mut file = File::open(path).with_context(|| format!("can't read {}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0; 1 << 20];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

/// Where an archive waits to be unpacked, under `root`.
pub fn archive(root: &Path, download: &Download) -> PathBuf {
    let name = download.url.rsplit('/').next().unwrap_or(download.to);
    root.join("downloads").join(name)
}

fn part(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(".part");
    PathBuf::from(name)
}

fn missing(path: &Path) -> Found {
    Found::Missing { have: std::fs::metadata(part(path)).map_or(0, |m| m.len()) }
}

/// Whether `download` is in place under `root`: its file, or the files its archive unpacked, with their fingerprints.
pub fn found(root: &Path, download: &Download) -> Result<Found> {
    let place = root.join(download.to);
    if !download.is_archive() {
        if !place.is_file() {
            return Ok(missing(&place));
        }
        return Ok(if sha256(&place)? == download.sha256 { Found::InPlace } else { Found::Changed });
    }
    if !place.is_dir() {
        return Ok(missing(&archive(root, download)));
    }
    Ok(if unpacked_files(&place, download.inside)? { Found::InPlace } else { Found::Changed })
}

/// Downloads `download` to `path`, carrying on from a part file an earlier run left, and keeps it only if its
/// fingerprint is the one in the manifest; `progress` hears the bytes done of all.
pub async fn fetch(http: &reqwest::Client, download: &Download, path: &Path, mut progress: impl FnMut(u64, u64)) -> Result<()> {
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let part = part(path);
    let from = match resume(std::fs::metadata(&part).map_or(0, |m| m.len()), download.bytes) {
        Resume::From(from) => from,
        Resume::Check => download.bytes,
        Resume::Restart => {
            std::fs::remove_file(&part)?;
            0
        }
    };
    if from < download.bytes {
        let mut request = http.get(download.url);
        if from > 0 {
            request = request.header(reqwest::header::RANGE, format!("bytes={from}-"));
        }
        let mut resp = request.send().await.with_context(|| format!("couldn't reach {}", host(download.url)))?;
        let status = resp.status();
        ensure!(status.is_success(), "{} answered {status} for {}", host(download.url), download.what);
        // A server that ignores the range sends the whole file again.
        let mut done = if status == reqwest::StatusCode::PARTIAL_CONTENT { from } else { 0 };
        let mut file = if done > 0 { OpenOptions::new().append(true).open(&part)? } else { File::create(&part)? };
        while let Some(bytes) = resp.chunk().await.with_context(|| format!("the download from {} stopped", host(download.url)))? {
            file.write_all(&bytes)?;
            done += bytes.len() as u64;
            if done > download.bytes {
                drop(file);
                std::fs::remove_file(&part).ok();
                return Err(Refused(format!("{} is bigger than it should be, so it was deleted; run setup again", download.what)).into());
            }
            progress(done, download.bytes);
        }
        file.sync_all()?;
        ensure!(done == download.bytes, "{} stopped part way; running setup again carries on", download.what);
    }
    let checked = part.clone();
    let sha = tokio::task::spawn_blocking(move || sha256(&checked)).await??;
    if sha != download.sha256 {
        std::fs::remove_file(&part).ok();
        return Err(Refused(format!(
            "{} came with another fingerprint than the one Ukoo OS was tested with, so it was deleted. Run setup again; if it \
             happens again, the file changed at {}.",
            download.what,
            host(download.url)
        ))
        .into());
    }
    std::fs::rename(&part, path)?;
    Ok(())
}

/// The tar that comes with the system: macOS's, Linux's, or Windows' own since Windows 10, which unpacks zips too.
#[cfg(not(windows))]
const TAR: &str = "/usr/bin/tar";
#[cfg(windows)]
const TAR: &str = "tar.exe";

/// Runs `step` until it isn't refused, at most `tries` times `wait` apart: Windows' virus scan holds a program it just
/// saw being written, so moving or deleting its folder is refused for a moment.
pub async fn patiently<T>(tries: u32, wait: std::time::Duration, mut step: impl FnMut() -> std::io::Result<T>) -> std::io::Result<T> {
    let mut left = tries;
    loop {
        match step() {
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied && left > 1 => {
                left -= 1;
                tokio::time::sleep(wait).await;
            }
            done => return done,
        }
    }
}

/// Unpacks a downloaded archive with the system's tar into a folder beside `place`, then moves the folder it holds into
/// place, or the files when it holds no folder of that name (PDFium's), so a stopped run never leaves half of one there.
/// The archive is deleted after.
pub async fn unpack(archive: &Path, download: &Download, place: &Path) -> Result<()> {
    let (Some(parent), Some(name)) = (place.parent(), place.file_name()) else { bail!("nowhere to unpack {}", download.what) };
    let staging = parent.join(format!(".unpacking-{}", name.to_string_lossy()));
    std::fs::remove_dir_all(&staging).ok();
    std::fs::create_dir_all(&staging)?;
    let status = tokio::process::Command::new(TAR).arg("-xf").arg(archive).arg("-C").arg(&staging).status().await?;
    ensure!(status.success(), "tar couldn't unpack {}", download.what);
    let inner = if staging.join(name).is_dir() { staging.join(name) } else { staging.clone() };
    let (checked, wanted) = (inner.clone(), download.inside);
    let whole = tokio::task::spawn_blocking(move || unpacked_files(&checked, wanted)).await??;
    if !whole {
        return Err(Refused(format!("{} doesn't hold the files Ukoo OS was tested with", download.what)).into());
    }
    let (tries, wait) = (20, std::time::Duration::from_millis(250));
    if place.exists() {
        patiently(tries, wait, || std::fs::remove_dir_all(place)).await?;
    }
    patiently(tries, wait, || std::fs::rename(&inner, place)).await?;
    if inner != staging {
        patiently(tries, wait, || std::fs::remove_dir_all(&staging)).await?;
    }
    patiently(tries, wait, || std::fs::remove_file(archive)).await?;
    Ok(())
}

fn unpacked_files(folder: &Path, inside: &'static [(&'static str, &'static str)]) -> Result<bool> {
    for (file, sha) in inside {
        let path = folder.join(file);
        if !path.is_file() || sha256(&path)? != *sha {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Unzips `zip` into `into` with macOS's ditto, which keeps an app's signature as it was.
#[cfg(not(target_os = "linux"))]
pub async fn unzip(zip: &Path, into: &Path) -> Result<()> {
    std::fs::create_dir_all(into)?;
    // ditto keeps what a Mac app needs (its links and attributes); Windows' tar is enough there.
    #[cfg(target_os = "macos")]
    let status = tokio::process::Command::new("/usr/bin/ditto").arg("-x").arg("-k").arg(zip).arg(into).status().await?;
    #[cfg(windows)]
    let status = tokio::process::Command::new(TAR).arg("-xf").arg(zip).arg("-C").arg(into).status().await?;
    ensure!(status.success(), "couldn't unzip {}", zip.display());
    Ok(())
}

/// Unzips `zip` into `into` with the reader the Library opens Word files with, since Linux's tar can't; each file keeps
/// its mode, so a program stays one.
#[cfg(target_os = "linux")]
pub async fn unzip(zip: &Path, into: &Path) -> Result<()> {
    std::fs::create_dir_all(into)?;
    let (archive, folder) = (zip.to_path_buf(), into.to_path_buf());
    tokio::task::spawn_blocking(move || zip::ZipArchive::new(std::fs::File::open(archive)?)?.extract(folder))
        .await?
        .with_context(|| format!("couldn't unzip {}", zip.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_move_refused_for_a_moment_is_tried_again_and_any_other_failure_is_not() {
        let quick = std::time::Duration::ZERO;
        let mut refusals = 2;
        let mut tries = 0;
        let moved = patiently(5, quick, || {
            tries += 1;
            if refusals > 0 {
                refusals -= 1;
                return Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied));
            }
            Ok("moved")
        })
        .await;
        assert_eq!((moved.unwrap(), tries), ("moved", 3));
        let mut tries = 0;
        let held = patiently(3, quick, || {
            tries += 1;
            Err::<(), _>(std::io::Error::from(std::io::ErrorKind::PermissionDenied))
        })
        .await;
        assert!(held.is_err() && tries == 3, "gives up after its tries");
        let mut tries = 0;
        let missing = patiently(3, quick, || {
            tries += 1;
            Err::<(), _>(std::io::Error::from(std::io::ErrorKind::NotFound))
        })
        .await;
        assert!(missing.is_err() && tries == 1, "a missing file isn't waited for");
    }

    #[tokio::test]
    async fn an_archive_with_no_folder_of_its_own_is_unpacked_into_place() {
        let root = std::env::temp_dir().join(format!("ukoo-flat-{}", std::process::id()));
        std::fs::remove_dir_all(&root).ok();
        let files = root.join("made");
        std::fs::create_dir_all(files.join("lib")).unwrap();
        std::fs::write(files.join("lib/libthing.dylib"), b"abc").unwrap();
        let archive = root.join("thing.tgz");
        let made = std::process::Command::new(TAR).arg("-czf").arg(&archive).arg("-C").arg(&files).arg("lib").status().unwrap();
        assert!(made.success());
        let download = Download {
            what: "a library with no folder of its own",
            part: crate::setup::plan::Part::Library,
            url: "https://example.com/thing.tgz",
            bytes: 1,
            sha256: "",
            licence: "MIT",
            to: "models/thing/build-1",
            inside: &[("lib/libthing.dylib", "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")],
        };
        let place = root.join(download.to);
        std::fs::create_dir_all(place.parent().unwrap()).unwrap();
        unpack(&archive, &download, &place).await.unwrap();
        assert_eq!(std::fs::read(place.join("lib/libthing.dylib")).unwrap(), b"abc");
        assert!(!archive.exists(), "the archive goes once it's unpacked");
        assert!(!place.parent().unwrap().join(".unpacking-build-1").exists(), "nothing half unpacked is left");
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn fingerprints_are_sha256_in_lowercase_hex() {
        let file = std::env::temp_dir().join(format!("ukoo-sha-{}", std::process::id()));
        std::fs::write(&file, b"abc").unwrap();
        assert_eq!(sha256(&file).unwrap(), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        std::fs::remove_file(&file).unwrap();
    }

    #[test]
    fn a_part_file_sits_beside_its_place() {
        assert_eq!(part(Path::new("/a/model.onnx")), Path::new("/a/model.onnx.part"));
        let llama = crate::setup::plan::DOWNLOADS.iter().find(|d| d.part == crate::setup::plan::Part::Mind && d.is_archive()).unwrap();
        let name = llama.url.rsplit('/').next().unwrap();
        assert_eq!(archive(Path::new("/u"), llama), Path::new("/u/downloads").join(name));
    }

    #[test]
    fn a_file_is_found_by_its_fingerprint() {
        let root = std::env::temp_dir().join(format!("ukoo-found-{}", std::process::id()));
        let download = Download {
            what: "abc",
            part: crate::setup::plan::Part::Voice,
            url: "https://example.com/abc",
            bytes: 3,
            sha256: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
            licence: "MIT",
            to: "models/abc",
            inside: &[],
        };
        std::fs::create_dir_all(root.join("models")).unwrap();
        assert_eq!(found(&root, &download).unwrap(), Found::Missing { have: 0 });
        std::fs::write(root.join("models/abc.part"), b"ab").unwrap();
        assert_eq!(found(&root, &download).unwrap(), Found::Missing { have: 2 });
        std::fs::write(root.join("models/abc"), b"abd").unwrap();
        assert_eq!(found(&root, &download).unwrap(), Found::Changed);
        std::fs::write(root.join("models/abc"), b"abc").unwrap();
        assert_eq!(found(&root, &download).unwrap(), Found::InPlace);
        std::fs::remove_dir_all(&root).unwrap();
    }
}
