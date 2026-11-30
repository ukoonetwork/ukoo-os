use std::collections::HashSet;
use std::ops::Range;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use jiff::tz::TimeZone;
use jiff::{Timestamp, Zoned};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::audio::speakers;
use crate::memory::recall::{self, as_document, dot, pieces, unit};
use crate::memory::speech;
pub use crate::memory::store::{PROFILE, PROFILE_AT};
use crate::memory::words as taught_words;
use crate::talk::chatty;
use ukoo_core::Message;
use ukoo_core::contract::{FORMER_NAMES, NAME};
use ukoo_core::skills::{Lasts, Skill};
use ukoo_core::words::put_back;

use crate::memory::store::{EMBEDDER, MemoryId, Speaker, Store, Turn};
use crate::memory::when;
use crate::mind::Mind;
use crate::mind::ollama::Client;

const INSTRUCTIONS: &str = r#"You keep the memory of {name}, a robot that talks with people. Read the conversation and write:
- "summary": 2 to 4 short sentences in the past tense, one topic each, about what people told {name}, asked it to do or decided, and what {name} did. Keep names, dates, numbers, plans and requests. Leave out questions {name} couldn't answer and anything it didn't remember. Copy day words and dates exactly as the conversation has them, brackets included; never add a date it doesn't have.
- "gist": one line under 15 words naming the main topics the summary keeps, starting with a past-tense verb, such as "talked about ... and ...".
- "facts": what is worth remembering for weeks, from what people said: who people are, what they like, plans and dates, where things are, and anything they asked {name} to remember; and how they asked {name} to talk or behave. For each one:
  - "kind": "preference" if it's about how {name} should talk or behave with them, otherwise "fact";
  - "text": one short sentence that makes sense on its own, with names rather than "he" or "she", and {name}'s name in a preference;
  - "evidence": the words a person said that show it, copied exactly from one "Person:" line;
  - "lasts": "today" if they said it's only for today, tonight or an occasion that day, "always" if they said it's for good, "not said" if they didn't say.
  Never take a fact from what {name} said, or from a "Guest:" line, which is someone whose voice {name} doesn't know. Leave out what they asked only for that conversation. Leave "facts" empty when nothing is worth keeping.
Write only what was said. Don't guess anyone's gender: use their name, or "they" if the conversation doesn't say."#;

// About 2,500 tokens: a part of a long conversation plus the instructions fit in the Mind's context.
const PART_CHARS: usize = 10_000;
// At 700 a wordy Mind's JSON was cut off, and the whole summary lost with it.
const NUM_PREDICT: i32 = 1_200;
// Measured with embeddinggemma: a fact and its update scored 0.64 to 0.84, unrelated facts 0.43 to 0.68,
// so from here the Mind decides whether a new fact repeats, updates or sits beside the old one.
const ASK_AT: f32 = 0.6;

const COMPARE: &str = r#"You keep the memory of {name}, a robot. Compare a note it already has with a new one. Answer "same" if the new note adds nothing, "updated" if it changes or corrects the old one, or "different" if both are worth keeping."#;

const PROFILE_INSTRUCTIONS: &str = r#"You keep the memory of {name}, a robot that talks with people. From the notes below, write what a close friend would keep in mind about the person {name} talks with most: who they are, what they're working on, the people in their life, their plans and dates, and what they like.
Write 3 to 6 short lines, the most important first, each one sentence that makes sense on its own, with their name if the notes give it. Merge notes that say the same thing. Leave out one-off questions and requests, how they felt on a particular day, anything that sounds like a joke or a mistake, and troubles with health, money or relationships: other people may be in the room. Use only what the notes say."#;

#[derive(Deserialize)]
struct Written {
    summary: String,
    gist: String,
    facts: Vec<WrittenFact>,
}

#[derive(Deserialize)]
struct WrittenFact {
    kind: String,
    text: String,
    evidence: String,
    lasts: Said,
}

