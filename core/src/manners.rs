//! How a reply's words come out: no second question in a row, nothing said twice, a cut reply ending in "…".

use serde_json::Value;

use crate::Message;
use crate::flourish;
use crate::text;

/// How many of Fren's last lines in a row ended on a question.
pub fn asked_in_a_row(messages: &[Message]) -> usize {
    in_a_row(messages, |say| say.trim_end().ends_with('?'))
}

// A line this short only kept them going: the note to keep them going asks for four words at most.
const FEW_WORDS: usize = 5;

/// How many of Fren's last lines in a row were a few words at most.
pub fn short_in_a_row(messages: &[Message]) -> usize {
    in_a_row(messages, |say| flourish::words(say).split_whitespace().count() <= FEW_WORDS)
}

/// Whether a line only keeps the other going: three words at most, a laugh not counted, and no question. The friend
/// benchmark counts replies this way, and Fren goes on after one of yours rather than ask back.
pub fn minimal(line: &str) -> bool {
    line.split_whitespace().filter(|word| *word != "(laughs)").count() <= 3 && !line.contains('?')
}

/// How many of Fren's last lines in a row `holds` is true of.
fn in_a_row(messages: &[Message], holds: impl Fn(&str) -> bool) -> usize {
    messages
        .iter()
        .rev()
        .filter(|m| m.role == "assistant")
        .take_while(|m| serde_json::from_str::<Value>(&m.content).ok().and_then(|reply| reply["say"].as_str().map(&holds)) == Some(true))
        .count()
}

/// Whether `line` says one of Fren's lines in `history` again.
pub fn says_again(history: &[Message], line: &str) -> bool {
    history.iter().filter(|m| m.role == "assistant").any(|m| {
        serde_json::from_str::<Value>(&m.content).ok().and_then(|reply| reply["say"].as_str().map(|say| text::same(line, say)))
            == Some(true)
    })
}

/// What Fren says of `text` written whole, after saying `before`: a closing question straight after one is left off,
/// and so is a later sentence it said already. A stage direction at its start goes too: only replies laugh or sigh.
pub fn spoken(text: &str, asked_last: bool, before: &[String]) -> String {
    let (mut asking, mut repeating) = (NoSecondQuestion::new(asked_last), NoRepeat::new(before.to_vec()));
    let mut said = repeating.push(&asking.push(&flourish::words(text)));
    said.push_str(&repeating.push(&asking.finish().unwrap_or_default()));
    said.push_str(&repeating.finish().unwrap_or_default());
    said.trim().to_string()
}

/// After a question a beat gives room: a closing question is left off, and a beat that still asks anything isn't said.
pub fn giving_room(beat: &str, asked: bool) -> Option<String> {
    let said = spoken(beat, asked, &[]);
    let nothing_left = said.is_empty() || (asked && said.contains('?'));
    (!nothing_left).then_some(said)
}

/// After a reply that ended on a question, the next one may not: past its first sentence, a sentence ending in "?" waits
/// until a statement follows it, and one still waiting at the end is left off. Four questions in a row made talking to
/// Fren feel like an interview. The first sentence goes out as it's written, since it's never left off: alone it's all
/// there is, and with more after it it isn't the closing one. Held, it kept the first sound waiting for a whole sentence.
pub struct NoSecondQuestion {
    on: bool,
    /// Still in the reply's first sentence.
    first: bool,
    held: String,
    said: String,
    pub dropped: bool,
}

impl NoSecondQuestion {
    pub fn new(on: bool) -> Self {
        Self { on, first: true, held: String::new(), said: String::new(), dropped: false }
    }

    /// What of the reply can go out now.
    pub fn push(&mut self, piece: &str) -> String {
        if !self.on {
            self.said.push_str(piece);
            return piece.to_string();
        }
        let (mut out, mut piece) = (String::new(), piece);
        if self.first {
            let text = format!("{}{piece}", self.said);
            let Some(next) = sentence_starts(&text, &['.', '!', '?', '…']).first().copied() else {
                self.said.push_str(piece);
                return piece.to_string();
            };
            let (first, rest) = piece.split_at(next.saturating_sub(self.said.len()));
            self.first = false;
            self.said.push_str(first);
            out.push_str(first);
            piece = rest;
        }
        self.held.push_str(piece);
        if let Some(end) = sentence_starts(&self.held, &['.', '!', '…']).last().copied() {
            let statements: String = self.held.drain(..end).collect();
            self.said.push_str(&statements);
            out.push_str(&statements);
        }
        out
    }

    /// The rest, once the reply is complete: nothing when it's a closing question after other words.
    pub fn finish(&mut self) -> Option<String> {
        let rest = std::mem::take(&mut self.held);
        if rest.trim_end().ends_with('?') && !self.said.trim().is_empty() {
            self.dropped = true;
            return None;
        }
        self.said.push_str(&rest);
        (!rest.is_empty()).then_some(rest)
    }
}

