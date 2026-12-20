//! Settings' sarcasm switch, out of Settings until sarcasm passes its eval: the same kind of rule as "be more sarcastic"
//! said aloud, so it reaches the system prompt's preferences, and a sarcasm rule said aloud shows on the switch.

use anyhow::Result;
use jiff::Timestamp;

use crate::memory::recall;
use crate::memory::store::{MemoryId, Store};
use crate::memory::upkeep;
use crate::mind::llama::Client;

/// The wording UFren 0.3 was taught to answer with sarcasm under.
pub(super) const RULE: &str = "Be sarcastic and playful with me.";

// Words a rule about sarcasm starts one of its words with, and words that make it a rule against sarcasm.
const ABOUT: [&str; 5] = ["sarcas", "tease", "teasing", "roast", "cheek"];
const AGAINST: [&str; 10] = ["no", "not", "stop", "never", "drop", "less", "without", "quit", "avoid", "enough"];

/// Whether a rule is about sarcasm, and if so whether it asks for it.
fn asks_for(rule: &str) -> Option<bool> {
    let lower = rule.to_lowercase();
    let words: Vec<&str> = lower.split(|c: char| !c.is_alphanumeric() && c != '\'' && c != '’').filter(|w| !w.is_empty()).collect();
    words
        .iter()
        .any(|word| ABOUT.iter().any(|about| word.starts_with(about)))
        .then(|| !words.iter().any(|word| AGAINST.contains(word) || word.ends_with("n't") || word.ends_with("n’t")))
}

/// The rules about sarcasm still on at `now`, oldest first, with whether each asks for it.
fn rules(store: &Store, now: i64) -> Result<Vec<(i64, bool)>> {
    let mut found: Vec<(i64, bool)> =
        store.current_facts("preference", now)?.into_iter().filter_map(|(id, text, ..)| Some((id, asks_for(&text)?))).collect();
    found.sort_unstable();
    Ok(found)
}

/// On when the newest rule about sarcasm asks for it.
pub(super) fn is_on(store: &Store, now: i64) -> Result<bool> {
    Ok(rules(store, now)?.last().is_some_and(|&(_, asks)| asks))
}

/// Keeps `RULE` in place of any rule against sarcasm, or forgets every rule about it.
pub(super) async fn switch(store: &Store, llama: &Client, embedder: &str, on: bool) -> Result<()> {
    let now = Timestamp::now().as_second();
    if on == is_on(store, now)? {
        return Ok(());
    }
    if on {
        let vector = upkeep::rule_vector(store, llama, embedder, RULE).await?;
        turn_on(store, &vector, now)?;
        recall::note_embedder(store, embedder)
    } else {
        turn_off(store, now)
    }
}

// Kept once the switch's rule is forgotten, so it's forgotten only the once.
const SWITCH_GONE: &str = "sarcasm.switch_gone";

/// Forgets the rule Settings' switch kept, once: the switch left Settings until sarcasm stops joking at people who are
/// hurting (SARCASM.md), so nobody keeps a rule they can't see. Whether one was forgotten.
pub(super) fn forget_switch_once(store: &Store, now: i64) -> Result<bool> {
    if store.setting(SWITCH_GONE)?.is_some() {
        return Ok(false);
    }
    let kept: Vec<i64> =
        store.current_facts("preference", now)?.into_iter().filter(|(_, text, ..)| text == RULE).map(|(id, ..)| id).collect();
    kept.iter().try_for_each(|&id| store.forget(MemoryId::Fact(id)).map(drop))?;
    store.set_setting(SWITCH_GONE, "yes")?;
    Ok(!kept.is_empty())
}

fn turn_on(store: &Store, vector: &[f32], now: i64) -> Result<()> {
    let older = rules(store, now)?;
    store.atomically(|| {
        let rule = store.add_set_rule(RULE, now, vector)?;
        older.iter().try_for_each(|&(id, _)| store.replace_fact(id, rule))
    })
}

fn turn_off(store: &Store, now: i64) -> Result<()> {
    // Each forget is its own transaction; SQLite can't nest them.
    rules(store, now)?.into_iter().try_for_each(|(id, _)| store.forget(MemoryId::Fact(id)).map(drop))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rules_about_sarcasm_are_told_from_the_rest() {
        for rule in
            [RULE, "Use dry sarcasm when talking to me.", "Tease me; I like a bit of sarcasm.", "Roast me a bit when I say silly things."]
        {
            assert_eq!(asks_for(rule), Some(true), "{rule}");
        }
        for rule in ["Stop being sarcastic.", "No more sarcasm.", "Don't tease me.", "Drop the sarcasm.", "Be nice to me, no more sarcasm."]
        {
            assert_eq!(asks_for(rule), Some(false), "{rule}");
        }
        for rule in ["Keep answers short.", "Don't call me Sam.", "Use a teaspoon in recipes."] {
            assert_eq!(asks_for(rule), None, "{rule}");
        }
    }

    #[test]
    fn the_switch_keeps_the_rule_and_removes_it() {
        let store = Store::in_memory().unwrap();
        let talk = store.start_conversation(0).unwrap();
        store.add_fact("preference", "Keep answers short.", "keep it short", talk, 1, &[1.0, 0.0]).unwrap();
        assert!(!is_on(&store, 10).unwrap());

        turn_on(&store, &[0.0, 1.0], 10).unwrap();
        assert!(is_on(&store, 11).unwrap());
        assert_eq!(store.preferences_at(10, 11).unwrap(), ["Keep answers short.", RULE]);

        // Said aloud, a rule against it replaces it, as keeping a rule does, and the switch shows off.
        let stop = store.add_fact("preference", "Stop being sarcastic.", "stop being sarcastic", talk, 20, &[0.0, 1.0]).unwrap();
        store.replace_fact(rules(&store, 21).unwrap()[0].0, stop).unwrap();
        assert!(!is_on(&store, 21).unwrap());

        // On again from Settings, its rule takes the spoken one's place rather than sitting beside it.
        turn_on(&store, &[0.0, 1.0], 30).unwrap();
        assert!(is_on(&store, 31).unwrap());
        assert_eq!(store.preferences_at(10, 31).unwrap(), ["Keep answers short.", RULE]);

        turn_off(&store, 40).unwrap();
        assert!(!is_on(&store, 41).unwrap());
        assert_eq!(store.preferences_at(10, 41).unwrap(), ["Keep answers short."]);
    }

    #[test]
    fn the_switch_rule_is_forgotten_once_and_a_spoken_one_stays() {
        let store = Store::in_memory().unwrap();
        let talk = store.start_conversation(0).unwrap();
        turn_on(&store, &[0.0, 1.0], 1).unwrap();
        assert!(forget_switch_once(&store, 2).unwrap());
        assert!(!is_on(&store, 3).unwrap());

        store.add_fact("preference", "Tease me more.", "tease me more, I can take it", talk, 4, &[0.0, 1.0]).unwrap();
        assert!(!forget_switch_once(&store, 5).unwrap());
        assert!(is_on(&store, 6).unwrap());
    }

    #[test]
    fn a_sarcasm_rule_said_aloud_shows_on_the_switch_and_switching_off_forgets_it() {
        let store = Store::in_memory().unwrap();
        let talk = store.start_conversation(0).unwrap();
        store.add_fact("preference", "Tease me more.", "tease me more, I can take it", talk, 1, &[0.0, 1.0]).unwrap();
        assert!(is_on(&store, 2).unwrap());
        turn_off(&store, 3).unwrap();
        assert!(!is_on(&store, 4).unwrap());
        assert!(store.preferences_at(10, 4).unwrap().is_empty());
    }
}