/// How long they said a preference is for. One they gave no time for is kept for good: made to choose, the Mind took
/// "keep your answers short" for today.
#[derive(Deserialize, PartialEq)]
enum Said {
    #[serde(rename = "today")]
    Today,
    #[serde(rename = "always")]
    Always,
    #[serde(rename = "not said")]
    Unsaid,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Verdict {
    Same,
    Updated,
    Different,
}

pub struct Summarized {
    pub id: i64,
    pub gist: String,
    /// New facts and preferences kept.
    pub learned: usize,
    /// Facts not kept: their evidence wasn't in what anyone said, they only quoted it, or a rule from them is over.
    pub dropped: usize,
    pub took: Duration,
}

/// Ends the conversation if it has gone quiet, then summarizes every finished one, oldest first. One that fails
/// doesn't hold up the rest; it's tried again next time.
pub async fn catch_up(store: &Store, ollama: &Client, mind: &Mind, embedder: &str) -> Result<Vec<Result<Summarized>>> {
    store.end_if_silent(Timestamp::now().as_second())?;
    let mut done = Vec::new();
    for id in store.unsummarized()? {
        done.push(summarize(store, ollama, mind, embedder, id).await);
    }
    speech::tidy(store, Timestamp::now().as_second(), speakers::owners_lines)?;
    let learned = done.iter().any(|summarized| summarized.as_ref().is_ok_and(|s| s.learned > 0));
    if (learned || store.setting(PROFILE)?.is_none())
        && let Err(e) = write_profile(store, ollama, mind).await
    {
        done.push(Err(e.context("the profile wasn't written")));
    }
    Ok(done)
}

/// What Fren keeps in mind about the person it talks with most: always in the prompt, so it knows them without being
/// asked about them. Asked "Zuri.io" without it, Fren asked what Zuri.io does, though it had the fact.
pub fn profile(store: &Store) -> Result<Vec<String>> {
    Ok(store.setting(PROFILE)?.and_then(|lines| serde_json::from_str(&lines).ok()).unwrap_or_default())
}

/// Rewrites the profile from the facts Fren has. Private ones stay out, since it can't tell who's in the room.
pub async fn write_profile(store: &Store, ollama: &Client, mind: &Mind) -> Result<()> {
    #[derive(Deserialize)]
    struct Written {
        lines: Vec<String>,
    }
    let notes: Vec<String> = store
        .current_facts("fact", Timestamp::now().as_second())?
        .into_iter()
        .filter(|(_, text, ..)| !chatty::private(text))
        .map(|(_, text, ..)| format!("- {text}"))
        .collect();
    // An old profile would keep what's since been forgotten.
    if notes.is_empty() {
        store.remove_setting(PROFILE_AT)?;
        return store.remove_setting(PROFILE);
    }
    let messages = [Message::system(PROFILE_INSTRUCTIONS.replace("{name}", NAME)), Message::user(format!("Notes:\n{}", notes.join("\n")))];
    let schema = json!({
        "type": "object",
        "properties": { "lines": { "type": "array", "minItems": 1, "maxItems": 6, "items": { "type": "string" } } },
        "required": ["lines"],
        "additionalProperties": false,
    });
    let generated = ollama.chat(&mind.contract.model, &messages, &mind.opts(NUM_PREDICT, schema), |_| {}).await?;
    let written: Written = serde_json::from_str(generated.text.trim()).context("the profile wasn't the JSON asked for")?;
    let lines: Vec<&str> = written.lines.iter().map(|line| line.trim()).filter(|line| !line.is_empty()).collect();
    store.atomically(|| {
        store.set_setting(PROFILE, &serde_json::to_string(&lines)?)?;
        store.set_setting(PROFILE_AT, &Timestamp::now().as_second().to_string())
    })
}

/// Writes a finished conversation's summary, vectors and facts, worked out first and written in one transaction,
/// so a failure or a dropped future leaves it to be summarized again instead of losing its facts.
pub async fn summarize(store: &Store, ollama: &Client, mind: &Mind, embedder: &str, id: i64) -> Result<Summarized> {
    let start = Instant::now();
    store.conversation(id)?.with_context(|| format!("there's no conversation c{id}"))?;
    recall::check_embedder(store, embedder)?;
    let tz = TimeZone::system();
    // No date in the heading: the Mind pinned it onto day words it couldn't date ("on Friday (28 October)").
    let heading = "Conversation:".to_string();

    // The Mind dates day words wrongly, even when thinking, so the code dates the ones that are certain.
    let turns = store.turns(id)?;
    let parts = parts(&turns, &tz);
    if parts.is_empty() {
        bail!("c{id} has no turns to summarize");
    }
    // A conversation too long to read at once is read in parts, each on its own, and keeps all their summaries and gists
    // in order: handed the summary so far, both Minds kept little but the last part's.
    let (mut summaries, mut gists, mut found) = (Vec::new(), Vec::new(), Vec::<WrittenFact>::new());
    for part in &parts {
        let messages = [Message::system(INSTRUCTIONS.replace("{name}", NAME)), Message::user(format!("{heading}\n{part}"))];
        let generated = ollama.chat(&mind.contract.model, &messages, &mind.opts(NUM_PREDICT, schema()), |_| {}).await?;
        let mut this: Written = serde_json::from_str(generated.text.trim()).context("the summary wasn't the JSON asked for")?;
        found.append(&mut this.facts);
        summaries.push(this.summary.trim().to_string());
        gists.push(this.gist.trim().trim_end_matches('.').to_string());
    }
    let joined = |pieces: &[String], by: &str| pieces.iter().filter(|piece| !piece.is_empty()).cloned().collect::<Vec<_>>().join(by);
    let (summary, gist) = (joined(&summaries, " "), joined(&gists, "; "));
    // It still adds a date now and then, as in "on Friday (2023-04-28)", so any date it wasn't given goes.
    let said = parts.concat();
    let (summary, gist) = (keep_said_dates(summary.trim(), &said), keep_said_dates(gist.trim(), &said));
    // Either can be empty: questions it couldn't answer leave no summary, and small talk ("hmm", "hi") no gist.
    let (summary, gist) = (summary.as_str(), gist.trim_end_matches('.'));

    // Neither gets a vector: as memories, unanswered questions outranked real answers.
    let vectors: Vec<f32> = if summary.is_empty() || gist.is_empty() {
        Vec::new()
    } else {
        let documents: Vec<String> = pieces(gist, Some(summary)).iter().map(|p| as_document(embedder, p)).collect();
        ollama.embed(embedder, &documents).await?.into_iter().flat_map(unit).collect()
    };

    // A fact is kept only if its evidence is in what a person said: the evidence check that replaces Cortex's
    // reviewer models. It counts from the moment it was said, so "what did I tell you on Monday?" finds it.
    let person: Vec<(i64, String)> =
        turns.iter().filter(|t| t.speaker == Speaker::Person && !t.guest).map(|t| (t.at, plain(&dated(t, &tz)))).collect();
    let total = found.len();
    // A line that made a rule Fren keeps to while they talked stays the rule it made then.
    let (told, now) = (store.rules_told(id)?, Timestamp::now().as_second());
    // Words people taught go into the facts as taught: the transcript may be older than the lesson.
    let taught = taught_words::taught(store)?;
    let kept: Vec<(WrittenFact, i64, Option<i64>)> = found
        .into_iter()
        .filter_map(|mut fact| {
            let at = evidence_at(&fact.evidence, &person)?;
            fact.text = put_back(&keep_said_dates(fact.text.trim(), &said), &taught, &taught_words::everyday);
            if !is_preference(&fact.kind, &fact.text) {
                fact.kind = "fact".to_string();
            }
            let preference = fact.kind == "preference";
            let lasts = if fact.lasts == Said::Today { Lasts::Today } else { Lasts::Always };
            let ends_at = if preference { ends(lasts, at, &tz) } else { None };
            let over = ends_at.is_some_and(|end| end <= now) || (preference && told.contains(&at));
            let quote = !preference && only_quotes(&fact.text, &fact.evidence);
            (!fact.text.is_empty() && !over && !quote).then_some((fact, at, ends_at))
        })
        .collect();
    let dropped = total - kept.len();
    let mut learning = Learning::new(store)?;
    if !kept.is_empty() {
        let documents: Vec<String> = kept.iter().map(|(fact, ..)| as_document(embedder, &fact.text)).collect();
        let vectors = ollama.embed(embedder, &documents).await?.into_iter().map(unit);
        for ((fact, at, ends_at), vector) in kept.into_iter().zip(vectors) {
            let replaces = match learning.nearest(&fact.kind, &vector) {
                Some((similarity, old, text)) if similarity >= ASK_AT => {
                    match settle(compare(ollama, mind, &text, &fact.text).await?, learning.for_good(old), ends_at.is_none()) {
                        Settled::Skip => continue,
                        Settled::Replace => Some(old),
                        Settled::Beside => None,
                    }
                }
                _ => None,
            };
            learning.add(NewFact { kind: fact.kind, text: fact.text, evidence: fact.evidence, at, vector, replaces, ends_at });
        }
    }

    let learned = store.atomically(|| {
        store.set_summary(id, summary, gist, &vectors)?;
        let learned = learning.write(store, id)?;
        if !vectors.is_empty() || learned > 0 {
            recall::note_embedder(store, embedder)?;
        }
        Ok(learned)
    })?;
    Ok(Summarized { id, gist: gist.to_string(), learned, dropped, took: start.elapsed() })
}

/// Writes every memory's vectors again with `embedder`, which becomes the memory's, in one transaction; returns how many.
pub async fn reembed(store: &Store, ollama: &Client, embedder: &str) -> Result<usize> {
    let mut written = Vec::new();
    for (id, text, summary) in store.embedded()? {
        let words = match id {
            MemoryId::Conversation(_) => pieces(&text, summary.as_deref()),
            MemoryId::Fact(_) => vec![text],
        };
        let documents: Vec<String> = words.iter().map(|piece| as_document(embedder, piece)).collect();
        let vectors: Vec<f32> = ollama.embed(embedder, &documents).await?.into_iter().flat_map(unit).collect();
        written.push((id, vectors));
    }
    store.atomically(|| {
        for (id, vectors) in &written {
            store.set_vectors(*id, vectors)?;
        }
        store.set_setting(EMBEDDER, embedder)
    })?;
    Ok(written.len())
}

/// A rule Fren was just told to keep, from the line `said` in `conversation` at `now`.
pub struct NewRule<'a> {
    pub text: &'a str,
    pub lasts: Lasts,
    pub said: &'a str,
    pub conversation: i64,
    pub now: &'a Zoned,
}

