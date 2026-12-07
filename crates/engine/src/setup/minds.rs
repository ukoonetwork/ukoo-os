//! A newer UFren than the one Fren runs on. Each Ukoo knows the newest Mind it was made for; when an update brings one
//! that isn't here, Fren keeps thinking with the one it has and offers the new one, fetched only when asked, since it's
//! gigabytes. Then it's switched to, with the old one kept or deleted.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{Result, bail};
use ukoo_protocol::{MindFile, ToClient};

use super::fetch;
use super::plan::{DOWNLOADS, NEWEST_MIND, Part};
use crate::body::page::Page;
use crate::mind::llama::{MINDS_FOLDER, same, stem};

/// The store's setting for the Mind picked to think with at every start, by its file's name.
pub const PICKED: &str = "mind";

static FETCHING: AtomicBool = AtomicBool::new(false);

/// The newest Mind's file name, without `.gguf`.
pub fn newest() -> String {
    Path::new(NEWEST_MIND.to).file_stem().map(|stem| stem.to_string_lossy().into_owned()).unwrap_or_default()
}

/// How a Mind is shown: "UFren 0.3" for ufren-0.3-4b, any other by its file's name.
pub fn shown(file: &str) -> String {
    match stem(file).strip_prefix("ufren-") {
        Some(rest) => format!("UFren {}", rest.split('-').next().unwrap_or(rest)),
        None => stem(file),
    }
}

/// The Minds' files under `root`, by name.
pub fn here(root: &Path) -> Vec<MindFile> {
    let Ok(files) = std::fs::read_dir(root.join(MINDS_FOLDER)) else { return Vec::new() };
    let mut here: Vec<MindFile> = files
        .flatten()
        .filter_map(|entry| {
            let file = entry.file_name().to_str()?.strip_suffix(".gguf")?.to_string();
            Some(MindFile { name: shown(&file), bytes: entry.metadata().ok()?.len(), file })
        })
        .collect();
    here.sort_by(|a, b| a.file.cmp(&b.file));
    here
}

/// Whether anything talking needs is missing. The newest Mind isn't, while an older one can think in its place.
pub fn talking_missing(root: &Path) -> bool {
    let has_a_mind = !here(root).is_empty();
    DOWNLOADS
        .iter()
        .filter(|d| Part::TALKING.contains(&d.part))
        .filter(|d| !(has_a_mind && d.to == NEWEST_MIND.to))
        .any(|d| !root.join(d.to).exists())
}

/// The Mind to start with, of the files `here`: the one picked while it's still here, else the newest, else the newest
/// UFren here, else any.
pub fn starting(picked: Option<&str>, newest: &str, here: &[String]) -> Option<String> {
    let has = |file: &str| here.iter().find(|here| same(here, file)).cloned();
    picked
        .and_then(has)
        .or_else(|| has(newest))
        .or_else(|| here.iter().filter(|file| file.starts_with("ufren-")).max_by(|a, b| version(a).cmp(&version(b))).cloned())
        .or_else(|| here.first().cloned())
}

/// A UFren's version as numbers, so 0.10 comes after 0.9.
fn version(file: &str) -> Vec<u32> {
    shown(file).trim_start_matches("UFren ").split('.').filter_map(|n| n.parse().ok()).collect()
}

/// What the page is offered while the newest Mind isn't here: none once it is.
pub fn offer(root: &Path, using: &str) -> Option<ToClient> {
    if root.join(NEWEST_MIND.to).is_file() {
        return None;
    }
    let file = newest();
    Some(ToClient::MindNew { name: shown(&file), file, bytes: NEWEST_MIND.bytes, using: stem(using) })
}

