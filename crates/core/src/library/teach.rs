//! What the Mind is asked when Fren teaches a page, quizzes on it or makes cards from it, and the code that checks what
//! it writes (LIBRARY.md, sections 6, 7 and 9): a number not on the page, a copy of the page, or a question the page
//! can't answer never goes out. Contract v2.44.

use serde::Deserialize;
use serde_json::{Value, json};

use crate::Message;

/// How a part is explained.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum How {
    Plain,
    Simpler,
    Deeper,
    /// An example of Fren's own, which no page backs.
    Example,
}

// Spoken explanations stay short: three sentences of about 20 words, five when they asked for more. Asked for three
// short sentences, the 4B ran past 70 words on 6 of 40 parts twice running (teaches_from_the_page, 26 Nov), so it's
// asked for fewer words than it's allowed.
const MOST_WORDS: usize = 80;
const MOST_DEEPER: usize = 120;
// An explanation sharing this share of its four-word runs with the part reads the part out instead of explaining it.
const COPIED: f64 = 0.6;

const TEACHER: &str = "You teach a student their own course material aloud, one part of a page at a time, the way a good lecturer \
explains it. You explain only what the part says, in plain spoken words. Never add a fact, number or name that isn't in the part. No \
lists, headings or symbols: everything you write is said aloud. Answer as JSON: {\"say\": \"...\"}.";

/// The messages that ask for a part's explanation: `title` and `page` say where it is, `heading` what it comes under,
/// `before` what Fren said about the part before it.
pub fn teach(title: &str, page: usize, heading: &str, part: &str, before: &str, how: How) -> Vec<Message> {
    let under = if heading.is_empty() { String::new() } else { format!(", under \"{heading}\"") };
    let before = if before.is_empty() { String::new() } else { format!(" Just before this you said: \"{before}\"") };
    let ask = match how {
        How::Plain => "Explain this part to them in two or three short sentences, under 50 words, for someone new to the subject.",
        How::Simpler => {
            "They found your explanation of this part hard. Explain it again more simply, in up to three short sentences of \
             everyday words."
        }
        How::Deeper => "They want more detail. Explain this part more fully, in up to five sentences, still only from what it says.",
        How::Example => {
            "They want an example. Give one short, everyday example of what this part says, in up to three sentences, starting \
             with \"For example\"."
        }
    };
    vec![
        Message::system(TEACHER.to_string()),
        Message::user(format!("From \"{title}\", page {page}{under}.{before}\n\nThe part:\n\"\"\"\n{part}\n\"\"\"\n\n{ask}")),
    ]
}

pub fn say_schema() -> Value {
    json!({ "type": "object", "properties": { "say": { "type": "string" } }, "required": ["say"] })
}

const SUMMER: &str = "You sum up a reader's own document aloud, from its pages. You say only what the pages say, in plain \
spoken words: the main points, in order. Never add a fact, number or name that isn't in the pages. No lists, headings or symbols: \
everything you write is said aloud. Answer as JSON: {\"say\": \"...\"}.";

/// How long a summary is asked to be, and the most words it may run to: the 4B runs past what it's asked, so it's asked
/// for less than it's allowed.
#[derive(Debug, Clone, PartialEq)]
pub struct Size {
    pub ask: String,
    pub most: usize,
}

/// A summary's size for `pages` pages: about three sentences a page, up to about two minutes of speech, past which a
/// listener stops taking it in.
pub fn summary_size(pages: usize) -> Size {
    match pages {
        0 | 1 => Size { ask: "in three to five short sentences, under 100 words".into(), most: 150 },
        2..=4 => Size { ask: format!("in up to {} short sentences, under {} words", 3 * pages, 60 * pages), most: 90 * pages },
        _ => Size { ask: "in ten to twelve short sentences, under 300 words".into(), most: 400 },
    }
}

/// What a summary's stretches are: a document's pages, or a web page's parts.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Unit {
    Page,
    Part,
}

impl Unit {
    /// "page 3", "pages 3 to 5"; "part 2", "parts 1 to 4".
    pub fn named(self, from: usize, to: usize) -> String {
        let one = if self == Unit::Page { "page" } else { "part" };
        if from == to { format!("{one} {from}") } else { format!("{one}s {from} to {to}") }
    }
}

