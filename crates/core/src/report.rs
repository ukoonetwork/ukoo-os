//! Reports Fren writes on a topic it reads up on: what asks for one, adds to one or finds one again; the
//! notes under those words and the lines Fren says itself; the one call that writes it from the pages read, with its
//! prompt, schema and checks; and the report as Markdown. Finding and reading the pages, and writing at a pause, are the
//! engine's.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use ukoo_protocol::{ReportPoint, ReportSection, ReportSource};

use crate::text::{self, Word};

pub mod edit;

// What's asked for.
const REPORTS: &[&str] = &["report", "reports", "write-up", "writeup"];
// Verbs that make one: "write me a report", "do a report on that", "compile a report".
const MAKE: &[&str] = &["write", "create", "make", "do", "draft", "prepare", "compile", "produce", "generate", "build"];
// These make one only when it's a new one, "a report": "give me the report" asks for one written already.
const HAND: &[&str] = &["give", "get", "send"];
const NEW: &[&str] = &["a", "an", "another"];
// Words just before a verb that leave it a request: "can you write", "please do", "and also make".
const LEADS: &[&str] = &["you", "please", "fren", "just", "now", "also", "then", "and", "so", "okay", "ok"];
// "You should write…", "you could do…": a request, said as advice.
const MODALS: &[&str] = &["should", "could", "can", "would", "will", "must"];
// "Did you make the report?" asks about one; it doesn't ask for one.
const ASKING_ABOUT: &[&str] = &["did", "didn't", "have", "haven't", "has", "hasn't"];
// Words that turn a verb and "report" into something else: "do you have a report", "make sure the report…".
const NOT_BETWEEN: &[&str] = &[
    "i", "you", "we", "they", "he", "she", "it", "have", "has", "had", "is", "are", "was", "were", "do", "does", "did", "sure", "to", "on",
    "about", "of", "know", "think", "read", "see", "saw",
];
// The most words between the verb and "report": "put together a short DIY report".
const MOST_BETWEEN: usize = 5;
// Ways of saying they want one: "I need a report on…", "can I get a report…".
const WANTS: &[&str] = &[
    "i need",
    "i want",
    "i'd like",
    "i would like",
    "i'd love",
    "i would love",
    "can i get",
    "could i get",
    "can i have",
    "could i have",
    "can we get",
    "we need",
];
// Words said in passing that leave a want one: "I also need like a DIY report".
const FILLERS: &[&str] = &["also", "really", "just", "like", "um", "uh", "actually", "still"];
// Words that start what it's on: "a report on solar power", "about", "into".
const ON: &[&str] = &["on", "about", "into", "covering", "regarding"];
// Weaker ones, used when the clause has none of ON: "a report of the costs".
const FOR: &[&str] = &["for", "of", "around"];
// Words that end what it's on: "…solar power, please", "…because I'm starting one".
const ENDS: &[&str] = &["please", "thanks", "because", "so", "asap"];
// Words it doesn't end on: "solar power for me", "…now".
const TRAILING: &[&str] = &["for", "me", "us", "now", "today", "too", "please", "and", "the", "a", "an", "to", "of", "on", "in", "with"];
// What points back to what was just talked about: "a report on that".
const BACK: &[&str] = &["that", "it", "this", "them", "those", "these", "one"];
// Words before "report" that say what kind it is, not what it's on: "a short report".
const KIND: &[&str] = &[
    "me", "us", "a", "an", "the", "that", "this", "my", "our", "another", "new", "short", "quick", "full", "detailed", "proper", "little",
    "brief", "small", "long", "simple", "good", "nice", "big", "whole", "complete", "written",
];
const MOST_TOPIC: usize = 14;

/// A report asked for, with what it's on in their words: empty when they point back at what the talk was about ("do a
/// report on that") or name nothing.
#[derive(Debug, PartialEq)]
pub enum Asked {
    /// Named after "on" or "about": "a report on solar power".
    On(String),
    /// Only the kind of report, before the word: "a solar power report", "a DIY report", "a report".
    Kind(String),
}

impl Asked {
    pub fn topic(&self) -> &str {
        match self {
            Asked::On(topic) | Asked::Kind(topic) => topic,
        }
    }
}

/// What their words ask for a report on. None when they don't ask for one: "I filed a report at work", "Did you write
/// the report?", "I'll write a report on it".
pub fn asked(said: &str) -> Option<Asked> {
    let words = text::words(said);
    words.iter().enumerate().find_map(|(at, word)| match word.lower.as_str() {
        "research" => research(&words, at),
        report if REPORTS.contains(&report) => asked_at(&words, at).map(|from| topic(&words, from, at)),
        _ => None,
    })
}

/// Research asked for on a topic, which is a report's job: "do detailed research on MPC wallets", "can you research MPC
/// wallets": a lookup reads only a few snippets. With no topic after it ("let's do the research", "do some research
/// online and tell me what's going on…") it's the Mind's lookup.
fn research(words: &[Word], at: usize) -> Option<Asked> {
    let on = words.get(at + 1).is_some_and(|next| ON.contains(&next.lower.as_str())) && !words[at].ends_clause;
    let noun = on.then(|| asked_at(words, at).map(|from| topic(words, from, at))).flatten();
    noun.or_else(|| researching(words, at).then(|| researched(words, at)).flatten())
}

/// Whether "research" at `at` is asked as a verb: "can you research", "please research", "I'd like you to research";
/// not "do you research…" or "Research shows…".
fn researching(words: &[Word], at: usize) -> bool {
    let before = |back: usize| at.checked_sub(back).map(|i| words[i].lower.as_str());
    match (before(2), before(1)) {
        (Some(modal), Some("you")) => MODALS.contains(&modal),
        (Some("you"), Some("to")) => true,
        (_, Some(lead)) => lead != "you" && LEADS.contains(&lead),
        _ => false,
    }
}

/// What "research" as a verb at `at` is asked on: the rest of the clause, without an "on" or "into" opening it.
fn researched(words: &[Word], at: usize) -> Option<Asked> {
    let end = (at..words.len()).find(|&i| words[i].ends_clause).map_or(words.len(), |i| i + 1);
    let mut rest = words.get(at + 1..end)?;
    if rest.first().is_some_and(|word| ON.contains(&word.lower.as_str())) {
        rest = &rest[1..];
    }
    let topic = kept_topic(rest.iter().take_while(|word| !ENDS.contains(&word.lower.as_str())).take(MOST_TOPIC).collect());
    Some(Asked::On(topic))
}

