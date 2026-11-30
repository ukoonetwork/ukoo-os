//! Words someone taught Fren by typing, spelling or correcting them: how each is spelled, and how Fren's hearing wrote
//! it when they said it, which is their accent a word at a time. Taught words are put back into what Fren hears and into
//! its facts. Only what people typed, spelled or corrected teaches: words from its own facts carry its mishearings, and
//! the experiment that took them too swapped 15 right words for wrong ones (learn/made/hearing-owner, round 4). They can
//! also teach how a word is said, which Fren's voice says from then on, and have it forget a word.

use serde::{Deserialize, Serialize};

use crate::corrections;
use crate::spelling;
use crate::text::{self, Word};

/// How close two words must sound for one heard to become a taught one: round 4's threshold, with no false swaps.
pub const SOUNDS_LIKE: f64 = 0.8;
/// How close the way it was heard must sound to a word taught that same turn to be kept as how they say it.
const HEARD_AS: f64 = 0.6;
/// How close how a word is said must sound to the word for "it" to be that word: "ah-MAH-rah" and Amara are 0.5.
const SAID_LIKE: f64 = 0.4;
/// The most words kept: the oldest go first.
const MOST: usize = 300;
/// How soon after a spelling another one like it puts it right, in seconds.
const RESPELLED_WITHIN: i64 = 120;
/// How long after a word is taught "that word" and "it" can still be it, in seconds.
pub const LATELY: i64 = 600;
/// How soon after a word is taught "it's pronounced…" is about it whatever it sounds like, in seconds.
pub const JUST_TAUGHT: i64 = 120;
// Said before a name that's wrong: "Zuri, not Surrey".
const NOT: &[&str] = &["not", "isn't", "isnt", "never"];
const EDGES: &[char] = &['.', ',', '!', '?', ';', ':', '"', '\'', '(', ')', '\u{201c}', '\u{201d}', '\u{2018}', '\u{2019}'];

/// How a word was taught.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum How {
    Typed,
    Spelled,
    Corrected,
    /// Only how it's said: written as Fren wrote it, so it puts nothing right in what Fren hears.
    Said,
}

/// A word someone taught Fren.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Taught {
    pub word: String,
    /// How its hearing wrote the word when they said it ("Surrey" for "Zuri").
    #[serde(default)]
    pub heard: Vec<String>,
    pub how: How,
    /// When it was last taught, in Unix seconds.
    pub at: i64,
    /// How Fren's voice says it, when taught that ("zoo-ree" for Zuri).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub said: Option<String>,
}

/// Adds `word` to `taught`, or the way it was heard to the word already there. Spelling it or typing it again keeps the
/// newest written form; a form heard that is itself a taught word is never kept, since it's no mishearing. A word
/// spelled soon after another spelled word that sounds like it puts that one right: its hearing wrote "A A M A R A" for
/// Amara, and the person spells it again.
pub fn learn(taught: &mut Vec<Taught>, word: &str, how: How, heard: Option<String>, at: i64) {
    let heard = heard.filter(|heard| !heard.eq_ignore_ascii_case(word));
    let mistaken = (how == How::Spelled)
        .then(|| {
            taught.iter().position(|known| {
                known.how == How::Spelled
                    && (0..=RESPELLED_WITHIN).contains(&(at - known.at))
                    && !known.word.eq_ignore_ascii_case(word)
                    && close(&known.word, word) >= HEARD_AS
            })
        })
        .flatten();
    let (carried, carried_said) = mistaken.map(|i| taught.remove(i)).map(|known| (known.heard, known.said)).unwrap_or_default();
    if let Some(known) = taught.iter_mut().find(|known| known.word.eq_ignore_ascii_case(word)) {
        if how != How::Spelled {
            known.word = word.to_string();
        }
        known.how = how;
        known.at = at;
        if let Some(heard) = heard.filter(|heard| !known.heard.iter().any(|form| form.eq_ignore_ascii_case(heard))) {
            known.heard.push(heard);
        }
    } else {
        taught.push(Taught { word: word.to_string(), heard: heard.into_iter().collect(), how, at, said: None });
    }
    if let Some(known) = taught.iter_mut().find(|known| known.word.eq_ignore_ascii_case(word)) {
        for form in carried {
            if !form.eq_ignore_ascii_case(word) && !known.heard.iter().any(|kept| kept.eq_ignore_ascii_case(&form)) {
                known.heard.push(form);
            }
        }
        known.said = known.said.take().or(carried_said);
    }
    let heard_as_taught = |form: &String, taught: &[Taught]| taught.iter().any(|known| known.word.eq_ignore_ascii_case(form));
    let words = taught.clone();
    for known in taught.iter_mut() {
        known.heard.retain(|form| !heard_as_taught(form, &words));
    }
    keep_newest(taught);
}

fn keep_newest(taught: &mut Vec<Taught>) {
    if taught.len() > MOST {
        taught.sort_by_key(|known| std::cmp::Reverse(known.at));
        taught.truncate(MOST);
    }
}

/// Learns how `word` is said: Fren's voice says `like` for it from then on. A word it wasn't taught is kept for that alone.
pub fn learn_said(taught: &mut Vec<Taught>, word: &str, like: &str, at: i64) {
    match taught.iter_mut().find(|known| known.word.eq_ignore_ascii_case(word)) {
        Some(known) => (known.said, known.at) = (Some(like.to_string()), at),
        None => taught.push(Taught { word: word.to_string(), heard: Vec::new(), how: How::Said, at, said: Some(like.to_string()) }),
    }
    keep_newest(taught);
}