/// The messages that ask for a summary of `from` to `to` of `title`, given their words, or the notes already made on
/// them in order when `of_notes`.
pub fn summary(title: &str, unit: Unit, (from, to): (usize, usize), words: &str, of_notes: bool, size: &Size) -> Vec<Message> {
    let what = if unit == Unit::Page { format!("\"{title}\"") } else { format!("the web page \"{title}\"") };
    let stretch = unit.named(from, to);
    let (given, from_what) = if of_notes { ("Notes on", " from these notes") } else { ("From", "") };
    let ask = &size.ask;
    vec![
        Message::system(SUMMER.to_string()),
        Message::user(format!("{given} {what}, {stretch}:\n\"\"\"\n{words}\n\"\"\"\n\nSum it up for them{from_what} {ask}.")),
    ]
}

/// A web page's words in parts of up to `most` characters, cut at line breaks, or at a space in a long line.
pub fn parts_of(words: &str, most: usize) -> Vec<(usize, String)> {
    let mut parts = Vec::new();
    for line in words.lines().map(str::trim).filter(|line| !line.is_empty()) {
        let mut rest = line;
        while !rest.is_empty() {
            let cut = if rest.chars().count() <= most {
                rest.len()
            } else {
                let end = rest.char_indices().nth(most).map_or(rest.len(), |(at, _)| at);
                rest[..end].rfind(' ').filter(|&at| at > 0).unwrap_or(end)
            };
            parts.push(rest[..cut].trim().to_string());
            rest = rest[cut..].trim_start();
        }
    }
    parts.into_iter().enumerate().map(|(i, part)| (i + 1, part)).collect()
}

/// About how many pages a web page's words would fill, for its summary's size.
pub fn pages_long(words: &str) -> usize {
    words.split_whitespace().count().div_ceil(400).max(1)
}

/// Pages `from` to `to` of a document, or notes on them.
#[derive(Debug, Clone, PartialEq)]
pub struct Chunk {
    pub from: usize,
    pub to: usize,
    pub words: String,
}

/// Pages, `(page, words)` in order, put together into chunks of whole pages of up to `most` characters each, at most
/// `chunks` of them; a page longer than `most` is cut to it. Pages with no words are left out.
pub fn chunked(pages: &[(usize, String)], most: usize, chunks: usize) -> Vec<Chunk> {
    let mut out: Vec<Chunk> = Vec::new();
    for (page, words) in pages {
        let words = words.trim();
        if words.is_empty() {
            continue;
        }
        let words: String = words.chars().take(most).collect();
        let full = out.len() == chunks;
        match out.last_mut() {
            Some(last) if last.words.len() + 1 + words.len() <= most => {
                last.to = *page;
                last.words.push('\n');
                last.words.push_str(&words);
            }
            _ if full => break,
            _ => out.push(Chunk { from: *page, to: *page, words }),
        }
    }
    out
}

/// Notes in order, put together into runs of up to `most` words, each summed up again as one; a run is never one note
/// alone unless it's the last, so each round has fewer.
pub fn batched(notes: &[Chunk], most: usize) -> Vec<Vec<Chunk>> {
    let mut out: Vec<Vec<Chunk>> = Vec::new();
    let mut words = 0;
    for note in notes {
        let length = note.words.split_whitespace().count();
        match out.last_mut() {
            Some(run) if run.len() < 2 || words + length <= most => {
                run.push(note.clone());
                words += length;
            }
            _ => {
                out.push(vec![note.clone()]);
                words = length;
            }
        }
    }
    out
}

/// Notes as given to be summed up again: each with its stretch.
pub fn notes_text(notes: &[Chunk], unit: Unit) -> String {
    let named = |note: &Chunk| {
        let named = unit.named(note.from, note.to);
        let mut chars = named.chars();
        chars.next().map(|first| first.to_uppercase().chain(chars).collect::<String>()).unwrap_or_default()
    };
    notes.iter().map(|note| format!("{}: {}", named(note), note.words)).collect::<Vec<_>>().join("\n")
}