/// What their answer to "on what?" names: "On drones with ROS, please." is "drones with ROS".
pub fn named(said: &str) -> String {
    let words = text::words(said);
    let start = words.iter().position(|word| !OPENERS.contains(&word.lower.as_str())).unwrap_or(words.len());
    let named: Vec<&Word> = words[start..].iter().take_while(|word| !ENDS.contains(&word.lower.as_str())).take(MOST_TOPIC).collect();
    kept_topic(named)
}

// Words an answer naming a topic opens on: "On drones", "Um, it's about drones".
const OPENERS: &[&str] = &[
    "on", "about", "into", "a", "an", "report", "um", "uh", "it's", "its", "it", "is", "just", "like", "maybe", "so", "well", "okay", "ok",
];

/// Where the words before the report at `at` start, after the verb or want that asks for it; none when nothing does.
fn asked_at(words: &[Word], at: usize) -> Option<usize> {
    (at.saturating_sub(MOST_BETWEEN + 1)..at).find_map(|verb| makes(words, verb, at)).or_else(|| wants(words, at))
}

/// Whether the word at `verb` makes the report at `at`, said as a request, with nothing between them that makes it
/// something else; where the words between start.
fn makes(words: &[Word], verb: usize, at: usize) -> Option<usize> {
    let next = words.get(verb + 1).map(|word| word.lower.as_str());
    let from = match words[verb].lower.as_str() {
        "put" if next == Some("together") => verb + 2,
        "draw" if next == Some("up") => verb + 2,
        hand if HAND.contains(&hand) && words[verb + 1..at].iter().any(|word| NEW.contains(&word.lower.as_str())) => verb + 1,
        made if MAKE.contains(&made) => verb + 1,
        _ => return None,
    };
    let between = words.get(from..at)?;
    let plain = between.iter().all(|word| !word.ends_clause && !NOT_BETWEEN.contains(&word.lower.as_str()));
    (plain && !words[verb].ends_clause && request(words, verb)).then_some(from)
}

/// Whether the verb at `at` is said as a request: first, at the start of a clause, after a word that leaves it one
/// ("can you write"), after "you to" ("I'd like you to make") or "you should". "I'll write a report" tells.
fn request(words: &[Word], at: usize) -> bool {
    let before = |back: usize| at.checked_sub(back).map(|i| words[i].lower.as_str());
    if before(1) == Some("you") && before(2).is_some_and(|word| ASKING_ABOUT.contains(&word)) {
        return false;
    }
    at == 0
        || words[at - 1].ends_clause
        || before(1).is_some_and(|word| LEADS.contains(&word))
        || (before(1) == Some("to") && before(2) == Some("you"))
        || (before(1).is_some_and(|word| MODALS.contains(&word)) && before(2) == Some("you"))
}

/// Whether they say they want a new report: one of WANTS, then "a" and a few words for its kind; where those start.
fn wants(words: &[Word], at: usize) -> Option<usize> {
    let kept: Vec<(usize, &str)> =
        words[..at].iter().enumerate().map(|(i, word)| (i, word.lower.as_str())).filter(|(_, word)| !FILLERS.contains(word)).collect();
    let det = kept.iter().rposition(|(_, word)| NEW.contains(word))?;
    let between = &words[kept[det].0 + 1..at];
    if between.len() > MOST_BETWEEN || between.iter().any(|word| word.ends_clause || NOT_BETWEEN.contains(&word.lower.as_str())) {
        return None;
    }
    let before = format!(" {}", kept[..det].iter().map(|(_, word)| *word).collect::<Vec<_>>().join(" "));
    WANTS.iter().any(|want| before.ends_with(&format!(" {want}"))).then_some(kept[det].0 + 1)
}

/// What the report at `at` is on, in their words: those after "on" or "about" to the end of the clause, else those
/// before "report" that aren't its kind ("a solar power report"); empty when they only point back.
fn topic(words: &[Word], from: usize, at: usize) -> Asked {
    let end = (at..words.len()).find(|&i| words[i].ends_clause).map_or(words.len(), |i| i + 1);
    let after = &words[at + 1..end.max(at + 1)];
    let start = after.iter().position(|word| ON.contains(&word.lower.as_str())).or_else(|| {
        // "for" only where nothing better says what it's on: "a report for my class on bees" is on bees.
        after.iter().position(|word| FOR.contains(&word.lower.as_str()))
    });
    match start {
        Some(on) => {
            let named = |after: &[Word]| {
                kept_topic(after.iter().take_while(|word| !ENDS.contains(&word.lower.as_str())).take(MOST_TOPIC).collect())
            };
            let topic = named(&after[again(after, on) + 1..]);
            match vague(&topic).then(|| later(words, end)).flatten() {
                Some(later) => Asked::On(named(later)),
                None => Asked::On(topic),
            }
        }
        None => Asked::Kind(kept_topic(words[from.min(at)..at].iter().filter(|word| !KIND.contains(&word.lower.as_str())).collect())),
    }
}

// Words that name no topic of their own: "the technical implications", "more details".
const VAGUE: &[&str] =
    &["technical", "implications", "details", "detail", "stuff", "things", "aspects", "basics", "side", "more", "everything", "all", "of"];

/// The "on" at `on`, or one said again just after it: speech recognition repeats a stretch now and then ("on the on the
/// wallets").
fn again(after: &[Word], on: usize) -> usize {
    match after[on + 1..].iter().take(2).position(|word| ON.contains(&word.lower.as_str())) {
        Some(next) => again(after, on + 1 + next),
        None => on,
    }
}

/// Whether a topic names nothing of its own: "the technical implications".
fn vague(topic: &str) -> bool {
    text::words(topic).iter().all(|word| [VAGUE, KIND, BACK].iter().any(|list| list.contains(&word.lower.as_str())))
}

/// What a later "on" or "about" in the same sentence names, from `from`: "…the technical implications, like what I need
/// to know, and explain them to me about the MPC wallet."
fn later(words: &[Word], from: usize) -> Option<&[Word]> {
    let rest = words.get(from..)?;
    let sentence = rest.iter().position(|word| word.ends_sentence).map_or(rest.len(), |i| i + 1);
    let on = rest[..sentence].iter().position(|word| ON.contains(&word.lower.as_str()))?;
    let after = &rest[on + 1..sentence];
    let clause = after.iter().position(|word| word.ends_clause).map_or(after.len(), |i| i + 1);
    Some(&after[..clause])
}