/// Forgets `word`, with the ways it was heard and how it's said: the word as it was taught, if it was.
pub fn forget(taught: &mut Vec<Taught>, word: &str) -> Option<Taught> {
    let at = taught.iter().position(|known| known.word.eq_ignore_ascii_case(word))?;
    Some(taught.remove(at))
}

/// The word taught last, if that was at `since` (Unix seconds) or later.
pub fn newest(taught: &[Taught], since: i64) -> Option<&Taught> {
    taught.iter().filter(|known| known.at >= since).max_by_key(|known| known.at)
}

/// Each word taught how it's said, and how, for Fren's voice.
pub fn said_pairs(taught: &[Taught]) -> Vec<(String, String)> {
    taught.iter().filter_map(|known| known.said.clone().map(|like| (known.word.clone(), like))).collect()
}

/// A rough spelling of how a word sounds, so "Catar" and "Qatar", "Uku" and "Ukoo" come out close: q and a hard c as k,
/// oo as u, doubled letters single, and so on.
pub fn sound(text: &str) -> String {
    let mut said: String = text.to_lowercase().chars().filter(char::is_ascii_lowercase).collect();
    for (written, sounds) in [("ph", "f"), ("ck", "k"), ("q", "k"), ("x", "ks"), ("z", "s"), ("oo", "u"), ("ee", "i"), ("y", "i")] {
        said = said.replace(written, sounds);
    }
    let letters: Vec<char> = said.chars().collect();
    let hard = |i: usize| letters.get(i + 1).is_none_or(|next| "aouklrt".contains(*next));
    let mut out = String::new();
    for (i, &letter) in letters.iter().enumerate() {
        let letter = if letter == 'c' && hard(i) { 'k' } else { letter };
        if !out.ends_with(letter) {
            out.push(letter);
        }
    }
    out
}

/// How alike two words sound, from 0 to 1: one less the edits between their sound spellings over the longer one.
pub fn close(a: &str, b: &str) -> f64 {
    let (a, b): (Vec<char>, Vec<char>) = (sound(a).chars().collect(), sound(b).chars().collect());
    let longest = a.len().max(b.len());
    if longest == 0 {
        return 0.0;
    }
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.iter().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, y) in b.iter().enumerate() {
            let above = row[j + 1];
            row[j + 1] = (above + 1).min(row[j] + 1).min(diagonal + usize::from(x != y));
            diagonal = above;
        }
    }
    1.0 - row[b.len()] as f64 / longest as f64
}

/// A word as written: the marks before it, the word, a possessive "'s", and the marks after it.
struct Piece<'a> {
    lead: &'a str,
    core: &'a str,
    possessive: &'a str,
    tail: &'a str,
}

fn piece(token: &str) -> Piece<'_> {
    let start = token.len() - token.trim_start_matches(EDGES).len();
    let end = token.trim_end_matches(EDGES).len().max(start);
    let (lead, middle, tail) = (&token[..start], &token[start..end], &token[end..]);
    let bare = ["'s", "\u{2019}s"].iter().find_map(|s| middle.strip_suffix(*s).map(|bare| (bare, &middle[bare.len()..])));
    let (core, possessive) = bare.filter(|(bare, _)| !bare.is_empty()).unwrap_or((middle, ""));
    Piece { lead, core, possessive, tail }
}

/// Whether words run across a mark, so they aren't one name: "Surrey. Is" or "on, Surrey".
fn crosses(pieces: &[Piece]) -> bool {
    let last = pieces.len() - 1;
    pieces.iter().enumerate().any(|(i, piece)| {
        piece.core.is_empty() || (i < last && (!piece.tail.is_empty() || !piece.possessive.is_empty())) || (i > 0 && !piece.lead.is_empty())
    })
}

fn capital(word: &str) -> bool {
    word.chars().next().is_some_and(char::is_uppercase)
}

/// Whether each word in `tokens` starts a sentence: the first, and any after a full stop, a question or an exclamation.
fn starts(tokens: &[&str]) -> Vec<bool> {
    let mut after_end = true;
    tokens
        .iter()
        .map(|token| {
            let starts = after_end;
            after_end = piece(token).tail.contains(['.', '!', '?']);
            starts
        })
        .collect()
}

/// `text` as heard, with taught words put back where Fren's hearing wrote them otherwise: a way it has heard someone say
/// one, or a run of up to three words that sounds like one, with a word in it that isn't everyday and its everyday
/// words the taught word's own. An everyday word heard as a taught one is put back only with a capital, as a name is
/// written: "on Surrey" becomes "on Zuri", "a golf surrey" stays.
pub fn put_back(text: &str, taught: &[Taught], everyday: &dyn Fn(&str) -> bool) -> String {
    let taught: Vec<Taught> = taught.iter().filter(|known| known.how != How::Said).cloned().collect();
    let taught = taught.as_slice();
    if taught.is_empty() {
        return text.to_string();
    }
    let tokens: Vec<&str> = text.split_whitespace().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < tokens.len() {
        match taught_at(&tokens[i..], taught, everyday) {
            Some((size, word)) => {
                let (first, last) = (piece(tokens[i]), piece(tokens[i + size - 1]));
                out.push(format!("{}{word}{}{}", first.lead, last.possessive, last.tail));
                i += size;
            }
            None => {
                out.push(tokens[i].to_string());
                i += 1;
            }
        }
    }
    out.join(" ")
}

