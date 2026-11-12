use std::collections::HashSet;
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use jiff::civil::Date;
use jiff::tz::TimeZone;
use jiff::{Timestamp, Zoned};

use crate::memory::store::{EMBEDDER, Memory, MemoryId, Store};
use crate::memory::when::{self, Asked};
use crate::mind::ollama::Client;

/// The most memories one message carries.
pub const MOST: usize = 2;
// Two pieces of one conversation can answer one question: Baraka's return and the pilau for him.
const MOST_FROM_ONE: usize = 2;
const MOST_WORDS: usize = 20;
// Words that say nothing about what a memory is about, left out when two are compared.
const FILLER: &[&str] = &[
    "person", "pebble", "they", "their", "them", "this", "that", "with", "from", "about", "also", "have", "been", "were",
    "what", "when", "which", "said", "talked", "mentioned", "discussed",
];
// Short words that say nothing about what a memory is about, beside FILLER, for pieces too short for `same`.
const SMALL: &[&str] = &[
    "the", "and", "for", "are", "was", "has", "had", "not", "but", "you", "she", "him", "her", "his", "its", "our", "who",
    "how", "why", "did", "got", "too", "can", "all", "any", "now", "told", "noted", "asked",
];
// Right answers scored 0.38 to 0.75 in tests; small talk scored 0.02 to 0.17 against summary sentences
// and up to 0.33 against short facts.
const MIN_SCORE: f32 = 0.30;
// Weaker matches must be this close to the best, so one strong match doesn't bring stragglers along.
const NEAR_BEST: f32 = 0.2;
// Memories the Mind used lately or often edge ahead of equally good matches. These lifts never carry a poor
// match over MIN_SCORE: unused memories fade in rank, but nothing is deleted.
const USED_LATELY: i64 = 30 * 86_400;
const LATELY_LIFT: f32 = 0.03;
const USED_OFTEN: i64 = 3;
const OFTEN_LIFT: f32 = 0.02;
// A question about a time gets only that time's conversations: "what did we talk about yesterday?" matched
// Monday's "talked about ..." gist better than Tuesday's. Facts hold for any day, so they all stay in, and the
// ones learned then are lifted.
const TIME_LIFT: f32 = 0.3;

pub struct Scored {
    pub id: MemoryId,
    /// When the conversation began, or when the fact was learned.
    pub from: i64,
    /// One piece of the memory, which is what the Mind reads: a fact, or a conversation's gist or summary sentence.
    pub shown: String,
    pub similarity: f32,
    pub in_time: bool,
    /// The lift for being used lately or often.
    pub used: f32,
    pub score: f32,
    /// Whether the Mind gets it.
    pub picked: bool,
}

/// What recall is asked: the question, and what the Mind already has.
pub struct Request<'a> {
    pub question: &'a str,
    /// The conversation still going: its turns are already in the history.
    pub current: Option<i64>,
    /// Remembered lines already in the history the Mind reads, so the message brings new ones instead.
    pub in_history: &'a [String],
    /// MOST, or another number to compare in evals.
    pub most: usize,
}

impl<'a> Request<'a> {
    pub fn new(question: &'a str) -> Self {
        Request { question, current: None, in_history: &[], most: MOST }
    }
}

pub struct Recall {
    pub asked: Option<Asked>,
    /// Every memory searched, best first.
    pub scored: Vec<Scored>,
    /// One line per picked memory, as the Mind reads it.
    pub lines: Vec<String>,
    pub took: Duration,
    /// Memories left out because their vectors don't line up with their pieces (see `unsearchable`).
    pub unsearchable: usize,
}

impl Recall {
    pub fn ids(&self) -> Vec<MemoryId> {
        let mut ids = Vec::new();
        for s in self.scored.iter().filter(|s| s.picked) {
            if !ids.contains(&s.id) {
                ids.push(s.id);
            }
        }
        ids
    }
}