// Asked long after its last line, "What?" isn't about it.
pub const REPEAT_WITHIN: i64 = 120;

/// What Fren last said in `messages`, without its stage directions.
pub fn last_said(messages: &[Message]) -> Option<String> {
    let last = messages.iter().rev().find(|message| message.role == "assistant")?;
    let say = flourish::words(serde_json::from_str::<Value>(&last.content).ok()?.get("say")?.as_str()?);
    (!say.trim().is_empty()).then_some(say)
}

// A reply they cut off after this many words or fewer, having done nothing, was Fren jumping in while they went on.
const JUMPED_IN: usize = 3;
// How soon after that they have to carry on for it to be the same turn.
pub const JUMPED_IN_WITHIN: i64 = 15;

/// Whether the last reply in `messages` was cut off almost as soon as it began, having done nothing: Fren jumped in
/// while they were still going ("Let's talk about" got "Let's…").
pub fn jumped_in(messages: &[Message]) -> bool {
    let [.., asked, reply] = messages else { return false };
    let Ok(said) = serde_json::from_str::<Value>(&reply.content) else { return false };
    let say = said["say"].as_str().unwrap_or("").trim_end();
    asked.role == "user"
        && reply.role == "assistant"
        && say.ends_with('…')
        && say.split_whitespace().count() <= JUMPED_IN
        && said["do"].as_array().is_none_or(|did| did.is_empty())
}

// How many of a sentence's first words, matching the start of one already said, get it held and checked.
const LIKE_BEFORE: usize = 3;

/// Leaves out a sentence Fren already said in this conversation: live, one came back four times in three minutes.
/// The first sentence of a reply goes out as it's written, so the first sound isn't held up. A later one that starts
/// the way an earlier one did waits until it's whole and goes only if it says something new; the rest go as written.
pub struct NoRepeat {
    before: Vec<String>,
    sentence: String,
    /// How much of `sentence` has gone out.
    sent: usize,
    /// Whether `sentence` is held to be checked, once that's known.
    holding: Option<bool>,
    first: bool,
    pub said: String,
    pub dropped: bool,
}

impl NoRepeat {
    pub fn new(before: Vec<String>) -> Self {
        Self { before, sentence: String::new(), sent: 0, holding: None, first: true, said: String::new(), dropped: false }
    }

    /// What of the reply can go out now.
    pub fn push(&mut self, piece: &str) -> String {
        self.sentence.push_str(piece);
        let mut out = String::new();
        while let Some(end) = sentence_end(&self.sentence) {
            let whole: String = self.sentence.drain(..end).collect();
            out.push_str(&self.ended(whole));
        }
        if self.holding.is_none() && (self.first || self.sentence.split_whitespace().count() >= LIKE_BEFORE) {
            self.holding = Some(!self.first && self.starts_like_before(&self.sentence));
        }
        if self.holding == Some(false) {
            out.push_str(&self.sentence[self.sent..]);
            self.sent = self.sentence.len();
        }
        self.said.push_str(&out);
        out
    }

    /// The rest, once the reply is complete.
    pub fn finish(&mut self) -> Option<String> {
        let rest = std::mem::take(&mut self.sentence);
        let out = if rest.trim().is_empty() { rest[self.sent.min(rest.len())..].to_string() } else { self.ended(rest) };
        self.said.push_str(&out);
        (!out.is_empty()).then_some(out)
    }

    /// What of a sentence that has just ended goes out now.
    fn ended(&mut self, whole: String) -> String {
        let holding = self.holding.take().unwrap_or_else(|| !self.first && self.starts_like_before(&whole));
        let sent = std::mem::take(&mut self.sent);
        self.first = false;
        if holding && self.before.iter().any(|before| text::same(&whole, before)) {
            self.dropped = true;
            return String::new();
        }
        self.before.push(whole.trim().to_string());
        whole[sent..].to_string()
    }

    fn starts_like_before(&self, sentence: &str) -> bool {
        let start = |text: &str| -> Vec<String> {
            text.split_whitespace()
                .take(LIKE_BEFORE)
                .map(|word| {
                    word.trim_matches(|c: char| !c.is_alphanumeric() && c != '\'' && c != '\u{2019}')
                        .to_lowercase()
                        .replace('\u{2019}', "'")
                })
                .collect()
        };
        let mine = start(sentence);
        mine.len() == LIKE_BEFORE && self.before.iter().any(|before| start(before) == mine)
    }
}