/// The taught word the run starting `tokens` was heard for, and how many words it took, the longest first.
fn taught_at(tokens: &[&str], taught: &[Taught], everyday: &dyn Fn(&str) -> bool) -> Option<(usize, String)> {
    for size in (1..=3.min(tokens.len())).rev() {
        let pieces: Vec<Piece> = tokens[..size].iter().map(|token| piece(token)).collect();
        if crosses(&pieces) {
            continue;
        }
        let heard: Vec<&str> = pieces.iter().map(|piece| piece.core).collect();
        let joined = heard.join(" ");
        let rare = heard.iter().any(|word| !everyday(&word.to_lowercase()));
        let other = |known: &&Taught| !known.word.eq_ignore_ascii_case(&joined);
        let said_so = taught.iter().filter(other).find(|known| known.heard.iter().any(|form| form.eq_ignore_ascii_case(&joined)));
        if let Some(known) = said_so.filter(|_| rare || capital(heard[0])) {
            return Some((size, known.word.clone()));
        }
        if !rare {
            continue;
        }
        let own_words = |known: &Taught| {
            let words: Vec<&str> = known.word.split_whitespace().collect();
            words.len() == size
                && heard.iter().all(|word| !everyday(&word.to_lowercase()) || words.iter().any(|own| own.eq_ignore_ascii_case(word)))
        };
        let sounds_like = taught
            .iter()
            .filter(other)
            .filter(|known| own_words(known))
            .map(|known| (close(&joined, &known.word), known))
            .filter(|(alike, _)| *alike >= SOUNDS_LIKE)
            .max_by(|a, b| a.0.total_cmp(&b.0));
        if let Some((_, known)) = sounds_like {
            return Some((size, known.word.clone()));
        }
    }
    None
}

/// The names in a line someone typed: a word with a capital that sits mid-sentence or isn't an everyday word, or with a
/// capital or a dot inside ("RunPod", "Zuri.io"). Names side by side stay one ("Elon Musk"). Words all in capitals
/// ("USA"), with numbers or under three letters are left out, and so is a name they say it isn't: "Zuri, not Surrey".
pub fn typed_names(text: &str, everyday: &dyn Fn(&str) -> bool) -> Vec<String> {
    let tokens: Vec<&str> = text.split_whitespace().collect();
    let mut names: Vec<String> = Vec::new();
    let mut run: Vec<&str> = Vec::new();
    let mut denied = false;
    for (token, starts) in tokens.iter().zip(starts(&tokens)) {
        let piece = piece(token);
        let looks = !piece.lead.contains(['"', '\u{201c}']) && is_name(piece.core, starts, everyday);
        let name = looks && !denied;
        denied = NOT.contains(&piece.core.to_lowercase().as_str()) || (denied && looks && piece.tail.is_empty());
        if name && run.len() < 3 {
            run.push(piece.core);
        }
        if !name || !piece.tail.is_empty() || !piece.possessive.is_empty() || run.len() == 3 {
            if !run.is_empty() && !names.iter().any(|known| known.eq_ignore_ascii_case(&run.join(" "))) {
                names.push(run.join(" "));
            }
            run.clear();
        }
    }
    if !run.is_empty() && !names.iter().any(|known| known.eq_ignore_ascii_case(&run.join(" "))) {
        names.push(run.join(" "));
    }
    names
}

fn is_name(word: &str, starts: bool, everyday: &dyn Fn(&str) -> bool) -> bool {
    // "I'll" and "I've" always have their capital, and a title is no name of its own: "Mrs. Smith".
    const NOT_NAMES: &[&str] = &["i'll", "i've", "i'd", "i'm", "mr", "mrs", "ms", "dr", "prof"];
    let letters: Vec<char> = word.chars().filter(|c| c.is_alphabetic()).collect();
    if letters.len() < 3
        || word.chars().any(|c| c.is_ascii_digit())
        || letters.iter().all(|c| c.is_uppercase())
        || NOT_NAMES.contains(&word.to_lowercase().replace('\u{2019}', "'").as_str())
    {
        return false;
    }
    let inside = word.chars().skip(1).any(char::is_uppercase) || word.trim_matches('.').contains('.');
    inside || (capital(word) && (!starts || !everyday(&word.to_lowercase())))
}

/// The words a line teaches: one spelled in it, and, when typed, the names in it. Typed after "I meant", they correct.
pub fn taught_in(said: &str, typed: bool, everyday: &dyn Fn(&str) -> bool) -> Vec<(String, How)> {
    let mut taught: Vec<(String, How)> = spelling::heard(said).map(|spelled| (spelled.word, How::Spelled)).into_iter().collect();
    if typed {
        let how = if corrections::corrects(said) { How::Corrected } else { How::Typed };
        for name in typed_names(said, everyday) {
            if !taught.iter().any(|(word, _)| word.eq_ignore_ascii_case(&name)) {
                taught.push((name, how));
            }
        }
    }
    taught
}

/// How Fren's hearing wrote `word` in `lines` before it was taught: the run of as many words that sounds most like it
/// without being it, and is written as a name is, with a capital mid-sentence or as a word that isn't everyday. "Surrey"
/// in "Amara is working on Surrey." for Zuri; not "ate" for Kate.
pub fn heard_as(word: &str, lines: &[&str], everyday: &dyn Fn(&str) -> bool) -> Option<String> {
    let size = word.split_whitespace().count();
    if size == 0 {
        return None;
    }
    let mut best: Option<(f64, String)> = None;
    for line in lines {
        let tokens: Vec<&str> = line.split_whitespace().collect();
        let starts = starts(&tokens);
        for (at, run) in tokens.windows(size).enumerate() {
            let pieces: Vec<Piece> = run.iter().map(|token| piece(token)).collect();
            if crosses(&pieces) {
                continue;
            }
            let heard: Vec<&str> = pieces.iter().map(|piece| piece.core).collect();
            let joined = heard.join(" ");
            // A spelling said back ("A-A-M-A-R-A") is no way of hearing the word.
            if spelling::heard(&joined).is_some() {
                continue;
            }
            let named = heard.iter().any(|word| !everyday(&word.to_lowercase())) || (capital(heard[0]) && !starts[at]);
            let alike = close(&joined, word);
            if named && !joined.eq_ignore_ascii_case(word) && alike >= HEARD_AS && best.as_ref().is_none_or(|(most, _)| alike > *most) {
                best = Some((alike, joined));
            }
        }
    }
    best.map(|(_, heard)| heard)
}

