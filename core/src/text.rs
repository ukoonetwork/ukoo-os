//! Whether two pieces of text say the same thing, for memories and for what Fren has already said.

use std::collections::HashSet;

// Words that say nothing about what a memory is about, left out when two are compared.
const FILLER: &[&str] = &[
    "person",
    "fren",
    // Its name before 13 Nov, in older memories.
    "pebble",
    "they",
    "their",
    "them",
    "this",
    "that",
    "with",
    "from",
    "about",
    "also",
    "have",
    "been",
    "were",
    "what",
    "when",
    "which",
    "said",
    "talked",
    "mentioned",
    "discussed",
];
// Short words that say nothing about what a memory is about, beside FILLER, for pieces too short for `same`.
const SMALL: &[&str] = &[
    "the", "and", "for", "are", "was", "has", "had", "not", "but", "you", "she", "him", "her", "his", "its", "our", "who", "how", "why",
    "did", "got", "too", "can", "all", "any", "now", "told", "noted", "asked",
];

/// Whether two pieces say the same: at least three words in common, most of the shorter one's. A fact and the summary
/// sentence it came from are seldom word for word ("likes beans, chapati…", "listed … beans, chapati…").
pub fn same(a: &str, b: &str) -> bool {
    let words = |text: &str| -> HashSet<String> {
        text.split(|c: char| !c.is_alphanumeric() && c != '\'')
            .map(str::to_lowercase)
            .filter(|word| word.len() >= 4 && !FILLER.contains(&word.as_str()))
            .collect()
    };
    let (a, b) = (words(a), words(b));
    let shared = a.intersection(&b).count();
    shared >= 3 && shared * 2 >= a.len().min(b.len())
}

/// Whether every word that says what `piece` is about is already in `given`. A short fact and the summary sentence it
/// came from ("The zip on the red tent is broken") share too few long words for `same`, and filled both of a message's
/// places on 10 Nov.
pub fn adds_nothing(piece: &str, given: &str) -> bool {
    let words = |text: &str| -> HashSet<String> {
        text.split(|c: char| !c.is_alphanumeric() && c != '\'')
            .map(str::to_lowercase)
            .filter(|word| {
                (word.len() >= 3 || word.chars().any(|c| c.is_ascii_digit()))
                    && !FILLER.contains(&word.as_str())
                    && !SMALL.contains(&word.as_str())
            })
            .collect()
    };
    let piece = words(piece);
    !piece.is_empty() && piece.is_subset(&words(given))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fact_and_its_summary_sentence_are_the_same() {
        assert!(same(
            "The person likes beans, chapati, rice, and beef",
            "The person listed their preferences as beans, chapati, rice, and beef"
        ));
        assert!(same(
            "The person works at Surrey and is dealing with a client's inquiries about APIs",
            "The person talked about feeling overwhelmed with work at Surrey and a client's inquiries about APIs"
        ));
        assert!(!same(
            "The person also mentioned receiving a visa response and considering attending DevCon in India",
            "Told jokes, explained a Sherlock Holmes story, and discussed visa and DevCon plans"
        ));
        assert!(!same(
            "Amara is working on the mind and brain for the drones",
            "Amara has been building a solar water pump since February"
        ));
    }

    #[test]
    fn a_piece_with_nothing_new_adds_nothing() {
        assert!(adds_nothing("They told Fren the zip on the red tent is broken.", "The zip on the red tent is broken"));
        assert!(!adds_nothing("The blue tent is broken", "The red tent is broken"));
        assert!(!adds_nothing("The demo moved to 13 November", "The demo moved to 12 November"));
        assert!(!adds_nothing("Baraka loves pilau but hates rice", "Baraka loves pilau"));
    }
}