/// A topic's words as said, without a word said twice in a row, words it doesn't end on, or only words that point back.
fn kept_topic(named: Vec<&Word>) -> String {
    let mut kept: Vec<&Word> = Vec::new();
    for word in named {
        // Speech recognition doubles a word now and then: "a DIY DIY report".
        if kept.last().is_none_or(|last| last.lower != word.lower) {
            kept.push(word);
        }
    }
    while kept.last().is_some_and(|word| TRAILING.contains(&word.lower.as_str())) {
        kept.pop();
    }
    if kept.iter().all(|word| BACK.contains(&word.lower.as_str())) {
        return String::new();
    }
    kept.iter().map(|word| word.text.as_str()).collect::<Vec<_>>().join(" ")
}

// Words that add to what a report waiting to be written covers: "It should also include the parts".
const ADDING: &[&str] =
    &["include", "includes", "including", "cover", "covers", "covering", "it should", "focus on", "mention", "don't forget", "add"];

/// Whether a line said while a report waits tells more of what it should cover: "It should also include the parts you
/// need to buy", "I also need it to be a DIY report". A question about it doesn't: "Are you writing the report?"
pub fn adds(said: &str) -> bool {
    text::says_any(said, ADDING) || (about_it(said) && !said.trim_end().ends_with('?'))
}

/// Whether a line talks of a report: "Are you making the report now?"
pub fn about_it(said: &str) -> bool {
    text::says_any(said, REPORTS)
}

/// A report asked for again: the last one, the one on a topic, or the list of them.
#[derive(Debug, PartialEq)]
pub enum Shown {
    Last,
    On(String),
    All,
}

// Verbs that bring one back: "show me the report", "open my last report", "pull up the report on…".
const SHOW: &[&str] = &["show", "open", "see", "find", "give"];
const DEFINITE: &[&str] = &["the", "my", "your", "our", "that", "this", "last", "latest"];

/// What their words ask to see again of the reports Fren keeps: "show me the report on bees", "open my last report",
/// "what reports have you written?". None when they ask for none, or for a new one.
pub fn shown(said: &str) -> Option<Shown> {
    let words = text::words(said);
    let lower: Vec<&str> = words.iter().map(|word| word.lower.as_str()).collect();
    if lower.windows(2).any(|pair| ["what", "which", "many", "list"].contains(&pair[0]) && pair[1] == "reports") {
        return Some(Shown::All);
    }
    words.iter().enumerate().filter(|(_, word)| REPORTS.contains(&word.lower.as_str())).find_map(|(at, _)| {
        (at.saturating_sub(MOST_BETWEEN + 1)..at).find(|&verb| shows(&words, verb, at))?;
        let topic = topic(&words, at, at).topic().to_string();
        Some(match (topic.is_empty(), lower[at] == "reports") {
            (true, true) => Shown::All,
            (true, false) => Shown::Last,
            (false, _) => Shown::On(topic),
        })
    })
}

/// Whether the word at `verb` brings back the report at `at`: "show me the report", "pull up my report", "let me see
/// the report".
fn shows(words: &[Word], verb: usize, at: usize) -> bool {
    let next = words.get(verb + 1).map(|word| word.lower.as_str());
    let from = match words[verb].lower.as_str() {
        "pull" | "bring" if next == Some("up") => verb + 2,
        shown if SHOW.contains(&shown) => verb + 1,
        _ => return false,
    };
    let Some(between) = words.get(from..at) else { return false };
    let before = |back: usize| verb.checked_sub(back).map(|i| words[i].lower.as_str());
    let let_me = before(1) == Some("me") && before(2) == Some("let");
    between.iter().any(|word| DEFINITE.contains(&word.lower.as_str()))
        && between.iter().all(|word| !word.ends_clause && !NEW.contains(&word.lower.as_str()))
        && (request(words, verb) || let_me)
}

/// The note under an ask for a report. Told to say it's on it in its own words, the small Mind said "Let me look that up." to
/// 9 of 12 asks; given the line's shape, it named the topic 12 of 12 times, so a misheard one can be put right.
pub fn on_it(topic: &str) -> String {
    format!(
        "(You'll write a report on \"{topic}\" when the talk pauses, and tell them when it's on the screen. Nothing is looked up \
         now and you haven't read anything, so say only something like \"On it: a report on {topic}.\")"
    )
}

/// The note under an ask for a report on nothing named.
pub const ON_WHAT: &str = "(They want a report, but on what isn't clear. Ask what it should be on, in a few words.)";

/// The note under what they add to one that waits.
pub fn added(topic: &str) -> String {
    format!(
        "(That goes into the report on \"{topic}\", which you write when the talk pauses. You haven't read anything yet, so \
         say only that you'll put it in, in a few words.)"
    )
}

/// The note under words about one that waits.
pub fn waiting(topic: &str) -> String {
    format!(
        "(You write the report on \"{topic}\" when the talk pauses, and tell them when it's on the screen. You haven't read \
         anything for it yet, so say only something like \"Not yet: I'll write it when we pause, and tell you when it's on the \
         screen.\")"
    )
}

/// What Fren says when one is on the screen, in the engine's words: the Mind didn't write it.
pub fn ready(topic: &str) -> String {
    format!("Your report on {topic} is ready. It's on the screen.")
}

/// What Fren says when one couldn't be written.
pub fn not_written(topic: &str) -> String {
    format!("I couldn't find enough to write the report on {topic}.")
}

/// What rides under the next turns once a report is told or shown, so "what did you find?" gets the report and not a
/// guess: its title, and each section's opening.
pub fn riding(report: &Report) -> String {
    let sections: Vec<String> = report
        .sections
        .iter()
        .map(|section| {
            let opening = match section.lead.as_str() {
                "" => section.points.first().map_or("", |point| point.text.as_str()),
                lead => lead,
            };
            format!("{}: {opening}", section.heading)
        })
        .collect();
    format!(
        "(The report on the screen is \"{}\". {} Answer from it, and say so when something isn't in it.)",
        report.title,
        sections.join(" ")
    )
}