/// What Fren says when taught a word by spelling: the spelling, the word, and that it's kept. "Z-U-R-I. Zuri. Got it."
pub fn got_it(word: &str, known: usize) -> String {
    const KEPT: [&str; 3] = ["Got it.", "Got it, I'll remember that.", "Okay, I'll remember how it's spelled."];
    format!("{}. {word}. {}", spelling::spelled(word), KEPT[known % KEPT.len()])
}

/// `text` as Fren's voice says it: each word taught how it's said written that way, with a capital where the word had
/// one. "Zuri's up." is "Zoo-ree's up.".
pub fn said_as(text: &str, said: &[(String, String)]) -> String {
    if said.is_empty() {
        return text.to_string();
    }
    let tokens: Vec<&str> = text.split_whitespace().collect();
    let mut out = Vec::new();
    let mut i = 0;
    'tokens: while i < tokens.len() {
        for size in (1..=3.min(tokens.len() - i)).rev() {
            let pieces: Vec<Piece> = tokens[i..i + size].iter().map(|token| piece(token)).collect();
            if crosses(&pieces) {
                continue;
            }
            let joined = pieces.iter().map(|piece| piece.core).collect::<Vec<_>>().join(" ");
            if let Some((_, like)) = said.iter().find(|(word, _)| word.eq_ignore_ascii_case(&joined)) {
                let (first, last) = (&pieces[0], &pieces[size - 1]);
                let like = if capital(first.core) { capitalized(like) } else { like.clone() };
                out.push(format!("{}{like}{}{}", first.lead, last.possessive, last.tail));
                i += size;
                continue 'tokens;
            }
        }
        out.push(tokens[i].to_string());
        i += 1;
    }
    out.join(" ")
}

fn capitalized(word: &str) -> String {
    let mut chars = word.chars();
    chars.next().map(|first| first.to_uppercase().chain(chars).collect()).unwrap_or_default()
}

/// What they asked Fren to forget of the words it was taught.
#[derive(Debug, PartialEq)]
pub enum Forget {
    /// Asked as a word, so it's answered even when it wasn't taught: "Forget the word Zuri", "Unlearn Zuri".
    Word(String),
    /// "Forget the name Imani" may mean the person, so only a taught word is forgotten this way.
    Name(String),
    /// "Forget that word": the one taught last.
    Last,
}

// Between "forget" and a word: "forget how to spell Zuri".
const AS_A_WORD: &[&str] = &[
    "the word",
    "the spelling of",
    "how to spell",
    "how you spell",
    "how to say",
    "how you say",
    "how to pronounce",
    "how you pronounce",
    "the pronunciation of",
];
// For the word taught last: "forget that word".
const THAT_WORD: &[&str] = &["that word", "that spelling", "that name", "this word", "the last word", "that pronunciation"];

/// Whether `said` asks Fren to forget the line said just before it: "forget what I just said", "forget I said that".
pub fn forgets_what_was_said(said: &str) -> bool {
    let said = format!(" {} ", text::words(said).iter().map(|word| word.lower.as_str()).collect::<Vec<_>>().join(" "));
    const ASKS: [&str; 9] = [
        " forget what i just said ",
        " forget what i said ",
        " forget i said that ",
        " forget that i said that ",
        " forget what i just told you ",
        " don't remember what i just said ",
        " delete what i just said ",
        " erase what i just said ",
        " unremember that ",
    ];
    ASKS.iter().any(|ask| said.contains(ask))
}

/// What `said` asks Fren to forget of the words it was taught, when that's all it asks.
pub fn forgets(said: &str) -> Option<Forget> {
    let words = text::words(said);
    let lower: Vec<&str> = words.iter().map(|word| word.lower.as_str()).collect();
    let first = lower.iter().position(|word| !spelling::LEADS.contains(word))?;
    let (verb, at) = (lower[first], first + 1);
    let rest = &lower[at..];
    match verb {
        "forget" => {
            if let Some(size) = phrase_at(rest, THAT_WORD) {
                return matches!(rest[size..], [] | ["please"]).then_some(Forget::Last);
            }
            if let Some(size) = phrase_at(rest, AS_A_WORD) {
                return word_in(&words[at + size..]).map(Forget::Word);
            }
            phrase_at(rest, &["the name"]).and_then(|size| word_in(&words[at + size..])).map(Forget::Name)
        }
        "unlearn" => word_in(&words[at + phrase_at(rest, &["the word", "the name"]).unwrap_or(0)..]).map(Forget::Word),
        _ => None,
    }
}

/// How many of `words` the first of `phrases` they start with takes.
fn phrase_at(words: &[&str], phrases: &[&str]) -> Option<usize> {
    phrases.iter().map(|phrase| phrase.split(' ').collect::<Vec<_>>()).find(|phrase| words.starts_with(phrase)).map(|phrase| phrase.len())
}

