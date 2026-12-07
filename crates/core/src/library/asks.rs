//! What someone's words ask of the Library (LIBRARY.md, section 12), caught by code: the Mind only words the replies.

use ukoo_protocol::Mode;

use crate::text::{self, Word};

/// A move through the document being read or taught.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Move {
    Next,
    Back,
    /// To page `n`, from 1.
    To(usize),
    /// The part being read again, from its start.
    Again,
    /// The same place, taught or read.
    Switch(Mode),
    /// Teaching: the part explained again, more simply, in more depth, or with an example.
    Simpler,
    Deeper,
    Example,
}

const NEXT: &[&str] = &[
    "next page",
    "turn the page",
    "turn over",
    "skip this page",
    "skip the page",
    "on to the next page",
    "the next page",
    "go to the next page",
    "move on to the next page",
    "carry on to the next page",
    "go on to the next page",
    "skip to the next page",
    "turn to the next page",
];
const BACK: &[&str] =
    &["previous page", "go back", "go back a page", "back a page", "the page before", "the previous page", "one page back"];
const TO_PAGE: &[&str] =
    &["go to page", "turn to page", "jump to page", "skip to page", "open page", "open it at page", "take me to page", "page"];
const AGAIN: &[&str] = &[
    "read that again",
    "read it again",
    "read that part again",
    "say that part again",
    "go over that again",
    "start the part again",
    "from the top of the page",
    "start the page again",
    "read the page again",
    "read that page again",
    "read this page again",
    "read it one more time",
    "repeat",
    "repeat that",
    "repeat it",
    "repeat the page",
    "repeat that page",
    "repeat this page",
    "say that again",
    "say it again",
    "one more time",
];
const TEACH: &[&str] = &[
    "teach me this page",
    "teach me this",
    "teach me it",
    "teach it",
    "teach me",
    "teach it to me",
    "explain this page",
    "explain the page",
    "explain this",
    "explain this to me",
    "explain it to me",
    "go through this page",
    "go through it",
    "walk me through this page",
    "walk me through it",
];
// "Just" is dropped with the words around an ask, so "just read it" is "read it".
const JUST_READ: &[&str] = &[
    "read it",
    "read",
    "read me",
    "read it to me",
    "read it out",
    "read it out loud",
    "read this",
    "read this to me",
    "read this page",
    "read me this",
    "read me this page",
    "read me the page",
    "read the page to me",
    "read it word for word",
    "word for word",
    "read it as it is",
    "read the words",
    "read the page",
];
const SIMPLER: &[&str] = &[
    "say it simpler",
    "say that simpler",
    "simpler",
    "make it simpler",
    "explain it more simply",
    "more simply",
    "in simpler words",
    "in simpler terms",
    "simplify that",
    "simplify it",
    "dumb it down",
    "explain that again",
    "explain it again",
    "explain this again",
];
// Said they didn't follow, whatever comes after: "I did not understand the last page you read".
const LOST: &[&str] = &[
    "i didn't understand",
    "i did not understand",
    "i don't understand",
    "i do not understand",
    "i didn't get it",
    "i did not get it",
    "i don't get it",
];
// How much may follow it and still be about what was just said.
const LOST_TAIL: usize = 6;
const DEEPER: &[&str] = &["more detail", "more details", "in more detail", "go deeper", "explain more", "in more depth", "deeper"];
const EXAMPLE: &[&str] = &["give me an example", "an example", "example", "example please", "for example", "show me an example"];
// Around a move that don't change it: "okay Fren, next page please".
const BESIDE: &[&str] = &[
    "fren", "friend", "ok", "okay", "alright", "right", "so", "please", "now", "then", "um", "uh", "can", "could", "you", "just", "let's",
    "lets", "and",
];

/// The move the words ask for, said on their own, in any of the forms an ask is said (`text::ask_forms`): "next page",
/// "Frank, go to page 16", "say it simpler", "I did not understand the last page you read".
pub fn moves(said: &str) -> Option<Move> {
    text::ask_forms(said, BESIDE).iter().find_map(|spoken| move_of(spoken))
}

