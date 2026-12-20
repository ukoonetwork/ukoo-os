//! The Minds Ukoo offers, from a list published beside the releases and signed with the updates' key, so a new UFren
//! reaches every Ukoo without a release of its own. Without the list, or with one that fails its check, Ukoo offers
//! the Mind it was built with.

use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

use anyhow::{Context, Result, bail, ensure};
use base64::Engine;
use serde::Deserialize;

use super::plan::{Download, Part};

pub const ADDRESS: &str = "https://github.com/ukoonetwork/ukoo-os/releases/download/minds/minds.json";
/// The updates' public key as tauri.conf.json holds it: minisign's text, in base64.
const KEY: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IDg2ODRDNkJEMzU0MzI0RDcKUldUWEpFTTF2Y2FFaHU3bTVidzE3NGVPRU1tajRQNjVXTXpoamoxZVFqSXZxUTVMKzA5dDNWeUQK";
/// The checked list and its signature, kept under ~/.ukoo and checked again each time they're read.
const KEPT: &str = "minds.json";
const KEPT_SIGNATURE: &str = "minds.json.sig";
const EVERY: Duration = Duration::from_secs(24 * 60 * 60);

#[derive(Debug, Deserialize)]
pub struct List {
    pub version: u32,
    pub minds: Vec<Entry>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Entry {
    /// Its file's name under the Minds' folder, without `.gguf`: a UFren's, such as ufren-0.3-1.7b.
    pub file: String,
    pub url: String,
    pub sha256: String,
    pub bytes: u64,
    #[serde(default)]
    pub memory_from_gb: Option<u64>,
    #[serde(default)]
    pub memory_below_gb: Option<u64>,
    /// The oldest Ukoo that gives this Mind the prompt it was trained on.
    pub least_app: String,
}

/// The list in `json`, if `signature` (as Tauri's signer writes it) is the updates' key's.
pub fn read(json: &[u8], signature: &str) -> Result<List> {
    let key = minisign_verify::PublicKey::decode(&text(KEY)?).context("the list's key")?;
    let signature = minisign_verify::Signature::decode(&text(signature.trim())?).context("the list's signature")?;
    key.verify(json, &signature, true).context("the Minds list isn't signed by Ukoo's key")?;
    let list: List = serde_json::from_slice(json).context("the Minds list")?;
    ensure!(list.version == 1, "a Minds list of version {}, newer than this Ukoo reads", list.version);
    for entry in &list.minds {
        ensure!(sane(entry), "the Minds list names {:?}, which isn't a UFren from ollama.com", entry.file);
    }
    Ok(list)
}

fn text(base64: &str) -> Result<String> {
    Ok(String::from_utf8(base64::engine::general_purpose::STANDARD.decode(base64)?)?)
}

/// A UFren's file name, its sha the file at ollama.com is kept under, so the list can't put a file anywhere else.
fn sane(entry: &Entry) -> bool {
    let named = entry.file.starts_with("ufren-") && entry.file.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-'));
    let sha = entry.sha256.len() == 64 && entry.sha256.chars().all(|c| c.is_ascii_hexdigit());
    named && sha && entry.url == format!("https://registry.ollama.ai/v2/ukoo/ufren/blobs/sha256:{}", entry.sha256)
}

/// The first Mind on the list that fits `memory` (bytes) and is meant for a Ukoo as new as `app`.
pub fn pick<'a>(list: &'a List, memory: Option<u64>, app: &str) -> Option<&'a Entry> {
    list.minds.iter().find(|entry| fits(entry, memory) && version(&entry.least_app) <= version(app))
}

/// Every Mind on the list meant for a Ukoo as new as `app`, whatever the computer's memory.
pub fn meant_for<'a>(list: &'a List, app: &'a str) -> impl Iterator<Item = &'a Entry> {
    list.minds.iter().filter(move |entry| version(&entry.least_app) <= version(app))
}

fn fits(entry: &Entry, memory: Option<u64>) -> bool {
    let Some(memory) = memory else { return entry.memory_from_gb.is_none() && entry.memory_below_gb.is_none() };
    entry.memory_from_gb.is_none_or(|from| memory >= from << 30) && entry.memory_below_gb.is_none_or(|below| memory < below << 30)
}

fn version(text: &str) -> Vec<u32> {
    text.trim_start_matches('v').split('.').map(|n| n.parse().unwrap_or(0)).collect()
}

/// As setup downloads it. Leaked once a Mind, for the `&'static` every other download is.
pub fn download(entry: &Entry) -> &'static Download {
    static MADE: Mutex<Vec<&'static Download>> = Mutex::new(Vec::new());
    let mut made = MADE.lock().unwrap();
    let to = format!("{}/{}.gguf", crate::mind::llama::MINDS_FOLDER, entry.file);
    if let Some(download) = made.iter().find(|d| d.to == to && d.sha256 == entry.sha256) {
        return download;
    }
    let leak = |text: String| -> &'static str { Box::leak(text.into_boxed_str()) };
    let download = Box::leak(Box::new(Download {
        what: leak(format!("{}, the Mind", super::minds::shown(&entry.file))),
        part: Part::Mind,
        url: leak(entry.url.clone()),
        bytes: entry.bytes,
        sha256: leak(entry.sha256.clone()),
        licence: "Apache-2.0",
        to: leak(to),
        inside: &[],
    }));
    made.push(download);
    download
}

