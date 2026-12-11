//! Reading a page aloud with someone, who can stop it anywhere to talk and have it go on: the page's words cut into the
//! pieces Fren's voice says, where a stop leaves the reading, what's said about it that the engine catches, and the lines
//! and notes around it. Fetching, the voice and memory are the chat loop's; whose turn it is stays with `Turns`.

use std::time::Duration;

use serde::{Deserialize, Serialize};
use ukoo_core::library::teach::How;
use ukoo_core::{manners, research};
use ukoo_protocol::Mode;

use crate::audio::clauses::{Clauses, speakable};
use crate::audio::mouth::Shown;
use crate::talk::chatty::words;

/// The most of a page that's read aloud: a long read, with room to spare.
pub const MOST_CHARS: usize = 200_000;
/// Where memory keeps the latest unfinished reading, among its settings.
pub const SAVED: &str = "reading_aloud";
pub const COULDNT_OPEN: &str = "I couldn't open that page.";
pub const NO_WORDS: &str = "I couldn't get the words off that page.";
pub const NO_VOICE: &str = "I can only read aloud with my voice on.";
/// Said before reading a page from the top again, when the place it stopped is gone from it.
pub const CHANGED: &str = "That page has changed since, so I'll start it from the top.";
pub const THE_END: &str = "That's the end of it.";
// The voice gets its next piece once less than this waits to be heard: it never runs dry, and a stop drops little.
const AHEAD: Duration = Duration::from_secs(4);
// The words kept of the sentence a reading stopped in, to find the place again in the page fetched anew.
const ANCHOR_WORDS: usize = 10;
// How many of their turns the reading's note goes with while it's paused.
const RIDES_FOR: u8 = 3;
// A title longer than this is "the article" when Fren offers to go back to it.
const TITLE_WORDS: usize = 8;
// The most of a Library page read so far that goes under their words, its end kept: about 400 tokens of a 4,096 window.
const PAGE_CHARS: usize = 1_500;

/// What a reading is started from.
#[derive(Debug, Clone, PartialEq)]
pub enum Source {
    /// A page they gave.
    Link(String),
    /// The page of the story Fren just told.
    Told,
    /// The unfinished reading memory keeps.
    Saved,
    /// A page of a document in the Library, read or taught.
    Book(Leaf),
    /// The Library document where it is now, read or taught as `Leaf` says: the part being read when it was stopped, or
    /// the leaf's own part when nothing tells a later one.
    Here(Leaf),
}

/// Where in a Library document to read or teach from: a page, from 1, and when teaching the part, from 1, and how it's
/// explained.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Leaf {
    pub book: i64,
    pub page: usize,
    pub part: Option<usize>,
    pub mode: Mode,
    pub how: How,
}

/// Where a reading of a Library document is, as the floor needs it to move on: its page among `pages`, and when teaching
/// the part among the page's `parts`, and whether it goes on to the next page without asking (`turns_pages`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BookAt {
    pub leaf: Leaf,
    pub pages: usize,
    pub parts: usize,
    pub turns_pages: bool,
}

/// The Library page a reading is on, for the note under what they say when they stop it.
#[derive(Debug, Clone, PartialEq)]
pub struct OnPage {
    pub book: String,
    pub page: usize,
    pub pages: usize,
    pub heading: Option<String>,
    /// Teaching, the page's words up to the part explained; read aloud, the reading's own words are the page's.
    pub taught: Option<String>,
}

/// A reading in hand: its title, and where it is when it's a Library document.
#[derive(Debug, Clone, PartialEq)]
pub struct Opened {
    pub title: String,
    pub book: Option<BookAt>,
}

/// The `reply` of a piece of a document read aloud: its `upto` is the piece's number, which the Library turns into a
/// place on the page.
pub const READ_ALONG: u64 = u64::MAX;

/// Why nothing is read.
#[derive(Debug, Clone, PartialEq)]
pub enum Unread {
    /// No story was just told, or no reading is kept: the words were the Mind's to answer after all.
    Nothing,
    /// The page couldn't be read, and Fren says this.
    Failed(&'static str),
}

/// A reading as the floor sees it.
#[derive(Debug, Clone, PartialEq)]
pub struct Aloud {
    pub title: String,
    pub step: Step,
    /// The words are in hand; otherwise only memory has the place, and the page is fetched again to go on.
    pub loaded: bool,
    /// Where it is, when it's a Library document.
    pub book: Option<BookAt>,
    /// What going on reads next, instead of the rest of this: the next page, once Fren has asked.
    pub next: Option<Source>,
}

impl Aloud {
    pub fn new(title: String, step: Step, loaded: bool) -> Self {
        Self { title, step, loaded, book: None, next: None }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Step {
    Reading,
    /// Stopped for them to talk; `offered` once Fren has asked to go back, which it does once a stop.
    Paused {
        offered: bool,
    },
    /// Fren just asked to go back: what they say next answers it.
    Asked,
    /// Stopped by talk that wasn't to Fren, during a reading: it goes on by itself once that's quiet.
    Aside,
}

/// A page's words, its title first, cut into the pieces Fren's voice says.
#[derive(Debug, Clone, PartialEq)]
pub struct Text {
    pub link: String,
    pub title: String,
    pieces: Vec<String>,
    /// Whether each piece begins a sentence.
    starts: Vec<bool>,
    /// Where the page shows each piece, when it does.
    shown: Vec<Option<Shown>>,
    /// A web page's words as written, for a summary; empty for the Library's, which keeps its own.
    words: String,
}

/// A web page read aloud, kept as the conversation goes on, so it can be summed up.
#[derive(Debug, Clone, PartialEq)]
pub struct Page {
    pub title: String,
    pub words: String,
}

/// A page's words as a text to read, or what Fren says when there are none worth reading.
pub fn text_of(link: &str, html: &str) -> Result<Text, &'static str> {
    let words = research::article_text(html, MOST_CHARS);
    if words.len() < research::ENOUGH_TEXT {
        return Err(NO_WORDS);
    }
    Ok(Text::new(link, research::page_title(html).as_deref(), &words))
}

impl Text {
    pub fn new(link: &str, title: Option<&str>, words: &str) -> Self {
        let title = title.map(str::trim).filter(|title| !title.is_empty());
        let heading = title.map_or(String::new(), |title| if ends_sentence(title) { format!("{title} ") } else { format!("{title}. ") });
        let mut clauses = Clauses::default();
        let mut pieces = clauses.push(&format!("{heading}{words}"));
        pieces.extend(clauses.finish());
        let pieces: Vec<String> = pieces.iter().map(|piece| speakable(&marked(piece))).filter(|piece| !piece.is_empty()).collect();
        let starts = (0..pieces.len()).map(|i| i == 0 || ends_sentence(&pieces[i - 1])).collect();
        let shown = vec![None; pieces.len()];
        let title = title.map_or_else(|| site(link), str::to_string);
        Self { link: link.to_string(), title, pieces, starts, shown, words: words.to_string() }
    }

