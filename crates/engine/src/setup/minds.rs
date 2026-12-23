//! A newer UFren than the one Fren runs on: the signed Minds list's pick for this computer (setup/list.rs), else the
//! one this Ukoo was built with. While it isn't here, Fren keeps thinking with the one it has and offers the new one,
//! fetched only when asked, since it's gigabytes. Then it's switched to, with the old one kept or deleted.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{Result, bail};
use ukoo_protocol::{MindFile, ToClient};

use super::fetch;
use super::list;
use super::plan::{self, Download, Part};
use crate::body::page::Page;
use crate::mind::llama::{MINDS_FOLDER, same, stem};

/// The store's setting for the Mind picked to think with at every start, by its file's name.
pub const PICKED: &str = "mind";

static FETCHING: AtomicBool = AtomicBool::new(false);

/// The newest Mind's file name, without `.gguf`.
pub fn newest() -> String {
    file_of(newest_mind(&crate::ukoo_folder()))
}

pub fn file_of(mind: &Download) -> String {
    Path::new(mind.to).file_stem().map(|stem| stem.to_string_lossy().into_owned()).unwrap_or_default()
}

/// The Mind for this computer: the kept list's pick for its memory, else the one this Ukoo was built with.
pub fn newest_mind(root: &Path) -> &'static Download {
    let memory = crate::mind::budget::total_memory();
    let listed = list::kept(root).and_then(|kept| list::pick(&kept, memory, env!("CARGO_PKG_VERSION")).map(list::download));
    listed.unwrap_or_else(|| plan::built_in_mind(memory))
}

/// Every Mind this Ukoo can download: the kept list's, else the ones it was built with.
fn listed(root: &Path) -> Vec<&'static Download> {
    match list::kept(root) {
        Some(kept) => list::meant_for(&kept, env!("CARGO_PKG_VERSION")).map(list::download).collect(),
        None => plan::built_in_minds().to_vec(),
    }
}

/// The Mind setup gets when nobody's asked: the newest, unless another this Ukoo can download is here to think with, as
/// after picking it in setup.
pub fn for_setup(root: &Path) -> &'static Download {
    let newest = newest_mind(root);
    let is_here = |mind: &&'static Download| root.join(mind.to).is_file();
    if is_here(&newest) { newest } else { listed(root).into_iter().find(is_here).unwrap_or(newest) }
}

/// The Minds setup asks the person to pick from, the one that suits this computer first: none while a Mind is here.
pub fn choices(root: &Path) -> Vec<&'static Download> {
    if !here(root).is_empty() {
        return Vec::new();
    }
    let newest = newest_mind(root);
    let others = listed(root).into_iter().filter(|mind| mind.to != newest.to);
    std::iter::once(newest).chain(others).collect()
}

/// The Mind `file` names among those this Ukoo can download.
fn listed_as(root: &Path, file: &str) -> Option<&'static Download> {
    listed(root).into_iter().find(|mind| same(&file_of(mind), file))
}

/// The Minds this Ukoo can download that aren't on this computer, for Settings' picker.
pub fn offered(root: &Path) -> Vec<MindFile> {
    listed(root)
        .into_iter()
        .filter(|mind| !root.join(mind.to).is_file())
        .map(|mind| MindFile { name: shown(&file_of(mind)), file: file_of(mind), bytes: mind.bytes })
        .collect()
}

/// Whether `file` is a Mind this Ukoo can download.
pub fn can_get(root: &Path, file: &str) -> bool {
    listed_as(root, file).is_some()
}

/// Looks for the Minds list once a day, unless Settings turned looking for updates off, and keeps it if it passes its
/// check. Whether it found one.
pub async fn look(root: &Path) -> bool {
    if std::env::var("UKOO_LOOK").is_ok_and(|look| look == "off") || !list::stale(root) {
        return false;
    }
    let found = async { list::fetch(&fetch::client()?, root).await };
    match found.await {
        Ok(_) => true,
        Err(e) => {
            eprintln!("couldn't look for new Minds: {e:#}");
            false
        }
    }
}