/// A word, or a name of up to three, with nothing after it but "please": not "for apple" in "the word for apple".
fn word_in(words: &[Word]) -> Option<String> {
    const NOT_A_WORD: &[&str] = &["for", "of", "about", "to", "in", "on", "a", "an", "the", "it", "that", "this", "you", "me"];
    let words = match words.split_last() {
        Some((last, before)) if last.lower == "please" => before,
        _ => words,
    };
    ((1..=3).contains(&words.len())
        && !NOT_A_WORD.contains(&words[0].lower.as_str())
        && !words.iter().any(|word| word.text.chars().any(|c| c.is_ascii_digit())))
    .then(|| words.iter().map(|word| word.text.as_str()).collect::<Vec<_>>().join(" "))
}

/// Which word they're teaching Fren to say.
#[derive(Debug, PartialEq)]
pub enum Of {
    /// Named: "Say Zuri like zoo-ree", "Zuri is pronounced zoo-ree".
    Word(String),
    /// The one being talked about: "It's pronounced zoo-ree", "Say it like zoo-ree".
    It,
    /// "My name is pronounced ah-MAH-rah."
    MyName,
}

/// A lesson in how a word is said.
#[derive(Debug, PartialEq)]
pub struct SayLike {
    pub of: Of,
    /// How it's said, as they wrote it or Fren's hearing wrote it: "zoo-ree".
    pub like: String,
    /// Said with "pronounce", so surely a lesson; "say hello like a pirate" is a game, not how "hello" is said.
    pub sure: bool,
}

// Said before a lesson in how a word is said: "No, it's pronounced zoo-ree."
const BEFORE_SAYING: &[&str] = &["no", "nope", "actually", "but", "well", "oh", "hey", "so", "sorry"];
// How a word is said is never only these: "say it like you mean it", "pronounce it right".
const NOT_A_SOUND: &[&str] = &[
    "you",
    "me",
    "i",
    "mean",
    "it",
    "that",
    "this",
    "right",
    "wrong",
    "correctly",
    "properly",
    "better",
    "again",
    "differently",
    "slowly",
    "louder",
    "quieter",
    "the",
    "same",
    "way",
    "so",
    "a",
    "an",
    "do",
    "did",
    "said",
    "say",
];

/// What `said` teaches of how a word is said, when that's all it does: "Say Zuri like zoo-ree", "It's pronounced
/// zoo-ree", "My name is pronounced ah-MAH-rah".
pub fn say_like(said: &str) -> Option<SayLike> {
    let words = text::words(said);
    let lower: Vec<&str> = words.iter().map(|word| word.lower.as_str()).collect();
    let first = lower.iter().position(|word| !spelling::LEADS.contains(word) && !BEFORE_SAYING.contains(word))?;
    let rest = &lower[first..];
    if let Some(&verb @ ("say" | "pronounce")) = rest.first() {
        let cue = rest.iter().position(|word| matches!(*word, "like" | "as"))?;
        let of = (2..=4).contains(&cue).then(|| of(&words[first + 1..first + cue])).flatten()?;
        return how_said(&words[first + cue + 1..]).map(|like| SayLike { of, like, sure: verb == "pronounce" });
    }
    let cue = rest.iter().position(|word| *word == "pronounced")?;
    let of = match &rest[..cue] {
        [] | ["it's" | "its" | "that's" | "thats"] => Of::It,
        ["my", "name's"] => Of::MyName,
        [.., "is"] => of(&words[first..first + cue - 1])?,
        _ => return None,
    };
    let after = &words[first + cue + 1..];
    let after = if after.first().is_some_and(|word| matches!(word.lower.as_str(), "like" | "as")) { &after[1..] } else { after };
    how_said(after).map(|like| SayLike { of, like, sure: true })
}

fn of(words: &[Word]) -> Option<Of> {
    let lower: Vec<&str> = words.iter().map(|word| word.lower.as_str()).collect();
    match lower.as_slice() {
        ["it" | "that" | "this"] | ["the" | "that" | "this", "word" | "name"] => Some(Of::It),
        ["my", "name"] => Some(Of::MyName),
        _ => word_in(words).map(Of::Word),
    }
}

/// How a word is said, after "like" or "pronounced": up to four words, to where the clause ends or a "not".
fn how_said(words: &[Word]) -> Option<String> {
    let mut said: Vec<&Word> = Vec::new();
    for word in words {
        if matches!(word.lower.as_str(), "not" | "please") {
            break;
        }
        said.push(word);
        if word.ends_clause {
            break;
        }
    }
    let sounds = (1..=4).contains(&said.len())
        && !said.iter().any(|word| word.text.chars().any(|c| c.is_ascii_digit()))
        && !said.iter().all(|word| NOT_A_SOUND.contains(&word.lower.as_str()));
    sounds.then(|| said.iter().map(|word| word.text.as_str()).collect::<Vec<_>>().join(" "))
}

/// The words "it" may be: those taught in the last ten minutes, newest first, then the names in Fren's last line.
pub fn lately(taught: &[Taught], now: i64, last_said: Option<&str>, everyday: &dyn Fn(&str) -> bool) -> Vec<String> {
    let mut recent: Vec<&Taught> = taught.iter().filter(|known| known.at >= now - LATELY).collect();
    recent.sort_by_key(|known| std::cmp::Reverse(known.at));
    let mut about: Vec<String> = recent.into_iter().map(|known| known.word.clone()).collect();
    for name in last_said.map(|line| typed_names(line, everyday)).unwrap_or_default() {
        if !about.iter().any(|word| word.eq_ignore_ascii_case(&name)) {
            about.push(name);
        }
    }
    about
}