/// The note when one asked for again is on the screen.
pub fn shown_again(title: &str) -> String {
    format!("(The report \"{title}\" is on the screen again. Say so in a few words.)")
}

/// The note when none is kept on what they asked for.
pub fn none_on(topic: &str) -> String {
    format!("(There's no report on \"{topic}\" in what you keep. Say so plainly, in a few words.)")
}

/// The note listing the reports kept, newest first.
pub fn listed(titles: &[String]) -> String {
    match titles {
        [] => "(You haven't written any reports yet. Say so plainly, in a few words.)".to_string(),
        _ => format!(
            "(The reports you keep, newest first: {}. They're in the Docs list on the screen.)",
            titles.iter().map(|title| format!("\"{title}\"")).collect::<Vec<_>>().join(", ")
        ),
    }
}

/// A page read for a report: where it's from, and its words.
#[derive(Clone, Debug, PartialEq)]
pub struct Read {
    pub title: String,
    pub site: String,
    pub link: String,
    pub text: String,
}

/// How much of each page the one call reads: six of them fill about 2,200 of the Mind's 4,096 tokens and leave room to
/// write.
pub const HEAD: usize = 1_800;
/// How many pages it's written from.
pub const MOST_PAGES: usize = 6;
/// Fewer pages than this aren't enough to write from.
pub const FEWEST_PAGES: usize = 2;
/// A page with fewer characters than this has nothing to write from.
pub const ENOUGH_TEXT: usize = 200;
/// What the Mind may write: measured reports took about 600 tokens.
pub const TOKENS: i32 = 1_024;
/// As measured.
pub const TEMPERATURE: f32 = 0.4;
// What each line of theirs may add to the prompt, so the pages still fit.
const MOST_SAID: usize = 300;
const MOST_LINES: usize = 4;

/// The start of a page's text the Mind reads, ended at a sentence's end when it's longer than HEAD.
pub fn head(text: &str) -> &str {
    if text.len() <= HEAD {
        return text;
    }
    let mut end = HEAD;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    let cut = &text[..end];
    cut.rfind(". ").map_or(cut, |at| &cut[..=at])
}

/// The system prompt of the writing call.
pub const WRITING: &str = "You write short reports from sources. Use only what the sources say.";

/// What the writing call reads: the pages, numbered, what they asked for in their own words, and how to write it.
pub fn to_write(topic: &str, said: &[String], read: &[Read]) -> String {
    let sources: Vec<String> =
        read.iter().enumerate().map(|(i, page)| format!("[{}] {}: {}", i + 1, page.title, head(&page.text))).collect();
    let quoted: Vec<String> = said.iter().take(MOST_LINES).map(|line| format!("\"{}\"", text::cut(line.trim(), MOST_SAID))).collect();
    let asked = if quoted.is_empty() { String::new() } else { format!("\n\nWhat they asked for, in their words: {}", quoted.join(" ")) };
    format!(
        "Sources:\n{}{asked}\n\nWrite a short report on \"{topic}\" that gives them what they asked for, as far as the sources say \
         it: a title and 3 or 4 sections. Each section has a heading, \"lead\": one sentence that states its point, and \
         \"points\": 2 to 4 facts from the sources, one sentence each in your own words, with the specifics they give (names, \
         numbers), each with the number of the source it comes from. Each section covers something different.",
        sources.join("\n")
    )
}

/// The writing call's schema: a point can only name a page it was shown.
pub fn schema(pages: usize) -> Value {
    let ids: Vec<usize> = (1..=pages).collect();
    json!({
        "type": "object",
        "properties": {
            "title": { "type": "string" },
            "sections": {
                "type": "array",
                "minItems": 3,
                "maxItems": 4,
                "items": {
                    "type": "object",
                    "properties": {
                        "heading": { "type": "string" },
                        "lead": { "type": "string" },
                        "points": {
                            "type": "array",
                            "minItems": 2,
                            "maxItems": 4,
                            "items": {
                                "type": "object",
                                "properties": { "text": { "type": "string" }, "source": { "type": "integer", "enum": ids } },
                                "required": ["text", "source"],
                                "additionalProperties": false
                            }
                        }
                    },
                    "required": ["heading", "lead", "points"],
                    "additionalProperties": false
                }
            }
        },
        "required": ["title", "sections"],
        "additionalProperties": false
    })
}

/// A report as kept and shown.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Report {
    pub title: String,
    pub sections: Vec<ReportSection>,
    /// The pages its points came from, numbered as the points name them.
    pub sources: Vec<ReportSource>,
    /// The words that left the computer: what was searched for.
    pub looked_up: String,
    /// How many pages it was written from.
    pub read: usize,
}

impl Report {
    pub fn points(&self) -> usize {
        self.sections.iter().map(|section| section.points.len()).sum()
    }

    /// The whole of it as Markdown, for a file of its own: each point marked with its source, the sources listed, and
    /// when it was `written`.
    pub fn markdown(&self, written: &str) -> String {
        let mut markdown = format!("# {}\n\n", self.title);
        for section in &self.sections {
            let points = section.points.iter().map(|point| marked(&point.text, point.source));
            let body: Vec<String> = (!section.lead.is_empty()).then(|| section.lead.clone()).into_iter().chain(points).collect();
            markdown.push_str(&format!("## {}\n\n{}\n\n", section.heading, body.join(" ")));
        }
        markdown.push_str("## Sources\n\n");
        for (i, source) in self.sources.iter().enumerate() {
            let site = if source.site.is_empty() { String::new() } else { format!(", {}", source.site) };
            markdown.push_str(&format!("{}. [{}]({}){site}\n", i + 1, source.title, source.link));
        }
        markdown.push_str(&format!("\n_Written {written} from {} pages, looked up as \"{}\"._\n", self.read, self.looked_up));
        markdown
    }
}

/// A sentence with its source's number before its full stop: "Bees make honey [2]."
fn marked(text: &str, source: usize) -> String {
    let (said, end) = match text.char_indices().last() {
        Some((at, end @ ('.' | '!' | '?'))) => (&text[..at], end),
        _ => (text, '.'),
    };
    format!("{said} [{source}]{end}")
}

/// What the Mind wrote, as the schema shapes it.
#[derive(Deserialize)]
struct Written {
    #[serde(default)]
    title: String,
    #[serde(default)]
    sections: Vec<WrittenSection>,
}