/// How a Mind is shown: "UFren 0.3 · 4B" for ufren-0.3-4b, any other by its file's name.
pub fn shown(file: &str) -> String {
    let stem = stem(file);
    let Some(rest) = stem.strip_prefix("ufren-") else { return stem };
    let (number, size) = rest.split_once('-').unwrap_or((rest, ""));
    if !number.split('.').all(|n| n.parse::<u32>().is_ok()) {
        return stem;
    }
    match size {
        "" => format!("UFren {number}"),
        size => format!("UFren {number} · {}", size.to_uppercase()),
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
    let newest = newest_mind(root);
    plan::downloads(newest)
        .filter(|d| Part::TALKING.contains(&d.part))
        .filter(|d| !(has_a_mind && d.to == newest.to))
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
    let stem = stem(file);
    let rest = stem.strip_prefix("ufren-").unwrap_or(&stem);
    rest.split('-').next().unwrap_or(rest).split('.').filter_map(|n| n.parse().ok()).collect()
}

/// What the page is offered while the newest Mind isn't here: none once it is, or while it's only another size of the
/// one `picked`.
pub fn offer(root: &Path, using: &str, picked: Option<&str>) -> Option<ToClient> {
    let newest = newest_mind(root);
    if picked.is_some_and(|picked| version(&file_of(newest)) <= version(picked)) {
        return None;
    }
    offer_of(root, newest, using)
}

fn offer_of(root: &Path, mind: &Download, using: &str) -> Option<ToClient> {
    if root.join(mind.to).is_file() {
        return None;
    }
    let file = file_of(mind);
    Some(ToClient::MindNew { name: shown(&file), file, bytes: mind.bytes, using: stem(using) })
}

/// Looks for the Minds list after start, and offers the Mind it picks if it isn't here.
pub async fn look_and_offer(page: Page, using: String, picked: Option<String>) {
    let root = crate::ukoo_folder();
    if look(&root).await
        && let Some(offer) = offer(&root, &using, picked.as_deref())
    {
        page.send(offer);
    }
}

/// Fetches the Mind `file` names, one this Ukoo can download, carrying on from where an earlier try stopped, telling
/// `page` how far it's got; the offer stands again if it fails.
pub async fn get(root: PathBuf, page: Page, using: String, file: String) {
    let Some(mind) = listed_as(&root, &file) else { return };
    if FETCHING.swap(true, Ordering::SeqCst) {
        return;
    }
    let file = file_of(mind);
    let mut said = 0u8;
    page.send(ToClient::MindDownload { file: file.clone(), percent: 0 });
    let got = match fetch::client() {
        Ok(http) => {
            fetch::fetch(&http, mind, &root.join(mind.to), |done, all| {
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
            if let Some(offer) = offer_of(&root, mind, &using) {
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
        assert_eq!(shown("ufren-0.3-4b"), "UFren 0.3 · 4B");
        assert_eq!(shown("ufren-0.3-1.7b"), "UFren 0.3 · 1.7B");
        assert_eq!(shown("ufren:0.4-4b"), "UFren 0.4 · 4B");
        assert_eq!(shown("ufren-0.5"), "UFren 0.5");
        assert_eq!(shown("ufren-1.7b-v11a"), "ufren-1.7b-v11a");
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
    fn settings_offers_every_mind_it_can_download_that_isnt_here() {
        let root = std::env::temp_dir().join(format!("ukoo-minds-offered-{}", std::process::id()));
        std::fs::create_dir_all(root.join(MINDS_FOLDER)).unwrap();
        let files = |offers: Vec<MindFile>| offers.into_iter().map(|mind| mind.file).collect::<Vec<_>>();
        assert_eq!(files(offered(&root)), ["ufren-0.3-4b", "ufren-0.3-1.7b"]);
        std::fs::write(root.join(MINDS_FOLDER).join("ufren-0.3-4b.gguf"), b"here").unwrap();
        let offers = offered(&root);
        assert_eq!(files(offers.clone()), ["ufren-0.3-1.7b"]);
        assert_eq!((offers[0].name.as_str(), offers[0].bytes), ("UFren 0.3 · 1.7B", 1_107_408_736));
        assert!(can_get(&root, "ufren-0.3-1.7b") && can_get(&root, "ufren:0.3-4b"));
        assert!(!can_get(&root, "qwen3-14b") && !can_get(&root, "../ufren-0.3-4b"));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_mind_picked_in_setup_is_the_one_kept() {
        let root = std::env::temp_dir().join(format!("ukoo-minds-picked-{}", std::process::id()));
        std::fs::create_dir_all(root.join(MINDS_FOLDER)).unwrap();
        let newest = newest_mind(&root);
        let choices = choices(&root);
        assert_eq!((choices.len(), choices[0].to), (2, newest.to), "the one that suits this computer first");
        assert_eq!(for_setup(&root).to, newest.to);

        let other = choices[1];
        std::fs::write(root.join(other.to), b"here").unwrap();
        assert!(super::choices(&root).is_empty(), "nothing to pick once a Mind is here");
        assert_eq!(for_setup(&root).to, other.to, "a repair doesn't bring the other size");
        assert_eq!(offer(&root, &file_of(other), Some(&file_of(other))), None, "the other size isn't newer");
        assert!(offer(&root, &file_of(other), None).is_some(), "never asked, they're offered the one that suits");
        assert!(offer(&root, "ufren-0.2-4b", Some("ufren-0.2-4b")).is_some(), "a newer one than they picked");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn the_newest_mind_is_offered_only_while_it_isnt_here_and_never_deleted_while_in_use() {
        let root = std::env::temp_dir().join(format!("ukoo-minds-test-{}", std::process::id()));
        let minds = root.join(MINDS_FOLDER);
        std::fs::create_dir_all(&minds).unwrap();
        std::fs::write(minds.join("ufren-0.1-4b.gguf"), b"old").unwrap();
        let (newest, file) = (newest_mind(&root), file_of(newest_mind(&root)));
        let offered = offer(&root, "ufren:0.1-4b", None);
        assert_eq!(
            offered,
            Some(ToClient::MindNew { name: shown(&file), file: file.clone(), bytes: newest.bytes, using: "ufren-0.1-4b".into() })
        );
        assert!(delete(&root, "ufren-0.1-4b", "ufren:0.1-4b").is_err());
        std::fs::write(root.join(newest.to), b"new").unwrap();
        assert_eq!(offer(&root, "ufren:0.1-4b", None), None);
        assert_eq!(here(&root).iter().map(|mind| mind.file.as_str()).collect::<Vec<_>>(), ["ufren-0.1-4b", file.as_str()]);
        delete(&root, "ufren-0.1-4b", &file).unwrap();
        assert_eq!(here(&root).len(), 1);
        std::fs::remove_dir_all(&root).unwrap();
    }
}
