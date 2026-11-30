//! The words people taught Fren (ukoo_core::words), kept in memory, and its facts and profile put right with them.

use std::collections::HashSet;
use std::path::Path;
use std::sync::OnceLock;

use anyhow::Result;
use ukoo_core::words::{self, How, Taught};

use crate::audio::kokoro::{KOKORO, LEXICON};
use crate::memory::store::{PROFILE, Store};
use crate::memory::upkeep;

/// The setting the taught words are kept in, as JSON.
const TAUGHT: &str = "taught words";

/// The words taught so far.
pub fn taught(store: &Store) -> Result<Vec<Taught>> {
    Ok(store.setting(TAUGHT)?.and_then(|json| serde_json::from_str(&json).ok()).unwrap_or_default())
}

/// Learns `word`, heard before as `heard`, and puts it right in the facts and the profile; returns the words now taught.
pub fn learn(store: &Store, word: &str, how: How, heard: Option<String>, at: i64, everyday: &dyn Fn(&str) -> bool) -> Result<Vec<Taught>> {
    let mut taught = taught(store)?;
    words::learn(&mut taught, word, how, heard, at);
    store.atomically(|| {
        store.set_setting(TAUGHT, &serde_json::to_string(&taught)?)?;
        respell(store, &taught, at, everyday)
    })?;
    Ok(taught)
}

/// Learns how `word` is said, as `like`, for Fren's voice.
pub fn learn_said(store: &Store, word: &str, like: &str, at: i64) -> Result<()> {
    let mut taught = taught(store)?;
    words::learn_said(&mut taught, word, like, at);
    store.set_setting(TAUGHT, &serde_json::to_string(&taught)?)
}

/// Forgets `word`: the word as it was taught, if it was. Facts already put right with it stay so.
pub fn forget(store: &Store, word: &str) -> Result<Option<Taught>> {
    let mut taught = taught(store)?;
    let gone = words::forget(&mut taught, word);
    if gone.is_some() {
        store.set_setting(TAUGHT, &serde_json::to_string(&taught)?)?;
    }
    Ok(gone)
}

/// Each word taught how it's said, and how, for Fren's voice.
pub fn said(store: &Store) -> Result<Vec<(String, String)>> {
    Ok(words::said_pairs(&taught(store)?))
}

/// The facts and preferences on at `now`, and the profile, with the taught words put back; how many lines changed.
pub fn respell(store: &Store, taught: &[Taught], now: i64, everyday: &dyn Fn(&str) -> bool) -> Result<usize> {
    let mut changed = 0;
    for kind in ["fact", "preference"] {
        for (id, text, ..) in store.current_facts(kind, now)? {
            let right = words::put_back(&text, taught, everyday);
            if right != text {
                store.set_fact_text(id, &right)?;
                changed += 1;
            }
        }
    }
    let profile = upkeep::profile(store)?;
    let right: Vec<String> = profile.iter().map(|line| words::put_back(line, taught, everyday)).collect();
    if right != profile {
        changed += profile.iter().zip(&right).filter(|(was, is)| was != is).count();
        store.set_setting(PROFILE, &serde_json::to_string(&right)?)?;
    }
    Ok(changed)
}

/// Whether a word in lower case is everyday English: one Fren's voice has in its word list, so a name it doesn't know
/// stands out. Without the list every word counts as everyday, so only ways a taught word was heard get put back.
pub fn everyday(word: &str) -> bool {
    static WORDS: OnceLock<HashSet<String>> = OnceLock::new();
    let words = WORDS.get_or_init(|| known(&crate::models_folder().join(KOKORO).join(LEXICON)));
    words.is_empty() || words.contains(word)
}

/// The words of Kokoro's word list at `path`, one per line before its sounds; none if it can't be read.
fn known(path: &Path) -> HashSet<String> {
    std::fs::read_to_string(path)
        .map(|lines| lines.lines().filter_map(|line| line.split_whitespace().next()).map(str::to_lowercase).collect())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn everyday(word: &str) -> bool {
        ["is", "working", "on", "surrey", "a", "platform", "with", "volume", "the", "keep", "answers", "short"].contains(&word)
    }

    #[test]
    fn a_taught_word_puts_its_facts_and_the_profile_right() {
        let store = Store::in_memory().unwrap();
        let id = store.start_conversation(1).unwrap();
        let fact = store.add_fact("fact", "Amara is working on Surrey.", "working on Surrey", id, 1, &[1.0]).unwrap();
        let other = store.add_fact("fact", "Surrey is a platform with volume.", "Surrey has volume", id, 1, &[1.0]).unwrap();
        store.add_fact("preference", "Keep answers short.", "keep it short", id, 1, &[1.0]).unwrap();
        store.set_setting(PROFILE, r#"["Amara is working on Surrey, a platform.", "Keep answers short."]"#).unwrap();

        let taught = learn(&store, "Zuri", How::Spelled, Some("Surrey".into()), 2, &everyday).unwrap();
        assert_eq!(taught.len(), 1);
        assert_eq!(store.fact(fact).unwrap().unwrap().text, "Amara is working on Zuri.");
        assert_eq!(store.fact(other).unwrap().unwrap().text, "Zuri is a platform with volume.");
        assert_eq!(upkeep::profile(&store).unwrap(), ["Amara is working on Zuri, a platform.", "Keep answers short."]);
        assert_eq!(respell(&store, &taught, 3, &everyday).unwrap(), 0, "put right once, it stays right");
    }

    #[test]
    fn taught_words_are_kept_between_starts() {
        let store = Store::in_memory().unwrap();
        assert!(taught(&store).unwrap().is_empty());
        learn(&store, "Ukoo", How::Typed, None, 1, &everyday).unwrap();
        learn(&store, "Ukoo", How::Spelled, Some("Uku".into()), 2, &everyday).unwrap();
        let kept = taught(&store).unwrap();
        assert_eq!((kept[0].word.as_str(), kept[0].heard.as_slice()), ("Ukoo", ["Uku".to_string()].as_slice()));
    }

    #[test]
    fn how_a_word_is_said_is_kept_and_goes_when_its_forgotten() {
        let store = Store::in_memory().unwrap();
        learn(&store, "Zuri", How::Spelled, Some("Surrey".into()), 1, &everyday).unwrap();
        learn_said(&store, "Zuri", "zoo-ree", 2).unwrap();
        assert_eq!(said(&store).unwrap(), [("Zuri".to_string(), "zoo-ree".to_string())]);
        assert_eq!(forget(&store, "zuri").unwrap().map(|gone| gone.word).as_deref(), Some("Zuri"));
        assert!(taught(&store).unwrap().is_empty() && said(&store).unwrap().is_empty(), "kept gone");
        assert_eq!(forget(&store, "Zuri").unwrap(), None);
    }

    #[test]
    fn the_voices_word_list_is_read_one_word_a_line() {
        let path = std::env::temp_dir().join(format!("ukoo-lexicon-{}.txt", std::process::id()));
        std::fs::write(&path, "surrey s ˈʌ ɹ i\nZuri z ˈu ɹ i\n").unwrap();
        assert_eq!(known(&path), HashSet::from(["surrey".to_string(), "zuri".to_string()]));
        std::fs::remove_file(&path).ok();
        assert!(known(&path).is_empty());
    }
}