fn move_of(spoken: &str) -> Option<Move> {
    let is = |phrases: &[&str]| phrases.contains(&spoken);
    if is(NEXT) {
        return Some(Move::Next);
    }
    if is(BACK) {
        return Some(Move::Back);
    }
    if let Some(page) = TO_PAGE.iter().find_map(|lead| spoken.strip_prefix(&format!("{lead} ")).and_then(number)) {
        return Some(Move::To(page));
    }
    let lost = LOST.iter().any(|lost| {
        spoken
            .strip_prefix(lost)
            .is_some_and(|rest| rest.is_empty() || (rest.starts_with(' ') && rest.split_whitespace().count() <= LOST_TAIL))
    });
    if lost {
        return Some(Move::Simpler);
    }
    [
        (AGAIN, Move::Again),
        (TEACH, Move::Switch(Mode::Teach)),
        (JUST_READ, Move::Switch(Mode::Read)),
        (SIMPLER, Move::Simpler),
        (DEEPER, Move::Deeper),
        (EXAMPLE, Move::Example),
    ]
    .into_iter()
    .find_map(|(phrases, ask)| is(phrases).then_some(ask))
}

const CLOSE: &[&str] = &[
    "close the book",
    "close the document",
    "close the file",
    "close it",
    "close this",
    "close this book",
    "close this document",
    "close my notes",
    "close the notes",
    "close the library",
    "i'm done with it",
    "i'm done with this",
    "i'm done with the book",
    "i'm done with this book",
    "we're done with it",
    "we're done with this",
    "put it away",
    "put the book away",
];

/// Whether the words, on their own, close the document open: "close the book", "I'm done with it".
pub fn closes(said: &str) -> bool {
    text::ask_forms(said, BESIDE).iter().any(|spoken| CLOSE.contains(&spoken.as_str()))
}

const ADD_FILE: &[&str] = &[
    "add a file",
    "add a document",
    "add a pdf",
    "add a book",
    "add a file to the library",
    "add a document to the library",
    "upload a file",
    "upload a document",
    "upload a pdf",
];

/// Whether the words, on their own, ask to add a file: Fren can't pick one, so it says how.
pub fn adds_a_file(said: &str) -> bool {
    text::ask_forms(said, BESIDE).iter().any(|spoken| ADD_FILE.contains(&spoken.as_str()))
}

/// Whether a line asks something, by its question mark or by how it starts: what goes with a document's parts.
pub fn question(said: &str) -> bool {
    said.trim_end().ends_with('?') || crate::manners::asks(said)
}

/// The words in lower case without punctuation, and without the words around an ask that don't change it.
fn core(said: &str) -> Vec<String> {
    let all: Vec<String> = text::words(said).into_iter().map(|word| word.lower).collect();
    let start = all.iter().position(|word| !BESIDE.contains(&word.as_str())).unwrap_or(all.len());
    let end = all.iter().rposition(|word| !BESIDE.contains(&word.as_str())).map_or(start, |last| last + 1);
    all[start..end.max(start)].to_vec()
}

const UNITS: &[&str] = &[
    "zero",
    "one",
    "two",
    "three",
    "four",
    "five",
    "six",
    "seven",
    "eight",
    "nine",
    "ten",
    "eleven",
    "twelve",
    "thirteen",
    "fourteen",
    "fifteen",
    "sixteen",
    "seventeen",
    "eighteen",
    "nineteen",
];
const TENS: &[&str] = &["", "", "twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety"];

/// A number said in digits or words, up to the thousands: "16", "sixteen", "two hundred and twelve".
pub fn number(said: &str) -> Option<usize> {
    let said = said.trim().trim_end_matches(['.', '?', '!']);
    if let Ok(n) = said.parse() {
        return Some(n);
    }
    let (mut total, mut current, mut any) = (0, 0, false);
    for word in said.split(|c: char| c.is_whitespace() || c == '-') {
        if let Some(unit) = UNITS.iter().position(|unit| *unit == word) {
            current += unit;
        } else if let Some(tens) = TENS.iter().position(|tens| !tens.is_empty() && *tens == word) {
            current += tens * 10;
        } else if word == "hundred" {
            current = current.max(1) * 100;
        } else if word == "thousand" {
            total += current.max(1) * 1000;
            current = 0;
        } else if word == "and" && any {
            continue;
        } else {
            return None;
        }
        any = true;
    }
    any.then_some(total + current)
}

/// A document asked for by name, and how: "read me the mitosis handout", "teach me lecture 4", "open my economics notes".
#[derive(Debug, Clone, PartialEq)]
pub struct Opening {
    pub named: String,
    /// Read or taught; none to only open it.
    pub mode: Option<Mode>,
}