/// The summary, if it passes: no number the pages don't have, not too long, and not the pages read out.
pub fn checked_summary(written: &str, words: &str, most: usize) -> Result<String, Dropped> {
    #[derive(Deserialize)]
    struct Said {
        say: String,
    }
    let said: Said = serde_json::from_str(written).map_err(|e| Dropped::Broken(e.to_string()))?;
    let say = said.say.split_whitespace().collect::<Vec<_>>().join(" ");
    if say.is_empty() {
        return Err(Dropped::Empty);
    }
    if say.split_whitespace().count() > most {
        return Err(Dropped::TooLong);
    }
    if let Some(number) = made_up(&say, words) {
        return Err(Dropped::MadeUp(number));
    }
    if copied(&say, words) {
        return Err(Dropped::Copied);
    }
    Ok(say)
}

/// Why an explanation, a question or a card was dropped.
#[derive(Debug, Clone, PartialEq)]
pub enum Dropped {
    Broken(String),
    Empty,
    /// A number that isn't in the part.
    MadeUp(String),
    Copied,
    TooLong,
    /// A question's sentence isn't in the part, or its options don't make a question.
    NotFromThePart,
    /// A question about the page rather than the subject: "What is the main idea of this part?"
    AboutThePage,
    /// The page's own sentence backs another option better than the one marked right.
    WrongKey,
}

/// A text's telling words: four letters or more, or numbers, lower case.
fn telling(text: &str) -> Vec<String> {
    plain_words(text).into_iter().filter(|word| word.len() >= 4 || word.chars().any(|c| c.is_ascii_digit())).collect()
}

// A part that sets work rather than teaching: numbered questions, a worked example's set-up, a list of sources.
const SETS_WORK: &[&str] = &["example", "exercise", "try it", "test at a", "solution", "homework", "use the following"];
const LISTS_SOURCES: &[&str] = &["available online", "http", "et al", "accessed", "retrieved", "doi"];
// Body text this long or longer makes a fair question or card.
const STUDY_WORDS: usize = 25;

/// Whether a part teaches something a quiz or a card can be made from: body text, not exercises, a worked example's
/// set-up or a list of sources, which questions made from it can't be answered from (quizzes_from_the_page, 26 Nov).
pub fn studyable(words: &str) -> bool {
    let lower = words.to_lowercase();
    let numbered = lower
        .split_whitespace()
        .filter(|word| word.len() <= 4 && word.ends_with('.') && word[..word.len() - 1].parse::<u32>().is_ok())
        .count();
    words.split_whitespace().count() >= STUDY_WORDS
        && numbered < 2
        && words.matches('?').count() < 2
        && !SETS_WORK.iter().any(|phrase| lower.contains(phrase))
        && !LISTS_SOURCES.iter().any(|phrase| lower.contains(phrase))
}

// A question with these asks about the page, not the subject, and a student can't answer it away from the page.
const ABOUT_THE_PAGE: &[&str] =
    &["this part", "the part", "this passage", "the passage", "this text", "the text", "main idea", "the author"];

fn about_the_page(question: &str) -> bool {
    let lower = question.to_lowercase();
    ABOUT_THE_PAGE.iter().any(|phrase| lower.contains(phrase))
}

/// The explanation, if it passes: what the Mind wrote as JSON, checked against the part.
pub fn checked(written: &str, part: &str, how: How) -> Result<String, Dropped> {
    #[derive(Deserialize)]
    struct Said {
        say: String,
    }
    let said: Said = serde_json::from_str(written).map_err(|e| Dropped::Broken(e.to_string()))?;
    let say = said.say.split_whitespace().collect::<Vec<_>>().join(" ");
    if say.is_empty() {
        return Err(Dropped::Empty);
    }
    let most = if how == How::Deeper { MOST_DEEPER } else { MOST_WORDS };
    if say.split_whitespace().count() > most {
        return Err(Dropped::TooLong);
    }
    // An example is Fren's own, so its numbers are too.
    if how != How::Example
        && let Some(number) = made_up(&say, part)
    {
        return Err(Dropped::MadeUp(number));
    }
    if copied(&say, part) {
        return Err(Dropped::Copied);
    }
    Ok(say)
}