    /// A Library page's parts, `(part, words)`, read word for word, and where each piece ends among them: its part and
    /// the character it ends at. The page shows each piece's place through READ_ALONG.
    pub fn of_parts(link: &str, title: &str, parts: &[(usize, String)]) -> (Self, Vec<(usize, usize)>) {
        let (mut pieces, mut ends) = (Vec::new(), Vec::new());
        for (part, words) in parts {
            let mut clauses = Clauses::default();
            let mut cut = clauses.clauses(words);
            cut.extend(clauses.rest());
            for clause in cut {
                let piece = speakable(&marked(&clause.words));
                if !piece.is_empty() {
                    pieces.push(piece);
                    ends.push((*part, clause.end));
                }
            }
        }
        let starts = (0..pieces.len()).map(|i| i == 0 || ends_sentence(&pieces[i - 1])).collect();
        let shown = (0..pieces.len()).map(|upto| Some(Shown { reply: READ_ALONG, upto })).collect();
        (Self { link: link.to_string(), title: title.to_string(), pieces, starts, shown, words: String::new() }, ends)
    }

    /// Fren's own words, shown on the page as reply `reply` and lit there as they're said.
    pub fn spoken(link: &str, title: &str, words: &str, reply: u64) -> Self {
        let mut clauses = Clauses::default();
        let mut cut = clauses.clauses(words);
        cut.extend(clauses.rest());
        let (pieces, shown): (Vec<String>, Vec<Option<Shown>>) = cut
            .into_iter()
            .map(|clause| (speakable(&clause.words), Some(Shown { reply, upto: clause.end })))
            .filter(|(piece, _)| !piece.is_empty())
            .unzip();
        let starts = (0..pieces.len()).map(|i| i == 0 || ends_sentence(&pieces[i - 1])).collect();
        Self { link: link.to_string(), title: title.to_string(), pieces, starts, shown, words: String::new() }
    }

    /// The page to sum up, for a web page.
    pub fn page(&self) -> Option<Page> {
        (!self.words.is_empty()).then(|| Page { title: self.title.clone(), words: self.words.clone() })
    }

    pub fn len(&self) -> usize {
        self.pieces.len()
    }

    /// The first piece of the sentence `piece` is in.
    fn sentence_of(&self, piece: usize) -> usize {
        (0..=piece.min(self.len().saturating_sub(1))).rev().find(|&i| self.starts[i]).unwrap_or(0)
    }

    /// The first words from `piece` on, to find it again.
    fn anchor(&self, piece: usize) -> String {
        let mut kept = Vec::new();
        for piece in self.pieces.iter().skip(piece) {
            kept.extend(words(piece));
            if kept.len() >= ANCHOR_WORDS {
                break;
            }
        }
        kept.truncate(ANCHOR_WORDS);
        kept.join(" ")
    }

    /// The sentence that starts with `anchor`'s words.
    fn find(&self, anchor: &str) -> Option<usize> {
        (!anchor.is_empty()).then(|| (0..self.len()).filter(|&i| self.starts[i]).find(|&i| self.anchor(i) == anchor)).flatten()
    }