/// Where the first sentence in `text` ends, past its mark and the space after it; None while it may go on.
fn sentence_end(text: &str) -> Option<usize> {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    for (i, &(_, c)) in chars.iter().enumerate() {
        if !matches!(c, '.' | '!' | '?' | '…') {
            continue;
        }
        let mut j = i + 1;
        while j < chars.len() && matches!(chars[j].1, '"' | '\'' | ')' | '’' | '”') {
            j += 1;
        }
        if j < chars.len() && chars[j].1.is_whitespace() {
            while j < chars.len() && chars[j].1.is_whitespace() {
                j += 1;
            }
            return Some(chars.get(j).map_or(text.len(), |&(at, _)| at));
        }
    }
    None
}

/// The sentences of `text`.
pub fn sentences(text: &str) -> Vec<String> {
    let (mut rest, mut all) = (text.trim(), Vec::new());
    while let Some(end) = sentence_end(rest) {
        all.push(rest[..end].trim().to_string());
        rest = &rest[end..];
    }
    if !rest.trim().is_empty() {
        all.push(rest.trim().to_string());
    }
    all
}

/// The sentences Fren said in `messages`.
pub fn said_in(messages: &[Message]) -> Vec<String> {
    messages
        .iter()
        .filter(|m| m.role == "assistant")
        .filter_map(|m| serde_json::from_str::<Value>(&m.content).ok()?.get("say")?.as_str().map(sentences))
        .flatten()
        .collect()
}

/// Where a sentence starts in `text` after each one ending in a mark in `marks`: past the mark, closing quotes and the
/// space after, or the end of `text` when nothing follows the space yet. "3.5" ends nothing.
fn sentence_starts(text: &str, marks: &[char]) -> Vec<usize> {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut starts = Vec::new();
    for (i, &(_, c)) in chars.iter().enumerate() {
        if !marks.contains(&c) {
            continue;
        }
        let mut j = i + 1;
        while j < chars.len() && matches!(chars[j].1, '"' | '\'' | ')' | '’' | '”') {
            j += 1;
        }
        if j < chars.len() && chars[j].1.is_whitespace() {
            while j < chars.len() && chars[j].1.is_whitespace() {
                j += 1;
            }
            starts.push(chars.get(j).map_or(text.len(), |&(at, _)| at));
        }
    }
    starts
}

/// What Fren said before it was stopped, marked as cut short; none if it hadn't started.
pub fn cut_short(said: &str) -> Option<String> {
    let said = said.trim().trim_end_matches(|c: char| c.is_ascii_punctuation() || c.is_whitespace());
    (!said.is_empty()).then(|| format!("{said}…"))
}

#[cfg(test)]
mod tests {
    use super::*;

    use serde_json::{Value, json};

    #[test]
    fn a_beat_after_a_question_asks_nothing() {
        assert_eq!(giving_room("No rush, by the way.", true).as_deref(), Some("No rush, by the way."));
        assert_eq!(giving_room("No rush. Did you eat?", true).as_deref(), Some("No rush."));
        assert_eq!(giving_room("Did you eat?", true), None);
        assert_eq!(giving_room("Did you eat?", false).as_deref(), Some("Did you eat?"));
        assert_eq!(giving_room(" ", false), None);
        let mid = "Maybe draw it on a whiteboard if you're in the office? Or try a tool like Draw.io.";
        assert_eq!(giving_room(mid, true), None);
        assert_eq!(giving_room(mid, false).as_deref(), Some(mid));
    }

    #[test]
    fn knows_when_it_jumped_in() {
        let turn = |said: &str, reply: Value| [Message::user(said.into()), Message::assistant(reply.to_string())];
        assert!(jumped_in(&turn("Let's talk about", json!({ "say": "Let's…", "do": [] }))));
        assert!(
            !jumped_in(&turn("Tell me a story.", json!({ "say": "Once upon a time there was a robot…", "do": [] }))),
            "they stopped a real answer"
        );
        assert!(
            !jumped_in(&turn("Go to the tent.", json!({ "say": "On my…", "do": [{ "skill": "drive_to", "target": "red_tent" }] }))),
            "it did something"
        );
        assert!(!jumped_in(&turn("Hi.", json!({ "say": "Hey.", "do": [] }))), "not cut off");
    }

    #[test]
    fn counts_its_questions_in_a_row() {
        let line = |say: &str| Message::assistant(json!({ "say": say, "do": [] }).to_string());
        let they = || Message::user("Okay.".into());
        assert_eq!(asked_in_a_row(&[]), 0);
        assert_eq!(asked_in_a_row(&[line("Nice."), they(), line("Why?"), they(), line("And then what?"), they()]), 2);
        assert_eq!(asked_in_a_row(&[line("Why?"), they(), line("Nice."), they()]), 0);
        let replies = [line("That's a long way to go for a sandwich."), they(), line("*laughs* No way."), they(), line("Really?"), they()];
        assert_eq!(short_in_a_row(&replies), 2, "a laugh isn't a word");
        assert_eq!(short_in_a_row(&replies[..2]), 0);
    }