/// The list kept under `root`, checked again.
pub fn kept(root: &Path) -> Option<List> {
    let json = std::fs::read(root.join(KEPT)).ok()?;
    let signature = std::fs::read_to_string(root.join(KEPT_SIGNATURE)).ok()?;
    read(&json, &signature).map_err(|e| eprintln!("the kept Minds list: {e:#}")).ok()
}

/// Whether the kept list is a day old or missing, so it's looked for again.
pub fn stale(root: &Path) -> bool {
    let at = std::fs::metadata(root.join(KEPT)).and_then(|m| m.modified());
    at.map_or(true, |at| SystemTime::now().duration_since(at).map_or(true, |age| age >= EVERY))
}

/// Fetches the list and keeps it if it passes its check. A failed look leaves the kept one as it was.
pub async fn fetch(http: &reqwest::Client, root: &Path) -> Result<List> {
    let get = |url: String| async move {
        let response = http.get(&url).send().await?.error_for_status()?;
        anyhow::Ok(response.bytes().await?)
    };
    let json = get(ADDRESS.to_string()).await?;
    if json.len() > 64 << 10 {
        bail!("a Minds list of {} bytes, far longer than one", json.len());
    }
    let signature = String::from_utf8(get(format!("{ADDRESS}.sig")).await?.to_vec())?;
    let list = read(&json, &signature)?;
    crate::memory::vault::write_whole(&root.join(KEPT_SIGNATURE), signature.as_bytes(), false)?;
    crate::memory::vault::write_whole(&root.join(KEPT), &json, false)?;
    Ok(list)
}

#[cfg(test)]
mod tests {
    use super::*;

    const GB: u64 = 1 << 30;

    fn entry(file: &str, from: Option<u64>, below: Option<u64>, least: &str) -> Entry {
        let sha = "a".repeat(64);
        Entry {
            file: file.into(),
            url: format!("https://registry.ollama.ai/v2/ukoo/ufren/blobs/sha256:{sha}"),
            sha256: sha,
            bytes: 1,
            memory_from_gb: from,
            memory_below_gb: below,
            least_app: least.into(),
        }
    }

    fn list() -> List {
        List {
            version: 1,
            minds: vec![
                entry("ufren-0.4-1.7b", None, Some(12), "0.0.9"),
                entry("ufren-0.3-1.7b", None, Some(12), "0.0.7"),
                entry("ufren-0.3-4b", Some(12), None, "0.0.1"),
            ],
        }
    }

    #[test]
    fn a_computer_gets_the_first_mind_that_fits_its_memory_and_its_ukoo() {
        let file = |memory, app| pick(&list(), memory, app).map(|entry| entry.file.clone());
        assert_eq!(file(Some(8 * GB), "0.0.7").as_deref(), Some("ufren-0.3-1.7b"));
        assert_eq!(file(Some(7_900_000_000), "0.0.9").as_deref(), Some("ufren-0.4-1.7b"), "an 8 GB PC, less its graphics' share");
        assert_eq!(file(Some(12 * GB), "0.0.7").as_deref(), Some("ufren-0.3-4b"));
        assert_eq!(file(Some(16 * GB), "0.0.10").as_deref(), Some("ufren-0.3-4b"), "0.0.10 is newer than 0.0.9");
        assert_eq!(file(Some(8 * GB), "0.0.6"), None, "an older Ukoo can't give either 1.7B its prompt");
        assert_eq!(file(None, "0.0.7"), None, "memory unknown: only a Mind for any computer, so this list leaves it to the built-in pick");
    }

    #[test]
    fn only_a_ufren_from_ollama_coms_ukoo_account_is_taken() {
        assert!(sane(&entry("ufren-0.3-1.7b", None, None, "0.0.7")));
        assert!(!sane(&entry("../ufren", None, None, "0.0.7")));
        assert!(!sane(&entry("qwen3-14b", None, None, "0.0.7")));
        let mut elsewhere = entry("ufren-0.3-1.7b", None, None, "0.0.7");
        elsewhere.url = "https://example.com/ufren.gguf".into();
        assert!(!sane(&elsewhere));
    }

    #[test]
    fn a_list_not_signed_by_the_key_is_refused() {
        let json = br#"{"version":1,"minds":[]}"#;
        assert!(read(json, "").is_err());
        assert!(read(json, &base64::engine::general_purpose::STANDARD.encode("untrusted comment: x\nRWQ=\n")).is_err());
    }

    #[test]
    fn the_list_to_publish_picks_what_this_ukoo_would() {
        let list: List = serde_json::from_str(include_str!("../../../../minds.json")).unwrap();
        assert!(list.minds.iter().all(sane));
        for memory in [8 * GB, 16 * GB] {
            let picked = pick(&list, Some(memory), "0.0.7").map(download).map(|d| d.to);
            assert_eq!(picked, Some(crate::setup::plan::built_in_mind(Some(memory)).to), "{} GB", memory / GB);
        }
    }

    #[test]
    fn the_key_is_the_updates_key() {
        let config: serde_json::Value = serde_json::from_str(include_str!("../../../app/tauri.conf.json")).unwrap();
        assert_eq!(config["plugins"]["updater"]["pubkey"], KEY);
    }

    #[test]
    fn a_minds_download_goes_in_the_minds_folder() {
        let download = download(&entry("ufren-0.3-1.7b", None, Some(12), "0.0.7"));
        assert_eq!(download.to, "models/minds/ufren-0.3-1.7b.gguf");
        assert_eq!(download.what, "UFren 0.3 · 1.7B, the Mind");
    }
}