/// Fetches the newest Mind, carrying on from where an earlier try stopped, telling `page` how far it's got; the offer
/// stands again if it fails.
pub async fn get(root: PathBuf, page: Page, using: String) {
    if FETCHING.swap(true, Ordering::SeqCst) {
        return;
    }
    let file = newest();
    let mut said = 0u8;
    page.send(ToClient::MindDownload { file: file.clone(), percent: 0 });
    let got = match fetch::client() {
        Ok(http) => {
            fetch::fetch(&http, NEWEST_MIND, &root.join(NEWEST_MIND.to), |done, all| {
                let percent = (done * 100 / all.max(1)).min(99) as u8;
                if percent != said {
                    said = percent;
                    page.send(ToClient::MindDownload { file: file.clone(), percent });
                }
            })
            .await
        }
        Err(e) => Err(e),
    };
    FETCHING.store(false, Ordering::SeqCst);
    match got {
        Ok(()) => page.send(ToClient::MindReady { file }),
        Err(e) => {
            page.send(ToClient::Note {
                text: format!("{} didn't download: {e:#}. Download carries on from where it stopped.", shown(&file)),
            });
            if let Some(offer) = offer(&root, &using) {
                page.send(offer);
            }
        }
    }
}

/// Deletes a Mind's file, never the one Fren thinks with.
pub fn delete(root: &Path, file: &str, using: &str) -> Result<()> {
    if same(file, using) {
        bail!("{} is the Mind Fren thinks with now: switch to another first", shown(file));
    }
    let path = root.join(MINDS_FOLDER).join(format!("{}.gguf", stem(file)));
    if !path.is_file() {
        bail!("{} isn't on this computer", shown(file));
    }
    std::fs::remove_file(&path).map_err(|e| anyhow::anyhow!("{} couldn't be deleted: {e}", shown(file)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| name.to_string()).collect()
    }

    #[test]
    fn a_mind_is_shown_by_its_ufren_version() {
        assert_eq!(shown("ufren-0.3-4b"), "UFren 0.3");
        assert_eq!(shown("ufren:0.4-4b"), "UFren 0.4");
        assert_eq!(shown("qwen3-14b"), "qwen3-14b");
    }

    #[test]
    fn fren_starts_on_the_mind_picked_then_the_newest_then_the_newest_here() {
        let here = files(&["qwen3-14b", "ufren-0.2-4b", "ufren-0.3-4b"]);
        assert_eq!(starting(Some("ufren-0.2-4b"), "ufren-0.4-4b", &here).as_deref(), Some("ufren-0.2-4b"), "picked");
        assert_eq!(starting(Some("ufren-0.1-4b"), "ufren-0.3-4b", &here).as_deref(), Some("ufren-0.3-4b"), "picked is gone");
        assert_eq!(starting(None, "ufren-0.4-4b", &here).as_deref(), Some("ufren-0.3-4b"), "the newest isn't here yet");
        let tenth = files(&["ufren-0.10-4b", "ufren-0.9-4b"]);
        assert_eq!(starting(None, "ufren-0.11-4b", &tenth).as_deref(), Some("ufren-0.10-4b"), "by version, not by letter");
        assert_eq!(starting(None, "ufren-0.4-4b", &files(&["qwen3-14b"])).as_deref(), Some("qwen3-14b"));
        assert_eq!(starting(None, "ufren-0.4-4b", &[]), None);
    }

    #[test]
    fn the_newest_mind_is_offered_only_while_it_isnt_here_and_never_deleted_while_in_use() {
        let root = std::env::temp_dir().join(format!("ukoo-minds-test-{}", std::process::id()));
        let minds = root.join(MINDS_FOLDER);
        std::fs::create_dir_all(&minds).unwrap();
        std::fs::write(minds.join("ufren-0.1-4b.gguf"), b"old").unwrap();
        let offered = offer(&root, "ufren:0.1-4b");
        assert_eq!(
            offered,
            Some(ToClient::MindNew { name: shown(&newest()), file: newest(), bytes: NEWEST_MIND.bytes, using: "ufren-0.1-4b".into() })
        );
        assert!(delete(&root, "ufren-0.1-4b", "ufren:0.1-4b").is_err());
        std::fs::write(root.join(NEWEST_MIND.to), b"new").unwrap();
        assert_eq!(offer(&root, "ufren:0.1-4b"), None);
        assert_eq!(here(&root).iter().map(|mind| mind.file.as_str()).collect::<Vec<_>>(), ["ufren-0.1-4b", newest().as_str()]);
        delete(&root, "ufren-0.1-4b", &newest()).unwrap();
        assert_eq!(here(&root).len(), 1);
        std::fs::remove_dir_all(&root).unwrap();
    }
}
