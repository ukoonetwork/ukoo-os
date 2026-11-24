//! Whether two pieces of text say the same thing, for memories and for what Fren has already said, and the phrases that
//! ask something of it, found in what's said.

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

/// The sounds people make while they look for the next word: a line ending on one isn't finished, and one said alone
/// isn't a turn.
pub const HESITATIONS: &[&str] = &["uh", "um", "uhm", "er", "erm", "ehm", "öhm"];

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

/// A word as said: as written, in lower case, and whether a comma, a full stop or the like came straight after it.
pub struct Word {
    pub text: String,
    pub lower: String,
    pub ends_clause: bool,
}

/// What's said as words, without the punctuation around each.
pub fn words(text: &str) -> Vec<Word> {
    text.split_whitespace()
        .filter_map(|chunk| {
            let word = chunk.trim_matches(|c: char| !c.is_alphanumeric());
            let ends_clause = chunk.trim_end_matches(['"', '\'', ')', '\u{201d}']).ends_with([',', '.', ';', ':', '!', '?']);
            (!word.is_empty()).then(|| Word { text: word.to_string(), lower: word.to_lowercase().replace('\u{2019}', "'"), ends_clause })
        })
        .collect()
}

/// The words in lower case with a space before and after each, for finding a phrase as whole words.
fn spaced(words: &[Word]) -> String {
    format!(" {} ", words.iter().map(|word| word.lower.as_str()).collect::<Vec<_>>().join(" "))
}

/// A phrase as written, and as speech recognition also writes it: "there's" and "what's" spelled out, or without the
/// apostrophe.
fn forms(phrase: &str) -> Vec<String> {
    let mut forms = vec![phrase.to_string()];
    for form in
        [phrase.replace("there's", "there is").replace("what's", "what is"), phrase.replace("there's", "theres").replace("what's", "whats")]
    {
        if !forms.contains(&form) {
            forms.push(form);
        }
    }
    forms
}

/// Whether the words hold one of `phrases`, in any of its forms, as whole words.
pub fn holds_any(words: &[Word], phrases: &[&str]) -> bool {
    let spaced = spaced(words);
    phrases.iter().flat_map(|phrase| forms(phrase)).any(|phrase| spaced.contains(&format!(" {phrase} ")))
}

/// The words after the earliest of `phrases` (the longest of those starting there), up to the end of the clause, a word
/// in `ends`, or `most` words. None when no phrase is there; empty when the phrase ends its clause: "Look it up."
pub fn after(words: &[Word], phrases: &[&str], ends: &[&str], most: usize) -> Option<String> {
    let (_, next) = phrase_at(words, phrases)?;
    Some(topic_from(words, next, ends, most))
}

/// Like `after`, for a phrase said as a request: at the start of what's said or of a clause, or straight after one of
/// `leads` ("can you", "please"). "Find out when the bus comes" asks; "I'll find out tomorrow" doesn't.
pub fn asked_after(words: &[Word], phrases: &[&str], leads: &[&str], ends: &[&str], most: usize) -> Option<String> {
    let (first, next) = phrase_at(words, phrases)?;
    let asks = first == 0 || words[first - 1].ends_clause || leads.contains(&words[first - 1].lower.as_str());
    asks.then(|| topic_from(words, next, ends, most))
}

/// Where the earliest of `phrases` is in the words, the longest of those starting there ("stop following the news on",
/// not "stop following"): the index of its first word, and of the word after it.
fn phrase_at(words: &[Word], phrases: &[&str]) -> Option<(usize, usize)> {
    let spaced = spaced(words);
    let (at, phrase) = phrases
        .iter()
        .flat_map(|phrase| forms(phrase))
        .filter_map(|phrase| spaced.find(&format!(" {phrase} ")).map(|at| (at, phrase)))
        .min_by_key(|(at, phrase)| (*at, std::cmp::Reverse(phrase.len())))?;
    // The spaced text holds one space before each word, so counting them gives where the phrase starts and ends.
    let first = spaced[..at + 1].matches(' ').count() - 1;
    let next = spaced[..at + 1 + phrase.len()].matches(' ').count();
    Some((first, next))
}

/// The words from `next` up to the end of the clause, a word in `ends`, or `most` words: none when the phrase before
/// them ended its clause.
fn topic_from(words: &[Word], next: usize, ends: &[&str], most: usize) -> String {
    if words[next - 1].ends_clause {
        return String::new();
    }
    let mut topic: Vec<&str> = Vec::new();
    for word in &words[next.min(words.len())..] {
        if ends.contains(&word.lower.as_str()) || topic.len() == most {
            break;
        }
        topic.push(&word.text);
        if word.ends_clause {
            break;
        }
    }
    topic.join(" ")
}

/// The first `most` bytes of `text`, cut where a character starts.
pub fn cut(text: &str, most: usize) -> String {
    let mut end = most.min(text.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_string()
}

/// Whether `said` holds one of `phrases` as whole words, whatever the case and punctuation: "the time", not "overtime".
pub fn says_any(said: &str, phrases: &[&str]) -> bool {
    let words: Vec<String> = said
        .to_lowercase()
        .replace('\u{2019}', "'")
        .split(|c: char| !(c.is_alphanumeric() || c == '\''))
        .filter(|word| !word.is_empty())
        .map(str::to_string)
        .collect();
    let lower = format!(" {} ", words.join(" "));
    phrases.iter().any(|phrase| lower.contains(&format!(" {phrase} ")))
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