/// The numbers in a text as written for comparing: "10,000" and "10000" are one, "26.1%" is "26.1".
pub fn numbers(text: &str) -> Vec<String> {
    text.split(|c: char| !(c.is_ascii_digit() || c == '.' || c == ','))
        .map(|run| run.trim_matches(['.', ',']).replace(',', ""))
        .filter(|run| run.chars().any(|c| c.is_ascii_digit()))
        .collect()
}

/// The first number in `said` that isn't in `part`.
pub fn made_up(said: &str, part: &str) -> Option<String> {
    let known = numbers(part);
    numbers(said).into_iter().find(|number| !known.contains(number))
}

fn plain_words(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric()).filter(|word| !word.is_empty()).map(str::to_lowercase).collect()
}

/// Whether `said` mostly reads the part out: most of its runs of four words are the part's.
fn copied(said: &str, part: &str) -> bool {
    let (said, part) = (plain_words(said), plain_words(part));
    if said.len() < 8 {
        return false;
    }
    let runs: Vec<String> = said.windows(4).map(|run| run.join(" ")).collect();
    let own: std::collections::HashSet<String> = part.windows(4).map(|run| run.join(" ")).collect();
    runs.iter().filter(|run| own.contains(*run)).count() as f64 >= COPIED * runs.len() as f64
}

const QUIZZER: &str = "You write quiz questions on a student's own course material, from one part of a page. A question can be \
answered from the part alone, has three short options, and exactly one of them is right. Answer as JSON.";

/// The messages that ask for one question on a part.
pub fn quiz(page: usize, part: &str) -> Vec<Message> {
    vec![
        Message::system(QUIZZER.to_string()),
        Message::user(format!(
            "The part, from page {page}:\n\"\"\"\n{part}\n\"\"\"\n\nWrite one multiple-choice question about the most important \
             point of this part, asked about the subject itself as an exam would ask it, never about \"this part\" or \"the \
             passage\". Give three short options that clearly differ, only one of them true by the part, which one is right (0, \
             1 or 2), and the sentence of the part the answer rests on, copied exactly."
        )),
    ]
}

pub fn quiz_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "question": { "type": "string" },
            "options": { "type": "array", "items": { "type": "string" }, "minItems": 3, "maxItems": 3 },
            "right": { "type": "integer", "enum": [0, 1, 2] },
            "sentence": { "type": "string" }
        },
        "required": ["question", "options", "right", "sentence"]
    })
}

/// A quiz question that passed: the page's sentence it rests on is kept with it.
#[derive(Debug, Clone, PartialEq, Deserialize, serde::Serialize)]
pub struct Question {
    pub question: String,
    pub options: Vec<String>,
    pub right: usize,
    pub sentence: String,
}

/// The question, if it passes: its sentence is in the part, its options differ, and the right one's numbers are the
/// part's.
pub fn checked_question(written: &str, part: &str) -> Result<Question, Dropped> {
    let mut question: Question = serde_json::from_str(written).map_err(|e| Dropped::Broken(e.to_string()))?;
    question.question = question.question.trim().to_string();
    question.options = question.options.iter().map(|option| option.trim().to_string()).collect();
    let distinct: std::collections::HashSet<String> = question.options.iter().map(|option| option.to_lowercase()).collect();
    if question.question.is_empty() || question.options.iter().any(String::is_empty) {
        return Err(Dropped::Empty);
    }
    if question.options.len() != 3 || distinct.len() != 3 || question.right > 2 || !in_part(&question.sentence, part) {
        return Err(Dropped::NotFromThePart);
    }
    if about_the_page(&question.question) {
        return Err(Dropped::AboutThePage);
    }
    // The page's own sentence backs the right option: when it backs another one better, the key is wrong.
    let backing = |option: &str| telling(option).iter().filter(|word| telling(&question.sentence).contains(word)).count();
    let keyed = backing(&question.options[question.right]);
    if question.options.iter().enumerate().any(|(i, option)| i != question.right && backing(option) > keyed) {
        return Err(Dropped::WrongKey);
    }
    if let Some(number) = made_up(&question.options[question.right], part) {
        return Err(Dropped::MadeUp(number));
    }
    Ok(question)
}