const OPEN: &[(&str, Option<Mode>)] = &[
    ("read me", Some(Mode::Read)),
    ("read out", Some(Mode::Read)),
    ("read", Some(Mode::Read)),
    ("teach me", Some(Mode::Teach)),
    ("go through", Some(Mode::Teach)),
    ("explain", Some(Mode::Teach)),
    ("open up", None),
    ("open", None),
    ("pull up", None),
    ("bring up", None),
    ("show me", None),
];
// Before the ask: "can you please read me…".
const LEADS: &[&str] = &["can", "could", "would", "will", "you", "please", "fren", "friend", "hey", "okay", "ok", "let's", "lets", "now"];
// Before the name, and not part of it.
const ARTICLES: &[&str] = &["my", "the", "our", "that", "this", "a", "some", "from", "in", "of", "to", "me", "us", "out", "aloud"];
// What "read me that" points at is reading aloud's, not the Library's.
const POINTERS: &[&str] = &["it", "that", "this", "them", "on", "again", "more", "page"];

/// What the words ask to open, if they start with an ask and go on to a name. Whether the name is on the shelf is the
/// shelf's to say (`best`).
pub fn opens(said: &str) -> Option<Opening> {
    let words = text::words(said);
    let start = words.iter().position(|word| !LEADS.contains(&word.lower.as_str()))?;
    let rest = &words[start..];
    let (ask, mode) = OPEN.iter().find(|(ask, _)| starts_with(rest, ask))?;
    let after = &rest[ask.split(' ').count()..];
    let named: Vec<&str> = after
        .iter()
        .skip_while(|word| ARTICLES.contains(&word.lower.as_str()))
        .map(|word| word.text.as_str())
        .take_while(|word| !matches!(word.to_lowercase().as_str(), "please" | "aloud"))
        .collect();
    let first = named.first()?.to_lowercase();
    (!POINTERS.contains(&first.as_str())).then(|| Opening { named: named.join(" "), mode: *mode })
}

fn starts_with(words: &[Word], phrase: &str) -> bool {
    let phrase: Vec<&str> = phrase.split(' ').collect();
    words.len() > phrase.len() && words.iter().zip(&phrase).all(|(word, part)| word.lower == *part)
}

// Too common to tell one document from another, or saying how it came rather than which it is: "the documents I just
// uploaded".
const COMMON: &[&str] = &[
    "the", "a", "an", "of", "and", "my", "note", "on", "for", "to", "in", "file", "document", "doc", "pdf", "book", "i", "you", "just",
    "those", "these", "they", "them", "are", "is", "were", "was", "which", "it", "uploaded", "added", "sent", "shared", "dropped", "gave",
];
// Said of a document they gave Fren, so with no name left it means the newest.
const GAVE: &[&str] = &["uploaded", "added", "sent", "shared", "dropped", "gave"];
// Added this close to the newest, documents came together.
const TOGETHER_SECS: i64 = 600;

/// Which of `titles` the name means, if one clearly does: the most of the name's telling words it holds, and more of
/// them than any other.
pub fn best(named: &str, titles: &[&str]) -> Option<usize> {
    match fitting(named, titles).as_slice() {
        [only] => Some(*only),
        _ => None,
    }
}

/// The titles that hold the most of the name's telling words, at least half of them, in shelf order: one when a title
/// clearly fits, more when two or more fit it as well, to be asked about.
pub fn fitting(named: &str, titles: &[&str]) -> Vec<usize> {
    let wanted = telling(named);
    let scores: Vec<usize> = titles
        .iter()
        .map(|title| {
            let has = telling(title);
            wanted.iter().filter(|word| has.iter().any(|own| singular(own) == singular(word) || own.starts_with(word.as_str()))).count()
        })
        .collect();
    let top = scores.iter().copied().max().unwrap_or(0);
    if top == 0 || top * 2 < wanted.len() {
        return Vec::new();
    }
    (0..titles.len()).filter(|&i| scores[i] == top).collect()
}

/// Whether a name with nothing in it to tell documents apart means the ones they just gave Fren: "the file I sent you".
pub fn means_newest(named: &str) -> bool {
    telling(named).is_empty() && text::words(named).iter().any(|word| GAVE.contains(&word.lower.as_str()))
}