#[derive(Deserialize)]
struct WrittenSection {
    #[serde(default)]
    heading: String,
    #[serde(default)]
    lead: String,
    #[serde(default)]
    points: Vec<WrittenPoint>,
}

#[derive(Deserialize)]
struct WrittenPoint {
    #[serde(default)]
    text: String,
    #[serde(default)]
    source: usize,
}

// Two sentences with this share of their words in common say the same.
const SAME_WORDS: f64 = 0.6;
// A point stays with the page it names unless another's words match it this much better.
const BETTER_BY: f64 = 0.2;
// The fewest a report holds, below which it isn't one.
const FEWEST_SECTIONS: usize = 2;
const FEWEST_POINTS: usize = 3;
const MOST_SECTIONS: usize = 4;
const MOST_POINTS: usize = 4;

/// The report from what the Mind `written`, held to the pages it read (`read`, as `to_write` gave them): a point is one
/// sentence, a repeat goes, a point names the page its words match best and one that holds its numbers or goes, an
/// opening that says what its points and pages don't, or only says a point again, goes, and code numbers the sources.
/// None when the answer isn't the schema's, or too little is left to be a report.
pub fn checked(written: &str, topic: &str, read: &[Read], looked_up: &str) -> Option<Report> {
    let written: Written = serde_json::from_str(crate::skills::first_value(written.trim())).ok()?;
    let pages: Vec<(HashSet<String>, HashSet<String>)> =
        read.iter().map(|page| (words(head(&page.text)), numbers(head(&page.text)))).collect();
    let all_words: HashSet<String> = pages.iter().flat_map(|(words, _)| words.iter().cloned()).collect();
    let (mut headings, mut said, mut sections) = (HashSet::new(), Vec::<HashSet<String>>::new(), Vec::new());
    for section in written.sections.into_iter().take(MOST_SECTIONS) {
        let heading = section.heading.trim().trim_matches('#').trim().to_string();
        if heading.is_empty() || !headings.insert(heading.to_lowercase()) {
            continue;
        }
        let Some((lead, points)) = held(section, &pages, &all_words, &mut said, MOST_POINTS) else { continue };
        sections.push((heading, lead, points));
    }
    if sections.len() < FEWEST_SECTIONS || sections.iter().map(|(_, _, points)| points.len()).sum::<usize>() < FEWEST_POINTS {
        return None;
    }
    let mut order: Vec<usize> = Vec::new();
    for (_, _, points) in &sections {
        for (_, source) in points {
            if !order.contains(source) {
                order.push(*source);
            }
        }
    }
    let number = |source: usize| order.iter().position(|&used| used == source).map_or(0, |at| at + 1);
    let sections = sections
        .into_iter()
        .map(|(heading, lead, points)| ReportSection {
            heading,
            lead,
            points: points.into_iter().map(|(text, source)| ReportPoint { text, source: number(source) }).collect(),
        })
        .collect();
    let sources = order
        .iter()
        .map(|&source| {
            let page = &read[source - 1];
            ReportSource { title: page.title.clone(), site: page.site.clone(), link: page.link.clone() }
        })
        .collect();
    let title = written.title.trim().trim_matches('#').trim().to_string();
    let title = if title.is_empty() { capital(topic) } else { title };
    Some(Report { title, sections, sources, looked_up: looked_up.to_string(), read: read.len() })
}

/// A section's opening and points held to the pages, as `checked` holds them, the pages numbered from 1; `said` holds
/// the points already kept, so a repeat goes. None when no point holds.
fn held(
    section: WrittenSection,
    pages: &[(HashSet<String>, HashSet<String>)],
    all_words: &HashSet<String>,
    said: &mut Vec<HashSet<String>>,
    most: usize,
) -> Option<(String, Vec<(String, usize)>)> {
    let mut points: Vec<(String, usize)> = Vec::new();
    for point in section.points.into_iter().take(most) {
        let text = sentence(&point.text);
        let mine = words(&text);
        if text.is_empty() || said.iter().any(|other| similar(&mine, other)) {
            continue;
        }
        let Some(source) = source_for(&mine, &numbers(&text), point.source, pages) else { continue };
        said.push(mine);
        points.push((text, source));
    }
    if points.is_empty() {
        return None;
    }
    let lead = sentence(&section.lead);
    let known: HashSet<String> = all_words.iter().cloned().chain(points.iter().flat_map(|(text, _)| words(text))).collect();
    let lead = if keeps_lead(&lead, &points, &known, pages) { lead } else { String::new() };
    Some((lead, points))
}

/// The page a point comes from, numbered from 1: the one it names, unless another's words match it much better, and
/// always one whose text holds every number the point gives. None when no page holds them.
fn source_for(
    mine: &HashSet<String>,
    numbers: &HashSet<String>,
    named: usize,
    pages: &[(HashSet<String>, HashSet<String>)],
) -> Option<usize> {
    let share = |page: usize| {
        if mine.is_empty() { 0.0 } else { mine.intersection(&pages[page - 1].0).count() as f64 / mine.len() as f64 }
    };
    let holds = |page: usize| numbers.is_subset(&pages[page - 1].1);
    let best = (1..=pages.len()).filter(|&page| holds(page)).max_by(|a, b| share(*a).total_cmp(&share(*b)))?;
    let named_holds = (1..=pages.len()).contains(&named) && holds(named);
    Some(if named_holds && (mine.len() < 3 || share(best) <= share(named) + BETTER_BY) { named } else { best })
}

/// Whether a section's opening stays: most of its words are in its points or the pages, its numbers are in a page,
/// and it isn't only one of its points again.
fn keeps_lead(lead: &str, points: &[(String, usize)], known: &HashSet<String>, pages: &[(HashSet<String>, HashSet<String>)]) -> bool {
    let mine = words(lead);
    if mine.is_empty() || points.iter().any(|(text, _)| similar(&mine, &words(text))) {
        return false;
    }
    let numbered = numbers(lead).iter().all(|number| pages.iter().any(|(_, numbers)| numbers.contains(number)));
    numbered && mine.intersection(known).count() * 2 >= mine.len()
}

/// Whether two sentences' words are mostly the same.
fn similar(a: &HashSet<String>, b: &HashSet<String>) -> bool {
    let union = a.union(b).count();
    union > 0 && a.intersection(b).count() as f64 / union as f64 >= SAME_WORDS
}