    /// What was just read when a stop came in `piece`: the sentence before and the one it came in, up to that piece.
    fn just_read(&self, piece: usize) -> String {
        let piece = piece.min(self.len().saturating_sub(1));
        let from = self.sentence_of(self.sentence_of(piece).saturating_sub(1));
        self.pieces[from..=piece].join(" ")
    }
}

/// A clause of a page with its brackets and quotes said, for a listener who can't see them: "in brackets, …" and a
/// pause after, "quote, … end quote". A footnote's number in brackets, "[12]", is left out.
fn marked(clause: &str) -> String {
    let chars: Vec<char> = clause.chars().collect();
    let mut said = String::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let opens = match c {
            '"' => i == 0 || chars[i - 1].is_whitespace() || matches!(chars[i - 1], '(' | '['),
            '\u{201c}' => true,
            _ => false,
        };
        match c {
            '[' if let Some(close) = footnote_end(&chars, i) => i = close,
            '(' | '[' => said.push_str(" in brackets, "),
            ')' | ']' => pause(&mut said, &chars[i + 1..], ""),
            '"' | '\u{201c}' if opens => said.push_str(" quote, "),
            '"' | '\u{201d}' => pause(&mut said, &chars[i + 1..], " end quote"),
            _ => said.push(c),
        }
        i += 1;
    }
    said.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Where a footnote's "[12]" or "[3, 4]" starting at `open` closes.
fn footnote_end(chars: &[char], open: usize) -> Option<usize> {
    let close = open + chars[open..].iter().position(|&c| c == ']')?;
    let inside = &chars[open + 1..close];
    (inside.iter().any(char::is_ascii_digit) && inside.iter().all(|&c| c.is_ascii_digit() || matches!(c, ',' | '-' | ' '))).then_some(close)
}

/// The end of something said in brackets or quotes: `then` before any stop it ended on, and a comma for a pause before
/// more words.
fn pause(said: &mut String, rest: &[char], then: &str) {
    let stops = |c: &char| matches!(c, '.' | ',' | ';' | ':' | '!' | '?');
    said.truncate(said.trim_end().len());
    if !then.is_empty() {
        let stop = said.chars().last().filter(stops);
        if stop.is_some() {
            said.pop();
        }
        said.push(',');
        said.push_str(then);
        said.extend(stop);
    }
    let next = rest.iter().find(|c| !c.is_whitespace());
    if next.is_some_and(|c| c.is_alphanumeric()) && !said.chars().last().is_some_and(|c| stops(&c)) {
        said.push(',');
    }
    if !next.is_some_and(stops) {
        said.push(' ');
    }
}

fn ends_sentence(text: &str) -> bool {
    text.trim_end_matches(['"', '\'', ')', ']', '\u{201d}', '\u{2019}']).ends_with(['.', '!', '?', '\u{2026}'])
}

/// A text being read aloud: where it goes on from after a stop, and what the voice has been handed since it last started.
#[derive(Debug)]
pub struct Reader {
    pub text: Text,
    /// The first piece of the sentence the last stop came in.
    place: usize,
    /// Where the voice last started, and the next piece to hand it.
    from: usize,
    next: usize,
    /// A line to say before the first piece, and whether the voice has it.
    lead: Option<(String, bool)>,
    /// The piece last handed to the voice; none when it was the lead.
    handed: Option<usize>,
    on: Option<OnPage>,
}

impl Reader {
    /// Ready to read from the start of the sentence `place` is in, saying `lead` first.
    pub fn new(text: Text, place: usize, lead: Option<&str>) -> Self {
        let place = text.sentence_of(place);
        Self { text, place, from: place, next: place, lead: lead.map(|lead| (lead.to_string(), false)), handed: None, on: None }
    }

    /// A Library page's reading, which its note names.
    pub fn on_page(self, on: OnPage) -> Self {
        Self { on: Some(on), ..self }
    }

    /// The piece it goes on from: the first of the sentence the last stop came in.
    pub fn place(&self) -> usize {
        self.place
    }

    /// Starts the voice again at the place: what it had been handed was dropped with the stop.
    pub fn go_on(&mut self) {
        (self.from, self.next) = (self.place, self.place);
    }

    /// The next piece for the voice, once what waits to be heard runs low and nothing is still being made.
    pub fn next_piece(&mut self, waiting: Duration, making: usize) -> Option<String> {
        if making > 0 || waiting >= AHEAD {
            return None;
        }
        if let Some((lead, given)) = self.lead.as_mut().filter(|(_, given)| !given) {
            *given = true;
            self.handed = None;
            return Some(lead.clone());
        }
        let piece = self.text.pieces.get(self.next)?.clone();
        self.handed = Some(self.next);
        self.next += 1;
        Some(piece)
    }

    /// Where the page shows the piece last handed to the voice, when it does.
    pub fn handed_shown(&self) -> Option<Shown> {
        self.handed.and_then(|piece| self.text.shown.get(piece).copied().flatten())
    }

    /// Everything has been handed to the voice.
    pub fn all_given(&self) -> bool {
        self.lead.as_ref().is_none_or(|(_, given)| *given) && self.next >= self.text.len()
    }

    /// Stopped, with `said` what the voice had started saying of what it was handed since it last started, or none
    /// when it had said all of it: the reading goes on from the start of the sentence the stop came in. Returns the
    /// piece it came in.
    pub fn stopped(&mut self, said: Option<&str>) -> usize {
        let lead = self.lead.take();
        let started = match said {
            None => self.next - self.from,
            Some(mut said) => {
                if let Some((lead, true)) = &lead {
                    said = said.strip_prefix(lead.as_str()).unwrap_or(said).trim_start();
                }
                // Counted in words: the voice joins what it started with spaces, and says each part of a dashed piece
                // on its own with a bip between, so a piece it started may be only partly there.
                let said = words(said).len();
                let (mut heard, mut started) = (0, 0);
                for piece in &self.text.pieces[self.from..self.next] {
                    if heard >= said {
                        break;
                    }
                    (heard, started) = (heard + words(piece).len(), started + 1);
                }
                started
            }
        };
        let stopped_in = (self.from + started).saturating_sub(1).max(self.from);
        self.place = self.text.sentence_of(stopped_in);
        self.next = self.place;
        stopped_in
    }

    /// What memory keeps of it at `at`, in seconds: where it goes on, never its words.
    pub fn saved(&self, at: i64) -> Saved {
        Saved {
            link: self.text.link.clone(),
            title: self.text.title.clone(),
            place: self.place,
            anchor: self.text.anchor(self.place),
            at,
            offered: false,
        }
    }

