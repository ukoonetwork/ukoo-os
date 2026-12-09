//! Smaller steps for one step of a plan, when they want more guidance with it: which step their words mean, and the note
//! under them. A step stays one line until they ask.

use crate::steps::{NUMBERS, ORDINALS};
use crate::text::{self, Word};

/// How the note under an ask for smaller steps starts.
pub const SMALLER: &str = "(They want smaller steps for";

/// The note under their words when they want smaller steps for `step`: in one paragraph, as a plan's steps, so the small
/// Mind doesn't stop before the list.
pub fn note(step: &str) -> String {
    format!(
        "{SMALLER} \"{step}\". Write three to five now, in this reply, as one paragraph with no line breaks, numbered 1., 2. and \
         so on, each one short thing to do, the first the very first thing they'd do. Before them, a few words at most.)"
    )
}

// Words that ask for more guidance with something.
const GUIDANCE: &[&str] = &[
    "how do i",
    "how do we",
    "how should i",
    "how can i",
    "how would i",
    "how to",
    "where do i start",
    "what do i do",
    "break",
    "smaller steps",
    "stuck",
    "help me with",
    "help with",
    "more detail",
    "more details",
    "in detail",
    "ideas",
    "guide me",
    "walk me through",
    "show me how",
    "explain",
    "tips",
    "go deeper",
];

// The step after the last one done: "how do I start the next one?"
const NEXT: &[&str] = &["the next one", "the next step", "the next thing", "this one", "this step"];

// Words after a count that make it a step's: "the second one", "the third step".
const COUNTED: &[&str] = &["one", "step", "thing", "part", "item"];

// Words that say nothing of which step they mean.
const FILLER: &[&str] = &[
    "that", "this", "with", "what", "when", "where", "step", "steps", "smaller", "break", "down", "help", "more", "detail", "details",
    "ideas", "stuck", "explain", "guide", "through", "start", "about", "should", "would", "could", "there", "their", "them", "then",
    "just", "really", "know", "want", "need", "your", "mine",
];

/// Which of a plan's `steps` their words want more guidance with, numbered from 1, given the `next` one to do: "how do I
/// do the second one?", "break step 3 down", "I'm stuck on the songs one", "how do I start the next one?". None when they
/// ask nothing of a step.
pub fn asked(said: &str, steps: &[String], next: Option<usize>) -> Option<usize> {
    let words = text::words(said);
    if !text::holds_any(&words, GUIDANCE) {
        return None;
    }
    counted(&words)
        .or_else(|| text::holds_any(&words, NEXT).then_some(next).flatten())
        .or_else(|| named(&words, steps))
        .filter(|step| (1..=steps.len()).contains(step))
}

/// A step by its number: "step 3", "step three", "number 2", "the third one", "the second", "3rd".
fn counted(words: &[Word]) -> Option<usize> {
    let count =
        |word: &str| -> Option<usize> { word.parse().ok().or_else(|| NUMBERS.iter().position(|named| *named == word).map(|at| at + 1)) };
    words.iter().enumerate().find_map(|(at, word)| {
        let before = at.checked_sub(1).map(|i| words[i].lower.as_str());
        let after = words.get(at + 1).map(|next| next.lower.as_str());
        let ordinal = ORDINALS.iter().position(|ordinal| *ordinal == word.lower).map(|n| n + 1);
        let suffixed = ["st", "nd", "rd", "th"].iter().find_map(|end| word.lower.strip_suffix(end)).and_then(|n| n.parse().ok());
        match (ordinal.or(suffixed), before) {
            (Some(n), _) if after.is_some_and(|next| COUNTED.contains(&next)) || before == Some("the") => Some(n),
            _ if matches!(before, Some("step" | "number")) => count(&word.lower),
            _ => None,
        }
    })
}

/// A step by its words: the one that shares the most words of four letters or more with theirs, two at least, or one
/// that long words make plain ("the arpeggios one").
fn named(words: &[Word], steps: &[String]) -> Option<usize> {
    let telling = |word: &str| word.len() >= 4 && !FILLER.contains(&word);
    let theirs: Vec<&str> = words.iter().map(|word| word.lower.as_str()).filter(|word| telling(word)).collect();
    let scores: Vec<usize> = steps
        .iter()
        .map(|step| {
            let own: Vec<String> = text::words(step).into_iter().map(|word| word.lower).collect();
            theirs.iter().filter(|word| own.iter().any(|w| w == *word)).map(|word| if word.len() >= 7 { 2 } else { 1 }).sum()
        })
        .collect();
    let best = *scores.iter().max()?;
    (best >= 2 && scores.iter().filter(|&&score| score == best).count() == 1)
        .then(|| scores.iter().position(|&score| score == best).map(|at| at + 1))
        .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn guitar() -> Vec<String> {
        [
            "Buy a basic guitar and learn the names of the strings and frets.",
            "Practice playing simple chords like C, G, and D for 15 minutes daily.",
            "Learn a few basic songs using those chords by month one.",
            "Practice scales and arpeggios to improve finger strength.",
            "Join a local music class or online course to get feedback.",
        ]
        .map(String::from)
        .to_vec()
    }

    #[test]
    fn the_step_they_want_guidance_with_is_found() {
        let steps = guitar();
        for (said, step) in [
            ("How do I do the second one?", 2),
            ("I'm stuck on step 3, can you break it down?", 3),
            ("Break down step 2: Practice playing simple chords like C, G, and D.", 2),
            ("Can you walk me through the 4th step?", 4),
            ("How do I start the next one?", 2),
            ("Give me some ideas for the songs, the basic songs one.", 3),
            ("How do I get better at the arpeggios bit?", 4),
            ("Where do I start with step five?", 5),
        ] {
            assert_eq!(asked(said, &steps, Some(2)), Some(step), "{said}");
        }
    }

    #[test]
    fn a_step_talked_about_is_no_ask_for_guidance() {
        let steps = guitar();
        for said in
            ["What was step 3 again?", "I finished the second one.", "How do I do step 9?", "How are you?", "Break it to me gently."]
        {
            assert_eq!(asked(said, &steps, Some(2)), None, "{said}");
        }
    }

    #[test]
    fn the_note_names_the_step() {
        assert!(note("Practice chords daily").starts_with("(They want smaller steps for \"Practice chords daily\". Write three to five"));
        assert!(crate::steps::lays_out(&note("Tune it")));
    }
}