/// The documents added together with the newest, from when each was added.
pub fn added_with_newest(added_at: &[i64]) -> Vec<usize> {
    let Some(newest) = added_at.iter().copied().max() else { return Vec::new() };
    (0..added_at.len()).filter(|&i| added_at[i] >= newest - TOGETHER_SECS).collect()
}

fn telling(text: &str) -> Vec<String> {
    text::words(text).into_iter().map(|word| word.lower).filter(|word| !COMMON.contains(&singular(word))).collect()
}

/// "resumes" for "Resume": a plural's last "s" off.
fn singular(word: &str) -> &str {
    match word.strip_suffix('s') {
        Some(stem) if stem.len() > 2 && !stem.ends_with('s') => stem,
        _ => word,
    }
}

/// Something left on the page by voice.
#[derive(Debug, Clone, PartialEq)]
pub enum Leave {
    /// "Note: learn the formula."
    Note(String),
    /// "Keep that as a note": Fren's last answer.
    KeepLast,
    /// "Highlight that": the sentence just read.
    Highlight,
}

// Not "remember that": what they ask Fren to remember is memory's, even with a document open.
const NOTE: &[&str] = &["note that", "note down", "make a note", "add a note", "take a note", "write down", "note"];
const KEEP_LAST: &[&str] = &[
    "keep that as a note",
    "keep it as a note",
    "save that as a note",
    "save it as a note",
    "make that a note",
    "note that",
    "note that down",
    "write that down",
    "save that",
    "keep that",
];
const HIGHLIGHT: &[&str] =
    &["highlight that", "highlight this", "highlight it", "mark that", "mark this", "highlight that sentence", "highlight"];

/// What the words leave on the page, if they ask to.
pub fn leaves(said: &str) -> Option<Leave> {
    let forms = text::ask_forms(said, BESIDE);
    if forms.iter().any(|spoken| HIGHLIGHT.contains(&spoken.as_str())) {
        return Some(Leave::Highlight);
    }
    if forms.iter().any(|spoken| KEEP_LAST.contains(&spoken.as_str())) {
        return Some(Leave::KeepLast);
    }
    let all = text::words(said);
    let start = all.iter().position(|word| !BESIDE.contains(&word.lower.as_str()))?;
    let (lead, _) = NOTE.iter().map(|lead| (lead, ())).find(|(lead, _)| starts_with(&all[start..], lead))?;
    let note: Vec<&str> =
        all[start + lead.split(' ').count()..].iter().map(|word| word.text.as_str()).skip_while(|word| *word == "that").collect();
    // Taken from the words as said, so the note keeps its own punctuation and numbers.
    let from = said.find(note.first()?)?;
    Some(Leave::Note(said[from..].trim().trim_end_matches(['.', '!']).to_string()))
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Study {
    /// A quiz on pages `from` to `to`, or the pages gone through.
    Quiz {
        from: Option<usize>,
        to: Option<usize>,
    },
    Cards,
}

const QUIZ: &[&str] = &["quiz me", "test me", "give me a quiz", "make me a quiz", "ask me questions", "quiz", "a quiz"];
const CARDS: &[&str] = &["cards", "flashcards", "flash cards", "make me flashcards", "make me cards", "drill me", "give me flashcards"];

/// A quiz or cards, if the words ask for them: "quiz me", "quiz me on pages 9 to 14", "flashcards".
pub fn studies(said: &str) -> Option<Study> {
    text::ask_forms(said, BESIDE).iter().find_map(|spoken| study_of(spoken))
}

fn study_of(spoken: &str) -> Option<Study> {
    if CARDS.contains(&spoken) {
        return Some(Study::Cards);
    }
    let lead = QUIZ.iter().filter(|lead| spoken == **lead || spoken.starts_with(&format!("{lead} on "))).max_by_key(|lead| lead.len())?;
    let rest = spoken.strip_prefix(*lead).unwrap_or_default().trim_start_matches(" on").trim();
    if rest.is_empty() {
        return Some(Study::Quiz { from: None, to: None });
    }
    let (from, to) = pages_said(rest)?;
    Some(Study::Quiz { from: Some(from), to: Some(to) })
}

/// "page 4", "pages 9 to 14": the first and last page, in order.
fn pages_said(rest: &str) -> Option<(usize, usize)> {
    let pages = rest.strip_prefix("pages ").or_else(|| rest.strip_prefix("page "))?;
    let (from, to) = match pages.split_once(" to ").or_else(|| pages.split_once(" through ")).or_else(|| pages.split_once(" and ")) {
        Some((from, to)) => (number(from)?, number(to)?),
        None => (number(pages)?, number(pages)?),
    };
    Some((from.min(to), from.max(to)))
}

/// What a summary is asked of.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Summed {
    /// The page open.
    Here,
    Whole,
    /// Pages `from` to `to`, from 1.
    Pages(usize, usize),
}