/// The word `lesson` teaches how to say. One named needs "pronounce" or to sound like how it's said; "my name" is the
/// owner's; "it" is whichever of `about` sounds most like it, or else, after "pronounced", the word `just_taught`.
pub fn said_of(lesson: &SayLike, owner: Option<&str>, about: &[String], just_taught: Option<&str>) -> Option<String> {
    match &lesson.of {
        Of::Word(word) => (lesson.sure || close(word, &lesson.like) >= SAID_LIKE).then(|| word.clone()),
        Of::MyName => owner.map(str::to_string),
        Of::It => about
            .iter()
            .map(|word| (close(word, &lesson.like), word))
            .filter(|(alike, _)| *alike >= SAID_LIKE)
            .max_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, word)| word.clone())
            .or_else(|| just_taught.filter(|_| lesson.sure).map(str::to_string)),
    }
}

/// What Fren says once taught how a word is said: the word, which its voice now says that way, and a check.
pub fn said_back(word: &str) -> String {
    format!("{word}. Like that?")
}

/// What Fren says once it has forgotten a word.
pub fn forgot(word: &str) -> String {
    format!("Okay, I've forgotten {word}.")
}

/// What Fren says when asked to forget a word it wasn't taught.
pub fn never_taught(word: &str) -> String {
    format!("You haven't taught me {word}.")
}

#[cfg(test)]
mod tests {
    use super::*;

    // A few everyday words for the tests; the engine asks the voice's own word list.
    fn everyday(word: &str) -> bool {
        [
            "the", "a", "is", "on", "working", "surrey", "golf", "network", "it's", "my", "company", "doing", "well", "i", "ate",
            "already", "met", "today", "up", "elon", "musk", "and", "at", "we", "moved", "to", "in", "kate", "sounds", "solid", "no",
            "said", "cat", "sat", "meeting", "tomorrow", "usa", "what", "about", "with", "talked", "ask", "not", "nice", "say", "hi",
        ]
        .contains(&word)
    }

    fn zuri(heard: &[&str]) -> Taught {
        Taught { word: "Zuri".into(), heard: heard.iter().map(|form| form.to_string()).collect(), how: How::Spelled, at: 1, said: None }
    }

    #[test]
    fn words_that_sound_alike_come_out_close() {
        assert_eq!(sound("Qatar"), sound("Catar"), "q and a hard c are both k");
        assert!(close("Uku", "Ukoo") >= SOUNDS_LIKE);
        assert!(close("Oko", "Ukoo") < SOUNDS_LIKE);
        assert!(close("Surrey", "Zuri") >= SOUNDS_LIKE);
        assert!(close("Tiaru", "Amara") < SOUNDS_LIKE);
        assert_eq!(close("", ""), 0.0);
    }

    #[test]
    fn a_way_it_was_heard_becomes_the_word_written_as_a_name() {
        let taught = [zuri(&["Surrey"])];
        assert_eq!(put_back("Amara is working on Surrey.", &taught, &everyday), "Amara is working on Zuri.");
        assert_eq!(put_back("Surrey's volume is up", &taught, &everyday), "Zuri's volume is up");
        assert_eq!(put_back("I met a golf surrey today", &taught, &everyday), "I met a golf surrey today", "an everyday word, no capital");
    }

    #[test]
    fn a_rare_word_that_sounds_like_a_taught_one_becomes_it() {
        let taught = [Taught { word: "Ukoo Network".into(), heard: vec![], how: How::Typed, at: 1, said: None }];
        assert_eq!(put_back("The Uku Network is up.", &taught, &everyday), "The Ukoo Network is up.");
        let taught = [Taught { word: "Ukoo".into(), heard: vec![], how: How::Typed, at: 1, said: None }];
        assert_eq!(put_back("Uku, is it?", &taught, &everyday), "Ukoo, is it?");
    }

    #[test]
    fn everyday_words_are_never_eaten() {
        let taught = [Taught { word: "Elon Musk".into(), heard: vec![], how: How::Typed, at: 1, said: None }];
        assert_eq!(put_back("elon musk up", &taught, &everyday), "elon musk up", "all everyday, and not heard so");
        let taught = [Taught { word: "Kate".into(), heard: vec![], how: How::Spelled, at: 1, said: None }];
        assert_eq!(put_back("I ate already.", &taught, &everyday), "I ate already.");
        assert_eq!(put_back("The cat sat.", &[zuri(&["Surrey"])], &everyday), "The cat sat.");
    }

    #[test]
    fn a_taught_word_heard_right_stays() {
        assert_eq!(put_back("We moved Zuri to Nairobi.", &[zuri(&["Surrey"])], &everyday), "We moved Zuri to Nairobi.");
    }

    #[test]
    fn learning_a_word_again_adds_how_it_was_heard() {
        let mut taught = Vec::new();
        learn(&mut taught, "Zuri", How::Spelled, Some("Surrey".into()), 1);
        learn(&mut taught, "ZURI", How::Spelled, Some("Surri".into()), 2);
        learn(&mut taught, "Zuri", How::Typed, Some("surrey".into()), 3);
        assert_eq!(
            taught,
            [Taught { word: "Zuri".into(), heard: vec!["Surrey".into(), "Surri".into()], how: How::Typed, at: 3, said: None }]
        );
    }

    #[test]
    fn spelled_again_soon_after_it_puts_the_spelling_right() {
        let mut taught = Vec::new();
        learn(&mut taught, "Aamara", How::Spelled, Some("Omara".into()), 100);
        learn(&mut taught, "Amara", How::Spelled, Some("Aamara".into()), 130);
        assert_eq!(
            taught,
            [Taught { word: "Amara".into(), heard: vec!["Aamara".into(), "Omara".into()], how: How::Spelled, at: 130, said: None }]
        );
        learn(&mut taught, "Zuri", How::Spelled, None, 140);
        learn(&mut taught, "Kadi", How::Spelled, None, 1_000);
        assert_eq!(taught.len(), 3, "spelled much later, it's a word of its own: {taught:?}");
    }

