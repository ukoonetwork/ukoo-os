//! How a reply's words come out: not opening with their words said back, no second question in a row, nothing said
//! twice, a cut reply ending in "…".

use std::time::Duration;

use serde_json::Value;

use crate::Message;
use crate::contract;
use crate::flourish;
use crate::steps;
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

// How a line starts when it asks Fren for something: "Give me…", "Can you…", "I want you to…".
const ASKING: &[&str] = &[
    "give me",
    "tell me",
    "show me",
    "teach me",
    "find me",
    "get me",
    "make me",
    "write me",
    "read me",
    "send me",
    "help me",
    "explain",
    "describe",
    "define",
    "list",
    "make",
    "create",
    "write",
    "draw",
    "build",
    "find",
    "look up",
    "search",
    "check",
    "compare",
    "summarize",
    "summarise",
    "recommend",
    "suggest",
    "translate",
    "can you",
    "could you",
    "would you",
    "will you",
    "i want you to",
    "i need you to",
    "i'd like you to",
    // As speech recognition writes it: once "I would like you to create a report…" was taken for telling, and got "Yeah.".
    "i would like you to",
    "please",
];

// Words before a request that leave it one: "So, give me…", "Okay Fren, tell me…".
const BEFORE_ASKING: &[&str] = &[
    "so", "okay", "ok", "well", "um", "uh", "erm", "er", "hmm", "hm", "hey", "fren", "alright", "right", "now", "yeah", "yes", "oh", "just",
];

// A question typed without its "?": "what does it take…" opens on a question word and then one of AFTER_ASKING, where
// "what I did yesterday…" and "when we got there…" tell something.
const QUESTION_WORDS: &[&str] = &["what", "how", "why", "who", "when", "where", "which"];
const AFTER_ASKING: &[&str] = &[
    "do", "does", "did", "is", "are", "was", "were", "can", "could", "should", "would", "will", "has", "have", "if", "about", "much",
    "many", "long", "far", "often", "old", "come", "kind", "one", "of",
];
// The same from its other end: "should I learn C first…", "is there a faster way…".
const ASKING_FIRST: &[&str] = &["do", "does", "did", "is", "are", "was", "were", "should", "can", "could", "would", "will", "has", "have"];
const ASKED_OF: &[&str] = &["i", "you", "we", "they", "he", "she", "it", "there", "this", "that", "anyone", "anybody", "someone"];

// A need said anywhere in a line asks for an answer, with no question in it: once "I just need to know how to
// monetize it. You're not even helping." was taken for telling, and got "Yeah.".
const NEEDS: &[&str] = &[
    "i need to know",
    "i want to know",
    "i'd like to know",
    "i need help",
    "i need your",
    "what do you think",
    "help me",
    "not helping",
    "i have a question",
    "quick question",
];
// Words inside a need that leave it one: "I just need to know", "you're not even helping".
const INSIDE_A_NEED: &[&str] = &["just", "really", "even", "still", "honestly", "actually"];

/// Whether a line asks Fren for something, by how it starts or by a need said in it: someone asking isn't in the middle
/// of telling.
pub fn asks(line: &str) -> bool {
    let words = text::words(line);
    let said = words.iter().map(|word| word.lower.as_str()).filter(|word| !INSIDE_A_NEED.contains(word));
    let whole = format!(" {} ", said.collect::<Vec<_>>().join(" "));
    if NEEDS.iter().any(|need| whole.contains(&format!(" {need} "))) || crate::advice::asked(line) {
        return true;
    }
    let start = words.iter().position(|word| !BEFORE_ASKING.contains(&word.lower.as_str())).unwrap_or(words.len());
    let rest: Vec<&str> = words[start..].iter().map(|word| word.lower.as_str()).collect();
    let spaced = format!(" {} ", rest.join(" "));
    ASKING.iter().any(|asking| spaced.starts_with(&format!(" {asking} "))) || opens_a_question(&rest)
}

// Last words that leave a line unfinished: "…and the whole place was flooded, and".
const CARRYING_ON: &[&str] = &["and", "but", "so", "because", "cause", "or", "then", "the", "a", "an"];
// Before a last "so", words that finish the line with it: "I think so."
const SO_FINISHES: &[&str] = &["think", "hope", "guess", "suppose", "believe"];

/// Whether a line stops part way, on "and", "but", "so" or the like, or trailing off: they've more to tell. In real
/// talk a whole line gets a turn of the other's own far more often than a bare "Yeah.".
pub fn trails_off(line: &str) -> bool {
    let line = line.replace("(laughs)", "");
    let line = line.trim_end();
    if line.ends_with(['-', '\u{2014}', '\u{2026}']) || line.ends_with("...") {
        return true;
    }
    let words = text::words(line);
    match words.as_slice() {
        [.., before, last] if last.lower == "so" => !SO_FINISHES.contains(&before.lower.as_str()),
        [.., last] => CARRYING_ON.contains(&last.lower.as_str()),
        [] => false,
    }
}