/// What became of a rule Fren was told to keep.
#[derive(Debug, PartialEq)]
pub enum Ruled {
    /// Kept until `ends_at`, or for good; `replaced` an older rule it updates.
    Kept { ends_at: Option<i64>, replaced: bool },
    /// It already keeps to one that says as much.
    Already,
}

/// Keeps a rule as a preference the moment it's told, so it's in the system prompt from the next reply on, not only
/// once the conversation is summarized. One close to a rule it has goes to the Mind, as a new fact does.
pub async fn keep_rule(store: &Store, ollama: &Client, mind: &Mind, embedder: &str, rule: NewRule<'_>) -> Result<Ruled> {
    recall::check_embedder(store, embedder)?;
    let at = rule.now.timestamp().as_second();
    let ends_at = ends(rule.lasts, at, rule.now.time_zone());
    let vector = ollama.embed(embedder, &[as_document(embedder, rule.text)]).await?.into_iter().map(unit).next();
    let vector = vector.context("the embedder sent back no vector")?;
    let mut learning = Learning::new(store)?;
    let replaces = match learning.nearest("preference", &vector) {
        Some((similarity, old, text)) if similarity >= ASK_AT => {
            match settle(compare(ollama, mind, &text, rule.text).await?, learning.for_good(old), ends_at.is_none()) {
                Settled::Skip => return Ok(Ruled::Already),
                Settled::Replace => Some(old),
                Settled::Beside => None,
            }
        }
        _ => None,
    };
    let (text, evidence) = (rule.text.to_string(), rule.said.to_string());
    learning.add(NewFact { kind: "preference".to_string(), text, evidence, at, vector, replaces, ends_at });
    store.atomically(|| {
        learning.write(store, rule.conversation)?;
        recall::note_embedder(store, embedder)
    })?;
    Ok(Ruled::Kept { ends_at, replaced: replaces.is_some() })
}

