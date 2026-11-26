//! The name someone meant when Fren's hearing wrote another: a lookup of "Elon Mox" comes back with pages on Elon Musk,
//! and none of them has a "Mox". Sound alone can't tell (the two are 0.62 alike, under a taught word's bar), so the swap
//! rests on what was found: the word heard is in none of it, and the name meant is in several things found, shares a
//! word with the one heard and sounds near it. Only the line is put right; nothing is taught, since nobody said so.

use std::collections::BTreeSet;

use crate::lookup::Found;
use crate::words::{close, typed_names};

/// How alike the name heard and the name found must sound: under a taught word's bar, since what was found backs it.
const SOUNDS_NEAR: f64 = 0.6;
/// How many of the things found must have the name: one page can be about anyone.
const FOUND_IN: usize = 2;

/// A line with the names they meant put in.
#[derive(Debug, PartialEq)]
pub struct Meant {
    pub line: String,
    /// Each name as it was heard, and the name it became.
    pub names: Vec<(String, String)>,
}

/// `line` with each name of two or three words that `found` shows was misheard put right, or None when there is none.
pub fn meant(line: &str, found: &Found, everyday: &dyn Fn(&str) -> bool) -> Option<Meant> {
    let things = found.texts();
    let texts: Vec<Vec<&str>> = things.iter().map(|text| words(text)).collect();
    let has: Vec<BTreeSet<String>> = texts.iter().map(|text| text.iter().map(|word| word.to_lowercase()).collect()).collect();
    let mut right = line.to_string();
    let mut names = Vec::new();
    for heard in typed_names(line, everyday) {
        if let Some(name) = found_for(&heard, &texts, &has)
            && right.contains(&heard)
        {
            right = right.replace(&heard, &name);
            names.push((heard, name));
        }
    }
    (!names.is_empty()).then_some(Meant { line: right, names })
}

/// The name in enough of `texts` that `heard` was heard for, as the first of them writes it: the one in the most, then
/// the one that sounds most like it.
fn found_for(heard: &str, texts: &[Vec<&str>], has: &[BTreeSet<String>]) -> Option<String> {
    let heard_words: Vec<&str> = heard.split_whitespace().collect();
    if heard_words.len() < 2 {
        return None;
    }
    let nowhere: Vec<bool> = heard_words.iter().map(|word| !has.iter().any(|text| text.contains(&word.to_lowercase()))).collect();
    // Written form, how alike it sounds, and the texts it's in.
    let mut near: Vec<(String, f64, BTreeSet<usize>)> = Vec::new();
    for (at, text) in texts.iter().enumerate() {
        for run in text.windows(heard_words.len()) {
            let same: Vec<bool> = heard_words.iter().zip(run).map(|(heard, word)| heard.eq_ignore_ascii_case(word)).collect();
            let a_name = run.iter().zip(&same).all(|(word, same)| *same || written_as_a_name(word));
            let only_unheard_differ = same.iter().zip(&nowhere).all(|(same, nowhere)| *same || *nowhere);
            if !a_name || !only_unheard_differ || !same.contains(&true) || !same.contains(&false) {
                continue;
            }
            let name = run.join(" ");
            match near.iter_mut().find(|(known, ..)| known.eq_ignore_ascii_case(&name)) {
                Some((.., found_in)) => {
                    found_in.insert(at);
                }
                None => {
                    let alike = close(heard, &name);
                    if alike >= SOUNDS_NEAR {
                        near.push((name, alike, BTreeSet::from([at])));
                    }
                }
            }
        }
    }
    near.into_iter()
        .filter(|(.., found_in)| found_in.len() >= FOUND_IN)
        .max_by(|a, b| a.2.len().cmp(&b.2.len()).then(a.1.total_cmp(&b.1)))
        .map(|(name, ..)| name)
}

/// A capital first, and not all capitals: a headline in capitals says nothing of how a name is written.
fn written_as_a_name(word: &str) -> bool {
    word.chars().next().is_some_and(char::is_uppercase) && word.chars().skip(1).any(char::is_lowercase)
}

fn words(text: &str) -> Vec<&str> {
    text.split(|c: char| !c.is_alphanumeric()).filter(|word| !word.is_empty()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lookup::Headline;

    fn everyday(word: &str) -> bool {
        ["what", "was", "the", "latest", "news", "about", "is", "guilty", "tell", "me", "and", "elon", "mox", "musk", "sam"].contains(&word)
    }

    fn found(titles: &[&str]) -> Found {
        let news = titles
            .iter()
            .map(|title| Headline {
                title: title.to_string(),
                source: "Example News".into(),
                day: String::new(),
                summary: String::new(),
                link: String::new(),
            })
            .collect();
        Found { page: None, news, web: Vec::new() }
    }

    fn musk() -> Found {
        found(&["Elon Musk faces lawsuit over AI deepfakes", "Judge sets a date in Elon Musk's case", "Markets shrug at the news"])
    }

    #[test]
    fn a_name_the_lookup_found_instead_is_put_in() {
        let fixed = meant("What was the latest news about Elon Mox?", &musk(), &everyday).unwrap();
        assert_eq!(fixed.line, "What was the latest news about Elon Musk?");
        assert_eq!(fixed.names, [("Elon Mox".to_string(), "Elon Musk".to_string())]);
        let fixed = meant("Tell me about Sam Oldman.", &found(&["Sam Altman returns", "What Sam Altman said"]), &everyday).unwrap();
        assert_eq!(fixed.line, "Tell me about Sam Altman.");
    }

    #[test]
    fn a_name_that_was_found_stays() {
        assert_eq!(meant("What was the latest news about Elon Musk?", &musk(), &everyday), None);
        let both = found(&["Elon Mox, the card game, sells out", "Elon Musk plays Elon Mox", "Elon Musk on the game"]);
        assert_eq!(meant("What was the latest news about Elon Mox?", &both, &everyday), None, "a real name, in what was found");
    }

    #[test]
    fn one_page_isnt_enough() {
        let one = found(&["Elon Musk faces lawsuit", "Markets shrug at the news"]);
        assert_eq!(meant("What was the latest news about Elon Mox?", &one, &everyday), None);
        let twice = found(&["Elon Musk faces lawsuit, Elon Musk says", "Markets shrug at the news"]);
        assert_eq!(meant("What was the latest news about Elon Mox?", &twice, &everyday), None, "twice on one page is one page");
    }

    #[test]
    fn a_name_that_only_shares_a_word_stays() {
        let obama = found(&["Michelle Obama's new book", "Michelle Obama on tour"]);
        assert_eq!(meant("Tell me about Barack Obama.", &obama, &everyday), None, "nothing alike in sound");
        let reeve = found(&["Elon Reeve Musk was born", "The Elon Reeve story"]);
        assert_eq!(meant("Tell me about Elon Mox.", &reeve, &everyday), None);
    }

    #[test]
    fn single_words_and_everyday_words_stay() {
        assert_eq!(meant("Is Mox guilty?", &musk(), &everyday), None, "one word has nothing found to lean on");
        let lower = found(&["the latest musk perfumes", "why musk perfumes sell"]);
        assert_eq!(meant("Tell me about Elon Mox.", &lower, &everyday), None, "not written as a name");
        let loud = found(&["ELON MUSK SUED", "ELON MUSK LOSES"]);
        assert_eq!(meant("Tell me about Elon Mox.", &loud, &everyday), None, "capitals don't say how it's written");
    }
}