    /// The note that goes with their next turns, after a stop in `piece`.
    pub fn riding(&self, piece: usize) -> Riding {
        let read = self.text.just_read(piece);
        let (note, place) = match &self.on {
            Some(on) => {
                let so_far = match &on.taught {
                    Some(words) => words.clone(),
                    None => self.text.pieces[..=piece.min(self.text.len().saturating_sub(1))].join(" "),
                };
                (
                    paused_on(on, &tail(&so_far, PAGE_CHARS), &read),
                    format!("(You're partway through {}; they'll say when to go on.)", on.doing()),
                )
            }
            None => {
                let (title, site) = (&self.text.title, site(&self.text.link));
                let place = format!("(You're partway through reading \"{title}\" ({site}) aloud to them; they'll say when to go on.)");
                (paused(title, &site, &read), place)
            }
        };
        Riding { note, place, turns: RIDES_FOR, read }
    }
}

/// What memory keeps of an unfinished reading: where it goes on, never its words.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Saved {
    pub link: String,
    pub title: String,
    /// The piece it goes on from, and that sentence's first words, to find it in the page fetched anew.
    pub place: usize,
    pub anchor: String,
    /// When it last stopped, in seconds.
    pub at: i64,
    /// Fren has offered to go on with it at a hello: once is enough.
    pub offered: bool,
}

impl Saved {
    /// Where to go on in the page as it reads now; none when the sentence it stopped in is gone from it.
    pub fn place_in(&self, text: &Text) -> Option<usize> {
        text.find(&self.anchor)
    }
}

/// What was just read, going with their next few turns while the reading is paused, so a question about a word or a
/// line gets the text, not a guess; after those, only where it is, for as long as it stays paused.
#[derive(Debug, Clone, PartialEq)]
pub struct Riding {
    note: String,
    place: String,
    turns: u8,
    read: String,
}

impl Riding {
    /// What was just read when it stopped.
    pub fn read(&self) -> &str {
        &self.read
    }