/// What a new note does to the old one like it.
#[derive(Debug, PartialEq)]
enum Settled {
    Skip,
    Replace,
    Beside,
}

/// The Mind's verdict, kept to one rule: a rule for the day never replaces anything, so one for good is back the next
/// day and two for the same day both stay (the Mind called "keep it quiet" an update of "no work talk"); one for good
/// takes over from a rule for the day that says the same.
fn settle(verdict: Verdict, old_for_good: bool, new_for_good: bool) -> Settled {
    match verdict {
        Verdict::Same if new_for_good && !old_for_good => Settled::Replace,
        Verdict::Same => Settled::Skip,
        Verdict::Updated if new_for_good => Settled::Replace,
        Verdict::Updated | Verdict::Different => Settled::Beside,
    }
}

/// When a preference said at `said_at` ends: one for today at the next 04:00, one for good never.
fn ends(lasts: Lasts, said_at: i64, tz: &TimeZone) -> Option<i64> {
    let day_after = said_at + 24 * 60 * 60;
    (lasts == Lasts::Today).then(|| Timestamp::from_second(said_at).map_or(day_after, |t| when::day_ends(&t.to_zoned(tz.clone()))))
}

/// Which fact a new one replaces: one already kept, or one this conversation has added before it.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Replaces {
    Kept(i64),
    New(usize),
}

struct NewFact {
    kind: String,
    text: String,
    evidence: String,
    at: i64,
    vector: Vec<f32>,
    replaces: Option<Replaces>,
    ends_at: Option<i64>,
}

/// A kept fact or preference: its id, kind, text and vector, and when a rule for the day ends.
type Kept = (i64, String, String, Vec<f32>, Option<i64>);

/// A conversation's new facts, decided before any is written, each checked against the kept ones and those added before it.
struct Learning {
    /// The current facts and preferences when it began.
    kept: Vec<Kept>,
    new: Vec<NewFact>,
}

impl Learning {
    fn new(store: &Store) -> Result<Self> {
        let mut kept = Vec::new();
        for kind in ["fact", "preference"] {
            let current = store.current_facts(kind, Timestamp::now().as_second())?;
            kept.extend(current.into_iter().map(|(id, text, vector, ends_at)| (id, kind.to_string(), text, vector, ends_at)));
        }
        Ok(Self { kept, new: Vec::new() })
    }