    #[test]
    fn a_word_taught_is_no_longer_a_mishearing_of_another() {
        let mut taught = Vec::new();
        learn(&mut taught, "Ukoo", How::Spelled, Some("Uku".into()), 1);
        learn(&mut taught, "Uku", How::Typed, None, 2);
        assert!(taught[0].heard.is_empty(), "{taught:?}");
    }

    #[test]
    fn names_are_taken_from_typed_lines() {
        assert_eq!(typed_names("I'm meeting Imani at Zuri.io tomorrow.", &everyday), ["Imani", "Zuri.io"]);
        assert_eq!(typed_names("Talked to Elon Musk about RunPod", &everyday), ["Elon Musk", "RunPod"]);
        assert_eq!(typed_names("No, I said Zuri", &everyday), ["Zuri"]);
        assert_eq!(typed_names("It's Zuri, not Surrey.", &everyday), ["Zuri"]);
        assert_eq!(typed_names("Ask Zuri, not Elon Musk", &everyday), ["Zuri"]);
        assert_eq!(
            typed_names("Today we met in the USA. Kate said hi.", &everyday),
            Vec::<String>::new(),
            "everyday at a sentence's start"
        );
        assert_eq!(typed_names("what about the cat", &everyday), Vec::<String>::new());
        assert_eq!(typed_names("We met, I'll ask Zuri and I\u{2019}ve met Kate.", &everyday), ["Zuri", "Kate"]);
        assert_eq!(typed_names("Ask Mrs. Smith", &everyday), ["Smith"]);
    }

    #[test]
    fn a_line_teaches_a_spelled_word_and_typed_names() {
        let taught = |said: &str, typed: bool| taught_in(said, typed, &everyday);
        assert_eq!(taught("No, it's spelled Z U R I", false), [("Zuri".to_string(), How::Spelled)]);
        assert_eq!(taught("My company is Zuri", false), Vec::<(String, How)>::new(), "a heard name teaches nothing");
        assert_eq!(taught("My company is Zuri", true), [("Zuri".to_string(), How::Typed)]);
        assert_eq!(taught("Zuri.io, I meant", true), [("Zuri.io".to_string(), How::Corrected)]);
    }

    #[test]
    fn how_it_was_heard_before_is_found_in_the_lines_before() {
        let lines = ["Surrey sounds solid.", "My company is Surrey."];
        assert_eq!(heard_as("Zuri", &lines, &everyday).as_deref(), Some("Surrey"));
        assert_eq!(heard_as("Kate", &["Ate already.", "I ate already."], &everyday), None, "an everyday word with no name's capital");
        assert_eq!(heard_as("Ukoo Network", &["The Uku Network is up."], &everyday).as_deref(), Some("Uku Network"));
        assert_eq!(heard_as("Zuri", &["We talked about Zuri."], &everyday), None, "heard right already");
        let said_back = ["A-A-M-A-R-A. Aamara. Got it."];
        assert_eq!(heard_as("Amara", &said_back, &everyday).as_deref(), Some("Aamara"), "not the spelling said back");
    }

    #[test]
    fn taught_by_spelling_it_says_the_spelling_back() {
        assert_eq!(got_it("Zuri", 0), "Z-U-R-I. Zuri. Got it.");
    }

    #[test]
    fn a_word_taught_how_its_said_is_said_so() {
        let said = [("Zuri".to_string(), "zoo-ree".to_string()), ("Ukoo Network".to_string(), "oo-KOH network".to_string())];
        assert_eq!(said_as("Zuri's up.", &said), "Zoo-ree's up.");
        assert_eq!(said_as("about zuri, then", &said), "about zoo-ree, then");
        assert_eq!(said_as("The Ukoo Network is up.", &said), "The Oo-KOH network is up.");
        assert_eq!(said_as("Z-U-R-I. Zuri. Got it.", &said), "Z-U-R-I. Zoo-ree. Got it.", "the spelling stays letters");
        assert_eq!(said_as("Surrey, the cat.", &said), "Surrey, the cat.");
        assert_eq!(said_as("Zuri is up.", &[]), "Zuri is up.");
    }

    #[test]
    fn how_a_word_is_said_is_kept_with_it() {
        let mut taught = Vec::new();
        learn(&mut taught, "Zuri", How::Spelled, Some("Surrey".into()), 1);
        learn_said(&mut taught, "zuri", "zoo-ree", 2);
        learn_said(&mut taught, "Imani", "ee-MAH-nee", 3);
        assert_eq!(said_pairs(&taught), [("Zuri".to_string(), "zoo-ree".to_string()), ("Imani".to_string(), "ee-MAH-nee".to_string())]);
        assert_eq!((taught[1].how, taught[1].heard.len()), (How::Said, 0), "kept for how it's said alone");
        learn(&mut taught, "Imani", How::Typed, None, 4);
        assert_eq!(
            (taught[1].how, taught[1].said.as_deref()),
            (How::Typed, Some("ee-MAH-nee")),
            "typed later, it's taught, and said as before"
        );
    }

    #[test]
    fn a_word_taught_only_how_its_said_puts_nothing_back() {
        let taught = [Taught { word: "Imani".into(), heard: vec![], how: How::Said, at: 1, said: Some("ee-MAH-nee".into()) }];
        assert_eq!(put_back("I met Tamaris today.", &taught, &everyday), "I met Tamaris today.");
    }