/// Whether a sentence said to be copied from the part is in it, whatever its spacing and case: most of its words, in order.
fn in_part(sentence: &str, part: &str) -> bool {
    let (sentence, part) = (plain_words(sentence), plain_words(part));
    if sentence.len() < 3 {
        return false;
    }
    let joined = format!(" {} ", part.join(" "));
    if joined.contains(&format!(" {} ", sentence.join(" "))) {
        return true;
    }
    let found = sentence.windows(3).filter(|run| joined.contains(&format!(" {} ", run.join(" ")))).count();
    found * 10 >= (sentence.len() - 2) * 8
}

const CARDS: &str = "You make study cards from a student's own course material, one part of a page at a time. A card has a \
term on its front and its meaning on its back, both from the part. Answer as JSON.";

/// The messages that ask for one card from a part.
pub fn card(page: usize, part: &str) -> Vec<Message> {
    vec![
        Message::system(CARDS.to_string()),
        Message::user(format!(
            "The part, from page {page}:\n\"\"\"\n{part}\n\"\"\"\n\nPick the one term this part defines or explains that a student \
             should learn, give its meaning in one short sentence from the part, and copy exactly the sentence of the part it \
             comes from."
        )),
    ]
}

pub fn card_schema() -> Value {
    json!({
        "type": "object",
        "properties": { "term": { "type": "string" }, "meaning": { "type": "string" }, "sentence": { "type": "string" } },
        "required": ["term", "meaning", "sentence"]
    })
}

#[derive(Debug, Clone, PartialEq, Deserialize, serde::Serialize)]
pub struct Card {
    pub term: String,
    pub meaning: String,
    pub sentence: String,
}

/// The card, if it passes: its term is in the part, its meaning's numbers are the part's, its sentence is there.
pub fn checked_card(written: &str, part: &str) -> Result<Card, Dropped> {
    let mut card: Card = serde_json::from_str(written).map_err(|e| Dropped::Broken(e.to_string()))?;
    (card.term, card.meaning) = (card.term.trim().trim_end_matches('.').to_string(), card.meaning.trim().to_string());
    if card.term.is_empty() || card.meaning.is_empty() {
        return Err(Dropped::Empty);
    }
    let part_words = plain_words(part);
    let term_in_part = plain_words(&card.term).iter().all(|word| part_words.contains(word));
    if !term_in_part || !in_part(&card.sentence, part) || card.term.split_whitespace().count() > 6 {
        return Err(Dropped::NotFromThePart);
    }
    if let Some(number) = made_up(&card.meaning, part) {
        return Err(Dropped::MadeUp(number));
    }
    Ok(card)
}

/// A part of a document that may answer a question: where it is and its words.
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    pub page: usize,
    pub part: usize,
    pub words: String,
}

// A part going under a question is cut to this many words, so three fit the Mind's context with room to spare.
const NOTE_WORDS: usize = 160;

/// The note under a question asked with a document open: the parts that may answer it. No page numbers go with them:
/// given "[page 114]", the 4B named pages loosely, and for a topic the book never covers said "it's explained on page
/// 114" (answers_from_the_document, 26 Nov). Where an answer came from is the engine's to show (`cites`).
pub fn document_note(title: &str, found: &[Found]) -> String {
    let parts: Vec<String> = found
        .iter()
        .map(|found| {
            let words: Vec<&str> = found.words.split_whitespace().take(NOTE_WORDS).collect();
            format!("\"{}\"", words.join(" "))
        })
        .collect();
    format!(
        "(They have \"{title}\" open in their Library. These parts of it may hold the answer: {} If they do, answer from them \
         in your own words. Don't name pages or say where in the book it is: their screen shows that. If these parts don't \
         answer it, say plainly that their document doesn't cover it, then answer from what you know.)",
        parts.join(" ")
    )
}

// Words too common to show where an answer came from.
const COMMON: &[&str] = &[
    "the", "and", "that", "this", "with", "from", "they", "their", "there", "what", "when", "which", "your", "have", "it's", "about",
    "would", "could", "should", "into", "than", "then", "them", "these", "those", "page", "part", "because", "more", "most", "some",
];
// A part is cited when at least this many of the answer's telling words are in it, and this share of them.
const SHARED_WORDS: usize = 3;
const SHARED_SHARE: f64 = 0.35;