    /// The current fact of `kind` most like `vector`: how alike, which, and its words.
    fn nearest(&self, kind: &str, vector: &[f32]) -> Option<(f32, Replaces, String)> {
        let kept = self.kept.iter().filter(|(_, k, ..)| k == kind).map(|(id, _, text, v, _)| (Replaces::Kept(*id), text, v));
        let new = self.new.iter().enumerate().filter(|(_, f)| f.kind == kind).map(|(i, f)| (Replaces::New(i), &f.text, &f.vector));
        kept.chain(new)
            .filter(|(which, ..)| !self.new.iter().any(|f| f.replaces == Some(*which)))
            .map(|(which, text, v)| (dot(v, vector), which, text.clone()))
            .max_by(|a, b| a.0.total_cmp(&b.0))
    }

    /// Whether the note `which` is kept for good, not just for the day.
    fn for_good(&self, which: Replaces) -> bool {
        match which {
            Replaces::Kept(id) => self.kept.iter().any(|(kept, .., ends_at)| *kept == id && ends_at.is_none()),
            Replaces::New(i) => self.new[i].ends_at.is_none(),
        }
    }

    fn add(&mut self, fact: NewFact) {
        self.new.push(fact);
    }

    /// Writes the new facts in the order they were learned; returns how many.
    fn write(&self, store: &Store, conversation: i64) -> Result<usize> {
        let mut ids = Vec::with_capacity(self.new.len());
        for fact in &self.new {
            let id = store.add_fact(&fact.kind, &fact.text, fact.evidence.trim(), conversation, fact.at, &fact.vector)?;
            if let Some(end) = fact.ends_at {
                store.end_at(id, end)?;
            }
            ids.push(id);
        }
        for (fact, &id) in self.new.iter().zip(&ids) {
            match fact.replaces {
                Some(Replaces::Kept(old)) => store.replace_fact(old, id)?,
                Some(Replaces::New(earlier)) => store.replace_fact(ids[earlier], id)?,
                None => {}
            }
        }
        Ok(ids.len())
    }
}

/// A preference says how Fren should talk or behave, and the Mind words each one with its name ("prefers Fren to
/// keep answers short"). One without it is about the person: "likes beans" filed as a preference had Fren bring beans
/// into every reply.
fn is_preference(kind: &str, text: &str) -> bool {
    let text = text.to_lowercase();
    kind == "preference" && std::iter::once(&NAME).chain(FORMER_NAMES).any(|name| text.contains(&name.to_lowercase()))
}

/// Whether a new note repeats, updates or sits beside an old one: the Mind's call, as words are what differ.
async fn compare(ollama: &Client, mind: &Mind, old: &str, new: &str) -> Result<Verdict> {
    #[derive(Deserialize)]
    struct Answer {
        answer: Verdict,
    }
    let messages = [Message::system(COMPARE.replace("{name}", NAME)), Message::user(format!("Old: {old}\nNew: {new}"))];
    let schema = json!({
        "type": "object",
        "properties": { "answer": { "enum": ["same", "updated", "different"] } },
        "required": ["answer"],
        "additionalProperties": false,
    });
    let generated = ollama.chat(&mind.contract.model, &messages, &mind.opts(16, schema), |_| {}).await?;
    Ok(serde_json::from_str::<Answer>(generated.text.trim()).context("the comparison wasn't the JSON asked for")?.answer)
}

/// When a person said `evidence`, in their own words: two words at least, whole words, any punctuation.
fn evidence_at(evidence: &str, person: &[(i64, String)]) -> Option<i64> {
    let evidence = plain(evidence);
    if evidence.split(' ').count() < 2 {
        return None;
    }
    let evidence = format!(" {evidence} ");
    person.iter().find(|(_, said)| format!(" {said} ").contains(&evidence)).map(|&(at, _)| at)
}

// The verbs of a fact that only says who said its words.
const SAYING: &[&str] = &["said", "says", "say", "mentioned", "mentions", "asked", "asks", "told", "tells", "stated", "states"];

/// Whether a fact is only its evidence quoted, with who said it: kept, a misheard "Now is Monday left." came back in replies
/// as "I remember you said…".
fn only_quotes(text: &str, evidence: &str) -> bool {
    let words = |text: &str| -> Vec<String> {
        plain(text).split(' ').map(|word| word.trim_matches('\'').to_string()).filter(|word| !word.is_empty()).collect()
    };
    let (text, evidence) = (words(text), words(evidence));
    let Some(at) = (!evidence.is_empty()).then(|| text.windows(evidence.len()).position(|run| run == evidence)).flatten() else {
        return false;
    };
    let rest: Vec<&String> = text[..at].iter().chain(&text[at + evidence.len()..]).collect();
    rest.len() <= 4 && rest.iter().any(|word| SAYING.contains(&word.as_str()))
}

