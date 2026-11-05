use std::collections::HashSet;
use std::ops::Range;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use jiff::tz::TimeZone;
use jiff::Timestamp;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::chatty;
use crate::memory::recall::{as_document, pieces, unit};
use crate::memory::speech;
use crate::memory::store::{SIZE_CAP, Speaker, Store, Turn};
use crate::memory::when;
use crate::mind::{Mind, NAME};
use crate::ollama::{Client, Message};
use crate::skills::Skill;

const INSTRUCTIONS: &str = r#"You keep the memory of {name}, a robot that talks with people. Read the conversation and write:
- "summary": 2 to 4 short sentences in the past tense, one topic each, about what people told {name}, asked it to do or decided, and what {name} did. Keep names, dates, numbers, plans and requests. Leave out questions {name} couldn't answer and anything it didn't remember. Copy day words and dates exactly as the conversation has them, brackets included; never add a date it doesn't have.
- "gist": one line under 15 words naming the main topics the summary keeps, starting with a past-tense verb, such as "talked about ... and ...".
- "facts": what is worth remembering for weeks, from what people said: who people are, what they like, plans and dates, where things are, and anything they asked {name} to remember. For each one:
  - "kind": "preference" if it's about how {name} should talk or behave with them, otherwise "fact";
  - "text": one short sentence that makes sense on its own, with names rather than "he" or "she";
  - "evidence": the words a person said that show it, copied exactly from one "Person:" line.
  Never take a fact from what {name} said. Leave "facts" empty when nothing is worth keeping.
Write only what was said. Don't guess anyone's gender: use their name, or "they" if the conversation doesn't say."#;

// About 2,500 tokens: a part of a long conversation plus the instructions fit in the Mind's context.
const PART_CHARS: usize = 10_000;
const NUM_PREDICT: i32 = 700;
// Measured with embeddinggemma: a fact and its update scored 0.64 to 0.84, unrelated facts 0.43 to 0.68,
// so from here the Mind decides whether a new fact repeats, updates or sits beside the old one.
const ASK_AT: f32 = 0.6;

const COMPARE: &str = r#"You keep the memory of {name}, a robot. Compare a note it already has with a new one. Answer "same" if the new note adds nothing, "updated" if it changes or corrects the old one, or "different" if both are worth keeping."#;

/// The setting that holds what Pebble keeps in mind about the person it talks with most, as a JSON list of lines.
pub const PROFILE: &str = "profile";
const PROFILE_INSTRUCTIONS: &str = r#"You keep the memory of {name}, a robot that talks with people. From the notes below, write what a close friend would keep in mind about the person {name} talks with most: who they are, what they're working on, the people in their life, their plans and dates, and what they like.
Write 3 to 6 short lines, the most important first, each one sentence that makes sense on its own, with their name if the notes give it. Merge notes that say the same thing. Leave out one-off questions and requests, anything that sounds like a joke or a mistake, and troubles with health, money or relationships: other people may be in the room. Use only what the notes say."#;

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
    /// Facts whose evidence wasn't in what anyone said.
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
    store.keep_under(SIZE_CAP)?;
    speech::keep_under(store, speech::SIZE_CAP)?;
    let learned = done.iter().any(|summarized| summarized.as_ref().is_ok_and(|s| s.learned > 0));
    if (learned || store.setting(PROFILE)?.is_none())
        && let Err(e) = write_profile(store, ollama, mind).await
    {
        done.push(Err(e.context("the profile wasn't written")));
    }
    Ok(done)
}

/// What Pebble keeps in mind about the person it talks with most: always in the prompt, so it knows them without being
/// asked about them. Asked "Zuri.io" without it, Pebble asked what Zuri.io does, though it had the fact.
pub fn profile(store: &Store) -> Result<Vec<String>> {
    Ok(store.setting(PROFILE)?.and_then(|lines| serde_json::from_str(&lines).ok()).unwrap_or_default())
}

/// Rewrites the profile from the facts Pebble has. Private ones stay out, since it can't tell who's in the room.
pub async fn write_profile(store: &Store, ollama: &Client, mind: &Mind) -> Result<()> {
    #[derive(Deserialize)]
    struct Written {
        lines: Vec<String>,
    }
    let notes: Vec<String> = store
        .current_facts("fact")?
        .into_iter()
        .filter(|(_, text, _)| !chatty::private(text))
        .map(|(_, text, _)| format!("- {text}"))
        .collect();
    if notes.is_empty() {
        return Ok(());
    }
    let messages = [Message::system(PROFILE_INSTRUCTIONS.replace("{name}", NAME)), Message::user(format!("Notes:\n{}", notes.join("\n")))];
    let schema = json!({
        "type": "object",
        "properties": { "lines": { "type": "array", "minItems": 1, "maxItems": 6, "items": { "type": "string" } } },
        "required": ["lines"],
        "additionalProperties": false,
    });
    let generated = ollama.chat(&mind.model, &messages, &mind.opts(NUM_PREDICT, schema), |_| {}).await?;
    let written: Written = serde_json::from_str(generated.text.trim()).context("the profile wasn't the JSON asked for")?;
    let lines: Vec<&str> = written.lines.iter().map(|line| line.trim()).filter(|line| !line.is_empty()).collect();
    store.set_setting(PROFILE, &serde_json::to_string(&lines)?)?;
    Ok(())
}