    #[test]
    fn a_word_forgotten_goes_with_how_it_was_heard_and_said() {
        let mut taught = Vec::new();
        learn(&mut taught, "Zuri", How::Spelled, Some("Surrey".into()), 100);
        learn(&mut taught, "Imani", How::Typed, None, 200);
        assert_eq!(newest(&taught, 150).map(|known| known.word.as_str()), Some("Imani"));
        assert_eq!(newest(&taught, 300), None, "nothing taught since");
        assert_eq!(forget(&mut taught, "zuri").map(|known| known.heard), Some(vec!["Surrey".to_string()]));
        assert_eq!(forget(&mut taught, "Zuri"), None, "gone already");
        assert_eq!(taught.len(), 1);
    }

    #[test]
    fn asked_to_forget_a_word_it_was_taught() {
        assert_eq!(forgets("Forget the word Zuri."), Some(Forget::Word("Zuri".into())));
        assert_eq!(forgets("Can you forget how to spell Zuri please?"), Some(Forget::Word("Zuri".into())));
        assert_eq!(forgets("Unlearn Ukoo Network"), Some(Forget::Word("Ukoo Network".into())));
        assert_eq!(forgets("Fren, forget the name Imani."), Some(Forget::Name("Imani".into())));
        assert_eq!(forgets("Forget that word."), Some(Forget::Last));
        assert_eq!(forgets("Okay, forget that spelling please"), Some(Forget::Last));
        for said in [
            "Forget it.",
            "Forget about Zuri.",
            "Don't forget the word Zuri.",
            "I forget the word for it.",
            "Forget the word for apple.",
            "Forget that word, it's fine, I was joking about it.",
            "Forget the name of that restaurant we went to last week.",
        ] {
            assert_eq!(forgets(said), None, "{said}");
        }
    }

    #[test]
    fn a_lesson_in_how_a_word_is_said() {
        let lesson = |of: Of, like: &str, sure: bool| Some(SayLike { of, like: like.into(), sure });
        assert_eq!(say_like("Say Zuri like zoo-ree"), lesson(Of::Word("Zuri".into()), "zoo-ree", false));
        assert_eq!(say_like("Pronounce Zuri as zoo-ree."), lesson(Of::Word("Zuri".into()), "zoo-ree", true));
        assert_eq!(say_like("No, it's pronounced zoo-ree, not Surrey."), lesson(Of::It, "zoo-ree", true));
        assert_eq!(say_like("My name is pronounced ah-MAH-rah."), lesson(Of::MyName, "ah-MAH-rah", true));
        assert_eq!(say_like("My name's pronounced kee ah no"), lesson(Of::MyName, "kee ah no", true));
        assert_eq!(say_like("Zuri is pronounced like zoo ree."), lesson(Of::Word("Zuri".into()), "zoo ree", true));
        assert_eq!(say_like("You say it like oo-KOH."), lesson(Of::It, "oo-KOH", false));
        assert_eq!(say_like("Pronounced zoo-ree."), lesson(Of::It, "zoo-ree", true));
        for said in [
            "Say it like you mean it.",
            "Pronounce it right.",
            "How is Zuri pronounced?",
            "Is it pronounced zoo-ree?",
            "I pronounced it wrong.",
            "Say hello.",
            "Say it again.",
            "It's pronounced differently.",
            "Say 20 like this.",
            "Say Zuri like zoo-ree and then tell me about the weather in Nairobi today please.",
        ] {
            assert_eq!(say_like(said), None, "{said}");
        }
    }

    #[test]
    fn a_lesson_is_about_the_word_it_sounds_like() {
        let about = ["Zuri".to_string(), "Imani".to_string()];
        let of = |said: &str, owner: Option<&str>, just: Option<&str>| said_of(&say_like(said).unwrap(), owner, &about, just);
        assert_eq!(of("It's pronounced ee-MAH-nee.", None, None).as_deref(), Some("Imani"));
        assert_eq!(of("Say it like zoo-ree.", None, None).as_deref(), Some("Zuri"));
        assert_eq!(of("Say Zuri like zoo-ree.", None, None).as_deref(), Some("Zuri"));
        assert_eq!(of("Say hello like a pirate.", None, None), None, "a game, not how hello is said");
        assert_eq!(of("Pronounce Niamh as neev.", None, None).as_deref(), Some("Niamh"), "pronounce names it surely");
        assert_eq!(of("It's pronounced neev.", None, Some("Niamh")).as_deref(), Some("Niamh"), "the word just taught");
        assert_eq!(of("Say it like neev.", None, Some("Niamh")), None, "without pronounce, only by its sound");
        assert_eq!(of("My name is pronounced ah-MAH-rah.", Some("Amara"), None).as_deref(), Some("Amara"));
        assert_eq!(of("My name is pronounced ah-MAH-rah.", None, None), None, "no name to say so");
    }

    #[test]
    fn it_is_a_word_taught_lately_or_a_name_fren_just_said() {
        let mut taught = Vec::new();
        learn(&mut taught, "Zuri", How::Spelled, None, 0);
        learn(&mut taught, "Ukoo", How::Typed, None, 1_000);
        assert_eq!(lately(&taught, 1_100, Some("Nice to meet you, Imani! Say hi to Ukoo."), &everyday), ["Ukoo", "Imani"]);
        assert_eq!(lately(&taught, 1_100, None, &everyday), ["Ukoo"]);
    }

    #[test]
    fn hears_being_asked_to_forget_what_was_just_said() {
        for said in ["Forget what I just said.", "Fren, forget I said that", "Please erase what I just said!"] {
            assert!(forgets_what_was_said(said), "{said}");
        }
        for said in ["Forget that word.", "I forget what you said.", "Don't forget the milk."] {
            assert!(!forgets_what_was_said(said), "{said}");
        }
    }
}