/// Which of `found` an answer came from, by code, not by the Mind's say: the parts holding enough of its telling words,
/// and only if every number it gives is in one of them. Empty when it didn't come from the document.
pub fn cites(answer: &str, found: &[Found]) -> Vec<usize> {
    let telling: Vec<String> = plain_words(answer).into_iter().filter(|word| word.len() >= 4 && !COMMON.contains(&word.as_str())).collect();
    if telling.is_empty() {
        return Vec::new();
    }
    let cited: Vec<usize> = found
        .iter()
        .enumerate()
        .filter(|(_, part)| {
            let own = plain_words(&part.words);
            let shared = telling.iter().filter(|word| own.contains(word)).count();
            shared >= SHARED_WORDS && shared as f64 >= SHARED_SHARE * telling.len() as f64
        })
        .map(|(i, _)| i)
        .collect();
    let backed = cited.iter().map(|&i| found[i].words.as_str()).collect::<Vec<_>>().join(" ");
    if cited.is_empty() || made_up(answer, &backed).is_some() { Vec::new() } else { cited }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PART: &str = "If a 10% rise in price cuts the quantity bought by 20%, the elasticity is 2. If the same rise cuts it \
                        by only 5%, the elasticity is 0.5. The number 1 is the dividing line between the two cases.";

    #[test]
    fn a_plain_explanation_passes() {
        let written = r#"{"say": "Elasticity tells you how strongly buyers react to a price change. Above 1, they react a lot; below 1, hardly at all."}"#;
        assert!(checked(written, PART, How::Plain).is_ok());
    }

    #[test]
    fn a_number_not_on_the_page_is_caught() {
        let written = r#"{"say": "If price rises 10%, people buy 30% less, so elasticity is 3."}"#;
        assert_eq!(checked(written, PART, How::Plain), Err(Dropped::MadeUp("30".into())));
        // An example is Fren's own, numbers and all.
        let example = r#"{"say": "For example, if bread goes from 50 to 55 shillings, you'd still buy it."}"#;
        assert!(checked(example, PART, How::Example).is_ok());
    }

    #[test]
    fn reading_the_part_out_is_not_explaining_it() {
        let written = r#"{"say": "If a 10% rise in price cuts the quantity bought by 20%, the elasticity is 2."}"#;
        assert_eq!(checked(written, PART, How::Plain), Err(Dropped::Copied));
    }

    #[test]
    fn broken_empty_or_long_explanations_are_dropped() {
        assert!(matches!(checked("not json", PART, How::Plain), Err(Dropped::Broken(_))));
        assert_eq!(checked(r#"{"say": "  "}"#, PART, How::Plain), Err(Dropped::Empty));
        let long = format!(r#"{{"say": "{}"}}"#, vec!["word"; 90].join(" "));
        assert_eq!(checked(&long, PART, How::Plain), Err(Dropped::TooLong));
        assert!(checked(&long, PART, How::Deeper).is_ok());
    }

    #[test]
    fn numbers_are_compared_as_written_values() {
        assert_eq!(numbers("It went from 10,000 to 26.1% and then 3."), ["10000", "26.1", "3"]);
        assert_eq!(made_up("It's 10000.", "about 10,000 of them"), None);
    }

    #[test]
    fn a_question_resting_on_the_part_passes_and_others_are_dropped() {
        let good = r#"{"question": "A 10% price rise cuts sales by 5%. What is the elasticity?", "options": ["2", "0.5", "5"], "right": 1, "sentence": "If the same rise cuts it by only 5%, the elasticity is 0.5."}"#;
        assert_eq!(checked_question(good, PART).unwrap().right, 1);
        let elsewhere = r#"{"question": "Who coined elasticity?", "options": ["Marshall", "Smith", "Keynes"], "right": 0, "sentence": "Alfred Marshall coined the term."}"#;
        assert_eq!(checked_question(elsewhere, PART), Err(Dropped::NotFromThePart));
        let same = r#"{"question": "What is it?", "options": ["2", "2", "5"], "right": 0, "sentence": "the elasticity is 2."}"#;
        assert_eq!(checked_question(same, PART), Err(Dropped::NotFromThePart));
        let made_up_answer = r#"{"question": "What is it?", "options": ["2", "7", "5"], "right": 1, "sentence": "The number 1 is the dividing line between the two cases."}"#;
        assert_eq!(checked_question(made_up_answer, PART), Err(Dropped::MadeUp("7".into())));
        let about_the_page = r#"{"question": "What is the main idea of this part?", "options": ["2", "0.5", "5"], "right": 1, "sentence": "the elasticity is 0.5"}"#;
        assert_eq!(checked_question(about_the_page, PART), Err(Dropped::AboutThePage));
        let wrong_key = r#"{"question": "When is a good called elastic?", "options": ["When buyers hardly respond", "When the elasticity is above 1, the dividing line", "When it is bread"], "right": 0, "sentence": "The number 1 is the dividing line between the two cases."}"#;
        assert_eq!(checked_question(wrong_key, PART), Err(Dropped::WrongKey));
    }

    #[test]
    fn quizzes_and_cards_come_from_teaching_text_only() {
        assert!(studyable(PART));
        assert!(!studyable(
            "3. Explain what x represents. 4. Explain what y represents. 5. Based upon the experiment: a. What was the average profit per game? b. Did this represent a win?"
        ));
        assert!(!studyable(
            "Example 10.9 A research study was conducted about gender differences. The researcher believed the proportion of girls is less than that of boys. Test at a 5% level of significance and say why it matters."
        ));
        assert!(!studyable(
            "Data from the U.S. Census Bureau. Available online at http://www.census.gov (accessed May 14, 2013). Ma, Y., et al. Association between eating patterns and obesity in a free-living adult population."
        ));
        assert!(!studyable("Too short to quiz on."));
    }

    #[test]
    fn a_card_from_the_part_passes() {
        let good = r#"{"term": "Elasticity", "meaning": "How strongly the quantity bought responds to a change in price.", "sentence": "the elasticity is 2"}"#;
        assert!(checked_card(good, PART).is_ok());
        let foreign = r#"{"term": "Giffen good", "meaning": "A good bought more as its price rises.", "sentence": "the elasticity is 2"}"#;
        assert_eq!(checked_card(foreign, PART), Err(Dropped::NotFromThePart));
    }

    fn found() -> Vec<Found> {
        vec![
            Found { page: 12, part: 2, words: PART.to_string() },
            Found {
                page: 14,
                part: 1,
                words: "Bread, fuel and medicine tend to be inelastic, because people need them and few things can take their place."
                    .to_string(),
            },
        ]
    }

    #[test]
    fn an_answer_cites_the_parts_it_came_from() {
        assert_eq!(cites("Salt is inelastic: people need it, and few things can take its place, like medicine and fuel.", &found()), [1]);
        assert_eq!(cites("With a 20% drop in the quantity bought after a 10% price rise, the elasticity is 2.", &found()), [0]);
    }

    #[test]
    fn an_answer_from_elsewhere_or_with_a_new_number_cites_nothing() {
        assert!(cites("Alfred Marshall wrote about it in the nineteenth century.", &found()).is_empty());
        assert!(cites("A 10% rise cuts the quantity bought by 40%, so the elasticity is 4.", &found()).is_empty());
    }

    #[test]
    fn the_note_quotes_the_parts_and_names_no_page() {
        let note = document_note("Lecture 4", &found());
        assert!(note.starts_with("(They have \"Lecture 4\" open in their Library."));
        assert!(note.contains("\"Bread, fuel"));
        assert!(!note.contains("page 1"), "{note}");
    }

    #[test]
    fn a_summary_keeps_to_the_pages() {
        let say = |text: &str| json!({ "say": text }).to_string();
        assert_eq!(
            checked_summary(&say("A price rise cuts what people buy, and how much it cuts is the elasticity."), PART, 150),
            Ok("A price rise cuts what people buy, and how much it cuts is the elasticity.".to_string())
        );
        assert_eq!(checked_summary(&say("Prices rose 35% last year."), PART, 150), Err(Dropped::MadeUp("35".into())));
        assert_eq!(checked_summary(&say(&"word ".repeat(200)), PART, 150), Err(Dropped::TooLong));
        assert_eq!(checked_summary(&say(PART), PART, 150), Err(Dropped::Copied));
        let asked = summary("Economics", Unit::Page, (3, 5), PART, false, &summary_size(3));
        assert!(asked[1].content.contains("pages 3 to 5") && asked[1].content.contains(PART));
        assert!(asked[1].content.contains("under 180 words"));
        let again = summary("Economics", Unit::Page, (1, 40), "Pages 1 to 20: …", true, &summary_size(40));
        assert!(again[1].content.starts_with("Notes on") && again[1].content.contains("from these notes in ten to twelve"));
        let web = summary("Why batteries got cheap", Unit::Part, (1, 1), PART, false, &summary_size(1));
        assert!(web[1].content.starts_with("From the web page \"Why batteries got cheap\", part 1:"));
    }

    #[test]
    fn a_summary_grows_with_its_pages_up_to_about_two_minutes() {
        assert_eq!(summary_size(1).most, 150);
        assert_eq!(summary_size(3), Size { ask: "in up to 9 short sentences, under 180 words".into(), most: 270 });
        assert_eq!(summary_size(5).most, 400);
        assert_eq!(summary_size(300), summary_size(5));
    }

    #[test]
    fn pages_go_in_chunks_of_whole_pages() {
        let pages: Vec<(usize, String)> =
            vec![(1, "a".repeat(40)), (2, String::new()), (3, "b".repeat(40)), (4, "c".repeat(40)), (5, "d".repeat(300))];
        let chunks = chunked(&pages, 100, 10);
        let spans: Vec<(usize, usize, usize)> = chunks.iter().map(|chunk| (chunk.from, chunk.to, chunk.words.len())).collect();
        assert_eq!(spans, [(1, 3, 81), (4, 4, 40), (5, 5, 100)], "page 2 had no words; page 5 is cut to the most");
        assert_eq!(chunked(&pages, 100, 2).last().map(|chunk| chunk.to), Some(4), "no more than two chunks");
    }

    #[test]
    fn notes_go_in_runs_that_shrink_each_round() {
        let note = |page: usize, words: usize| Chunk { from: page, to: page, words: "word ".repeat(words) };
        let notes: Vec<Chunk> = (1..=5).map(|page| note(page, 100)).collect();
        let runs: Vec<Vec<usize>> = batched(&notes, 250).iter().map(|run| run.iter().map(|note| note.from).collect()).collect();
        assert_eq!(runs, [vec![1, 2], vec![3, 4], vec![5]]);
        let big: Vec<Chunk> = (1..=3).map(|page| note(page, 300)).collect();
        assert_eq!(batched(&big, 250).len(), 2, "two at least to a run, even past the most");
        assert_eq!(
            notes_text(&[note(1, 1), Chunk { from: 2, to: 4, words: "two".into() }], Unit::Page),
            "Page 1: word \nPages 2 to 4: two"
        );
        assert_eq!(notes_text(&[note(3, 1)], Unit::Part), "Part 3: word ");
    }

    #[test]
    fn a_web_page_goes_in_parts_at_its_lines() {
        let parts = parts_of("First line.\n\n  Second line is longer than ten.\nThird.", 12);
        let parts: Vec<&str> = parts.iter().map(|(_, part)| part.as_str()).collect();
        assert_eq!(parts, ["First line.", "Second line", "is longer", "than ten.", "Third."]);
        assert_eq!(pages_long(&"word ".repeat(401)), 2);
        assert_eq!(pages_long(""), 1);
    }

    #[test]
    fn the_prompts_say_where_the_part_is_and_what_is_wanted() {
        let messages =
            teach("Lecture 4", 14, "What changes it", "The first is substitutes.", "Elasticity measures response.", How::Simpler);
        assert!(messages[1].content.contains("page 14, under \"What changes it\". Just before this you said"));
        assert!(messages[1].content.contains("more simply"));
        assert_eq!(quiz(12, PART)[1].content.matches("page 12").count(), 1);
        assert!(card(12, PART)[1].content.contains("copy exactly"));
    }
}