/// Refuses an embedder other than the one that wrote the memory's vectors: two models' numbers don't compare.
pub fn check_embedder(store: &Store, embedder: &str) -> Result<()> {
    match store.setting(EMBEDDER)? {
        Some(wrote) if wrote != embedder => bail!(
            "this memory's vectors were written by {wrote}, not {embedder}: run with --embedder {wrote}, or write them \
             again with `ukoo --embedder {embedder} memory reembed`"
        ),
        _ => Ok(()),
    }
}

/// Names the embedder the first time any vectors are written.
pub fn note_embedder(store: &Store, embedder: &str) -> Result<()> {
    if store.setting(EMBEDDER)?.is_none() {
        store.set_setting(EMBEDDER, embedder)?;
    }
    Ok(())
}

/// How many memories can't be searched because their vectors no longer fit their pieces (`ukoo memory reembed` fixes it).
pub fn unsearchable(memories: &[Memory], dimensions: usize) -> usize {
    memories.iter().filter(|m| m.vector.len() != pieces(&m.text, m.summary.as_deref()).len() * dimensions).count()
}

/// Checks the memory can be searched with `embedder` before a chat starts; returns how many memories it can't search.
pub async fn ready(store: &Store, ollama: &Client, embedder: &str) -> Result<usize> {
    check_embedder(store, embedder)?;
    let memories = store.memories(None)?;
    if memories.is_empty() {
        return Ok(0);
    }
    ollama.capabilities(embedder).await?;
    let dimensions = ollama.embed(embedder, &[as_query(embedder, "hi")]).await?.first().map_or(0, Vec::len);
    Ok(unsearchable(&memories, dimensions))
}

/// Finds what to remember for the question, leaving out the conversation still going.
pub async fn recall(store: &Store, ollama: &Client, embedder: &str, request: &Request<'_>, now: &Zoned) -> Result<Recall> {
    let start = Instant::now();
    check_embedder(store, embedder)?;
    let asked = when::asked(request.question, now.date());
    let window = match asked {
        Some(Asked::Days { first, last }) => {
            Some((day_start(first, now.time_zone())?, day_start(last.tomorrow()?, now.time_zone())?))
        }
        Some(Asked::LastTime) => store.last_conversation(request.current)?.map(|(from, to)| (from, to + 1)),
        None => None,
    };
    let query = unit(ollama.embed(embedder, &[as_query(embedder, request.question)]).await?.remove(0));
    let memories = store.memories(request.current)?;
    let unsearchable = unsearchable(&memories, query.len());
    let mut scored = score(memories, &query, window, now.timestamp().as_second());
    pick(&mut scored, request.most, request.in_history, now);
    let lines = scored.iter().filter(|s| s.picked).map(|s| line(s, now)).collect();
    Ok(Recall { asked, scored, lines, took: start.elapsed(), unsearchable })
}

fn day_start(day: Date, tz: &TimeZone) -> Result<i64> {
    Ok(day.to_zoned(tz.clone())?.timestamp().as_second())
}

/// What gets its own vector: a fact whole; a conversation's gist and each sentence of its summary.
/// One vector for a whole summary blurs its topics together, so a question about one of them matches weakly.
pub fn pieces(text: &str, summary: Option<&str>) -> Vec<String> {
    let mut pieces = vec![text.to_string()];
    pieces.extend(summary.map(sentences).unwrap_or_default());
    pieces
}

/// Splits after ".", "!" or "?" when a space and a capital letter follow.
fn sentences(text: &str) -> Vec<String> {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let (mut sentences, mut start) = (Vec::new(), 0);
    for (i, &(at, c)) in chars.iter().enumerate() {
        let ends = matches!(c, '.' | '!' | '?')
            && chars.get(i + 1).is_some_and(|(_, next)| next.is_whitespace())
            && chars.get(i + 2).is_some_and(|(_, next)| next.is_uppercase());
        if ends {
            sentences.push(text[start..=at].trim().to_string());
            start = at + 1;
        }
    }
    let rest = text[start..].trim();
    if !rest.is_empty() {
        sentences.push(rest.to_string());
    }
    sentences
}