/// The first sentence of a piece, without any source marks, ending on its full stop.
fn sentence(text: &str) -> String {
    let unmarked = unmark(text);
    let spaced = unmarked.split_whitespace().collect::<Vec<_>>().join(" ");
    let first = spaced
        .char_indices()
        .find(|&(at, c)| matches!(c, '.' | '!' | '?') && spaced[at + 1..].starts_with(' ') && !shortened(&spaced[..at]))
        .map_or(spaced.as_str(), |(at, _)| &spaced[..=at])
        .trim();
    match first.chars().last() {
        None => String::new(),
        Some('.' | '!' | '?') => first.to_string(),
        Some(_) => format!("{first}."),
    }
}

// Words with a full stop that don't end a sentence: "about 4 times a night, e.g. in REM".
const SHORTENED: &[&str] = &["e.g", "i.e", "etc", "vs", "dr", "mr", "mrs", "ms", "st", "no", "approx", "u.s", "u.k", "a.m", "p.m"];

/// Whether the text ends on a word that a full stop only shortens.
fn shortened(before: &str) -> bool {
    let last = before.rsplit(' ').next().unwrap_or("").to_lowercase();
    SHORTENED.contains(&last.as_str()) || (last.len() == 1 && last.chars().all(char::is_alphabetic))
}

/// The text without marks like "[2]" or "[1, 3]".
fn unmark(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find('[') {
        let close = rest[open..].find(']').map(|at| open + at);
        match close {
            Some(close) if rest[open + 1..close].chars().all(|c| c.is_ascii_digit() || c == ',' || c == ' ') && close > open + 1 => {
                out.push_str(rest[..open].trim_end());
                rest = &rest[close + 1..];
            }
            _ => {
                out.push_str(&rest[..=open]);
                rest = &rest[open + 1..];
            }
        }
    }
    out.push_str(rest);
    out
}

// Words that say nothing of what a sentence is about, as the report checks leave them out.
const STOP: &[&str] = &[
    "that", "this", "with", "from", "have", "they", "their", "than", "then", "also", "which", "when", "where", "what", "into", "about",
    "more", "most", "some", "such", "other", "these", "those", "there", "been", "being", "were", "will", "would", "could", "should",
    "over", "only", "very", "many", "much", "each", "both", "while", "during", "between", "after", "before", "under", "through", "because",
    "often", "used", "using",
];

/// The words that say what a sentence is about: four letters or more, not in STOP, without a plural's "s".
pub fn words(text: &str) -> HashSet<String> {
    text.to_lowercase()
        .split(|c: char| !c.is_ascii_lowercase())
        .filter(|word| word.len() >= 4 && !STOP.contains(word))
        .map(|word| word.strip_suffix('s').unwrap_or(word).to_string())
        .collect()
}

/// The numbers in a text as written there, without their thousands' commas: "10,000" is "10000", "0.5" stays.
pub fn numbers(text: &str) -> HashSet<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut found = HashSet::new();
    let mut i = 0;
    while i < chars.len() {
        let starts = chars[i].is_ascii_digit() && (i == 0 || !(chars[i - 1].is_alphanumeric() || chars[i - 1] == '.'));
        if !starts {
            i += 1;
            continue;
        }
        let mut number = String::new();
        while i < chars.len() && (chars[i].is_ascii_digit() || (chars[i] == ',' && chars.get(i + 1).is_some_and(char::is_ascii_digit))) {
            if chars[i] != ',' {
                number.push(chars[i]);
            }
            i += 1;
        }
        if chars.get(i) == Some(&'.') && chars.get(i + 1).is_some_and(char::is_ascii_digit) {
            number.push('.');
            i += 1;
            while i < chars.len() && chars[i].is_ascii_digit() {
                number.push(chars[i]);
                i += 1;
            }
        }
        found.insert(number);
    }
    found
}

/// The text with its first letter a capital.
fn capital(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map(|first| first.to_uppercase().chain(chars).collect()).unwrap_or_default()
}

// Words of their additions that say nothing worth searching for.
const UNSEARCHED: &[&str] = &[
    "i",
    "a",
    "an",
    "the",
    "it",
    "is",
    "do",
    "to",
    "of",
    "in",
    "on",
    "or",
    "so",
    "we",
    "me",
    "my",
    "um",
    "uh",
    "be",
    "if",
    "at",
    "as",
    "by",
    "up",
    "ok",
    "and",
    "how",
    "can",
    "get",
    "got",
    "need",
    "also",
    "should",
    "include",
    "includes",
    "including",
    "like",
    "what",
    "it's",
    "its",
    "they",
    "them",
    "this",
    "that",
    "with",
    "for",
    "you",
    "your",
    "report",
    "reports",
    "about",
    "into",
    "want",
    "would",
    "could",
    "etc",
    "too",
    "really",
    "just",
    "some",
    "any",
    "all",
    "out",
    "are",
    "was",
    "were",
    "has",
    "have",
    "had",
    "will",
    "make",
    "sure",
    "cover",
    "covers",
    "covering",
    "mention",
    "add",
    "focus",
    "don't",
    "forget",
    "who",
    "why",
    "when",
    "where",
    "which",
    "there",
    "their",
    "then",
    "than",
    "from",
    "but",
    "not",
    "please",
    "thanks",
    "yes",
    "yeah",
    "okay",
    "write",
    "create",
];
/// The most words searched for.
const MOST_QUERY: usize = 20;