/// Whether the words open the way a question does, whatever they end on.
fn opens_a_question(words: &[&str]) -> bool {
    let (Some(first), Some(second)) = (words.first(), words.get(1)) else { return false };
    let shortened = first.split_once('\'').is_some_and(|(word, _)| QUESTION_WORDS.contains(&word));
    shortened
        || (QUESTION_WORDS.contains(first) && AFTER_ASKING.contains(second))
        || (ASKING_FIRST.contains(first) && ASKED_OF.contains(second))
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

/// Whether `line` says one of Fren's lines in `history` again, or a sentence of one word for word.
pub fn says_again(history: &[Message], line: &str) -> bool {
    let said = said_in(history);
    history.iter().filter(|m| m.role == "assistant").any(|m| {
        serde_json::from_str::<Value>(&m.content).ok().and_then(|reply| reply["say"].as_str().map(|say| text::same(line, say)))
            == Some(true)
    }) || sentences(line).iter().any(|mine| said.iter().any(|before| copies(mine, before)))
}

/// What Fren says of `text` written whole in answer to `theirs`, after saying `before`: their words said back at its
/// start are left off, so is a closing question straight after one, and so is a later sentence it said already. A stage
/// direction at its start goes too: only replies laugh or sigh.
pub fn spoken(text: &str, theirs: &str, asked_last: bool, before: &[String]) -> String {
    let (mut echo, mut asking, mut repeating) = (NoEcho::new(theirs), NoSecondQuestion::new(asked_last), NoRepeat::new(before.to_vec()));
    let mut said = repeating.push(&asking.push(&echo.push(&flourish::words(text))));
    said.push_str(&repeating.push(&asking.push(&echo.finish().unwrap_or_default())));
    said.push_str(&repeating.push(&asking.finish().unwrap_or_default()));
    said.push_str(&repeating.finish().unwrap_or_default());
    said.trim().to_string()
}

/// After a question a beat gives room: a closing question is left off, and a beat that still asks anything isn't said.
pub fn giving_room(beat: &str, asked: bool) -> Option<String> {
    let said = spoken(beat, "", asked, &[]);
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

// The most words in a line that asks for nothing: "Yeah, sure.", its name.
const ASKS_NOTHING: usize = 3;

/// Whether a line is short enough that, when the Mind still has only what it said before, Fren says nothing.
pub fn quiet_after(said: &str) -> bool {
    text::words(said).len() <= ASKS_NOTHING
}

// Words that greet, thank or agree and ask for nothing.
const PLEASANTRIES: &[&str] = &[
    "hi",
    "hey",
    "hello",
    "yo",
    "fren",
    "friend",
    "thanks",
    "thank",
    "you",
    "cheers",
    "ok",
    "okay",
    "cool",
    "nice",
    "great",
    "alright",
    "awesome",
    "good",
    "morning",
    "evening",
    "afternoon",
    "there",
    "got",
    "it",
    "sweet",
];

/// Whether a line only greets, thanks or agrees ("hi fren", "cool, thanks"): a note about what was found, under it, had
/// the small Minds say their answer again.
pub fn only_pleasantries(said: &str) -> bool {
    let words = text::words(said);
    !words.is_empty() && words.iter().all(|word| PLEASANTRIES.contains(&word.lower.as_str()))
}

// How many of a sentence's first words, matching the start of one already said, get it held and checked.
const LIKE_BEFORE: usize = 3;

/// Whether `sentence` says `before` again word for word, at LIKE_BEFORE words or more: with only two long words, "I'm
/// Fran, spelled F-R-A-N." was never `same` as itself and opened 18 replies. A shorter one, "Oh no.", may come back.
fn copies(sentence: &str, before: &str) -> bool {
    let lower = |text: &str| text::words(text).into_iter().map(|word| word.lower).collect::<Vec<_>>();
    let mine = lower(sentence);
    mine.len() >= LIKE_BEFORE && mine == lower(before)
}

/// Whether `sentence` says `before` again. Most words the same isn't enough: once, a reminder for a new time was left out
/// as said before.
fn repeats(sentence: &str, before: &str) -> bool {
    (text::same(sentence, before) && text::adds_nothing(sentence, before)) || copies(sentence, before)
}

// A reply that took the Mind this long isn't worth waiting for twice.
const TOO_SLOW_TO_ASK_AGAIN: Duration = Duration::from_secs(3);

/// What Fren does with a reply that was all said before.
#[derive(Debug, PartialEq)]
pub enum OnRepeat {
    AskAgain,
    SayAgain,
    SayNothing,
}

/// On a slow computer another reply takes about as long as this one did, so the line comes back instead. Not a third
/// time, since the small Mind copies what it sees itself repeat: a bare "hello" then gets nothing, as it mostly does when
/// asked for again.
pub fn on_repeat(took: Duration, times: usize, said: &str) -> OnRepeat {
    if took < TOO_SLOW_TO_ASK_AGAIN {
        OnRepeat::AskAgain
    } else if times < 2 {
        OnRepeat::SayAgain
    } else if only_pleasantries(said) {
        OnRepeat::SayNothing
    } else {
        OnRepeat::AskAgain
    }
}

/// Leaves out a sentence Fren already said in this conversation: live, one came back four times in three minutes. A
/// sentence that starts the way one said before did waits until it's whole and goes only if it says something new; the
/// rest go as they come. The first sentence of a reply too: let through so the first sound wasn't held up, the same line
/// came back six times in a row. It goes as soon as its start stops matching, so a new one isn't held.
pub struct NoRepeat {
    before: Vec<String>,
    sentence: String,
    /// How much of `sentence` has gone out.
    sent: usize,
    /// Whether `sentence` is held to be checked, once that's known.
    holding: Option<bool>,
    pub said: String,
    /// The sentences left out, as written.
    pub left_out: String,
    pub dropped: bool,
    /// How often a sentence left out had been said before; the most, of several.
    pub times: usize,
}

impl NoRepeat {
    pub fn new(before: Vec<String>) -> Self {
        Self {
            before,
            sentence: String::new(),
            sent: 0,
            holding: None,
            said: String::new(),
            left_out: String::new(),
            dropped: false,
            times: 0,
        }
    }

    /// What of the reply can go out now.
    pub fn push(&mut self, piece: &str) -> String {
        self.sentence.push_str(piece);
        let mut out = String::new();
        while let Some(end) = sentence_end(&self.sentence) {
            let whole: String = self.sentence.drain(..end).collect();
            out.push_str(&self.ended(whole));
        }
        if self.holding.is_none() {
            self.holding = self.held(&self.sentence);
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
        let holding = self.holding.take().unwrap_or_else(|| self.starts_like_before(&whole));
        let sent = std::mem::take(&mut self.sent);
        let times = if holding { self.before.iter().filter(|before| repeats(&whole, before)).count() } else { 0 };
        if times > 0 {
            self.dropped = true;
            self.times = self.times.max(times);
            self.left_out.push_str(&whole);
            return String::new();
        }
        self.before.push(whole.trim().to_string());
        whole[sent..].to_string()
    }

    /// Whether a sentence still being written is held, once that's known: not as soon as its whole words so far begin no
    /// sentence said before, held once its first LIKE_BEFORE begin one.
    fn held(&self, sentence: &str) -> Option<bool> {
        // A word the next piece may still go on.
        let whole = if sentence.ends_with(char::is_whitespace) {
            sentence
        } else {
            sentence.rsplit_once(char::is_whitespace).map_or("", |(done, _)| done)
        };
        let mine = first_words(whole);
        match (self.before.iter().any(|before| first_words(before).starts_with(&mine)), mine.len()) {
            (false, _) => Some(false),
            (true, LIKE_BEFORE) => Some(true),
            (true, _) => None,
        }
    }

    fn starts_like_before(&self, sentence: &str) -> bool {
        let mine = first_words(sentence);
        mine.len() == LIKE_BEFORE && self.before.iter().any(|before| first_words(before) == mine)
    }
}

// Its former name, which UFren 0.1 and 0.2 learned from 70 training replies and said to a hello.
const OLD_NAME: &str = "Pebble";
// How Fren names itself; only there is the old name its own, since the rover keeps the word.
const NAMES_ITSELF: &[&str] = &["i'm", "i am", "im", "name is", "name's", "call me", "this is", "it's me,", "it's me"];

/// Fren's own name where the Mind called itself by the old one ("Hi, I'm Pebble!"), as the reply streams: a word that
/// may still go on ("Peb") waits for the next piece.
#[derive(Default)]
pub struct OwnName {
    held: String,
    /// The end of what went out, for what came before a name.
    tail: String,
}

impl OwnName {
    pub fn push(&mut self, piece: &str) -> String {
        self.held.push_str(piece);
        let cut = self.held.char_indices().rev().find(|(_, c)| !c.is_alphanumeric()).map_or(0, |(at, c)| at + c.len_utf8());
        let ready: String = self.held.drain(..cut).collect();
        self.out(&ready)
    }

    pub fn finish(&mut self) -> Option<String> {
        let rest = std::mem::take(&mut self.held);
        (!rest.is_empty()).then(|| self.out(&rest))
    }

    fn out(&mut self, ready: &str) -> String {
        let out = own_name_after(&self.tail, ready);
        self.tail.push_str(&out);
        let keep = self.tail.char_indices().rev().nth(15).map_or(0, |(at, _)| at);
        self.tail.drain(..keep);
        out
    }
}

/// `text` with its old name made Fren's where it names itself.
pub fn own_name(text: &str) -> String {
    own_name_after("", text)
}

fn own_name_after(before: &str, text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find(OLD_NAME) {
        let (head, after) = rest.split_at(at);
        let whole_word = !head.ends_with(char::is_alphanumeric) && !after[OLD_NAME.len()..].starts_with(char::is_alphanumeric);
        let leading = format!("{before}{out}{head}").to_lowercase().replace('\u{2019}', "'");
        let leading = leading.trim_end();
        let itself = NAMES_ITSELF
            .iter()
            .any(|name| leading.ends_with(name) && !leading[..leading.len() - name.len()].ends_with(char::is_alphanumeric));
        out.push_str(head);
        out.push_str(if whole_word && itself { contract::NAME } else { OLD_NAME });
        rest = &after[OLD_NAME.len()..];
    }
    out.push_str(rest);
    out
}

/// Leaves out the start of a reply that only says their words back: once, the small Mind opened reply after reply
/// with the line it was answering ("It's doing a lot of work. That's a good sign…"), once with nothing else, and each
/// one in the history made the next likelier. An opening sentence of LIKE_BEFORE words or more that is one of theirs
/// word for word goes, and the next one is checked the same way. A statement of theirs asked back stays ("Kiambu?
/// That's close to Nairobi."), and so does a shorter echo, mostly a hello returned. The reply waits only while its
/// words so far could still be theirs.
pub struct NoEcho {
    theirs: Vec<Sentence>,
    held: String,
    /// Past the opening, where everything goes as it comes.
    through: bool,
    pub dropped: bool,
}

/// A sentence as an echo is told: its words in lower case, and whether it asks.
struct Sentence {
    words: Vec<String>,
    asks: bool,
}

impl Sentence {
    fn of(text: &str) -> Self {
        let words = text::words(text).into_iter().map(|word| word.lower).collect();
        let asks = text.trim_end().trim_end_matches(['"', '\'', ')', '’', '”']).ends_with('?');
        Self { words, asks }
    }
}

impl NoEcho {
    /// For a reply to `theirs`; with none of their sentences long enough to count, nothing is ever held.
    pub fn new(theirs: &str) -> Self {
        let theirs: Vec<Sentence> = sentences(theirs)
            .iter()
            .map(|sentence| Sentence::of(sentence))
            .filter(|sentence| sentence.words.len() >= LIKE_BEFORE)
            .collect();
        Self { through: theirs.is_empty(), theirs, held: String::new(), dropped: false }
    }

    /// What of the reply can go out now.
    pub fn push(&mut self, piece: &str) -> String {
        if self.through {
            return piece.to_string();
        }
        self.held.push_str(piece);
        while let Some(end) = sentence_end(&self.held) {
            if !self.echoes(&self.held[..end]) {
                return self.let_through();
            }
            self.held.drain(..end);
            self.dropped = true;
        }
        if self.could_be_theirs() { String::new() } else { self.let_through() }
    }

    /// The rest, once the reply is complete: nothing when all of it was theirs.
    pub fn finish(&mut self) -> Option<String> {
        if !self.through && self.echoes(&self.held) {
            self.held.clear();
            self.dropped = true;
        }
        let rest = self.let_through();
        (!rest.is_empty()).then_some(rest)
    }

    fn let_through(&mut self) -> String {
        self.through = true;
        std::mem::take(&mut self.held)
    }

    fn echoes(&self, sentence: &str) -> bool {
        let mine = Sentence::of(sentence);
        mine.words.len() >= LIKE_BEFORE && self.theirs.iter().any(|theirs| theirs.words == mine.words && (theirs.asks || !mine.asks))
    }

    /// Whether the whole words held so far begin one of their sentences.
    fn could_be_theirs(&self) -> bool {
        // A word the next piece may still go on.
        let whole = if self.held.ends_with(char::is_whitespace) {
            self.held.as_str()
        } else {
            self.held.rsplit_once(char::is_whitespace).map_or("", |(done, _)| done)
        };
        let mine = Sentence::of(whole).words;
        self.theirs.iter().any(|theirs| theirs.words.starts_with(&mine))
    }
}

/// Opens a reply with `lead`, such as "Actually,", when the engine knows the reply corrects what was just said. After
/// "I can't browse the internet." the 1.7B went on "I can look things up online…", right but never with "Actually"
/// (0 of 42 in corrects_what_it_can_do, the 4B 40), so the two lines sounded like a contradiction. A reply that already
/// opens with the lead's word goes as it comes; any other waits only for its first word.
pub struct LeadsWith {
    lead: Option<&'static str>,
    held: String,
    through: bool,
    pub added: bool,
}

impl LeadsWith {
    /// With no lead, everything goes as it comes.
    pub fn new(lead: Option<&'static str>) -> Self {
        Self { lead, held: String::new(), through: lead.is_none(), added: false }
    }

    /// What of the reply can go out now.
    pub fn push(&mut self, piece: &str) -> String {
        if self.through {
            return piece.to_string();
        }
        self.held.push_str(piece);
        let opening = self.held.trim_start();
        if opening.find(|c: char| c.is_whitespace() || c == ',').is_none() {
            return String::new();
        }
        self.lead_in()
    }

    /// The rest, once the reply is complete.
    pub fn finish(&mut self) -> Option<String> {
        let rest = if self.through || self.held.trim().is_empty() { std::mem::take(&mut self.held) } else { self.lead_in() };
        (!rest.is_empty()).then_some(rest)
    }

    /// `say` as it went out: the lead before it when one was added.
    pub fn onto(&self, say: &str) -> String {
        match self.lead.filter(|_| self.added) {
            Some(lead) => format!("{lead} {}", lowered(say.trim_start())),
            None => say.to_string(),
        }
    }

    fn lead_in(&mut self) -> String {
        self.through = true;
        let held = std::mem::take(&mut self.held);
        let Some(lead) = self.lead else { return held };
        let word = |text: &str| text.trim_start().split(|c: char| !c.is_alphanumeric()).next().unwrap_or_default().to_lowercase();
        if word(&held) == word(lead) {
            return held;
        }
        self.added = true;
        format!("{lead} {}", lowered(held.trim_start()))
    }
}

/// A reply's first letter in lower case after a lead when its first word is a common one; "I" and names stay.
fn lowered(text: &str) -> String {
    const COMMON: [&str; 16] =
        ["none", "no", "the", "that", "this", "it", "it's", "there", "you", "my", "we", "what", "sure", "yes", "of", "only"];
    let first = text.split(|c: char| c.is_whitespace() || c == ',').next().unwrap_or_default().to_lowercase().replace('\u{2019}', "'");
    let mut chars = text.chars();
    match chars.next() {
        Some(c) if COMMON.contains(&first.as_str()) => c.to_lowercase().chain(chars).collect(),
        _ => text.to_string(),
    }
}

/// Their lines since Fren last spoke, before the newest one it's answering now.
pub fn unanswered(messages: &[Message]) -> Vec<String> {
    let Some((_, before)) = messages.split_last() else { return Vec::new() };
    before.iter().rev().take_while(|message| message.role == "user").map(|message| message.content.clone()).collect()
}

/// A sentence this many words long or longer, word for word in something it was given, is a copy.
pub const COPIED_RUN: usize = 8;

/// Leaves out a sentence copied word for word from a note it was given or from their lines it never answered: once the
/// small Mind answered "hi fren" by reading out a lookup's page, and once said back the lyrics a song in the room had
/// put in their lines. A sentence of COPIED_RUN words or more found in one of them goes, anywhere in the reply; a
/// sentence waits only while its words so far run on in one of them.
pub struct NoCopy {
    given: Vec<Vec<String>>,
    held: String,
    /// The sentence under way has left everything given, so it goes as it comes.
    fresh: bool,
    pub dropped: bool,
}

impl NoCopy {
    pub fn new(given: &[String]) -> Self {
        let given = given.iter().map(|text| words_of(text)).filter(|words| words.len() >= COPIED_RUN).collect();
        Self { given, held: String::new(), fresh: false, dropped: false }
    }

    /// What of the reply can go out now.
    pub fn push(&mut self, piece: &str) -> String {
        if self.given.is_empty() {
            return piece.to_string();
        }
        self.held.push_str(piece);
        let mut out = String::new();
        loop {
            let end = sentence_end(&self.held);
            if self.fresh {
                let Some(end) = end else {
                    out.push_str(&std::mem::take(&mut self.held));
                    return out;
                };
                out.extend(self.held.drain(..end));
                self.fresh = false;
                continue;
            }
            match end {
                Some(end) => {
                    if self.copied(&self.held[..end]) {
                        self.dropped = true;
                    } else {
                        out.push_str(&self.held[..end]);
                    }
                    self.held.drain(..end);
                }
                None => {
                    if !self.could_be_copied() {
                        self.fresh = true;
                        out.push_str(&std::mem::take(&mut self.held));
                    }
                    return out;
                }
            }
        }
    }

    /// The rest, once the reply is complete.
    pub fn finish(&mut self) -> Option<String> {
        if !self.fresh && self.copied(&self.held) {
            self.held.clear();
            self.dropped = true;
        }
        let rest = std::mem::take(&mut self.held);
        (!rest.trim().is_empty()).then_some(rest)
    }

    fn copied(&self, sentence: &str) -> bool {
        let words = words_of(sentence);
        words.len() >= COPIED_RUN && self.runs_in_given(&words)
    }

    fn could_be_copied(&self) -> bool {
        // A word the next piece may still go on.
        let whole = if self.held.ends_with(char::is_whitespace) {
            self.held.as_str()
        } else {
            self.held.rsplit_once(char::is_whitespace).map_or("", |(done, _)| done)
        };
        self.runs_in_given(&words_of(whole))
    }

    fn runs_in_given(&self, words: &[String]) -> bool {
        words.is_empty() || self.given.iter().any(|given| given.windows(words.len()).any(|run| run == words))
    }
}

fn words_of(text: &str) -> Vec<String> {
    text::words(text).into_iter().map(|word| word.lower).collect()
}

/// A sentence's first LIKE_BEFORE words as they're compared for a repeat: lower case, without the punctuation around them.
fn first_words(text: &str) -> Vec<String> {
    text.split_whitespace()
        .take(LIKE_BEFORE)
        .map(|word| {
            word.trim_matches(|c: char| !c.is_alphanumeric() && c != '\'' && c != '\u{2019}').to_lowercase().replace('\u{2019}', "'")
        })
        .collect()
}

/// Where the first sentence in `text` ends, past its mark and the space after it; None while it may go on.
pub(crate) fn sentence_end(text: &str) -> Option<usize> {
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

/// What Fren said last in `messages`, or nothing.
pub fn said_last(messages: &[Message]) -> String {
    messages
        .iter()
        .rev()
        .filter(|m| m.role == "assistant")
        .find_map(|m| serde_json::from_str::<Value>(&m.content).ok()?.get("say")?.as_str().map(String::from))
        .unwrap_or_default()
}

/// The sentences Fren said in `messages`, but for its lists of steps: asked about a step, it says it again.
pub fn said_in(messages: &[Message]) -> Vec<String> {
    messages
        .iter()
        .filter(|m| m.role == "assistant" && !steps::lists_steps(m))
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

    #[test]
    fn a_hello_or_thanks_asks_for_nothing_but_why_does() {
        for line in ["hi fren", "Hey!", "cool, thanks fren", "ok", "thank you", "good morning"] {
            assert!(only_pleasantries(line), "{line}");
        }
        for line in ["why?", "what's that?", "tell me more", "ok but why", "", "thanks, what about Io?"] {
            assert!(!only_pleasantries(line), "{line}");
        }
    }
    use super::*;

    use serde_json::{Value, json};

    fn led(lead: Option<&'static str>, pieces: &[&str]) -> (String, bool) {
        let mut leads = LeadsWith::new(lead);
        let mut out: String = pieces.iter().map(|piece| leads.push(piece)).collect();
        out.push_str(&leads.finish().unwrap_or_default());
        (out, leads.added)
    }

    #[test]
    fn a_correction_opens_with_actually_whoever_wrote_it() {
        let lead = Some("Actually,");
        assert_eq!(led(lead, &["I can", " look things up."]), ("Actually, I can look things up.".to_string(), true));
        assert_eq!(led(lead, &["Act", "ually, I can."]), ("Actually, I can.".to_string(), false), "one already there stays");
        assert_eq!(led(lead, &["actually I can"]), ("actually I can".to_string(), false));
        assert_eq!(led(lead, &["None of my", " skills send messages."]), ("Actually, none of my skills send messages.".to_string(), true));
        assert_eq!(led(lead, &["I'm not able to text you."]), ("Actually, I'm not able to text you.".to_string(), true), "\"I\" stays");
        assert_eq!(
            led(lead, &["Wikipedia is", " where I look."]),
            ("Actually, Wikipedia is where I look.".to_string(), true),
            "a name stays"
        );
        assert_eq!(led(lead, &["OK."]), ("Actually, OK.".to_string(), true), "a reply of one word, at the end");
        assert_eq!(led(lead, &[""]), (String::new(), false), "nothing said, nothing led");
        assert_eq!(led(None, &["I can", " look."]), ("I can look.".to_string(), false));
        let mut leads = LeadsWith::new(lead);
        leads.push("I can look things up.");
        assert_eq!(leads.onto("I can look things up."), "Actually, I can look things up.");
    }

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
    fn a_request_is_told_by_how_it_starts() {
        assert!(asks("give me some hard facts about tech that will blow my mind"));
        assert!(asks("Okay Fren, tell me the three biggest risks of opening a bakery in a small town"));
        assert!(asks("So can you walk me through how the inverter on a home solar system works"));
        assert!(!asks("So I went to the market this morning and the guy tried to charge me double for tomatoes"));
        assert!(!asks("My sister wants me to help her move this weekend but I already promised to go to the match"));
        // Typed with no "?": told to just react, the Mind answered "Yeah.".
        assert!(asks("what does it take for me to be a badass rust systems engineer"));
        assert!(asks("So how long would it take me to learn enough Rust to write a small operating system"));
        assert!(asks("what's the fastest way for someone like me to get good at systems programming"));
        assert!(asks("should I learn C first or go straight into Rust if I want to write drivers"));
        assert!(asks("I would like you to create a report on building AI-powered drones using ROS."));
        // Spoken over a reading, with no "?" written: dropped as talk in the room.
        assert!(asks("Hmm, what is an embedding"));
        assert!(asks("Define latency."));
        assert!(!asks("What I did yesterday was walk all the way to the market and back with no shoes"));
        assert!(!asks("When we got there the whole place was shut and nobody could tell us why at all"));
        assert!(!asks("Did the laundry this morning and then the power went out for the rest of the day"));
    }

    #[test]
    fn a_need_said_anywhere_asks_for_an_answer() {
        assert!(asks("I'm not facing any challenge. I just need to know how to monetize it. You're not even helping."));
        assert!(asks("People can crack the application and make it free forever, so I don't know how I'm going to monetize it"));
        assert!(asks("My landlord put the rent up by a third last week and honestly what should I do about it"));
        assert!(!asks("I didn't know how to get home so we walked all the way from the market in the rain"));
        assert!(asks("Hold on, I have a question about that."));
        assert!(!asks("She said she needed to know by Friday and then never picked up when I called her back"));
    }

    #[test]
    fn its_lists_of_steps_can_be_said_again() {
        let line = |say: &str| Message::assistant(json!({ "say": say, "do": [] }).to_string());
        let messages = [line("Nice one."), line("For the bakery: 1. Bake three recipes. 2. Price them. 3. Find a stall.")];
        assert_eq!(said_in(&messages), ["Nice one."]);
    }

    #[test]
    fn leaves_out_their_words_said_back() {
        let run = |theirs: &str, pieces: &[&str]| {
            let mut echo = NoEcho::new(theirs);
            let mut out: Vec<String> = pieces.iter().map(|piece| echo.push(piece)).collect();
            out.push(echo.finish().unwrap_or_default());
            (out, echo.dropped)
        };
        // the line it answered came back at the start of reply after reply.
        let (out, dropped) = run("It's doing a lot of work.", &["It's do", "ing a lot of wo", "rk. That's a good", " sign."]);
        assert_eq!((out.concat(), dropped), ("That's a good sign.".to_string(), true));
        let line = "Kofi is the one who introduced us. Kofi, you still with us?";
        assert_eq!(run(line, &[line]), (vec![String::new(), String::new()], true), "all of it theirs, nothing is said");
        let (out, _) = run("Kofi, the drone's LEDs are", &["Kofi, the drone's LEDs are… wait, did you mean the LEDs?"]);
        assert_eq!(out.concat(), "wait, did you mean the LEDs?", "an unfinished line said back");
        // Asked back, a statement of theirs stays, and so does an echo too short to count, mostly a hello returned.
        let asked = "Atoms floating in a vacuum? That sounds like a quantum computer.";
        assert_eq!(run("Atoms floating in a vacuum.", &[asked]), (vec![asked.to_string(), String::new()], false));
        assert_eq!(run("Hi, bro.", &["Hi, bro! "]).0[0], "Hi, bro! ", "after a line too short to count, nothing waits");
        let later = "Sounds busy. It's doing a lot of work.";
        assert_eq!(run("It's doing a lot of work.", &[later]).0.concat(), later, "only the opening is checked");
        // A reply that starts like their line goes out at the first word that isn't theirs.
        assert_eq!(run("I think so.", &["I think", " you're", " right."]).0, ["", "", "I think you're right.", ""]);
        assert_eq!(spoken("It's doing a lot of work. Busy day?", "It's doing a lot of work.", false, &[]), "Busy day?", "the evals' too");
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
        assert_eq!(out[0], "Rocket science is ", "a first sentence that starts like none said before goes out as it comes");
        // A first sentence said again is left off too: the same one came back six times in a row once.
        let (out, dropped) =
            run(&["It's the kind of thing that makes me want ", "to build a drone that can fly to the moon. Wild, right?"]);
        assert_eq!((out.concat(), dropped), ("Wild, right?".to_string(), true));
        // One that only starts like one said before is held until it's whole, then goes.
        let (out, dropped) = run(&["It's the kind ", "of day I'd rather spend outside. "]);
        assert_eq!(
            (out, dropped),
            (vec![String::new(), "It's the kind of day I'd rather spend outside. ".to_string(), String::new()], false)
        );
        // New sentences go out as they're written, from the first word on once their start matches nothing said before.
        assert_eq!(run(&["Mars is ", "far. Drones can't ", "fly there."]).0, ["Mars is ", "far. Drones can't ", "fly there.", ""]);
        assert_eq!(NoRepeat::new(Vec::new()).push("Quantum "), "Quantum ", "with nothing said before, nothing waits");
        assert_eq!(run(&["It's "]).0, ["", "It's "], "a word that might begin a repeat waits for the next, or the end");
        // Within one reply too.
        let (out, dropped) = run(&["Drones need a real problem to solve first. ", "Drones need a real problem to solve first!"]);
        assert_eq!((out.concat(), dropped), ("Drones need a real problem to solve first. ".to_string(), true));
        // Adding a word is saying something new, so a near-repeat goes out too: the price of letting a new time through.
        let (out, dropped) = run(&["It's the kind of thing that makes me want to build a drone that can fly to the moon, honestly."]);
        assert_eq!(
            (out.concat(), dropped),
            ("It's the kind of thing that makes me want to build a drone that can fly to the moon, honestly.".to_string(), false)
        );
    }

    #[test]
    fn says_a_new_time_or_name() {
        let before = vec!["You'll be reminded in five minutes.".to_string(), "You'll be reminded to call Esther in Ap twelve.".to_string()];
        let run = |line: &str| {
            let mut guard = NoRepeat::new(before.clone());
            let out = guard.push(line) + &guard.finish().unwrap_or_default();
            (out, guard.dropped)
        };
        // a talk's confirmations, once each left out as said before.
        for line in ["You'll be reminded to call Esther at 12:16 pm.", "You'll be reminded to call Esther in five minutes."] {
            assert_eq!(run(line), (line.to_string(), false));
        }
        assert_eq!(run("You'll be reminded to call Esther in Ap twelve."), (String::new(), true), "the same line again is still left out");
    }

    #[test]
    fn keeps_what_it_left_out() {
        let said = "It's the kind of thing that makes me want to build a drone that can fly to the moon.";
        let mut guard = NoRepeat::new(vec![said.to_string()]);
        let out = guard.push(&format!("{said} Wild, right?")) + &guard.finish().unwrap_or_default();
        assert_eq!((out.as_str(), guard.left_out.trim()), ("Wild, right?", said));
    }

    #[test]
    fn a_slow_computer_lets_a_line_come_back_once() {
        let line = "Hey, what's on your mind?";
        let times = |said: usize| {
            let mut guard = NoRepeat::new(vec![line.to_string(); said]);
            assert_eq!(guard.push(line) + &guard.finish().unwrap_or_default(), if said == 0 { line } else { "" });
            guard.times
        };
        assert_eq!([0, 1, 2].map(times), [0, 1, 2]);
        let (quick, slow) = (Duration::from_millis(900), Duration::from_millis(6400));
        assert_eq!([1, 2].map(|times| on_repeat(quick, times, "Hello?")), [OnRepeat::AskAgain, OnRepeat::AskAgain]);
        assert_eq!(["Hello?", "Who are you?"].map(|said| on_repeat(slow, 1, said)), [OnRepeat::SayAgain, OnRepeat::SayAgain]);
        assert_eq!(["Hello?", "Who are you?"].map(|said| on_repeat(slow, 2, said)), [OnRepeat::SayNothing, OnRepeat::AskAgain]);
    }

    #[test]
    fn says_a_short_line_only_once() {
        // A talk's own line and the reply after it, as the Mind wrote them.
        let said = "I'm Fran, spelled F-R-A-N.";
        let run = |before: &str, pieces: &[&str]| {
            let mut guard = NoRepeat::new(sentences(before));
            let out = pieces.iter().map(|piece| guard.push(piece)).collect::<String>() + &guard.finish().unwrap_or_default();
            (out, guard.dropped)
        };
        let before = format!("{said} It's not a name I've changed.");
        let next = ["I'm ", "Fran, spelled ", "F-R-A-N. ", "I'm glad you're here."];
        assert_eq!(run(&before, &next), ("I'm glad you're here.".to_string(), true));
        assert_eq!(run("I'm Fran, spelled F-R-A-N…", &[said]), (String::new(), true), "said cut short, then whole");
        assert_eq!(run(said, &["I'm Fren, spelled F-R-E-N."]), ("I'm Fren, spelled F-R-E-N.".to_string(), false));
        assert_eq!(run("Oh no.", &["Oh no."]), ("Oh no.".to_string(), false), "under three words it may come back");
    }

    #[test]
    fn calls_itself_fren() {
        // A hello, as the Mind streamed it.
        let mut name = OwnName::default();
        let pieces = ["Hi friends! I'm ", "Peb", "ble, and I'm here", " to chat with you."];
        let out = pieces.iter().map(|piece| name.push(piece)).collect::<String>() + &name.finish().unwrap_or_default();
        assert_eq!(out, "Hi friends! I'm Fren, and I'm here to chat with you.");
        assert_eq!(own_name("My name is Pebble. Call me Pebble!"), "My name is Fren. Call me Fren!");
        for kept in ["Pebble, the rover, needs a new wheel.", "Your Pebble rover is charging.", "I'm Pebbles' fan."] {
            assert_eq!(own_name(kept), kept, "the rover's name, or another word");
        }
    }

    #[test]
    fn a_beat_says_no_sentence_again() {
        let reply = json!({ "say": "I'm Fran, spelled F-R-A-N. Open sourcing it sounds like a great way in.", "do": [] });
        let history = [Message::user("Open sourcing the Oco Network project.".into()), Message::assistant(reply.to_string())];
        assert!(says_again(&history, "I'm Fran, spelled F-R-A-N."), "a talk's beat after that reply");
        assert!(!says_again(&history, "Oh no."));
        assert!(!says_again(&history, "What's the main goal behind it?"));
    }

    #[test]
    fn stays_quiet_only_after_a_line_that_asks_nothing() {
        // a talk's "Yeah, sure." and the like.
        for line in ["Yeah, sure.", "Friend?", "Message.", "choose and But"] {
            assert!(quiet_after(line), "{line}");
        }
        // Asked again, the same answer is mostly the honest one: a talk's selfie, after "I can't show pictures of people".
        for line in ["Take me a selfie.", "Hello, what are you saying?"] {
            assert!(!quiet_after(line), "{line}");
        }
    }

    #[test]
    fn finds_what_it_said() {
        assert_eq!(
            sentences("Hi. It costs 3.5 dollars! Why? \"Fine.\" Okay"),
            ["Hi.", "It costs 3.5 dollars!", "Why?", "\"Fine.\"", "Okay"]
        );
        let messages = [Message::user("hi".into()), Message::assistant(json!({ "say": "Hey. What's up?", "do": [] }).to_string())];
        assert_eq!(said_in(&messages), ["Hey.", "What's up?"]);
        assert_eq!(said_last(&[messages.as_slice(), &[Message::user("ok".into())]].concat()), "Hey. What's up?");
        assert_eq!(said_last(&[Message::user("hi".into())]), "");
    }

    #[test]
    fn a_line_stopped_part_way_trails_off() {
        assert!(trails_off("So we got to the market and the whole place was flooded, and"));
        assert!(trails_off("it was interrupted by the whole COVID crisis. So,"));
        assert!(trails_off("and then my cousin turned up with the..."));
        assert!(trails_off("we drove all night and- (laughs)"));
        assert!(trails_off("i couldn't talk at all but"), "speech written with no marks");
        assert!(!trails_off("So we got to the market and the whole place was flooded, stalls floating down the road."));
        assert!(!trails_off("I'd go back next year, I think so."));
        assert!(!trails_off(""));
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

    fn uncopied(given: &[&str], reply: &str) -> (String, bool) {
        let given: Vec<String> = given.iter().map(|text| text.to_string()).collect();
        let mut copy = NoCopy::new(&given);
        let mut out: String = reply.split_inclusive(' ').map(|piece| copy.push(piece)).collect();
        out.push_str(&copy.finish().unwrap_or_default());
        (out.trim().to_string(), copy.dropped)
    }

    #[test]
    fn a_note_read_out_word_for_word_goes() {
        let page = "Tesla's Reality View 'Only Gets Better From Here,' Musk Says | TeslaNorth.com (11 December 2026) says \
                    'Tesla started sending Reality View to early testers in November with FSD v15. The view gives drivers a look \
                    at the road around the car and the path FSD plans to take.'";
        let read_out = "Tesla's Reality View 'Only Gets Better From Here,' Musk Says | TeslaNorth.com (11 December 2026) says \
                        'Tesla started sending Reality View to early testers in November with FSD v15. The view gives drivers a \
                        look at the road around the car and the path FSD plans to take.'";
        assert_eq!(uncopied(&[page], read_out), (String::new(), true));
        assert_eq!(uncopied(&[page], "Hey! Good to see you."), ("Hey! Good to see you.".to_string(), false));
    }

    #[test]
    fn only_the_copied_sentences_go_and_short_ones_stay() {
        let line = "have you seen what elon's Tesla reality view does? so cool, i wonder how it works";
        let reply = "Right. have you seen what elon's Tesla reality view does? It shows what the car sees.";
        assert_eq!(uncopied(&[line], reply), ("Right. It shows what the car sees.".to_string(), true));
        assert_eq!(uncopied(&[line], "So cool, I wonder how it works too."), ("So cool, I wonder how it works too.".to_string(), false));
        assert_eq!(uncopied(&[], reply), (reply.to_string(), false), "nothing given");
    }

    #[test]
    fn their_unanswered_lines_are_the_ones_since_frens_last_reply() {
        let messages = [
            Message::system("prompt".into()),
            Message::user("hi".into()),
            Message::assistant("hello".into()),
            Message::user("living like a rock star".into()),
            Message::user("yeah".into()),
            Message::user("what's new?".into()),
        ];
        assert_eq!(unanswered(&messages), ["yeah", "living like a rock star"]);
        let answered = [messages[2].clone(), messages[5].clone()];
        assert!(unanswered(&answered).is_empty());
        assert!(unanswered(&[]).is_empty());
    }
}