/// Scores every piece of every memory against the question; `window` is the time it names, as [from, to)
/// in Unix seconds.
fn score(memories: Vec<Memory>, query: &[f32], window: Option<(i64, i64)>, now: i64) -> Vec<Scored> {
    let mut scored = Vec::new();
    for memory in memories {
        let in_time = window.is_some_and(|(from, to)| memory.from < to && memory.to >= from);
        if window.is_some() && !in_time && matches!(memory.id, MemoryId::Conversation(_)) {
            continue;
        }
        let pieces = pieces(&memory.text, memory.summary.as_deref());
        if query.is_empty() || memory.vector.len() != pieces.len() * query.len() {
            continue;
        }
        let similarities: Vec<f32> =
            memory.vector.chunks_exact(query.len()).map(|v| v.iter().zip(query).map(|(a, b)| a * b).sum()).collect();
        let lately = memory.last_used_at.is_some_and(|at| now - at <= USED_LATELY);
        let used = if lately { LATELY_LIFT } else { 0.0 } + if memory.use_count >= USED_OFTEN { OFTEN_LIFT } else { 0.0 };
        let lift = if in_time { TIME_LIFT } else { 0.0 } + used;
        // "What did we talk about on Tuesday?" matches no one sentence well; the gist, naming every topic, answers it.
        let gist_only = in_time && similarities.iter().all(|&s| s < MIN_SCORE);
        for (shown, similarity) in pieces.into_iter().zip(similarities).take(if gist_only { 1 } else { usize::MAX }) {
            let (id, from) = (memory.id, memory.from);
            scored.push(Scored { id, from, shown, similarity, in_time, used, score: similarity + lift, picked: false });
        }
    }
    scored.sort_by(|a, b| b.score.total_cmp(&a.score));
    scored
}

/// Marks up to `most` best-first pieces worth the Mind's reading time, skipping repeats: a fact often says the same as
/// the summary sentence it came from, and a line cost about 0.19 s of reading on 5 Nov. A piece already in the history
/// is skipped too, so a conversation that stays on one topic brings new memories instead of the same ones again. Pieces
/// from a named time skip the closeness rule: the person asked about that time, whatever else matches better.
fn pick(scored: &mut [Scored], most: usize, in_history: &[String], now: &Zoned) {
    // The best of all, read or not, so skipping a piece already read never lets in one the closeness rule keeps out.
    let Some(best) = scored.first().map(|s| s.score) else {
        return;
    };
    let mut taken: Vec<(MemoryId, String)> = Vec::new();
    for s in scored.iter_mut() {
        if taken.len() >= most {
            break;
        }
        let worth = s.score - s.used >= MIN_SCORE && (s.in_time || s.score >= best - NEAR_BEST);
        let words = s.shown.trim().trim_end_matches('.').to_lowercase();
        let repeat = taken.iter().any(|(_, w)| *w == words || same(w, &words) || adds_nothing(&words, w));
        let read = in_history.iter().any(|seen| *seen == line(s, now) || same(seen, &s.shown) || adds_nothing(&s.shown, seen));
        let full = taken.iter().filter(|(id, _)| *id == s.id).count() == MOST_FROM_ONE;
        if worth && !repeat && !read && !full {
            s.picked = true;
            taken.push((s.id, words));
        }
    }
}

fn line(scored: &Scored, now: &Zoned) -> String {
    let text = at_most(&scored.shown, MOST_WORDS);
    match scored.id {
        MemoryId::Fact(_) => text,
        MemoryId::Conversation(_) => {
            let day = Timestamp::from_second(scored.from)
                .map_or(now.date(), |t| t.to_zoned(now.time_zone().clone()).date());
            format!("{}: {text}", label(day, now.date()))
        }
    }
}