    #[test]
    fn a_few_words_without_a_question_only_keep_them_going() {
        assert!(minimal("mhm.") && minimal("Yeah, totally. (laughs)") && minimal("Nice."));
        assert!(!minimal("no way?") && !minimal("That sounds like a long day."));
    }

    #[test]
    fn says_nothing_twice() {
        let before = vec!["It's the kind of thing that makes me want to build a drone that can fly to the moon.".to_string()];
        let run = |pieces: &[&str]| {
            let mut guard = NoRepeat::new(before.clone());
            let mut out: Vec<String> = pieces.iter().map(|piece| guard.push(piece)).collect();
            out.push(guard.finish().unwrap_or_default());
            (out, guard.dropped)
        };
        let (out, dropped) = run(&[
            "Rocket science is ",
            "about getting to space. ",
            "It's the kind ",
            "of thing that makes me want to build a drone that can fly to the moon.",
        ]);
        assert_eq!((out.concat(), dropped), ("Rocket science is about getting to space. ".to_string(), true));
        assert_eq!(out[0], "Rocket science is ", "the first sentence goes out as it comes");
        // A first sentence goes out even when it's said again: holding it would hold up the first sound.
        let (out, dropped) =
            run(&["It's the kind of thing that makes me want ", "to build a drone that can fly to the moon. Wild, right?"]);
        assert_eq!(
            (out.concat(), dropped),
            ("It's the kind of thing that makes me want to build a drone that can fly to the moon. Wild, right?".to_string(), false)
        );
        // New sentences go out as they're written.
        assert_eq!(run(&["Mars is ", "far. Drones can't ", "fly there."]).0, ["Mars is ", "far. ", "Drones can't fly there.", ""]);
        // Within one reply too.
        let (out, dropped) = run(&["Drones need a real problem to solve first. ", "Drones need a real problem to solve first, honestly."]);
        assert_eq!((out.concat(), dropped), ("Drones need a real problem to solve first. ".to_string(), true));
    }

    #[test]
    fn finds_what_it_said() {
        assert_eq!(
            sentences("Hi. It costs 3.5 dollars! Why? \"Fine.\" Okay"),
            ["Hi.", "It costs 3.5 dollars!", "Why?", "\"Fine.\"", "Okay"]
        );
        let messages = [Message::user("hi".into()), Message::assistant(json!({ "say": "Hey. What's up?", "do": [] }).to_string())];
        assert_eq!(said_in(&messages), ["Hey.", "What's up?"]);
    }

    #[test]
    fn asks_no_second_question_in_a_row() {
        let run = |on: bool, pieces: &[&str]| {
            let mut asking = NoSecondQuestion::new(on);
            let mut out: String = pieces.iter().map(|piece| asking.push(piece)).collect();
            out.extend(asking.finish());
            (out, asking.dropped)
        };
        assert_eq!(run(true, &["They'll move ", "overseas. What stops ", "them?"]), ("They'll move overseas. ".into(), true));
        assert_eq!(run(true, &["Taxing them? ", "They'll just ", "move."]), ("Taxing them? They'll just move.".into(), false));
        assert_eq!(run(true, &["What do you ", "mean?"]), ("What do you mean?".into(), false), "a question alone stays");
        assert_eq!(run(true, &["Fine! ", "Really? ", "Sure?"]), ("Fine! ".into(), true));
        assert_eq!(run(false, &["Fine. ", "What then?"]), ("Fine. What then?".into(), false));
        assert_eq!(run(true, &["Why? ", "Really?"]), ("Why? ".into(), true), "nothing but questions");
        // Past the first sentence nothing goes out until a statement ends, so a closing question is never half said.
        let mut asking = NoSecondQuestion::new(true);
        assert_eq!(asking.push("Good, "), "Good, ", "the first sentence goes out as it's written");
        assert_eq!(asking.push("bro. What's the"), "bro. ");
        assert_eq!(asking.push(" deal?"), "");
        assert_eq!(asking.finish(), None);
        // A reply that opens on a question doesn't wait for the sentence after it.
        let mut asking = NoSecondQuestion::new(true);
        assert_eq!(asking.push("Not too much? That's"), "Not too much? ");
        assert_eq!(
            asking.push(" the kind of answer that hides a whole story. What's"),
            "That's the kind of answer that hides a whole story. "
        );
        let mut asking = NoSecondQuestion::new(true);
        assert_eq!(asking.push("Is it 3.5 or"), "Is it 3.5 or", "\"3.5\" ends no sentence");
        assert_eq!(asking.push(" 4? It's 4. "), " 4? It's 4. ");
    }

    #[test]
    fn a_cut_reply_ends_in_an_ellipsis() {
        assert_eq!(cut_short("Qubits can be zero and one at once."), Some("Qubits can be zero and one at once…".to_string()));
        assert_eq!(cut_short(" "), None);
    }
}
