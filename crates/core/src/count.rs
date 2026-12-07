//! A count they ask for ("Give me three ideas"), and the note that holds the reply to it. With "keep your answers short"
//! kept, UFren 0.3 gave two dinner ideas of three, then one breakfast idea when the ask was redone (3 Dec).

use crate::library::asks::number;
use crate::steps::NUMBERS;
use crate::text::{self, Word};

// Words right before a count that ask Fren for that many things.
const ASKING: &[&[&str]] = &[
    &["give", "me"],
    &["give", "us"],
    &["tell", "me"],
    &["list"],
    &["list", "of"],
    &["name"],
    &["suggest"],
    &["recommend"],
    &["share"],
    &["think", "of"],
    &["come", "up", "with"],
    &["what", "are"],
    &["what're"],
    &["top"],
    &["pick"],
    &["brainstorm"],
];
// What a count of time, money or measure is in, or a sum: "Give me two minutes" asks for time, not two things.
const UNITS: &[&str] = &[
    "second",
    "seconds",
    "minute",
    "minutes",
    "min",
    "mins",
    "hour",
    "hours",
    "day",
    "days",
    "week",
    "weeks",
    "month",
    "months",
    "year",
    "years",
    "dollars",
    "bucks",
    "pounds",
    "euros",
    "shillings",
    "naira",
    "rand",
    "cents",
    "percent",
    "kilos",
    "km",
    "miles",
    "metres",
    "meters",
    "plus",
    "minus",
    "times",
    "divided",
];
// A count only roughly: "two or three", "two to three".
const ROUGHLY: &[&str] = &["or", "to"];
// Counts a spoken reply can give in full.
const MOST: usize = 10;

/// How many things `said` asks Fren for, when it names a count right after the ask: "Give me three ideas for dinner",
/// "Can you list 5 reasons?". None for a count of anything else ("in ten minutes", "my three kids", "the three little
/// pigs"), or only a rough one.
pub fn asked_for(said: &str) -> Option<usize> {
    let words = text::words(said);
    (1..words.len()).find_map(|at| {
        let asked = ASKING.iter().any(|ask| at >= ask.len() && (0..ask.len()).all(|i| words[at - ask.len() + i].lower == ask[i]));
        let count = number(&words[at].lower).filter(|n| (2..=MOST).contains(n))?;
        let next = words.get(at + 1).filter(|_| !words[at].ends_clause).map(|word: &Word| word.lower.as_str())?;
        (asked && !UNITS.contains(&next) && !ROUGHLY.contains(&next)).then_some(count)
    })
}

/// The count an ask redone with a correction holds: the correction's own, or the ask's while the correction names no
/// number ("Actually, I meant two" leaves "three ideas" behind).
pub fn kept_in(redone: &str, correction: &str) -> Option<usize> {
    let names_one = text::words(correction).iter().any(|word| number(&word.lower).is_some());
    asked_for(correction).or_else(|| if names_one { None } else { asked_for(redone) })
}

/// The note under an ask for `count` things, in place of a question back, so neither that nor a rule for short answers
/// cuts the list. Contract v2.52.
pub fn note(count: usize) -> String {
    match count {
        2 => "(They asked for two: give them both.)".to_string(),
        n => {
            let named = NUMBERS.get(n - 1).map_or_else(|| n.to_string(), |named| named.to_string());
            format!("(They asked for {named}: give them all {named}.)")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_a_count_asked_for() {
        assert_eq!(asked_for("Give me three ideas for dinner tonight."), Some(3));
        assert_eq!(asked_for("Give me three ideas for dinner tonight. Actually, I meant ideas for breakfast."), Some(3));
        assert_eq!(asked_for("Can you list 5 reasons to learn Rust?"), Some(5));
        assert_eq!(asked_for("Name two countries that border Kenya."), Some(2));
        assert_eq!(asked_for("What are your top ten films?"), Some(10));
        assert_eq!(asked_for("Okay Fren, tell me four quick jokes."), Some(4));
        for none in [
            "Remind me to drink water in ten minutes.",
            "Give me two minutes.",
            "Give me five!",
            "My three kids are asleep.",
            "Tell me about the three little pigs.",
            "Give me two or three ideas.",
            "Give me one idea.",
            "Give me 50 names.",
            "I had three meetings today.",
            "What are two plus two?",
        ] {
            assert_eq!(asked_for(none), None, "{none}");
        }
    }

    #[test]
    fn a_redone_ask_keeps_its_count_unless_the_correction_names_one() {
        let redone = |correction: &str| kept_in(&format!("Give me three ideas for dinner tonight. {correction}"), correction);
        assert_eq!(redone("Actually, I meant ideas for breakfast."), Some(3));
        assert_eq!(redone("Actually, I meant two."), None);
        assert_eq!(redone("No, I mean give me five ideas."), Some(5));
    }

    #[test]
    fn the_note_names_the_count() {
        assert_eq!(note(3), "(They asked for three: give them all three.)");
        assert_eq!(note(2), "(They asked for two: give them both.)");
        assert_eq!(note(10), "(They asked for ten: give them all ten.)");
    }
}