/// Whether two pieces say the same: at least three words in common, most of the shorter one's. A fact and the summary
/// sentence it came from are seldom word for word ("likes beans, chapati…", "listed … beans, chapati…").
pub(crate) fn same(a: &str, b: &str) -> bool {
    let words = |text: &str| -> HashSet<String> {
        text.split(|c: char| !c.is_alphanumeric() && c != '\'')
            .map(str::to_lowercase)
            .filter(|word| word.len() >= 4 && !FILLER.contains(&word.as_str()))
            .collect()
    };
    let (a, b) = (words(a), words(b));
    let shared = a.intersection(&b).count();
    shared >= 3 && shared * 2 >= a.len().min(b.len())
}

/// Whether every word that says what `piece` is about is already in `given`. A short fact and the summary sentence it
/// came from ("The zip on the red tent is broken") share too few long words for `same`, and filled both of a message's
/// places on 10 Nov.
fn adds_nothing(piece: &str, given: &str) -> bool {
    let words = |text: &str| -> HashSet<String> {
        text.split(|c: char| !c.is_alphanumeric() && c != '\'')
            .map(str::to_lowercase)
            .filter(|word| (word.len() >= 3 || word.chars().any(|c| c.is_ascii_digit())) && !FILLER.contains(&word.as_str()) && !SMALL.contains(&word.as_str()))
            .collect()
    };
    let piece = words(piece);
    !piece.is_empty() && piece.is_subset(&words(given))
}

/// "Yesterday (27 Oct)", the way a person says when something was.
pub fn label(day: Date, today: Date) -> String {
    let ago = day.until(today).map_or(0, |span| span.get_days());
    match ago {
        ..=0 => "Earlier today".to_string(),
        1 => format!("Yesterday ({})", day.strftime("%-d %b")),
        2..=6 => format!("On {} ({})", day.strftime("%A"), day.strftime("%-d %b")),
        _ if day.year() == today.year() => format!("On {}", day.strftime("%-d %b")),
        _ => format!("On {}", day.strftime("%-d %b %Y")),
    }
}

fn at_most(text: &str, words: usize) -> String {
    let all: Vec<&str> = text.split_whitespace().collect();
    if all.len() > words {
        return format!("{}…", all[..words].join(" "));
    }
    let mut text = all.join(" ");
    if !text.ends_with(['.', '!', '?']) {
        text.push('.');
    }
    text
}

// Each model was trained with its own prompts for questions and documents; plain text costs accuracy.
pub fn as_document(model: &str, text: &str) -> String {
    if model.starts_with("embeddinggemma") { format!("title: none | text: {text}") } else { text.to_string() }
}

fn as_query(model: &str, text: &str) -> String {
    if model.starts_with("embeddinggemma") {
        format!("task: search result | query: {text}")
    } else if model.starts_with("qwen3-embedding") {
        format!("Instruct: Given a question, find the remembered note that answers it\nQuery: {text}")
    } else {
        text.to_string()
    }
}