/// What's searched for: the topic as asked, then the words their additions name that it doesn't, up to MOST_QUERY.
pub fn query(topic: &str, also: &[String]) -> String {
    let mut kept: Vec<String> = topic.split_whitespace().map(str::to_string).collect();
    let mut seen: HashSet<String> = text::words(topic).into_iter().map(|word| word.lower).collect();
    for word in also.iter().flat_map(|line| text::words(line)) {
        if kept.len() >= MOST_QUERY {
            break;
        }
        let names = word.lower.len() >= 3 || word.text.chars().any(|c| c.is_ascii_digit() || c.is_uppercase());
        if names && !UNSEARCHED.contains(&word.lower.as_str()) && seen.insert(word.lower.clone()) {
            kept.push(word.text);
        }
    }
    kept.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asks_for_a_report_are_caught_with_their_topic() {
        let on = |topic: &str| Asked::On(topic.into());
        let kind = |topic: &str| Asked::Kind(topic.into());
        for (said, wanted) in [
            ("I would like you to create a report on building AI-powered drones using ROS.", on("building AI-powered drones using ROS")),
            ("Write me a report on solar power for a home.", on("solar power for a home")),
            ("Can you put together a report about the history of Lagos?", on("the history of Lagos")),
            ("Do a report on that.", on("")),
            ("I meant you should create a report.", kind("")),
            ("Okay Fren, make a short report on electric cars please.", on("electric cars")),
            ("Could you write a quick report into how bees make honey?", on("how bees make honey")),
            ("I need a report on the best phones under 300 dollars.", on("the best phones under 300 dollars")),
            ("Give me a report on Kenyan tea exports.", on("Kenyan tea exports")),
            ("Write me a solar power report.", kind("solar power")),
            ("Create a report.", kind("")),
            ("Can you draw up a report on the rover's battery?", on("the rover's battery")),
            ("I also need like a DIY DIY report.", kind("DIY")),
            ("Can you write a report for my class on volcanoes?", on("volcanoes")),
            ("Could I get a write-up on the new tax rules?", on("the new tax rules")),
        ] {
            assert_eq!(asked(said), Some(wanted), "{said}");
        }
    }

    #[test]
    fn research_on_a_topic_is_asked_as_a_report() {
        let on = |topic: &str| Some(Asked::On(topic.into()));
        for (said, wanted) in [
            // Said to Fren on 13 Dec, as speech recognition wrote them.
            ("Can you do some research on the NPC wallets so you can teach me instead of using the CAD PDF?", on("the NPC wallets")),
            ("Yeah, do more research on the on the wallets.", on("the wallets")),
            (
                "I need you to do detailed research on the technical implications, like what do I need to know, things that I need to \
                 learn and understand, and explain them to me about the MPC wallet.",
                on("the MPC wallet"),
            ),
            ("Can you research electric buses for me?", on("electric buses")),
            ("Fren, research solar loans in Kenya.", on("solar loans in Kenya")),
            ("I'd like you to research into how bees make honey.", on("how bees make honey")),
            ("Please do a deep research about the history of Lagos.", on("the history of Lagos")),
            ("Just research it.", on("")),
        ] {
            assert_eq!(asked(said), wanted, "{said}");
        }
        for said in [
            "Alright, let's do the research then.",
            "Just do some research online and tell me what's going on with physical AI.",
            "Research shows that bees dance.",
            "Do you research things before you answer?",
            "I did some research on bees yesterday.",
            "My research on bees is done.",
            "I'm doing research on batteries.",
            "I'll do some research on it tomorrow.",
        ] {
            assert_eq!(asked(said), None, "{said}");
        }
    }

    #[test]
    fn an_answer_to_on_what_names_the_topic() {
        assert_eq!(named("On drones with ROS, please."), "drones with ROS");
        assert_eq!(named("Um, it's about the history of Lagos."), "the history of Lagos");
        assert_eq!(named("That one."), "");
    }

    #[test]
    fn a_report_talked_about_is_not_an_ask() {
        for said in [
            "I filed a report at work today.",
            "My report is due on Friday.",
            "I'll create a report on nuclear fission.",
            "Did you write the report?",
            "So did you make the report?",
            "The report said prices went up.",
            "I'm writing a report on climate change.",
            "Make sure the report covers the costs.",
            "Do you have a report on solar?",
            "Give me the report on solar power.",
            "Tiger reports about nuclear fission.",
            "Show me the report on drones.",
            "I need to write a report for school.",
            "We should make a report for the board.",
        ] {
            assert_eq!(asked(said), None, "{said}");
        }
    }

    #[test]
    fn what_they_add_while_it_waits_goes_in_and_questions_about_it_dont() {
        for said in [
            "It should also include um raised beds, and how I can get to build the beds.",
            "I also need like a DIY DIY report.",
            "Can you add the costs?",
            "Focus on the cheap ones.",
        ] {
            assert!(adds(said), "{said}");
        }
        for said in ["Are you downcreating the reports?", "What's the weather like?", "Thanks."] {
            assert!(!adds(said), "{said}");
        }
        assert!(about_it("Are you downcreating the reports?"));
    }

    #[test]
    fn a_report_asked_for_again_is_found() {
        assert_eq!(shown("Show me the report on drones."), Some(Shown::On("drones".into())));
        assert_eq!(shown("Can you open my last report?"), Some(Shown::Last));
        assert_eq!(shown("Pull up the report about solar power."), Some(Shown::On("solar power".into())));
        assert_eq!(shown("Let me see that report."), Some(Shown::Last));
        assert_eq!(shown("What reports have you written?"), Some(Shown::All));
        assert_eq!(shown("Show me my reports."), Some(Shown::All));
        for said in ["Write me a report on drones.", "I filed a report.", "Show me a picture of a drone.", "Give me a report on bees."] {
            assert_eq!(shown(said), None, "{said}");
        }
    }

    #[test]
    fn the_search_adds_what_their_additions_name() {
        let also = [
            "I also need like a DIY DIY report.".to_string(),
            "It should also include um raised beds, and how I can get to build the beds, how I can get to water them, \
             plant them, what seeds or tools do I need to buy soil, compost, mulch, um drip lines etc."
                .to_string(),
        ];
        assert_eq!(
            query("growing vegetables in a small yard", &also),
            "growing vegetables in a small yard DIY raised beds build water plant seeds tools buy soil compost mulch drip lines"
        );
        assert_eq!(query("solar power", &[]), "solar power");
    }

    fn page(title: &str, text: &str) -> Read {
        Read { title: title.into(), site: "example.org".into(), link: format!("https://example.org/{title}"), text: text.into() }
    }

    fn pages() -> Vec<Read> {
        vec![
            page("Honey", "Honey bees turn nectar into honey inside the hive. A strong colony makes about 25 kilograms of honey a year."),
            page("Hive", "A hive holds one queen and up to 60,000 worker bees. Workers fan their wings to dry the nectar."),
            page("Beekeeping", "Beekeepers harvest honey in late summer. Smoke calms the bees while the frames come out."),
        ]
    }

    #[test]
    fn a_report_is_held_to_its_pages() {
        let written = json!({
            "title": "How Bees Make Honey",
            "sections": [
                {
                    "heading": "From nectar to honey",
                    "lead": "Honey starts as nectar that worker bees bring back to the hive.",
                    "points": [
                        { "text": "Honey bees turn nectar into honey inside the hive [1].", "source": 1 },
                        { "text": "A strong colony makes about 25 kilograms of honey a year. It's a lot.", "source": 2 },
                        { "text": "Honey bees turn nectar into honey inside their hive.", "source": 1 }
                    ]
                },
                {
                    "heading": "Inside the hive",
                    "lead": "Rockets launch from Florida.",
                    "points": [
                        { "text": "A hive holds one queen and up to 60,000 worker bees.", "source": 2 },
                        { "text": "A hive holds 90,000 drones.", "source": 2 }
                    ]
                },
                { "heading": "Inside the hive", "lead": "Again.", "points": [{ "text": "Smoke calms the bees.", "source": 3 }] },
                {
                    "heading": "## Harvest",
                    "lead": "Beekeepers harvest honey in late summer.",
                    "points": [{ "text": "Beekeepers harvest honey in late summer while smoke calms the bees.", "source": 3 }]
                }
            ]
        })
        .to_string();
        let report = checked(&written, "how bees make honey", &pages(), "how bees make honey").expect("a report");
        let texts: Vec<Vec<(&str, usize)>> =
            report.sections.iter().map(|s| s.points.iter().map(|p| (p.text.as_str(), p.source)).collect()).collect();
        assert_eq!(
            texts,
            [
                vec![
                    ("Honey bees turn nectar into honey inside the hive.", 1),
                    ("A strong colony makes about 25 kilograms of honey a year.", 1),
                ],
                vec![("A hive holds one queen and up to 60,000 worker bees.", 2)],
                vec![("Beekeepers harvest honey in late summer while smoke calms the bees.", 3)],
            ],
            "one sentence each, the repeat and the made-up number gone, the 25 kg moved to the page that has it"
        );
        assert_eq!(report.sections[0].lead, "Honey starts as nectar that worker bees bring back to the hive.");
        assert_eq!(report.sections[1].lead, "", "says what neither its points nor the pages do");
        assert_eq!(report.sections[2].lead, "", "only one of its points again");
        assert_eq!(
            report.sections.iter().map(|s| s.heading.as_str()).collect::<Vec<_>>(),
            ["From nectar to honey", "Inside the hive", "Harvest"]
        );
        assert_eq!(report.sources.iter().map(|s| s.title.as_str()).collect::<Vec<_>>(), ["Honey", "Hive", "Beekeeping"]);
        assert_eq!((report.read, report.points()), (3, 4));
    }

    #[test]
    fn sources_are_numbered_as_the_report_uses_them() {
        let written = json!({
            "title": "",
            "sections": [
                { "heading": "Hive", "lead": "", "points": [{ "text": "A hive holds one queen and up to 60,000 worker bees.", "source": 2 }] },
                { "heading": "Harvest", "lead": "", "points": [
                    { "text": "Beekeepers harvest honey in late summer.", "source": 3 },
                    { "text": "Workers fan their wings to dry the nectar.", "source": 2 }
                ] }
            ]
        })
        .to_string();
        let report = checked(&written, "bees", &pages(), "bees").unwrap();
        assert_eq!(report.title, "Bees", "the topic, when the Mind gave none");
        assert_eq!(report.sources.iter().map(|s| s.title.as_str()).collect::<Vec<_>>(), ["Hive", "Beekeeping"]);
        assert_eq!(report.sections[1].points.iter().map(|p| p.source).collect::<Vec<_>>(), [2, 1]);
    }

    #[test]
    fn too_little_is_no_report() {
        let one = json!({ "title": "Bees", "sections": [
            { "heading": "Hive", "lead": "", "points": [{ "text": "A hive holds one queen.", "source": 2 }] }
        ] })
        .to_string();
        assert_eq!(checked(&one, "bees", &pages(), "bees"), None);
        assert_eq!(checked("Sorry, I can't.", "bees", &pages(), "bees"), None);
    }

    #[test]
    fn a_report_writes_itself_as_markdown() {
        let report = Report {
            title: "Bees".into(),
            sections: vec![ReportSection {
                heading: "Hive".into(),
                lead: "A hive is busy.".into(),
                points: vec![ReportPoint { text: "A hive holds one queen.".into(), source: 1 }],
            }],
            sources: vec![ReportSource { title: "Hive".into(), site: "example.org".into(), link: "https://example.org/Hive".into() }],
            looked_up: "bees".into(),
            read: 3,
        };
        assert_eq!(
            report.markdown("25 November 2026"),
            "# Bees\n\n## Hive\n\nA hive is busy. A hive holds one queen [1].\n\n## Sources\n\n1. [Hive](https://example.org/Hive), \
             example.org\n\n_Written 25 November 2026 from 3 pages, looked up as \"bees\"._\n"
        );
        assert!(riding(&report).starts_with("(The report on the screen is \"Bees\". Hive: A hive is busy."));
    }

    #[test]
    fn the_writing_call_reads_each_page_up_to_a_sentence_end() {
        let long = format!("{} The end is never read.", "Bees fly. ".repeat(200));
        assert!(head(&long).len() <= HEAD && head(&long).ends_with("Bees fly."));
        assert_eq!(head("Short. Whole."), "Short. Whole.");
        let asked = to_write("bees", &["Write me a report on bees.".into()], &pages());
        assert!(asked.starts_with("Sources:\n[1] Honey: Honey bees turn nectar"), "{asked}");
        assert!(asked.contains("What they asked for, in their words: \"Write me a report on bees.\""));
        assert_eq!(
            schema(3)["properties"]["sections"]["items"]["properties"]["points"]["items"]["properties"]["source"]["enum"],
            json!([1, 2, 3])
        );
    }

    #[test]
    fn numbers_and_sentences_are_read_as_the_checks_need() {
        assert_eq!(
            numbers("About 10,000 bees, 0.5–4.5 Hz, ESP32 and 3D parts."),
            HashSet::from(["10000".into(), "0.5".into(), "4.5".into(), "3".into()])
        );
        assert_eq!(
            sentence("REM comes about 4 times a night, e.g. in the morning [2]. More."),
            "REM comes about 4 times a night, e.g. in the morning."
        );
        assert_eq!(sentence("No full stop"), "No full stop.");
        assert_eq!(marked("Bees make honey.", 2), "Bees make honey [2].");
    }
}