    pub fn this_turn(&mut self) -> String {
        if self.turns == 0 {
            return self.place.clone();
        }
        self.turns -= 1;
        self.note.clone()
    }
}

/// Fren's question once the talk about a stop goes quiet: going back is theirs to choose.
pub fn offer(title: &str) -> String {
    if title.split_whitespace().count() <= TITLE_WORDS { format!("Back to \"{title}\"?") } else { "Back to the article?".to_string() }
}

/// The note under what they say while a reading is paused.
fn paused(title: &str, site: &str, just_read: &str) -> String {
    format!(
        "(You're reading \"{title}\" ({site}) aloud to them, and they stopped you to talk. The last you read: \"{just_read}\" \
         If they ask about a word, a line or what it means, answer from this, in your own words. You haven't read past it, \
         so don't guess what comes next, and don't offer to carry on reading: they'll say when.)"
    )
}

impl OnPage {
    /// "reading \"Microeconomics\" aloud to them, page 12 of 40, in \"Elasticity\"".
    fn doing(&self) -> String {
        let (book, page, pages) = (&self.book, self.page, self.pages);
        let doing = if self.taught.is_some() { "teaching" } else { "reading" };
        let heading = self
            .heading
            .as_ref()
            .filter(|heading| !heading.is_empty() && !heading.eq_ignore_ascii_case(book))
            .map_or(String::new(), |h| format!(", in \"{h}\""));
        format!("{doing} \"{book}\" aloud to them, page {page} of {pages}{heading}")
    }
}

/// The note under what they say while a Library page's reading is paused: the place, the page so far and the last lines.
fn paused_on(on: &OnPage, so_far: &str, just_said: &str) -> String {
    let last = if on.taught.is_some() { "The last you said" } else { "The last you read" };
    format!(
        "(You're {}, and they stopped you to talk. The page so far: \"{so_far}\" {last}: \"{just_said}\" If they ask \
         about a word, a line, the page or what it means, answer from this, in your own words. You haven't read past it, so \
         don't guess what comes next, and don't offer to carry on: they'll say when.)",
        on.doing()
    )
}

/// The last `most` characters of `words` or fewer, from a word's start, marked as cut.
fn tail(words: &str, most: usize) -> String {
    if words.len() <= most {
        return words.to_string();
    }
    let mut from = words.len() - most;
    while !words.is_char_boundary(from) {
        from += 1;
    }
    let rest = &words[from..];
    let rest = rest.split_once(char::is_whitespace).map_or(rest, |(_, after)| after);
    format!("\u{2026}{}", rest.trim_start())
}

/// What goes under a hello that starts a conversation, when there's a reading to go on with: `start` and `hello` are
/// the opening's own words (`mind::opening`).
pub fn opening(saved: &Saved, start: &str, hello: &str) -> String {
    format!(
        "{start} Last time you were reading \"{}\" ({}) aloud to them, and they stopped partway. {hello} ask whether \
         they'd like you to carry on with it, in a few words. Don't say \"I remember\".)",
        saved.title,
        site(&saved.link)
    )
}

/// The site a link is on, as people say it: "bbc.com" for "https://www.bbc.com/news/…".
fn site(link: &str) -> String {
    if link.starts_with("library:") {
        return "their Library".to_string();
    }
    let host = link.split("://").nth(1).unwrap_or(link).split(['/', '?', '#']).next().unwrap_or_default();
    host.trim_start_matches("www.").to_string()
}

// Said before "read": "Fren, could you please just read me this".
const BEFORE_READ: &[&str] =
    &["fren", "friend", "hey", "hi", "ok", "okay", "please", "can", "could", "would", "will", "you", "now", "so", "and", "just", "also"];
// Around what "read" points at: "read it to me", "read that out loud for us".
const AROUND_POINTING: &[&str] = &["me", "us", "out", "loud", "aloud", "to", "for", "please", "fren", "friend", "now"];
// What "read me that" points at: the story Fren just told, or the page it just found.
const POINTERS: &[&str] = &["that", "it", "this"];
const THE: &[&str] = &["the", "that", "this"];
// Between "the" and the page: "the entire article", "the full blog post". Only the first: a lookup keeps one page.
const WHICH: &[&str] = &["whole", "entire", "full", "complete", "first", "top", "blog", "news"];
const PAGES: &[&str] = &["article", "story", "post", "blog", "piece", "page", "one", "thing"];
// After the page, pointing back at it: "the article you just found", "the story you told me about".
const FOUND: &[&str] = &["you", "just", "found", "mentioned", "got", "looked", "up", "told", "about"];
// Each asks, all on its own, to go on with a reading that's paused. "What happens next?" means it too: asked it, the
// Mind talked around the last line instead (reads_aloud_with_them).
const GO_ON: &[&str] = &[
    "go on",
    "carry on",
    "continue",
    "keep going",
    "go ahead",
    "resume",
    "where were we",
    "where was i",
    "back to it",
    "let's carry on",
    "let's continue",
    "let's keep going",
    "let's go on",
    "let's go back",
    "go back to it",
    "carry on with it",
    "go on with it",
    "continue with it",
    "finish it",
    "what happens next",
    "what happened next",
    "what comes next",
    "what's next",
    "then what",
    "and then",
    "and then what",
];
// These name the reading, so they also reach one kept from another day.
const BACK_TO_READING: &[&str] = &[
    "keep reading",
    "read on",
    "carry on reading",
    "continue reading",
    "go on reading",
    "back to reading",
    "back to the reading",
    "back to the article",
    "back to the story",
    "back to the book",
    "go back to the article",
    "go back to reading",
    "carry on with the article",
    "carry on with the reading",
    "continue the article",
    "finish the article",
    "finish reading it",
    "finish reading",
    "where did we stop reading",
    "pick up the reading",
    "go on with my reading",
    "go on with the reading",
    "carry on with my reading",
    "continue my reading",
    "back to my reading",
    "continue the reading",
    "continue with the reading",
    "continue teaching",
    "keep teaching",
    "carry on teaching",
    "go on teaching",
    "continue the lesson",
    "continue with the lesson",
    "carry on with the lesson",
    "back to the lesson",
    "go back to the lesson",
];
const STOP_READING: &[&str] = &[
    "stop reading",
    "stop reading it",
    "stop reading that",
    "stop the reading",
    "no more reading",
    "enough reading",
    "that's enough reading",
    "done reading",
    "i'm done reading",
    "we're done reading",
    "let's stop reading",
    "forget the article",
    "forget the reading",
];
const YES: &[&str] = &[
    "yes",
    "yeah",
    "yep",
    "yup",
    "sure",
    "ok",
    "okay",
    "alright",
    "please",
    "yes please",
    "sure thing",
    "why not",
    "go for it",
    "do it",
    "let's do it",
    "let's",
    "absolutely",
    "definitely",
    "of course",
    "mm hmm",
    "uh huh",
];
// A no wherever it's said in the line: "Not now", "Okay, maybe later".
const NO: &[&str] = &["no", "nope", "nah", "not", "later", "enough", "don't", "dont"];
// Words around such a request that don't change it: "Okay Fren, carry on please".
const BESIDE: &[&str] = &[
    "fren", "friend", "ok", "okay", "alright", "right", "yes", "yeah", "sure", "please", "now", "then", "so", "um", "uh", "oh", "cool",
    "great",
];

/// Whether the words are one of `phrases`, with only words that don't change it around them, in any of the forms an ask
/// is said (`text::ask_forms`): "Frank, continue", "Go on, go on", "yeah, continue reading the book".
pub(super) fn whole(text: &str, phrases: &[&str]) -> bool {
    let all = words(text);
    let core: Vec<&str> = all.iter().map(String::as_str).filter(|word| !BESIDE.contains(word)).collect();
    phrases.contains(&all.join(" ").as_str())
        || (!core.is_empty() && phrases.contains(&core.join(" ").as_str()))
        || ukoo_core::text::ask_forms(text, BESIDE).iter().any(|form| phrases.contains(&form.as_str()))
}

/// What the words ask to have read, if they ask to: a link given after "read", or "read me that" for the story Fren just
/// told or the page it just found.
pub fn asked_to_read(text: &str) -> Option<Source> {
    let all = words(text);
    let read = all.iter().position(|word| !BEFORE_READ.contains(&word.as_str()))?;
    if all[read] != "read" {
        return None;
    }
    let link = text
        .split_whitespace()
        .map(|word| word.trim_matches(|c: char| "<>()[]\"',.!?;\u{201c}\u{201d}".contains(c)))
        .find(|word| word.starts_with("https://") || word.starts_with("http://"));
    if let Some(link) = link {
        return Some(Source::Link(link.to_string()));
    }
    let rest: Vec<&str> = all[read + 1..].iter().map(String::as_str).filter(|word| !AROUND_POINTING.contains(word)).collect();
    points_back(&rest).then_some(Source::Told)
}

/// Whether the words after "read" point at what Fren just told or found: "it all", "the entire article", "the post you found".
fn points_back(rest: &[&str]) -> bool {
    let rest = match rest.iter().position(|word| *word == "you") {
        Some(you) if you > 0 && rest[you..].iter().all(|word| FOUND.contains(word)) => &rest[..you],
        _ => rest,
    };
    match rest {
        [pointer] => POINTERS.contains(pointer),
        ["it", "all"] | ["all", "of", "it"] => true,
        [the, between @ .., page] => {
            THE.contains(the) && PAGES.contains(page) && between.len() <= 2 && between.iter().all(|word| WHICH.contains(word))
        }
        _ => false,
    }
}

/// Whether the words ask to go on with a reading: any way of saying so while one is paused (`paused`), only words that
/// name the reading otherwise.
pub fn goes_on(text: &str, paused: bool) -> bool {
    whole(text, BACK_TO_READING) || (paused && whole(text, GO_ON))
}

pub fn stops_reading(text: &str) -> bool {
    whole(text, STOP_READING)
}

/// Whether the words, all of them, say yes.
pub fn says_yes(text: &str) -> bool {
    YES.contains(&unfilled(text).join(" ").as_str())
}

/// Whether the words open with a yes and only keep it going after it, as `manners::minimal` counts: "Yep, I see him."
/// A "but" or a no after it makes it no yes: "Yes, but first…", "Okay, not yet".
pub fn leads_with_yes(text: &str) -> bool {
    let words = unfilled(text);
    !text.contains('?')
        && (1..=words.len()).any(|n| {
            let rest = &words[n..];
            YES.contains(&words[..n].join(" ").as_str())
                && manners::minimal(&rest.join(" "))
                && !rest.iter().any(|word| *word == "but" || NO.contains(&word.as_str()))
        })
}

/// Whether any of the words says no: "Not yet", "Nah, later".
pub fn says_no(text: &str) -> bool {
    words(text).iter().any(|word| NO.contains(&word.as_str()))
}

/// The words, without those said around a yes that don't change it.
fn unfilled(text: &str) -> Vec<String> {
    words(text).into_iter().filter(|word| !matches!(word.as_str(), "fren" | "friend" | "oh" | "um" | "uh")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const LINK: &str = "https://www.example.com/news/batteries?ref=home";
    const WORDS: &str = "Batteries got cheap. Prices fell by 90% in a decade, and nobody saw it coming. \
                         Dr. Ann Wanjiru, who studies them, says the drop isn't over! What comes next?";

    fn text() -> Text {
        Text::new(LINK, Some("Why batteries got cheap"), WORDS)
    }

    #[test]
    fn reads_the_title_then_the_words_a_clause_at_a_time() {
        let text = text();
        assert_eq!(
            text.pieces,
            [
                "Why batteries got cheap.",
                "Batteries got cheap.",
                "Prices fell by 90% in a decade,",
                "and nobody saw it coming.",
                "Dr. Ann Wanjiru, who studies them,",
                "says the drop isn't over!",
                "What comes next?",
            ]
        );
        assert_eq!(text.starts, [true, true, true, false, true, false, true], "\"Dr.\" alone doesn't end a sentence");
        let untitled = Text::new(LINK, None, WORDS);
        assert_eq!(untitled.title, "example.com", "no title: the site stands in, and nothing extra is read");
        assert_eq!(untitled.pieces[0], "Batteries got cheap.");
    }

    #[test]
    fn a_web_page_keeps_its_words_to_sum_up_and_a_library_page_does_not() {
        assert_eq!(text().page(), Some(Page { title: "Why batteries got cheap".into(), words: WORDS.into() }));
        let (library, _) = Text::of_parts("library:1/2", "Data", &[(0, "Some words here.".into())]);
        assert_eq!(library.page(), None);
    }

    #[test]
    fn says_its_brackets_and_quotes() {
        assert_eq!(marked("can find it again later (databases)"), "can find it again later in brackets, databases");
        assert_eq!(
            marked("an expensive operation (caches), to speed up reads."),
            "an expensive operation in brackets, caches, to speed up reads."
        );
        assert_eq!(marked("such as [sic] this"), "such as in brackets, sic, this");
        assert_eq!(marked("She said \"no.\" Then left."), "She said quote, no, end quote. Then left.");
        assert_eq!(marked("the \u{201c}grid\u{201d} was slow"), "the quote, grid, end quote, was slow");
        assert_eq!(marked("It rose 90%[12] in a year[3, 4]."), "It rose 90% in a year.");
        assert_eq!(marked("Batteries got cheap."), "Batteries got cheap.");
        let (text, _) = Text::of_parts(LINK, "Data", &[(0, "Remember an operation (caches). Search by keyword (search indexes).".into())]);
        assert_eq!(text.pieces, ["Remember an operation in brackets, caches.", "Search by keyword in brackets, search indexes."]);
    }

    #[test]
    fn hands_the_voice_a_piece_only_as_it_runs_low() {
        let mut reader = Reader::new(text(), 0, None);
        assert_eq!(reader.next_piece(Duration::ZERO, 1).as_deref(), None, "one is still being made");
        assert_eq!(reader.next_piece(AHEAD, 0).as_deref(), None, "enough waits to be heard");
        assert_eq!(reader.next_piece(Duration::from_secs(1), 0).as_deref(), Some("Why batteries got cheap."));
        for _ in 1..text().len() {
            assert!(!reader.all_given());
            assert!(reader.next_piece(Duration::ZERO, 0).is_some());
        }
        assert!(reader.all_given() && reader.next_piece(Duration::ZERO, 0).is_none());
    }

    #[test]
    fn a_stop_goes_back_to_the_start_of_its_sentence() {
        let mut reader = Reader::new(text(), 0, None);
        for _ in 0..4 {
            reader.next_piece(Duration::ZERO, 0);
        }
        let said = "Why batteries got cheap. Batteries got cheap. Prices fell by 90% in a decade,";
        assert_eq!(reader.stopped(Some(said)), 2, "the stop came in the third piece");
        assert_eq!(reader.place, 2);
        reader.go_on();
        assert_eq!(reader.next_piece(Duration::ZERO, 0).as_deref(), Some("Prices fell by 90% in a decade,"));
        reader.next_piece(Duration::ZERO, 0);
        let said = "Prices fell by 90% in a decade, and nobody saw it coming.";
        assert_eq!(reader.stopped(Some(said)), 3, "mid-sentence, so back to where the sentence began");
        assert_eq!(reader.place, 2);
        reader.go_on();
        reader.next_piece(Duration::ZERO, 0);
        assert_eq!(reader.stopped(Some("")), 2, "stopped before a word was said");
        assert_eq!(reader.place, 2);
        reader.go_on();
        (0..3).for_each(|_| _ = reader.next_piece(Duration::ZERO, 0));
        assert_eq!(reader.stopped(None), 4, "the voice had said all three pieces it was handed");
        assert_eq!(reader.place, 4);
    }

    #[test]
    fn a_line_said_first_isnt_counted_as_the_reading() {
        let mut reader = Reader::new(text(), 0, Some(CHANGED));
        assert_eq!(reader.next_piece(Duration::ZERO, 0).as_deref(), Some(CHANGED));
        reader.next_piece(Duration::ZERO, 0);
        reader.next_piece(Duration::ZERO, 0);
        assert_eq!(reader.stopped(Some(&format!("{CHANGED} Why batteries got cheap. Batteries got cheap."))), 1);
        reader.go_on();
        assert_eq!(reader.next_piece(Duration::ZERO, 0).as_deref(), Some("Batteries got cheap."), "said once");
    }

    #[test]
    fn a_dashed_piece_counts_as_the_voice_says_it() {
        let dashed = || Text::new(LINK, None, "It began. The grid\u{2014}built for coal\u{2014}is slow to change. Nobody minds.");
        let mut reader = Reader::new(dashed(), 0, None);
        (0..3).for_each(|_| _ = reader.next_piece(Duration::ZERO, 0));
        // The voice says the words on either side of each dash on their own, with a bip between.
        assert_eq!(reader.stopped(Some("It began. The grid built for coal is slow to change. Nobody minds.")), 2);
        let mut reader = Reader::new(dashed(), 0, None);
        (0..3).for_each(|_| _ = reader.next_piece(Duration::ZERO, 0));
        assert_eq!(reader.stopped(Some("It began. The grid built for coal")), 1, "partway through the dashed piece");
        assert_eq!(reader.place, 1);
    }

    #[test]
    fn finds_its_place_in_a_page_that_moved() {
        let mut reader = Reader::new(text(), 0, None);
        (0..6).for_each(|_| _ = reader.next_piece(Duration::ZERO, 0));
        let said = "Why batteries got cheap. Batteries got cheap. Prices fell by 90% in a decade, and nobody saw it coming. \
                    Dr. Ann Wanjiru, who studies them,";
        assert_eq!(reader.stopped(Some(said)), 4);
        let saved = reader.saved(100);
        assert_eq!((saved.place, saved.anchor.as_str()), (4, "dr ann wanjiru who studies them says the drop isn't"));
        let moved = Text::new(LINK, Some("Why batteries got cheap"), &format!("An update came first. {WORDS}"));
        assert_eq!(saved.place_in(&moved), Some(5), "a sentence was added above it");
        let gone = Text::new(LINK, Some("Why batteries got cheap"), "Batteries got cheap. Then the story was rewritten.");
        assert_eq!(saved.place_in(&gone), None);
        let kept: Saved = serde_json::from_str(&serde_json::to_string(&saved).unwrap()).unwrap();
        assert_eq!(kept, saved);
    }

    #[test]
    fn what_was_just_read_goes_with_their_next_turns() {
        let text = text();
        assert_eq!(text.just_read(3), "Batteries got cheap. Prices fell by 90% in a decade, and nobody saw it coming.");
        assert_eq!(text.just_read(2), "Batteries got cheap. Prices fell by 90% in a decade,", "only up to where it stopped");
        assert_eq!(text.just_read(0), "Why batteries got cheap.");
        let mut riding = Reader::new(text, 0, None).riding(2);
        let note = riding.this_turn();
        assert!(note.contains("\"Why batteries got cheap\" (example.com)"), "{note}");
        assert!(note.contains("The last you read: \"Batteries got cheap. Prices fell by 90% in a decade,\""), "{note}");
        assert_eq!((riding.this_turn(), riding.this_turn()), (note.clone(), note), "three turns");
        let place = riding.this_turn();
        assert_eq!(
            place,
            "(You're partway through reading \"Why batteries got cheap\" (example.com) aloud to them; they'll say when to go on.)"
        );
        assert_eq!(riding.this_turn(), place, "and its place for as long as it's paused");
    }

    #[test]
    fn a_library_pages_note_names_its_place_and_the_page_so_far() {
        let on = OnPage { book: "Microeconomics".into(), page: 12, pages: 40, heading: Some("Elasticity".into()), taught: None };
        let mut riding = Reader::new(text(), 0, None).on_page(on.clone()).riding(3);
        let note = riding.this_turn();
        assert!(note.starts_with("(You're reading \"Microeconomics\" aloud to them, page 12 of 40, in \"Elasticity\""), "{note}");
        assert!(
            note.contains("The page so far: \"Why batteries got cheap. Batteries got cheap. Prices fell by 90% in a decade, and nobody saw it coming.\""),
            "{note}"
        );
        (0..2).for_each(|_| _ = riding.this_turn());
        assert_eq!(
            riding.this_turn(),
            "(You're partway through reading \"Microeconomics\" aloud to them, page 12 of 40, in \"Elasticity\"; they'll say when to go on.)"
        );
        let taught = OnPage { taught: Some("Elasticity is how much demand moves with price.".into()), heading: None, ..on };
        let note = Reader::new(text(), 0, None).on_page(taught).riding(0).this_turn();
        assert!(note.starts_with("(You're teaching \"Microeconomics\" aloud to them, page 12 of 40, and"), "{note}");
        assert!(note.contains("The page so far: \"Elasticity is how much") && note.contains("The last you said:"), "{note}");
    }

    #[test]
    fn a_long_page_so_far_keeps_its_end() {
        let words = format!("{} the last words.", "Elasticity matters here. ".repeat(100));
        let cut = tail(&words, PAGE_CHARS);
        assert!(cut.len() <= PAGE_CHARS + '\u{2026}'.len_utf8() && cut.ends_with("the last words."), "{cut}");
        assert!(cut.starts_with("\u{2026}Elasticity") || cut.starts_with("\u{2026}matters") || cut.starts_with("\u{2026}here."), "{cut}");
        assert_eq!(tail("Short page.", PAGE_CHARS), "Short page.");
        assert_eq!(tail("ab\u{e9}\u{e9} cd", 4), "\u{2026}cd", "cut on a character, then a word");
    }

    #[test]
    fn catches_what_asks_for_a_reading() {
        let link = Some(Source::Link("https://example.com/a".to_string()));
        assert_eq!(asked_to_read("read https://example.com/a"), link);
        assert_eq!(asked_to_read("Fren, can you read me this? <https://example.com/a>."), link);
        assert_eq!(asked_to_read("Please read this one out: https://example.com/a"), link);
        for told in [
            "Read me that.",
            "read it to me please",
            "Could you read me the whole article?",
            "Okay, read that one out.",
            "can you read out the first article",
            "can you read out the entire article?",
            "Just read it all out loud.",
            "Read me the full blog post you found.",
            "Could you read the story you told me about?",
        ] {
            assert_eq!(asked_to_read(told), Some(Source::Told), "{told}");
        }
        for not in [
            "I read https://example.com/a yesterday",
            "read me a story",
            "Read",
            "What did you read?",
            "Can you read?",
            "Read the second article.",
            "Can you read the room?",
            "Read me the news.",
        ] {
            assert_eq!(asked_to_read(not), None, "{not}");
        }
    }

    #[test]
    fn no_everyday_line_asks_for_a_reading() {
        let lines = include_str!("../../evals/everyday.txt").lines().map(str::trim);
        let caught: Vec<&str> = lines.filter(|line| !line.starts_with('#') && asked_to_read(line).is_some()).collect();
        assert!(caught.is_empty(), "everyday talk read aloud: {caught:?}");
    }

    #[test]
    fn catches_going_on_stopping_and_yes() {
        for go in [
            "Carry on.",
            "Okay Fren, go on please",
            "Where were we?",
            "Right, back to it.",
            "continue",
            "So what happens next?",
            "And then?",
        ] {
            assert!(goes_on(go, true), "{go}");
            assert!(!goes_on(go, false), "{go} could be about anything with no reading paused");
        }
        for named in ["Carry on reading.", "Back to the article, Fren.", "Keep reading", "finish the article please"] {
            assert!(goes_on(named, false), "{named}");
        }
        for not in ["Go on, what did he mean?", "carry on with your day", "Where were we going?", "What's the next bit about?"] {
            assert!(!goes_on(not, true), "{not}");
        }
        assert!(stops_reading("Okay, stop reading.") && stops_reading("that's enough reading"));
        assert!(!stops_reading("stop") && !stops_reading("Stop reading my mind!"), "a bare stop only pauses");
        for yes in ["Yes.", "yeah", "Sure, Fren.", "Yes please!", "Mm-hmm"] {
            assert!(says_yes(yes), "{yes}");
        }
        for not in ["No.", "Not now.", "Yes, but first tell me what that word means.", "Sure it was?"] {
            assert!(!says_yes(not), "{not}");
        }
        // A yes with a few words after it, as said once.
        for yes in ["Yep, I see him.", "Sure, sounds good.", "Okay, cool.", "Yes please!", "Mm-hmm, I see", "Sure."] {
            assert!(leads_with_yes(yes), "{yes}");
        }
        for not in [
            "So",
            "No.",
            "Okay, not yet.",
            "Yes, but first tell me what that word means.",
            "Sure it was?",
            "Yes, and then explain it again",
        ] {
            assert!(!leads_with_yes(not), "{not}");
        }
        for no in ["No.", "Not now.", "Nah, later", "That's enough for today", "I don't want to"] {
            assert!(says_no(no), "{no}");
        }
        for not in ["So", "Sure.", "Yep, I see him.", "Nobody knows"] {
            assert!(!says_no(not), "{not}");
        }
    }

    #[test]
    fn no_everyday_line_goes_back_to_a_reading() {
        let lines = include_str!("../../evals/everyday.txt").lines().map(str::trim);
        let caught: Vec<&str> = lines.filter(|line| !line.starts_with('#') && (goes_on(line, false) || stops_reading(line))).collect();
        assert!(caught.is_empty(), "everyday talk taken for a reading's: {caught:?}");
    }

    #[test]
    fn going_on_is_caught_as_its_said_in_a_lesson() {
        // Lines said in a lesson that went to the Mind instead.
        for paused in ["Frank, continue.", "Go on, go on."] {
            assert!(goes_on(paused, true), "{paused}");
        }
        for named in [
            "Friend continued reading.",
            "Yeah, continue reading the book.",
            "There's a lot of things wrong with Dolingo, anyways. Anyways, let's continue reading the book.",
            "Continue the lesson, Fren.",
            "Keep teaching.",
        ] {
            assert!(goes_on(named, false), "{named}");
        }
        assert!(!goes_on("I continued reading it after work.", false));
    }

    #[test]
    fn offers_by_title_when_its_short() {
        assert_eq!(offer("Why batteries got cheap"), "Back to \"Why batteries got cheap\"?");
        assert_eq!(offer("Why batteries and solar panels got so cheap so fast"), "Back to the article?");
    }

    #[test]
    fn names_the_site_as_people_do() {
        assert_eq!(site(LINK), "example.com");
        assert_eq!(site("http://blog.example.org"), "blog.example.org");
    }
}