const SUM_UP: &[&str] = &[
    "summarise",
    "summarize",
    "sum up",
    "give me a summary of",
    "give me a summary",
    "a summary of",
    "summary of",
    "give me the gist of",
    "the gist of",
    "give me the short version of",
];
const HERE: &[&str] = &["", "it", "this", "that", "this page", "the page", "that page", "this one", "it for me", "this page for me"];
const WHOLE: &[&str] = &[
    "the document",
    "this document",
    "the whole document",
    "the book",
    "this book",
    "the whole book",
    "the whole thing",
    "the file",
    "this file",
    "it all",
    "everything",
];

/// A summary, if the words ask for one: "summarise this page", "can you sum up pages 3 to 5?", "sum it up", "give me
/// a summary of the document".
pub fn summarises(said: &str) -> Option<Summed> {
    text::ask_forms(said, BESIDE).iter().find_map(|spoken| summed(spoken))
}

fn summed(spoken: &str) -> Option<Summed> {
    let spoken = spoken.strip_suffix(" for me").unwrap_or(spoken);
    let rest = match spoken.strip_prefix("sum ").and_then(|rest| rest.strip_suffix(" up")) {
        Some(rest) => rest,
        None => {
            let lead =
                SUM_UP.iter().filter(|lead| spoken == **lead || spoken.starts_with(&format!("{lead} "))).max_by_key(|lead| lead.len())?;
            spoken[lead.len()..].trim()
        }
    };
    let rest = rest.strip_prefix("for me ").unwrap_or(rest);
    if HERE.contains(&rest) {
        return Some(Summed::Here);
    }
    if WHOLE.contains(&rest) {
        return Some(Summed::Whole);
    }
    pages_said(rest).map(|(from, to)| Summed::Pages(from, to))
}

const LETTERS: &[&str] = &["a", "b", "c", "d"];

/// Which of a question's `options` the words pick: "the second one", "b", "option c", or an option's own words.
pub fn choice(said: &str, options: &[String]) -> Option<usize> {
    let words = core(said);
    let spoken = words.join(" ");
    let mut picked = spoken.trim_start_matches("it's ").trim_start_matches("its ").trim_start_matches("i think ").to_string();
    for lead in ["the answer is ", "answer ", "option ", "the "] {
        picked = picked.strip_prefix(lead).unwrap_or(&picked).to_string();
    }
    let picked = picked.strip_suffix(" one").unwrap_or(&picked).trim();
    let within = |i: usize| (i < options.len()).then_some(i);
    if let Some(i) = crate::steps::ORDINALS.iter().position(|ordinal| *ordinal == picked) {
        return within(i);
    }
    if let Some(i) = LETTERS.iter().position(|letter| *letter == picked) {
        return within(i);
    }
    if picked == "last" {
        return options.len().checked_sub(1);
    }
    let said_words: Vec<String> = text::words(picked).into_iter().map(|word| word.lower).collect();
    let matching: Vec<usize> = options
        .iter()
        .enumerate()
        .filter(|(_, option)| {
            let own: Vec<String> = text::words(option).into_iter().map(|word| word.lower).collect();
            !own.is_empty() && own == said_words
        })
        .map(|(i, _)| i)
        .collect();
    match matching.as_slice() {
        [only] => Some(*only),
        _ => number(picked)
            .filter(|n| (1..=options.len()).contains(n) && !options.iter().any(|option| option.trim() == picked))
            .map(|n| n - 1),
    }
}

/// A card answered: true for "got it", false for "again"; none for anything else.
pub fn knew(said: &str) -> Option<bool> {
    let spoken = core(said).join(" ");
    match spoken.as_str() {
        "got it" | "i got it" | "i know it" | "i knew it" | "knew it" | "easy" | "yes" | "yep" | "correct" | "next" => Some(true),
        "again" | "i don't know" | "i dont know" | "no" | "nope" | "i forgot" | "forgot" | "not sure" | "show me again" => Some(false),
        _ => None,
    }
}