/// Lower case and plain apostrophes, with every run of anything but letters and digits made one space.
fn plain(text: &str) -> String {
    let (mut out, mut gap) = (String::with_capacity(text.len()), false);
    for c in text.chars().flat_map(char::to_lowercase) {
        let c = if matches!(c, '\u{2018}' | '\u{2019}') { '\'' } else { c };
        if c.is_alphanumeric() || c == '\'' {
            if gap && !out.is_empty() {
                out.push(' ');
            }
            out.push(c);
            gap = false;
        } else {
            gap = true;
        }
    }
    out
}

/// A turn's words with the dates of certain day words added, as the Mind reads them.
fn dated(turn: &Turn, tz: &TimeZone) -> String {
    match Timestamp::from_second(turn.at) {
        Ok(at) => when::date_day_words(&turn.text, at.to_zoned(tz.clone()).date()),
        Err(_) => turn.text.clone(),
    }
}

fn schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "summary": { "type": "string" },
            "gist": { "type": "string" },
            "facts": {
                "type": "array",
                "maxItems": 8,
                "items": {
                    "type": "object",
                    "properties": {
                        "kind": { "enum": ["fact", "preference"] },
                        "text": { "type": "string" },
                        "evidence": { "type": "string" },
                        "lasts": { "enum": ["today", "always", "not said"] },
                    },
                    "required": ["kind", "text", "evidence", "lasts"],
                    "additionalProperties": false,
                },
            },
        },
        "required": ["summary", "gist", "facts"],
        "additionalProperties": false,
    })
}

/// The transcript as "Person:" lines and lines under the robot's name, cut into parts of at most PART_CHARS.
pub(crate) fn parts(turns: &[Turn], tz: &TimeZone) -> Vec<String> {
    let (mut parts, mut part) = (Vec::new(), String::new());
    for turn in turns {
        let text = dated(turn, tz);
        let line = match turn.speaker {
            Speaker::Person if turn.guest => format!("Guest: {text}\n"),
            Speaker::Person => format!("Person: {text}\n"),
            Speaker::Ukoo => {
                let skills: Vec<Skill> = turn.actions.as_deref().and_then(|a| serde_json::from_str(a).ok()).unwrap_or_default();
                let chose: Vec<String> = skills.iter().map(Skill::to_string).collect();
                if chose.is_empty() { format!("{NAME}: {text}\n") } else { format!("{NAME}: {text} (skills: {})\n", chose.join(", ")) }
            }
        };
        if !part.is_empty() && part.len() + line.len() > PART_CHARS {
            parts.push(std::mem::take(&mut part));
        }
        part.push_str(&line);
    }
    if !part.is_empty() {
        parts.push(part);
    }
    parts
}

