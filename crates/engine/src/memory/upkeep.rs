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
use ukoo_core::text::{its_own, puts_right};
use ukoo_core::words::put_back;

use crate::memory::store::{EMBEDDER, MemoryId, Speaker, Store, Turn};
use crate::memory::when;
use crate::mind::Mind;
use crate::mind::llama::Client;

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
    /// Facts not kept: their evidence wasn't in what anyone said, they only quoted it, they're Fren's own words, or a rule
    /// from them is over.
    pub dropped: usize,
    pub took: Duration,
}

/// Ends the conversation if it has gone quiet, then summarizes every finished one, oldest first. One that fails
/// doesn't hold up the rest; it's tried again next time.
pub async fn catch_up(store: &Store, llama: &Client, mind: &Mind, embedder: &str) -> Result<Vec<Result<Summarized>>> {
    store.end_if_silent(Timestamp::now().as_second())?;
    let mut done = Vec::new();
    for id in store.unsummarized()? {
        done.push(summarize(store, llama, mind, embedder, id).await);
    }
    speech::tidy(store, Timestamp::now().as_second(), speakers::owners_lines)?;
    let learned = done.iter().any(|summarized| summarized.as_ref().is_ok_and(|s| s.learned > 0));
    if (learned || store.setting(PROFILE)?.is_none())
        && let Err(e) = write_profile(store, llama, mind).await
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
pub async fn write_profile(store: &Store, llama: &Client, mind: &Mind) -> Result<()> {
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
    let generated = llama.chat(&mind.contract.model, &messages, &mind.opts(NUM_PREDICT, schema), |_| {}).await?;
    let written: Written = serde_json::from_str(generated.text.trim()).context("the profile wasn't the JSON asked for")?;
    let lines: Vec<&str> = written.lines.iter().map(|line| line.trim()).filter(|line| !line.is_empty()).collect();
    store.atomically(|| {
        store.set_setting(PROFILE, &serde_json::to_string(&lines)?)?;
        store.set_setting(PROFILE_AT, &Timestamp::now().as_second().to_string())
    })
}

/// Writes a finished conversation's summary, vectors and facts, worked out first and written in one transaction,
/// so a failure or a dropped future leaves it to be summarized again instead of losing its facts.
pub async fn summarize(store: &Store, llama: &Client, mind: &Mind, embedder: &str, id: i64) -> Result<Summarized> {
    let start = Instant::now();
    store.conversation(id)?.with_context(|| format!("there's no conversation c{id}"))?;
    recall::check_embedder(store, embedder)?;
    let tz = TimeZone::system();

    // The Mind dates day words wrongly, even when thinking, so the code dates the ones that are certain.
    let turns = store.turns(id)?;
    let parts = parts(&turns, &tz);
    if parts.is_empty() {
        bail!("c{id} has no turns to summarize");
    }
    let (summary, gist, found) = read(llama, mind, &parts).await?;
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
        llama.embed(embedder, &documents).await?.into_iter().flat_map(unit).collect()
    };

    // A fact is kept only if its evidence is in what a person said: the evidence check that replaces Cortex's
    // reviewer models. It counts from the moment it was said, so "what did I tell you on Monday?" finds it.
    let person: Vec<(i64, String)> =
        turns.iter().filter(|t| t.speaker == Speaker::Person && !t.guest).map(|t| (t.at, plain(&dated(t, &tz)))).collect();
    // Asked about ending an agreement, the Mind kept Fren's answer as a fact: its evidence was their question. What they
    // told before is theirs too, though Fren says it: it recalls it, and a correction of it is worded with its words.
    let lines =
        |speaker: Speaker| -> Vec<String> { turns.iter().filter(|t| t.speaker == speaker && !t.guest).map(|t| dated(t, &tz)).collect() };
    let mut learning = Learning::new(store)?;
    let (their_lines, its) = (lines(Speaker::Person), lines(Speaker::Ukoo));
    let theirs: Vec<String> = their_lines.iter().cloned().chain(learning.kept.iter().map(|(_, _, text, ..)| text.clone())).collect();
    let total = found.len();
    // A line that made a rule Fren keeps to while they talked stays the rule it made then.
    let (told, now) = (store.rules_told(id)?, Timestamp::now().as_second());
    // Words people taught go into the facts as taught: the transcript may be older than the lesson.
    let taught = taught_words::taught(store)?;
    let kept: Vec<(WrittenFact, i64, Option<i64>)> = found
        .into_iter()
        .filter_map(|mut fact| {
            let (at, evidence) = said_at(&fact.text, &fact.evidence, &person, &turns, &tz)?;
            fact.evidence = evidence;
            fact.text = put_back(&dates_said(fact.text.trim(), &said)?, &taught, &taught_words::everyday);
            if !is_preference(&fact.kind, &fact.text) {
                fact.kind = "fact".to_string();
            }
            let preference = fact.kind == "preference";
            let lasts = if fact.lasts == Said::Today { Lasts::Today } else { Lasts::Always };
            let ends_at = if preference { ends(lasts, at, &tz) } else { None };
            let over = ends_at.is_some_and(|end| end <= now) || (preference && told.contains(&at));
            let quote = !preference && only_quotes(&fact.text, &fact.evidence);
            let asked = !preference && only_asked(&fact.text, &fact.evidence, &their_lines);
            let answer = !preference && its_own(&fact.text, &theirs, &its);
            (!fact.text.is_empty() && !over && !quote && !asked && !answer).then_some((fact, at, ends_at))
        })
        .collect();
    let dropped = total - kept.len();
    learning.learn(llama, mind, embedder, kept).await?;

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

/// The parts' summaries and gists, joined in order, and every fact the Mind wrote. A conversation too long to read at
/// once is read in parts, each on its own: handed the summary so far, both Minds kept little but the last part's.
async fn read(llama: &Client, mind: &Mind, parts: &[String]) -> Result<(String, String, Vec<WrittenFact>)> {
    // No date in the heading: the Mind pinned it onto day words it couldn't date ("on Friday (28 October)").
    let heading = "Conversation:";
    let (mut summaries, mut gists, mut found) = (Vec::new(), Vec::new(), Vec::new());
    for part in parts {
        let messages = [Message::system(INSTRUCTIONS.replace("{name}", NAME)), Message::user(format!("{heading}\n{part}"))];
        let generated = llama.chat(&mind.contract.model, &messages, &mind.opts(NUM_PREDICT, schema()), |_| {}).await?;
        let mut this: Written = serde_json::from_str(generated.text.trim()).context("the summary wasn't the JSON asked for")?;
        found.append(&mut this.facts);
        summaries.push(this.summary.trim().to_string());
        gists.push(this.gist.trim().trim_end_matches('.').to_string());
    }
    let joined = |pieces: &[String], by: &str| pieces.iter().filter(|piece| !piece.is_empty()).cloned().collect::<Vec<_>>().join(by);
    Ok((joined(&summaries, " "), joined(&gists, "; "), found))
}

/// Writes every memory's vectors again with `embedder`, which becomes the memory's, in one transaction; returns how many.
pub async fn reembed(store: &Store, llama: &Client, embedder: &str) -> Result<usize> {
    let mut written = Vec::new();
    for (id, text, summary) in store.embedded()? {
        let words = match id {
            MemoryId::Conversation(_) => pieces(&text, summary.as_deref()),
            MemoryId::Fact(_) => vec![text],
        };
        let documents: Vec<String> = words.iter().map(|piece| as_document(embedder, piece)).collect();
        let vectors: Vec<f32> = llama.embed(embedder, &documents).await?.into_iter().flat_map(unit).collect();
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
pub async fn keep_rule(store: &Store, llama: &Client, mind: &Mind, embedder: &str, rule: NewRule<'_>) -> Result<Ruled> {
    let at = rule.now.timestamp().as_second();
    let ends_at = ends(rule.lasts, at, rule.now.time_zone());
    let vector = rule_vector(store, llama, embedder, rule.text).await?;
    let mut learning = Learning::new(store)?;
    let replaces = match learning.nearest("preference", &vector) {
        Some((similarity, old, text)) if similarity >= ASK_AT => {
            match settle(compare(llama, mind, &text, rule.text).await?, learning.for_good(old), ends_at.is_none()) {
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

/// A rule's vector, from the embedder that wrote the memory's others.
pub async fn rule_vector(store: &Store, llama: &Client, embedder: &str, text: &str) -> Result<Vec<f32>> {
    recall::check_embedder(store, embedder)?;
    let vector = llama.embed(embedder, &[as_document(embedder, text)]).await?.into_iter().map(unit).next();
    vector.context("the embedder sent back no vector")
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

    /// Adds each fact, with when it was said and when a rule for the day ends; one like a fact it has goes to the Mind,
    /// which says whether it repeats, updates or sits beside it.
    async fn learn(&mut self, llama: &Client, mind: &Mind, embedder: &str, facts: Vec<(WrittenFact, i64, Option<i64>)>) -> Result<()> {
        if facts.is_empty() {
            return Ok(());
        }
        let documents: Vec<String> = facts.iter().map(|(fact, ..)| as_document(embedder, &fact.text)).collect();
        let vectors = llama.embed(embedder, &documents).await?.into_iter().map(unit);
        for ((fact, at, ends_at), vector) in facts.into_iter().zip(vectors) {
            let replaces = match self.nearest(&fact.kind, &vector) {
                Some((similarity, old, text)) if similarity >= ASK_AT => {
                    match settle(compare(llama, mind, &text, &fact.text).await?, self.for_good(old), ends_at.is_none()) {
                        Settled::Skip => continue,
                        Settled::Replace => Some(old),
                        Settled::Beside => None,
                    }
                }
                _ => None,
            };
            self.add(NewFact { kind: fact.kind, text: fact.text, evidence: fact.evidence, at, vector, replaces, ends_at });
        }
        Ok(())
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
async fn compare(llama: &Client, mind: &Mind, old: &str, new: &str) -> Result<Verdict> {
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
    let generated = llama.chat(&mind.contract.model, &messages, &mind.opts(16, schema), |_| {}).await?;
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

/// When a person said a fact's evidence, and in which words. For a correction the Mind cited the line of Fren's it put
/// right ("Zawadi turns five on 20 November." for "No, it's the 21st."), so their next line counts instead, when it has
/// a word of the fact that Fren's line lacks.
fn said_at(text: &str, evidence: &str, person: &[(i64, String)], turns: &[Turn], tz: &TimeZone) -> Option<(i64, String)> {
    if let Some(at) = evidence_at(evidence, person) {
        return Some((at, evidence.to_string()));
    }
    let cited = format!(" {} ", plain(evidence));
    if !cited.trim().contains(' ') {
        return None;
    }
    let from = turns.iter().position(|turn| turn.speaker == Speaker::Ukoo && format!(" {} ", plain(&dated(turn, tz))).contains(&cited))?;
    let reply = turns[from + 1..].iter().find(|turn| turn.speaker == Speaker::Person).filter(|turn| !turn.guest)?;
    let (said, put) = (dated(&turns[from], tz), dated(reply, tz));
    puts_right(text, &put, &said).then_some((reply.at, put))
}

// How the Mind names the person, and what it writes when they only asked.
const THEM: &[&str] = &["person", "the person", "they"];
const ASKING: &[&str] = &["asked", "asks", "wondered", "inquired", "wanted to know", "wants to know"];

/// Whether a fact only says what they asked, from a question of theirs: "Person asked about boiling eggs for soft
/// yolks." Asking Fren to remember something tells it.
fn only_asked(text: &str, evidence: &str, lines: &[String]) -> bool {
    let text = plain(text);
    let says_asked = THEM.iter().any(|them| ASKING.iter().any(|asking| text.starts_with(&format!("{them} {asking} "))));
    let evidence = format!(" {} ", plain(evidence));
    let asks = |sentence: &str| sentence.trim_end().ends_with('?') && format!(" {} ", plain(sentence)).contains(&evidence);
    says_asked && !text.contains("remember") && lines.iter().flat_map(|line| line.split_inclusive(['.', '!', '?'])).any(asks)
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

// Words a sentence can't end on.
const HANGING: &[&str] = &["the", "a", "an", "on", "of", "at", "by", "in", "for", "to", "until", "from", "before", "after", "since"];

/// A fact without the dates `said` doesn't have, or none when cutting one leaves it hanging: "Zawadi's birthday is on
/// the.".
fn dates_said(text: &str, said: &str) -> Option<String> {
    let kept = keep_said_dates(text, said);
    let hangs = kept != text && plain(&kept).rsplit(' ').next().is_some_and(|last| HANGING.contains(&last));
    (!hangs).then_some(kept)
}

/// `text` without the dates `said` doesn't have: a bracketed one goes whole, a bare "25 October" goes alone.
fn keep_said_dates(text: &str, said: &str) -> String {
    let dates = when::day_months(said);
    // A day said on its own ("No, it's the 21st.") is in the month of a date said around it.
    let alone = when::lone_days(said).into_iter().flat_map(|day| dates.iter().map(move |&(_, month, _)| (day, month)));
    let known: HashSet<(i8, i8)> = dates.iter().map(|&(day, month, _)| (day, month)).chain(alone).collect();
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
mod tests;