/// Where a document goes on the shelf.
#[derive(Debug, Clone, PartialEq)]
pub enum Filing {
    Folder(String),
    Tag(String),
}

const FOLDER: &[&str] = &["put this in", "put it in", "move this to", "move it to", "file this under", "file it under", "file this in"];
const TAG: &[&str] = &["tag it as", "tag this as", "tag it", "tag this", "label it", "label this as"];

/// A folder or a tag the words give the open document: "put this in Microeconomics", "tag it exam in June".
pub fn files(said: &str) -> Option<Filing> {
    let all = text::words(said);
    let start = all.iter().position(|word| !BESIDE.contains(&word.lower.as_str()))?;
    let rest = &all[start..];
    let named = |lead: &str| -> Option<String> {
        let after: Vec<&str> = rest[lead.split(' ').count()..]
            .iter()
            .map(|word| word.text.as_str())
            .skip_while(|word| matches!(word.to_lowercase().as_str(), "the" | "my"))
            .take_while(|word| !matches!(word.to_lowercase().as_str(), "please" | "folder"))
            .collect();
        (!after.is_empty()).then(|| after.join(" "))
    };
    if let Some(lead) = FOLDER.iter().filter(|lead| starts_with(rest, lead)).max_by_key(|lead| lead.len()) {
        return named(lead).map(Filing::Folder);
    }
    let lead = TAG.iter().filter(|lead| starts_with(rest, lead)).max_by_key(|lead| lead.len())?;
    named(lead).map(Filing::Tag)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moves_are_caught_said_on_their_own() {
        assert_eq!(moves("Next page."), Some(Move::Next));
        assert_eq!(moves("okay Fren, turn the page please"), Some(Move::Next));
        assert_eq!(moves("go back a page"), Some(Move::Back));
        assert_eq!(moves("Go to page 16."), Some(Move::To(16)));
        assert_eq!(moves("page two hundred and twelve"), Some(Move::To(212)));
        assert_eq!(moves("jump to page sixteen"), Some(Move::To(16)));
        assert_eq!(moves("read that again"), Some(Move::Again));
        assert_eq!(moves("Teach me this page."), Some(Move::Switch(Mode::Teach)));
        assert_eq!(moves("just read it"), Some(Move::Switch(Mode::Read)));
        assert_eq!(moves("Say it simpler."), Some(Move::Simpler));
        assert_eq!(moves("more detail please"), Some(Move::Deeper));
        assert_eq!(moves("Give me an example."), Some(Move::Example));
        assert_eq!(moves("Go back."), Some(Move::Back));
        assert_eq!(moves("Read it to me."), Some(Move::Switch(Mode::Read)));
        assert_eq!(moves("could you read this page"), Some(Move::Switch(Mode::Read)));
        assert_eq!(moves("Explain this."), Some(Move::Switch(Mode::Teach)));
    }

    #[test]
    fn a_document_is_closed_by_words_said_on_their_own() {
        for said in ["Close the book.", "okay Fren, close it", "I'm done with it.", "I\u{2019}m done with this book"] {
            assert!(closes(said), "{said}");
        }
        for said in ["Close the window.", "I'm done with my homework", "close", "when do you close it?"] {
            assert!(!closes(said), "{said}");
        }
    }

    #[test]
    fn adding_a_file_is_asked_for_on_its_own() {
        assert!(adds_a_file("Can you add a file?"));
        assert!(adds_a_file("okay, upload a document please"));
        assert!(!adds_a_file("How do I add a file to my email?"));
    }

    #[test]
    fn questions_and_requests_go_with_a_documents_parts_and_telling_doesnt() {
        for said in ["What's scarcity, in plain terms?", "explain how elasticity works", "Why do prices rise", "Tell me about rent caps."] {
            assert!(question(said), "{said}");
        }
        for said in ["Yeah, that makes sense.", "I find elasticity confusing.", "Okay."] {
            assert!(!question(said), "{said}");
        }
    }

    #[test]
    fn no_everyday_line_moves_a_document() {
        let lines = include_str!("../../../engine/evals/everyday.txt").lines().map(str::trim);
        let caught: Vec<&str> = lines.filter(|line| !line.starts_with('#') && !line.is_empty() && moves(line).is_some()).collect();
        assert!(caught.is_empty(), "everyday talk taken for a move, were a document open: {caught:?}");
    }

    #[test]
    fn moves_are_caught_as_they_were_said_in_lessons() {
        // Lines said in a lesson that went to the Mind instead.
        assert_eq!(moves("Carry on to the next page."), Some(Move::Next));
        assert_eq!(moves("Read that page again."), Some(Move::Again));
        assert_eq!(moves("Repeat the page."), Some(Move::Again));
        assert_eq!(moves("Repeat."), Some(Move::Again));
        assert_eq!(moves("I did not understand the last page you read."), Some(Move::Simpler));
        assert_eq!(moves("Fren, explain that again."), Some(Move::Simpler));
        assert_eq!(moves("Next page, next page."), Some(Move::Next));
        assert_eq!(moves("I didn't understand why my landlord raised the rent so much last year"), None, "too much after it");
    }

    #[test]
    fn words_about_pages_that_ask_for_no_move_are_left_alone() {
        for said in ["What's on the next page?", "The page before was hard.", "page", "go to page", "I'm on page twelve of my notes"] {
            assert_eq!(moves(said), None, "{said}");
        }
    }

    #[test]
    fn numbers_are_read_in_digits_or_words() {
        assert_eq!(number("16"), Some(16));
        assert_eq!(number("twenty-one"), Some(21));
        assert_eq!(number("one hundred and five"), Some(105));
        assert_eq!(number("a thousand"), None);
        assert_eq!(number("two thousand and three"), Some(2003));
        assert_eq!(number("lots"), None);
    }

    #[test]
    fn a_document_asked_for_by_name_is_opened_and_read_or_taught() {
        assert_eq!(opens("Read me the mitosis handout."), Some(Opening { named: "mitosis handout".into(), mode: Some(Mode::Read) }));
        assert_eq!(opens("Can you teach me lecture 4?"), Some(Opening { named: "lecture 4".into(), mode: Some(Mode::Teach) }));
        assert_eq!(opens("open my economics notes"), Some(Opening { named: "economics notes".into(), mode: None }));
        assert_eq!(
            opens("Read out the lab safety rules please"),
            Some(Opening { named: "lab safety rules".into(), mode: Some(Mode::Read) })
        );
    }

    #[test]
    fn reading_alouds_own_asks_and_other_talk_open_nothing() {
        for said in ["Read me that.", "read it again", "read on", "Open the window.", "I read the whole thing", "show me"] {
            assert_eq!(opens(said).filter(|opening| best(&opening.named, &["Mitosis handout"]).is_some()), None, "{said}");
        }
        assert_eq!(opens("read me that"), None);
        assert_eq!(opens("I read the news"), None);
    }

    #[test]
    fn a_name_means_the_title_holding_most_of_its_telling_words() {
        let titles = ["Demand and supply, lecture 4", "Mitosis handout", "Probability, chapter 2", "Lecture 5: Elasticity"];
        assert_eq!(best("mitosis handout", &titles), Some(1));
        assert_eq!(best("lecture 4", &titles), Some(0));
        assert_eq!(best("the probability chapter", &titles), Some(2));
        assert_eq!(best("lecture", &titles), None, "two titles hold it");
        assert_eq!(fitting("lecture", &titles), vec![0, 3], "so both are asked about");
        assert_eq!(best("the window", &titles), None);
        assert_eq!(fitting("the window", &titles), Vec::<usize>::new());
        assert_eq!(best("my notes", &titles), None);
    }

    #[test]
    fn a_plural_or_how_it_came_still_finds_the_documents() {
        let titles = ["Data-Intensive Applications", "Ada Obi FullStack Resume", "Ada Obi Blockchain Resume", "Mitosis handout"];
        let asked = opens("Can you go through the documents I just uploaded? Those are my resumes.").unwrap();
        assert_eq!(asked.mode, Some(Mode::Teach));
        assert_eq!(fitting(&asked.named, &titles), vec![1, 2]);
        assert_eq!(best("the mitosis handouts", &titles), Some(3));
        assert_eq!(best("my analysis", &["Data analysis"]), Some(0), "a word ending in s is its own word too");
    }

    #[test]
    fn a_document_they_just_gave_means_the_newest() {
        assert!(means_newest(&opens("Can you go through the documents I just uploaded?").unwrap().named));
        assert!(means_newest(&opens("open the file I sent you").unwrap().named));
        assert!(!means_newest(&opens("go through my resumes").unwrap().named), "a name says which");
        assert!(!means_newest(&opens("explain quantum computing").unwrap().named));
        assert_eq!(added_with_newest(&[1_000, 5_000, 4_700, 2_000]), vec![1, 2]);
        assert_eq!(added_with_newest(&[]), Vec::<usize>::new());
    }

    #[test]
    fn notes_and_highlights_are_caught_with_their_words() {
        assert_eq!(leaves("Note: learn the formula."), Some(Leave::Note("learn the formula".into())));
        assert_eq!(leaves("make a note that elasticity above 1 is elastic"), Some(Leave::Note("elasticity above 1 is elastic".into())));
        assert_eq!(leaves("Keep that as a note."), Some(Leave::KeepLast));
        assert_eq!(leaves("note that"), Some(Leave::KeepLast));
        assert_eq!(leaves("Highlight that."), Some(Leave::Highlight));
        assert_eq!(leaves("That's a good note."), None);
        assert_eq!(leaves("I highlighted it yesterday"), None);
        assert_eq!(leaves("Remember that I park on level 3."), None, "memory's, not the document's");
    }

    #[test]
    fn a_quiz_or_cards_are_asked_for_with_their_pages() {
        assert_eq!(studies("Quiz me."), Some(Study::Quiz { from: None, to: None }));
        assert_eq!(studies("quiz me on pages 9 to 14"), Some(Study::Quiz { from: Some(9), to: Some(14) }));
        assert_eq!(studies("test me on page twelve"), Some(Study::Quiz { from: Some(12), to: Some(12) }));
        assert_eq!(studies("Flashcards please"), Some(Study::Cards));
        assert_eq!(studies("I had a quiz today"), None);
    }

    #[test]
    fn catches_a_summary_asked_for() {
        assert_eq!(summarises("Can you summarise this page?"), Some(Summed::Here));
        assert_eq!(summarises("Fren, sum it up."), Some(Summed::Here));
        assert_eq!(summarises("summarize pages 3 to 5"), Some(Summed::Pages(3, 5)));
        assert_eq!(summarises("Give me a summary of page twelve."), Some(Summed::Pages(12, 12)));
        assert_eq!(summarises("Could you give me a summary of the whole document please"), Some(Summed::Whole));
        assert_eq!(summarises("Sum this page up for me."), Some(Summed::Here));
        assert_eq!(summarises("I wrote a summary of my week"), None);
        assert_eq!(summarises("summarise the news for me"), None);
    }

    #[test]
    fn an_answer_picks_its_option_by_place_letter_or_words() {
        let options: Vec<String> = ["2", "0.5", "5"].map(String::from).to_vec();
        assert_eq!(choice("the second one", &options), Some(1));
        assert_eq!(choice("B", &options), Some(1));
        assert_eq!(choice("option c", &options), Some(2));
        assert_eq!(choice("0.5", &options), Some(1));
        assert_eq!(choice("It's 5.", &options), Some(2));
        assert_eq!(choice("the last one", &options), Some(2));
        assert_eq!(choice("I have no idea", &options), None);
        let words: Vec<String> = ["Bread", "A soft drink brand"].map(String::from).to_vec();
        assert_eq!(choice("a soft drink brand", &words), Some(1));
    }

    #[test]
    fn a_card_is_known_or_wanted_again() {
        assert_eq!(knew("Got it."), Some(true));
        assert_eq!(knew("again please"), Some(false));
        assert_eq!(knew("what does it mean?"), None);
    }

    #[test]
    fn a_folder_or_a_tag_is_given_by_name() {
        assert_eq!(files("Put this in Microeconomics."), Some(Filing::Folder("Microeconomics".into())));
        assert_eq!(files("put it in the cell biology folder"), Some(Filing::Folder("cell biology".into())));
        assert_eq!(files("Tag it exam in June."), Some(Filing::Tag("exam in June".into())));
        assert_eq!(files("tag this as week 4"), Some(Filing::Tag("week 4".into())));
        assert_eq!(files("put the kettle on"), None);
    }
}