/// `text` without the dates `said` doesn't have: a bracketed one goes whole, a bare "25 October" goes alone.
fn keep_said_dates(text: &str, said: &str) -> String {
    let known: HashSet<(i8, i8)> = when::day_months(said).into_iter().map(|(day, month, _)| (day, month)).collect();
    let unknown = |part: &str| when::day_months(part).iter().any(|(day, month, _)| !known.contains(&(*day, *month)));
    let mut cuts: Vec<Range<usize>> = Vec::new();

    let mut from = 0;
    while let Some(open) = text[from..].find('(').map(|at| at + from) {
        let Some(close) = text[open..].find(')').map(|at| at + open) else {
            break;
        };
        let inside = &text[open + 1..close];
        let invented = if when::day_months(inside).is_empty() {
            inside.contains(|c: char| c.is_ascii_digit()) && !said.contains(inside)
        } else {
            unknown(inside)
        };
        if invented {
            cuts.push(text[..open].trim_end().len()..close + 1);
        }
        from = close + 1;
    }
    for (day, month, span) in when::day_months(text) {
        if known.contains(&(day, month)) || cuts.iter().any(|cut| cut.contains(&span.start)) {
            continue;
        }
        let year = text[span.end..]
            .strip_prefix(' ')
            .is_some_and(|rest| rest.as_bytes().get(..4).is_some_and(|digits| digits.iter().all(u8::is_ascii_digit)));
        cuts.push(text[..span.start].trim_end().len()..if year { span.end + 5 } else { span.end });
    }

    cuts.sort_by_key(|cut| cut.start);
    let (mut out, mut at) = (String::with_capacity(text.len()), 0);
    for cut in cuts {
        if cut.start >= at {
            out.push_str(&text[at..cut.start]);
            at = cut.end;
        }
    }
    out.push_str(&text[at..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rule_for_the_day_never_replaces_another() {
        assert_eq!(settle(Verdict::Updated, true, false), Settled::Beside, "the one for good is back the next day");
        assert_eq!(settle(Verdict::Updated, false, false), Settled::Beside, "both rules for the day stay");
        assert_eq!(settle(Verdict::Same, false, true), Settled::Replace, "said for good, it lasts");
        assert_eq!(settle(Verdict::Same, true, false), Settled::Skip);
        assert_eq!(settle(Verdict::Same, false, false), Settled::Skip);
        assert_eq!(settle(Verdict::Updated, true, true), Settled::Replace);
        assert_eq!(settle(Verdict::Updated, false, true), Settled::Replace);
        assert_eq!(settle(Verdict::Different, false, false), Settled::Beside);
    }

    #[test]
    fn a_preference_for_today_ends_that_night() {
        let at =
            |day: i8, hour: i8| jiff::civil::date(2026, 11, day).at(hour, 0, 0, 0).to_zoned(TimeZone::UTC).unwrap().timestamp().as_second();
        assert_eq!(ends(Lasts::Today, at(11, 21), &TimeZone::UTC), Some(at(12, 4)));
        assert_eq!(ends(Lasts::Always, at(11, 21), &TimeZone::UTC), None);
    }

    fn turn(speaker: Speaker, text: &str, actions: Option<&str>) -> Turn {
        Turn { at: 0, speaker, text: text.into(), actions: actions.map(str::to_string), guest: false }
    }

    #[test]
    fn evidence_must_be_what_a_person_said() {
        let person = vec![(10, plain("My brother Baraka — he's back on Sunday!")), (20, plain("I don't take sugar."))];
        assert_eq!(evidence_at("he's back on Sunday", &person), Some(10));
        assert_eq!(evidence_at("My BROTHER, Baraka", &person), Some(10));
        assert_eq!(evidence_at("I don\u{2019}t take sugar", &person), Some(20));
        assert_eq!(evidence_at("Baraka is back", &person), None);
        assert_eq!(evidence_at("sugar", &person), None);
        assert_eq!(evidence_at("ther Baraka", &person), None);
    }

    #[test]
    fn a_fact_that_only_quotes_its_evidence_isnt_kept() {
        assert!(only_quotes("The person said 'the bus is late again.'", "The bus is late again."));
        assert!(only_quotes("Amina mentioned \"the van is blue\".", "the van is blue"));
        assert!(only_quotes("Otieno asked what time is it", "What time is it?"));
        assert!(!only_quotes("The person likes beans and chapati.", "beans and chapati"), "no one says it");
        assert!(!only_quotes("The bakery is called 'Pika Pika'.", "Pika Pika"), "a name, not a quote");
        assert!(!only_quotes("Wanjiru said the shop opens at 9 on Saturdays, after the market.", "the shop opens at 9"), "says more");
        assert!(!only_quotes("Otieno takes two sugars.", "I take two sugars"), "said in other words");
    }

    #[test]
    fn a_preference_is_about_it() {
        assert!(is_preference("preference", "A person prefers Fren to keep answers short."));
        assert!(is_preference("preference", "Pebble keeps answers short."), "an older memory, from its name before");
        assert!(!is_preference("preference", "The person likes beans, chapati, rice, and beef."));
        assert!(!is_preference("fact", "Wanjiru loves football."));
    }

    fn new_fact(kind: &str, text: &str, vector: [f32; 2], replaces: Option<Replaces>) -> NewFact {
        NewFact {
            kind: kind.into(),
            text: text.into(),
            evidence: "they said so".into(),
            at: 0,
            vector: vector.to_vec(),
            replaces,
            ends_at: None,
        }
    }

    #[test]
    fn a_new_fact_meets_the_kept_ones_and_those_learned_before_it() {
        let store = Store::in_memory().unwrap();
        let id = store.start_conversation(0).unwrap();
        let old = store.add_fact("fact", "Otieno takes no sugar.", "no sugar", id, 1, &[1.0, 0.0]).unwrap();
        let preference = store.add_fact("preference", "Fren keeps answers short.", "keep it short", id, 1, &[1.0, 0.0]).unwrap();
        let mut learning = Learning::new(&store).unwrap();
        assert_eq!(learning.nearest("fact", &[1.0, 0.0]), Some((1.0, Replaces::Kept(old), "Otieno takes no sugar.".into())));
        learning.add(new_fact("fact", "Otieno takes two sugars.", [0.8, 0.6], Some(Replaces::Kept(old))));
        let nearest = |learning: &Learning, kind| learning.nearest(kind, &[1.0, 0.0]).map(|(_, which, _)| which);
        assert_eq!(nearest(&learning, "fact"), Some(Replaces::New(0)), "the one it replaced is out of the running");
        learning.add(new_fact("fact", "Otieno takes three sugars.", [0.8, 0.6], Some(Replaces::New(0))));
        assert_eq!(nearest(&learning, "fact"), Some(Replaces::New(1)));
        assert_eq!(nearest(&learning, "preference"), Some(Replaces::Kept(preference)), "kinds don't mix");

        assert_eq!(learning.write(&store, id).unwrap(), 2);
        let current: Vec<String> = store.current_facts("fact", 10).unwrap().into_iter().map(|(_, text, ..)| text).collect();
        assert_eq!(current, ["Otieno takes three sugars."]);
        let chain: Vec<(String, Option<i64>)> = store.facts(10).unwrap().into_iter().map(|f| (f.text, f.replaced_by)).collect();
        assert!(chain.contains(&("Otieno takes no sugar.".into(), Some(old + 2))), "{chain:?}");
        assert!(chain.contains(&("Otieno takes two sugars.".into(), Some(old + 3))), "{chain:?}");
    }

    #[test]
    fn writes_the_transcript() {
        let turns = [
            turn(Speaker::Person, "Go to the red tent.", None),
            turn(Speaker::Ukoo, "I can't move yet.", Some(r#"[{"skill":"drive_to","target":"red_tent"}]"#)),
            turn(Speaker::Person, "Okay.", None),
            turn(Speaker::Ukoo, "Anything else?", Some("[]")),
        ];
        assert_eq!(
            parts(&turns, &TimeZone::UTC),
            ["Person: Go to the red tent.\nFren: I can't move yet. (skills: drive_to red_tent)\nPerson: Okay.\nFren: Anything else?\n"]
        );
    }

    #[test]
    fn drops_dates_nobody_said() {
        let said = "Person: We had a meeting on Friday. Call the vet tomorrow (Thursday 29 October). The demo is November 12th.\n";
        assert_eq!(keep_said_dates("A meeting on Friday (2023-04-28) went well.", said), "A meeting on Friday went well.");
        assert_eq!(keep_said_dates("A meeting on Friday (28 October 2026) went well.", said), "A meeting on Friday went well.");
        assert_eq!(keep_said_dates("Baraka returns on Sunday 25 October 2026.", said), "Baraka returns on Sunday.");
        assert_eq!(keep_said_dates("Call the vet on Thursday (29 October).", said), "Call the vet on Thursday (29 October).");
        assert_eq!(keep_said_dates("The demo is on 12 November.", said), "The demo is on 12 November.");
    }

    #[test]
    fn cuts_long_conversations_into_parts() {
        let long = "word ".repeat(600);
        let turns: Vec<Turn> = (0..5).map(|_| turn(Speaker::Person, &long, None)).collect();
        let parts = parts(&turns, &TimeZone::UTC);
        assert_eq!(parts.len(), 2);
        assert!(parts.iter().all(|p| p.len() <= PART_CHARS));
    }

    #[tokio::test]
    async fn a_long_conversation_keeps_every_part() {
        let (ollama, script) = Client::scripted(&[
            r#"{"summary": "They asked about quantum computers.", "gist": "talked about quantum computers", "facts": []}"#,
            r#"{"summary": "They said they were going house hunting.", "gist": "talked about house hunting.", "facts": []}"#,
        ]);
        let (body, can) = (ukoo_core::contract::Body::Nothing, ukoo_core::contract::Abilities::default());
        let mind = Mind::new(&ollama, "scripted", body, can).await.unwrap();
        let store = Store::in_memory().unwrap();
        let id = store.start_conversation(0).unwrap();
        let long = "word ".repeat(1_200);
        for at in 0..2 {
            store.add_turn(id, at, Speaker::Person, &long, None).unwrap();
        }
        store.end_conversation(id).unwrap();
        summarize(&store, &ollama, &mind, "scripted", id).await.unwrap();
        let kept = store.conversation(id).unwrap().unwrap();
        // its summary kept only the second part.
        assert_eq!(kept.summary.as_deref(), Some("They asked about quantum computers. They said they were going house hunting."));
        assert_eq!(kept.gist.as_deref(), Some("talked about quantum computers; talked about house hunting"));
        let sent = script.lock().unwrap().sent.clone();
        assert!(
            sent.iter().flatten().all(|(_, content)| !content.contains("quantum")),
            "the second part isn't read with the first's summary"
        );
    }
}