/// Writes a finished conversation's summary and gist, and the vector recall searches.
pub async fn summarize(store: &Store, ollama: &Client, mind: &Mind, embedder: &str, id: i64) -> Result<Summarized> {
    let start = Instant::now();
    store.conversation(id)?.with_context(|| format!("there's no conversation c{id}"))?;
    let tz = TimeZone::system();
    // No date in the heading: the Mind pinned it onto day words it couldn't date ("on Friday (28 October)").
    let heading = "Conversation:".to_string();

    // The Mind dates day words wrongly, even when thinking, so the code dates the ones that are certain.
    let turns = store.turns(id)?;
    let parts = parts(&turns, &tz);
    // A conversation too long to read at once is read in parts, each with the summary so far.
    let (mut written, mut found): (Option<Written>, Vec<WrittenFact>) = (None, Vec::new());
    for part in &parts {
        let mut content = heading.clone();
        if let Some(earlier) = &written {
            content.push_str(&format!("\nSummary of the part before: {}\nIt went on:", earlier.summary));
        }
        content.push('\n');
        content.push_str(part);
        let messages = [Message::system(INSTRUCTIONS.replace("{name}", NAME)), Message::user(content)];
        let generated = ollama.chat(&mind.model, &messages, &mind.opts(NUM_PREDICT, schema()), |_| {}).await?;
        let mut this: Written = serde_json::from_str(generated.text.trim()).context("the summary wasn't the JSON asked for")?;
        found.append(&mut this.facts);
        written = Some(this);
    }
    let Some(Written { summary, gist, .. }) = written else {
        bail!("c{id} has no turns to summarize");
    };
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
    store.set_summary(id, summary, gist, &vectors)?;

    // A fact is kept only if its evidence is in what a person said: the evidence check that replaces Cortex's
    // reviewer models. It counts from the moment it was said, so "what did I tell you on Monday?" finds it.
    let person: Vec<(i64, String)> =
        turns.iter().filter(|t| t.speaker == Speaker::Person).map(|t| (t.at, plain(&dated(t, &tz)))).collect();
    let total = found.len();
    let kept: Vec<(WrittenFact, i64)> = found
        .into_iter()
        .filter_map(|mut fact| {
            let at = evidence_at(&fact.evidence, &person)?;
            fact.text = keep_said_dates(fact.text.trim(), &said);
            if !is_preference(&fact.kind, &fact.text) {
                fact.kind = "fact".to_string();
            }
            (!fact.text.is_empty()).then_some((fact, at))
        })
        .collect();
    let dropped = total - kept.len();
    let mut learned = 0;
    if !kept.is_empty() {
        let documents: Vec<String> = kept.iter().map(|(fact, _)| as_document(embedder, &fact.text)).collect();
        let vectors = ollama.embed(embedder, &documents).await?.into_iter().map(unit);
        for ((fact, at), vector) in kept.into_iter().zip(vectors) {
            let nearest = store
                .current_facts(&fact.kind)?
                .into_iter()
                .map(|(old, text, v)| (v.iter().zip(&vector).map(|(a, b)| a * b).sum::<f32>(), old, text))
                .max_by(|a, b| a.0.total_cmp(&b.0));
            let replaces = match nearest {
                Some((similarity, old, text)) if similarity >= ASK_AT => match compare(ollama, mind, &text, &fact.text).await? {
                    Verdict::Same => continue,
                    Verdict::Updated => Some(old),
                    Verdict::Different => None,
                },
                _ => None,
            };
            let new = store.add_fact(&fact.kind, &fact.text, fact.evidence.trim(), id, at, &vector)?;
            if let Some(old) = replaces {
                store.replace_fact(old, new)?;
            }
            learned += 1;
        }
    }
    Ok(Summarized { id, gist: gist.to_string(), learned, dropped, took: start.elapsed() })
}

/// A preference says how Pebble should talk or behave, and the Mind words each one with its name ("prefers Pebble to
/// keep answers short"). One without it is about the person: "likes beans" filed as a preference had Pebble bring beans
/// into every reply.
fn is_preference(kind: &str, text: &str) -> bool {
    kind == "preference" && text.to_lowercase().contains(&NAME.to_lowercase())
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
    let generated = ollama.chat(&mind.model, &messages, &mind.opts(16, schema), |_| {}).await?;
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
                    },
                    "required": ["kind", "text", "evidence"],
                    "additionalProperties": false,
                },
            },
        },
        "required": ["summary", "gist", "facts"],
        "additionalProperties": false,
    })
}

/// The transcript as "Person:" lines and lines under the robot's name, cut into parts of at most PART_CHARS.
fn parts(turns: &[Turn], tz: &TimeZone) -> Vec<String> {
    let (mut parts, mut part) = (Vec::new(), String::new());
    for turn in turns {
        let text = dated(turn, tz);
        let line = match turn.speaker {
            Speaker::Person => format!("Person: {text}\n"),
            Speaker::Ukoo => {
                let skills: Vec<Skill> = turn.actions.as_deref().and_then(|a| serde_json::from_str(a).ok()).unwrap_or_default();
                let chose: Vec<String> = skills.iter().map(Skill::to_string).collect();
                if chose.is_empty() {
                    format!("{NAME}: {text}\n")
                } else {
                    format!("{NAME}: {text} (skills: {})\n", chose.join(", "))
                }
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
        let year = text[span.end..].strip_prefix(' ').is_some_and(|rest| {
            rest.as_bytes().get(..4).is_some_and(|digits| digits.iter().all(u8::is_ascii_digit))
        });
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

    fn turn(speaker: Speaker, text: &str, actions: Option<&str>) -> Turn {
        Turn { at: 0, speaker, text: text.into(), actions: actions.map(str::to_string) }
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
    fn a_preference_is_about_pebble() {
        assert!(is_preference("preference", "A person prefers Pebble to keep answers short."));
        assert!(!is_preference("preference", "The person likes beans, chapati, rice, and beef."));
        assert!(!is_preference("fact", "Wanjiru loves football."));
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
            ["Person: Go to the red tent.\nPebble: I can't move yet. (skills: drive_to red_tent)\nPerson: Okay.\nPebble: Anything else?\n"]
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
}