pub fn unit(mut v: Vec<f32>) -> Vec<f32> {
    let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    if norm > 0.0 {
        v.iter_mut().for_each(|x| *x /= norm);
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::civil::date;

    fn memory(id: MemoryId, from: i64, vector: [f32; 2]) -> Memory {
        Memory {
            id,
            text: format!("memory {id}"),
            summary: None,
            from,
            to: from + 60,
            vector: vector.to_vec(),
            last_used_at: None,
            use_count: 0,
        }
    }

    fn now() -> Zoned {
        date(2026, 11, 10).at(9, 0, 0, 0).to_zoned(TimeZone::UTC).unwrap()
    }

    fn picked(memories: Vec<Memory>, query: &[f32], window: Option<(i64, i64)>) -> Vec<String> {
        picked_of(memories, query, window, MOST, &[])
    }

    fn picked_of(memories: Vec<Memory>, query: &[f32], window: Option<(i64, i64)>, most: usize, in_history: &[String]) -> Vec<String> {
        let mut scored = score(memories, query, window, 100);
        pick(&mut scored, most, in_history, &now());
        scored.iter().filter(|s| s.picked).map(|s| s.id.to_string()).collect()
    }

    fn fact(id: i64, text: &str, vector: [f32; 2]) -> Memory {
        Memory { text: text.to_string(), ..memory(MemoryId::Fact(id), 0, vector) }
    }

    #[test]
    fn takes_up_to_the_most_it_may() {
        let good: Vec<Memory> = (1..=6).map(|id| fact(id, &format!("fact number {id}"), [0.9 - 0.02 * id as f32, 0.3])).collect();
        assert_eq!(picked_of(good, &[1.0, 0.0], None, 5, &[]), ["f1", "f2", "f3", "f4", "f5"]);
    }

    #[test]
    fn a_short_fact_and_its_sentence_take_one_place() {
        let memories = vec![
            fact(1, "The zip on the red tent is broken", [0.9, 0.436]),
            fact(2, "They also mentioned that the zip on the red tent is broken", [0.88, 0.475]),
            fact(3, "The generator needs oil every fifty hours", [0.8, 0.6]),
        ];
        assert_eq!(picked(memories, &[1.0, 0.0], None), ["f1", "f3"]);
        assert!(adds_nothing("They told Pebble the zip on the red tent is broken.", "The zip on the red tent is broken"));
        assert!(!adds_nothing("The blue tent is broken", "The red tent is broken"));
        assert!(!adds_nothing("The demo moved to 13 November", "The demo moved to 12 November"));
        assert!(!adds_nothing("Baraka loves pilau but hates rice", "Baraka loves pilau"));
    }

    #[test]
    fn brings_what_the_history_doesnt_have() {
        let query = [1.0, 0.0];
        let memories = || {
            vec![
                fact(1, "Baraka gets back from Mombasa on Saturday", [0.9, 0.436]),
                fact(2, "Baraka loves pilau", [0.8, 0.6]),
                fact(3, "The generator needs oil every fifty hours", [0.75, 0.661]),
                fact(4, "The red tent has a broken zip", [0.6, 0.8]),
            ]
        };
        assert_eq!(picked(memories(), &query, None), ["f1", "f2"]);
        let read = ["Baraka gets back from Mombasa on Saturday.".to_string()];
        assert_eq!(picked_of(memories(), &query, None, MOST, &read), ["f2", "f3"]);
        // In other words, as the summary put it, it's still read.
        let reworded = ["Yesterday (9 Nov): Baraka is getting back from Mombasa on Saturday.".to_string()];
        assert_eq!(picked_of(memories(), &query, None, MOST, &reworded), ["f2", "f3"]);
        // f4 is too far behind the best, even with the best already read.
        let all_but_f4 = ["Baraka gets back from Mombasa on Saturday.", "Baraka loves pilau.", "The generator needs oil every fifty hours."].map(String::from);
        assert!(picked_of(memories(), &query, None, MOST, &all_but_f4).is_empty());
    }

    #[test]
    fn a_fact_and_its_summary_sentence_are_the_same() {
        assert!(same("The person likes beans, chapati, rice, and beef", "The person listed their preferences as beans, chapati, rice, and beef"));
        assert!(same(
            "The person works at Surrey and is dealing with a client's inquiries about APIs",
            "The person talked about feeling overwhelmed with work at Surrey and a client's inquiries about APIs"
        ));
        assert!(!same(
            "The person also mentioned receiving a visa response and considering attending DevCon in India",
            "Told jokes, explained a Sherlock Holmes story, and discussed visa and DevCon plans"
        ));
        assert!(!same("Amara is working on the mind and brain for the drones", "Amara has been building a solar water pump since February"));
    }

    #[test]
    fn keeps_strong_matches_and_drops_weak_ones() {
        let query = [1.0, 0.0];
        let memories = vec![
            memory(MemoryId::Conversation(1), 0, [0.9, 0.436]),
            memory(MemoryId::Fact(2), 0, [0.3, 0.954]),
            memory(MemoryId::Conversation(3), 0, [0.75, 0.661]),
            memory(MemoryId::Conversation(4), 0, [0.5, 0.866]),
        ];
        // c4 scores 0.5: over the minimum, but too far behind the best.
        assert_eq!(picked(memories, &query, None), ["c1", "c3"]);
    }

    #[test]
    fn a_question_about_a_day_leaves_other_days_conversations_out() {
        let query = [1.0, 0.0];
        let memories = vec![
            memory(MemoryId::Conversation(1), 1_000, [0.445, 0.895]),
            memory(MemoryId::Conversation(2), 90_000, [0.227, 0.974]),
            memory(MemoryId::Fact(3), 5_000, [0.6, 0.8]),
        ];
        assert_eq!(picked(memories, &query, Some((86_400, 172_800))), ["f3", "c2"]);
    }

    #[test]
    fn up_to_two_pieces_of_one_memory_and_no_repeats() {
        let conversation = Memory {
            text: "talked about Baraka".to_string(),
            summary: Some("Baraka gets back on Saturday. They will cook pilau for Baraka. They fixed the tank.".to_string()),
            vector: vec![0.5, 0.866, 0.9, 0.436, 0.8, 0.6, 0.7, 0.714],
            ..memory(MemoryId::Conversation(1), 0, [0.0, 0.0])
        };
        let fact = Memory { text: "Baraka gets back on Saturday.".to_string(), ..memory(MemoryId::Fact(2), 0, [0.9, 0.436]) };
        let mut scored = score(vec![conversation, fact], &[1.0, 0.0], None, 0);
        pick(&mut scored, MOST, &[], &now());
        let shown: Vec<&str> = scored.iter().filter(|s| s.picked).map(|s| s.shown.as_str()).collect();
        assert_eq!(shown, ["Baraka gets back on Saturday.", "They will cook pilau for Baraka."]);
    }

    #[test]
    fn use_breaks_ties_but_never_lets_a_poor_match_in() {
        let query = [1.0, 0.0];
        let used = |m: Memory| Memory { last_used_at: Some(90), use_count: 5, ..m };
        let memories = vec![
            memory(MemoryId::Fact(1), 0, [0.6, 0.8]),
            used(memory(MemoryId::Fact(2), 0, [0.59, 0.807])),
            used(memory(MemoryId::Fact(3), 0, [0.28, 0.96])),
        ];
        assert_eq!(picked(memories, &query, None), ["f2", "f1"]);
    }

    #[test]
    fn small_talk_recalls_nothing() {
        assert!(picked(vec![memory(MemoryId::Conversation(1), 0, [0.2, 0.98])], &[1.0, 0.0], None).is_empty());
    }

    #[test]
    fn named_times_lift_their_memories() {
        let query = [1.0, 0.0];
        let memories = vec![
            memory(MemoryId::Conversation(1), 1_000, [0.6, 0.8]),
            memory(MemoryId::Conversation(2), 90_000, [0.2, 0.98]),
            memory(MemoryId::Fact(3), 5_000, [0.95, 0.312]),
        ];
        // c2 matches poorly but comes from the day asked about; c1 matches better but from another day.
        assert_eq!(picked(memories, &query, Some((86_400, 172_800))), ["f3", "c2"]);
    }

    #[test]
    fn shows_the_sentence_that_matched() {
        let summary = "Wanjiru visits on Friday 30 October. The demo moved to 12 November.";
        assert_eq!(pieces("talked about a visit and the demo", Some(summary)).len(), 3);
        let conversation = Memory {
            summary: Some(summary.to_string()),
            vector: vec![0.6, 0.8, 0.0, 1.0, 1.0, 0.0],
            ..memory(MemoryId::Conversation(1), 0, [0.0, 0.0])
        };
        let scored = score(vec![conversation], &[1.0, 0.0], None, 0);
        assert_eq!(scored[0].shown, "The demo moved to 12 November.");
        assert_eq!(scored[0].similarity, 1.0);
    }

    #[test]
    fn a_question_about_a_day_gets_the_gist() {
        let conversation = |vector: Vec<f32>| Memory {
            summary: Some("Wanjiru visits on Friday. The demo moved to 12 November.".to_string()),
            vector,
            ..memory(MemoryId::Conversation(1), 100, [0.0, 0.0])
        };
        let vague = vec![0.1, 0.995, 0.2, 0.98, 0.15, 0.989];
        let scored = score(vec![conversation(vague)], &[1.0, 0.0], Some((0, 1_000)), 0);
        assert_eq!(scored[0].shown, "memory c1");
        let sharp = vec![0.1, 0.995, 0.2, 0.98, 0.9, 0.436];
        let scored = score(vec![conversation(sharp)], &[1.0, 0.0], Some((0, 1_000)), 0);
        assert_eq!(scored[0].shown, "The demo moved to 12 November.");
    }

    #[test]
    fn splits_sentences() {
        assert_eq!(sentences("It rained. Then? It stopped!"), ["It rained.", "Then?", "It stopped!"]);
        assert_eq!(sentences("Version 2.1 is kept. done"), ["Version 2.1 is kept. done"]);
    }

    #[test]
    fn keeps_to_the_embedder_that_wrote_the_vectors() {
        let store = Store::in_memory().unwrap();
        check_embedder(&store, "anything").unwrap();
        note_embedder(&store, "embeddinggemma").unwrap();
        note_embedder(&store, "qwen3-embedding").unwrap();
        check_embedder(&store, "embeddinggemma").unwrap();
        assert!(check_embedder(&store, "qwen3-embedding").is_err());
    }

    #[test]
    fn counts_vectors_that_no_longer_line_up() {
        // A gist and two sentences, two numbers each.
        let conversation = |vector: Vec<f32>| Memory {
            summary: Some("It rained. Then it stopped.".to_string()),
            vector,
            ..memory(MemoryId::Conversation(1), 0, [0.0, 0.0])
        };
        assert_eq!(unsearchable(&[conversation(vec![0.0; 6]), fact(2, "A fact", [0.0, 1.0])], 2), 0);
        assert_eq!(unsearchable(&[conversation(vec![0.0; 4]), fact(2, "A fact", [0.0, 1.0])], 2), 1, "cut differently");
        assert_eq!(unsearchable(&[fact(2, "A fact", [0.0, 1.0])], 3), 1, "another embedder's size");
    }

    #[test]
    fn says_when_like_a_person() {
        let today = date(2026, 10, 28);
        assert_eq!(label(today, today), "Earlier today");
        assert_eq!(label(date(2026, 10, 27), today), "Yesterday (27 Oct)");
        assert_eq!(label(date(2026, 10, 26), today), "On Monday (26 Oct)");
        assert_eq!(label(date(2026, 10, 12), today), "On 12 Oct");
        assert_eq!(label(date(2025, 12, 31), today), "On 31 Dec 2025");
    }

    #[test]
    fn keeps_lines_short() {
        assert_eq!(at_most("talked about the demo", 25), "talked about the demo.");
        assert_eq!(at_most("one two three four", 3), "one two three…");
    }

    /// UKOO_DB=<a copy of a memory> cargo test --release -- --ignored recalls_on_real_lines --nocapture: the person's
    /// last 200 lines, each recalled for as the first of a conversation: how many memories they'd carry at 2, 3 and 5.
    /// With nothing in the history, the 2 or 3 are the first of the 5.
    #[tokio::test]
    #[ignore]
    async fn recalls_on_real_lines() {
        let store = Store::open(std::path::Path::new(&std::env::var("UKOO_DB").expect("UKOO_DB: a copy of a memory"))).unwrap();
        let ollama = Client::new("http://localhost:11434").unwrap();
        let now = Zoned::now();
        let lines = store.last_said(200).unwrap();
        let mut carried = [0usize; 3];
        for line in &lines {
            let got = recall(&store, &ollama, "embeddinggemma", &Request { most: 5, ..Request::new(line) }, &now).await.unwrap();
            for (total, most) in carried.iter_mut().zip([2, 3, 5]) {
                *total += got.lines.len().min(most);
            }
        }
        let per = |n: usize| n as f64 / lines.len().max(1) as f64;
        println!("{} lines: memories a message {:.2} at 2, {:.2} at 3, {:.2} at 5", lines.len(), per(carried[0]), per(carried[1]), per(carried[2]));
    }
}
