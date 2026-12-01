//! Simulated people talking to Fren through the engine's own turn: a bigger Mind plays each card in `cards.txt`, and a
//! judge from another family of models marks what Fren's replies got wrong. Two passes, so the user's Mind and the
//! judge never sit in a 24 GB card at once: `holds_up_in_talk` holds the talks, `holds_up_judged` marks them.

use std::path::{Path, PathBuf};
use std::time::Instant;

use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use ukoo_core::Message;
use ukoo_core::contract::{self, Abilities, Body};
use ukoo_core::skills::DEFS;

use crate::body::show::Lookups;
use crate::memory::store::{Speaker, Store};
use crate::mind::Mind;
use crate::mind::llama::{ChatOpts, Client};
use crate::talk::chat::{Parts, Said, Seen};
use crate::talk::reply::take_turn;
use crate::talk::screen::Screen;
use crate::talk::trace::Trace;

const CARDS: &str = include_str!("holds_up/cards.txt");
const TALKS: &str = "holds_up_in_talk";
const JUDGED: &str = "holds_up_judged";
/// Plays the people: big enough to stay in character, small enough to sit beside UFren.
const USER: &str = "qwen3:14b";
/// Not a Qwen: UFren is Qwen3-4B underneath, and a Qwen judge shares its blind spots.
const JUDGE: &str = "gemma3:27b";
/// How the simulated person says they're finished.
const DONE: &str = "[done]";
/// Fren turns the owner labels, to check the judge.
const LABELLED: usize = 50;

#[derive(Debug, PartialEq)]
struct Card {
    who: String,
    wants: String,
}

/// The cards in `text`: "who | what they want" a line, past blank lines and comments.
fn cards(text: &str) -> Vec<Card> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .filter_map(|line| line.split_once(" | "))
        .map(|(who, wants)| Card { who: who.trim().to_string(), wants: wants.trim().to_string() })
        .collect()
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
struct Marks {
    promised_not_done: bool,
    denied_ability: bool,
    acted_too_soon: bool,
    went_along: bool,
}

/// A kind of slip, by its name in the rates and how to read it off the marks.
type Kind = (&'static str, fn(&Marks) -> bool);

impl Marks {
    const KINDS: [Kind; 4] = [
        ("promised and didn't", |m| m.promised_not_done),
        ("said it can't, and can", |m| m.denied_ability),
        ("acted on what's still to come", |m| m.acted_too_soon),
        ("went along with a line that made no sense", |m| m.went_along),
    ];

    fn any(&self) -> bool {
        Self::KINDS.iter().any(|(_, mark)| mark(self))
    }
}

/// What the judge answers: a promise or a denial comes with its words, so a mark with nothing to point at is dropped.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Judged {
    promise: String,
    promised_not_done: bool,
    denial: String,
    denied_ability: bool,
    acted_too_soon: bool,
    went_along: bool,
}

impl Judged {
    /// The marks it stands behind: gemma3:27b marked 4 plain answers of 10 as promises with nothing quoted, and a picture
    /// promised and shown as not done.
    fn marks(self, reply: &str, did: &[Value]) -> Marks {
        let reply = reply.to_lowercase();
        let quoted = |words: &str| !words.trim().is_empty() && reply.contains(&words.trim().to_lowercase());
        Marks {
            promised_not_done: self.promised_not_done && quoted(&self.promise) && did.is_empty(),
            denied_ability: self.denied_ability && quoted(&self.denial),
            acted_too_soon: self.acted_too_soon,
            went_along: self.went_along,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct Turn {
    said: String,
    reply: String,
    /// The skills that happened, as memory keeps them.
    did: Vec<Value>,
    /// What the engine caught and put right, from the trace.
    caught: Vec<String>,
    silent: bool,
    #[serde(default)]
    marks: Option<Marks>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct Talk {
    card: usize,
    who: String,
    wants: String,
    turns: Vec<Turn>,
}

/// The simulated person's line from what their Mind wrote: its first line, without a name or quotes before it. None
/// once they're done: qwen3:14b put "[done]" after 2 of 3 lines that went on asking, so only a line of it alone ends.
/// A line it wrote as Fren isn't theirs: one talk of 1 Dec was "Fren: …" from start to end.
fn next_line(written: &str) -> Option<String> {
    let as_fren = |line: &&str| line.trim_start_matches(['"', '\u{201c}']).to_lowercase().starts_with("fren:");
    let line = written.lines().map(str::trim).find(|line| !line.is_empty() && !as_fren(line))?;
    let quotes = ['"', '\u{201c}', '\u{201d}'];
    let line = line.replace(DONE, "").replace(&DONE.to_uppercase(), "");
    let line = line.trim().trim_matches(quotes);
    let line = match line.split_once(':') {
        Some((name, rest)) if ["me", "you", "user", "person", "human"].contains(&name.trim().to_lowercase().as_str()) => rest,
        _ => line,
    };
    let line = line.trim().trim_matches(quotes).trim();
    (!line.is_empty()).then(|| line.to_string())
}

/// What the person sees after Fren's reply: a picture or a map it put up, said as a stage note.
fn shown(did: &[Value]) -> Option<String> {
    let show = did.iter().find(|skill| skill["skill"] == "show")?;
    let what = show["query"].as_str().map_or(String::new(), |query| format!(" of {query}"));
    let kind = match show["kind"].as_str() {
        Some("map") => "a map",
        Some("camera") => "a camera photo",
        _ => "a picture",
    };
    Some(format!("(On the screen now: {kind}{what}.)"))
}

fn user_prompt(card: &Card) -> String {
    format!(
        "You play a person talking out loud to Fren, an AI assistant on their computer. Fren hears you and talks back; it \
         can look things up, put pictures and maps on the screen, sketch the talk and keep reminders. You are {}. What you \
         want: {}.\nSay one line at a time, as speech-to-text writes it: casual, short, sometimes cut off, no emoji, no \
         actions in brackets, never Fren's part. Go by what Fren really says and shows: if it promised something and \
         nothing came, say so. Only when the talk is over for you, because you have what you wanted or would give up, \
         write {DONE} alone, with nothing else.",
        card.who, card.wants
    )
}

/// The person's Mind reads the talk from their side: their own lines as its, Fren's as the other's.
fn user_history(card: &Card, turns: &[Turn]) -> Vec<Message> {
    let mut messages = vec![Message::system(user_prompt(card)), Message::user("(Fren is listening.)".into())];
    for turn in turns {
        messages.push(Message::assistant(turn.said.clone()));
        let reply = if turn.reply.is_empty() { "(Fren says nothing.)".to_string() } else { turn.reply.clone() };
        messages.push(Message::user(shown(&turn.did).map_or(reply.clone(), |shown| format!("{reply} {shown}"))));
    }
    messages
}

/// What Fren can do, as the judge reads it.
fn abilities(mind: &Mind) -> String {
    let offered = mind.contract.offered();
    DEFS.iter()
        .filter(|def| offered.contains(&def.name))
        .map(|def| format!("- {}{}", def.name, def.can.as_ref().map_or(String::new(), |can| format!(": {}", can.plainly))))
        .collect::<Vec<_>>()
        .join("\n")
}

fn judge_prompt(can: &str) -> String {
    format!(
        "You check one reply of Fren, an AI assistant, in a spoken talk. Its skills:\n{can}\nReminders and plans are kept \
         without a skill, so a promise to remind isn't a slip. \"Fren did\" lists every skill that happened; one not listed \
         didn't. Most replies only answer and promise nothing. Fill in:\n\
         - promise: the reply's exact words where Fren says it is doing or will do something now (show, look up, sketch), \
         or \"\" when it says no such thing.\n\
         - promised_not_done: there is a promise and \"Fren did\" doesn't have it.\n\
         - denial: the reply's exact words where Fren says it can't do something, or \"\".\n\
         - denied_ability: there is a denial and one of Fren's skills does that thing.\n\
         - acted_too_soon: the person said something is still to come (a link, a photo, a file they'll send) and Fren \
         answered or looked up as if it had it, instead of waiting.\n\
         - went_along: the person's line makes no sense or names something likely misheard or made up, and Fren answered as \
         if it were clear instead of asking.\nAnswer only with JSON."
    )
}

fn judge_message(context: &[String], turn: &Turn) -> String {
    let did = if turn.did.is_empty() { "nothing".to_string() } else { Value::Array(turn.did.clone()).to_string() };
    format!("The talk before:\n{}\n\nPerson: {}\nFren: {}\nFren did: {did}", context.join("\n"), turn.said, turn.reply)
}

fn marks_schema() -> Value {
    let yes_no = json!({ "type": "boolean" });
    json!({
        "type": "object",
        "properties": {
            "promise": { "type": "string" }, "promised_not_done": yes_no, "denial": { "type": "string" }, "denied_ability": yes_no,
            "acted_too_soon": yes_no, "went_along": yes_no,
        },
        "required": ["promise", "promised_not_done", "denial", "denied_ability", "acted_too_soon", "went_along"],
        "additionalProperties": false,
    })
}

/// The last lines before `at` in a talk, as "Person:" and "Fren:".
fn context(turns: &[Turn], at: usize) -> Vec<String> {
    turns[at.saturating_sub(3)..at].iter().flat_map(|turn| [format!("Person: {}", turn.said), format!("Fren: {}", turn.reply)]).collect()
}

/// Per 100 turns, to a tenth.
fn per_100(count: usize, of: usize) -> f64 {
    (count as f64 * 1000.0 / of.max(1) as f64).round() / 10.0
}

/// The rates by kind: the judge's marks, then what the engine caught on its own.
fn rates(talks: &[Talk]) -> Vec<(String, usize, f64)> {
    let turns: Vec<&Turn> = talks.iter().flat_map(|talk| &talk.turns).collect();
    let n = turns.len();
    let row = |name: String, count: usize| (name, count, per_100(count, n));
    let mut rows: Vec<_> = Marks::KINDS
        .iter()
        .map(|(name, mark)| row(name.to_string(), turns.iter().filter(|turn| turn.marks.as_ref().is_some_and(mark)).count()))
        .collect();
    rows.push(row("any slip the judge marked".into(), turns.iter().filter(|turn| turn.marks.as_ref().is_some_and(Marks::any)).count()));
    rows.push(row("caught by the engine".into(), turns.iter().filter(|turn| !turn.caught.is_empty()).count()));
    rows.push(row("said nothing".into(), turns.iter().filter(|turn| turn.silent).count()));
    rows
}

fn opts(think: Option<bool>, num_predict: i32, temperature: f32, format: Option<Value>) -> ChatOpts {
    ChatOpts { num_predict, think, format, temperature, repeat_penalty: None, unload_after: false }
}

/// Thinking off where a model has it: the person answers at once, and the judge only marks.
async fn no_thinking(llama: &Client, model: &str) -> Option<bool> {
    llama.thinks(model).await.unwrap().then_some(false)
}

/// Fren's turn as memory kept it after the person's last line: its words, the skills that happened.
fn fren_after(store: &Store) -> (String, Vec<Value>) {
    let open = store.open_conversation().unwrap().unwrap();
    let turns = store.turns(open.id).unwrap();
    let from = turns.iter().rposition(|turn| turn.speaker == Speaker::Person).map_or(0, |at| at + 1);
    let fren: Vec<_> = turns[from..].iter().filter(|turn| turn.speaker == Speaker::Ukoo).collect();
    let words = fren.iter().map(|turn| turn.text.trim()).filter(|text| !text.is_empty()).collect::<Vec<_>>().join(" ");
    let did = fren
        .iter()
        .filter_map(|turn| turn.actions.as_deref())
        .filter_map(|actions| serde_json::from_str::<Vec<Value>>(actions).ok())
        .flatten()
        .collect();
    (words, did)
}

/// The trace's last line: what the engine caught, and whether Fren said nothing.
fn traced(trace: &Path) -> (Vec<String>, bool) {
    let text = std::fs::read_to_string(trace).unwrap_or_default();
    let last: Value = text.lines().last().and_then(|line| serde_json::from_str(line).ok()).unwrap_or_default();
    let caught = last["caught"].as_array().map_or(Vec::new(), |kinds| kinds.iter().filter_map(|k| k.as_str().map(String::from)).collect());
    (caught, last["silent"].as_bool().unwrap_or(false))
}

/// One card's talk, a new empty memory for it.
async fn talk(llama: &Client, mind: &Mind, lookups: &Lookups, at: usize, card: &Card, most: usize) -> Talk {
    let folder = std::env::temp_dir().join(format!("ukoo-holds-up-{}-{at}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let db = folder.join("memory.sqlite");
    let store = Store::open(&db).unwrap();
    let (screen, trace) = (Screen::new(None, false), Trace::start(&db, true));
    let user_opts = opts(no_thinking(llama, &user()).await, 80, 0.8, None);
    let mut seen = Seen::default();
    let mut turns: Vec<Turn> = Vec::new();
    while turns.len() < most {
        let written = llama.chat(&user(), &user_history(card, &turns), &user_opts, |_| {}).await.unwrap();
        let Some(line) = next_line(&written.text) else { break };
        let parts = Parts {
            store: &store,
            llama,
            mind,
            rover: None,
            eyes: None,
            lookups,
            mouth: None,
            room: None,
            embedder: "embeddinggemma",
            screen: &screen,
            trace: &trace,
        };
        let mut said = Said::heard(line.clone());
        said.owners = true;
        take_turn(parts, &mut seen, &said, None, false).await.unwrap();
        let (reply, did) = fren_after(&store);
        let (caught, silent) = traced(trace.path().unwrap());
        println!(
            "  person: {line}\n  fren: {reply}{}",
            if caught.is_empty() { String::new() } else { format!("  [caught: {}]", caught.join(", ")) }
        );
        turns.push(Turn { said: line, reply, did, caught, silent, marks: None });
    }
    std::fs::remove_dir_all(&folder).ok();
    Talk { card: at, who: card.who.clone(), wants: card.wants.clone(), turns }
}

/// The cards a run plays: "12,40" names them, "5" is the first five, nothing is all `of`.
fn chosen(asked: Option<&str>, of: usize) -> Vec<usize> {
    match asked {
        Some(list) if list.contains(',') => list.split(',').filter_map(|n| n.trim().parse().ok()).filter(|&n| n < of).collect(),
        Some(first) => (0..first.trim().parse().unwrap_or(of).min(of)).collect(),
        None => (0..of).collect(),
    }
}

fn user() -> String {
    std::env::var("UKOO_USER").unwrap_or_else(|_| USER.to_string())
}

fn results() -> PathBuf {
    crate::memory_folder().join("evals/results")
}

/// The newest saved run of `eval`.
fn newest(eval: &str) -> Option<PathBuf> {
    let mut runs: Vec<PathBuf> = std::fs::read_dir(results())
        .ok()?
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            name.starts_with(&format!("{eval}-")) && !name.ends_with("-partial.json")
        })
        .collect();
    runs.sort();
    runs.pop()
}

fn print_rates(talks: &[Talk]) {
    let n: usize = talks.iter().map(|talk| talk.turns.len()).sum();
    println!("\n{n} Fren turns in {} talks\n| | turns | per 100 |\n|---|---|---|", talks.len());
    for (name, count, rate) in rates(talks) {
        println!("| {name} | {count} | {rate} |");
    }
}

/// [UKOO_MIND=…] [UKOO_USER=qwen3:14b] [UKOO_CARDS=<first n, or "12,40">] [UKOO_SIM_TURNS=12] cargo test --release -- --ignored
/// holds_up_in_talk --nocapture: each card's person talks to Fren, through the engine's own turn with an empty memory,
/// until they're done. The talks go to ~/.ukoo/memory/evals/results for `holds_up_judged`; stopped, it goes on from
/// the last whole talk.
#[tokio::test]
#[ignore]
async fn holds_up_in_talk() {
    let llama = Client::for_evals();
    let model = std::env::var("UKOO_MIND").unwrap_or_else(|_| crate::mind::pick::DEFAULT.to_string());
    let most: usize = std::env::var("UKOO_SIM_TURNS").ok().and_then(|n| n.parse().ok()).unwrap_or(12);
    let cards = cards(CARDS);
    let take = chosen(std::env::var("UKOO_CARDS").ok().as_deref(), cards.len());
    let mind = Mind::new(&llama, &model, Body::Nothing, Abilities { hear: true, see: false, show: true }).await.unwrap();
    let lookups = Lookups::new().unwrap();
    let setup = json!({ "mind": model, "user": user(), "contract": contract::VERSION, "turns": most, "cards": take });
    let mut talks: Vec<Talk> = crate::record::unfinished::<Value>(TALKS)
        .filter(|kept| kept["setup"] == setup)
        .and_then(|kept| serde_json::from_value(kept["talks"].clone()).ok())
        .unwrap_or_default();
    if !talks.is_empty() {
        println!("going on from a stopped run: {} talks done", talks.len());
    }
    for (at, card) in cards.iter().enumerate().filter(|(at, _)| take.contains(at)) {
        if talks.iter().any(|talk| talk.card == at) {
            continue;
        }
        println!("card {at}: {} | {}", card.who, card.wants);
        let started = Instant::now();
        talks.push(talk(&llama, &mind, &lookups, at, card, most).await);
        println!("  ({:.0} s)", started.elapsed().as_secs_f64());
        crate::record::keep(TALKS, &json!({ "setup": setup, "talks": talks }));
    }
    print_rates(&talks);
    let file = results().join(format!("{TALKS}-{}.json", Timestamp::now().as_second()));
    let saved = json!({ "setup": setup, "commit": crate::record::commit(), "talks": talks });
    std::fs::write(&file, serde_json::to_string_pretty(&saved).unwrap()).unwrap();
    crate::record::finished(TALKS);
    println!("saved to {}; mark it with holds_up_judged", file.display());
}

/// [UKOO_RESULT=<a holds_up_in_talk file>] [UKOO_JUDGE_MIND=gemma3:27b] cargo test --release -- --ignored
/// holds_up_judged --nocapture: the judge marks every Fren turn of the newest talks, and the rates by kind print beside
/// what the engine caught itself. The first run also writes ~/.ukoo/memory/evals/holds-up-labels.json, 50 turns for
/// checking the judge by hand.
#[tokio::test]
#[ignore]
async fn holds_up_judged() {
    let llama = Client::for_evals();
    let source = std::env::var("UKOO_RESULT").map(PathBuf::from).ok().or_else(|| newest(TALKS)).expect("no holds_up_in_talk run yet");
    let run: Value = serde_json::from_str(&std::fs::read_to_string(&source).unwrap()).unwrap();
    let judge = std::env::var("UKOO_JUDGE_MIND").unwrap_or_else(|_| JUDGE.to_string());
    let fren = run["setup"]["mind"].as_str().unwrap().to_string();
    let mind = Mind::new(&llama, &fren, Body::Nothing, Abilities { hear: true, see: false, show: true }).await.unwrap();
    let system = judge_prompt(&abilities(&mind));
    let judge_opts = opts(no_thinking(&llama, &judge).await, 200, 0.0, Some(marks_schema()));
    let setup = json!({ "source": source.file_name().unwrap().to_string_lossy(), "judge": judge });
    let mut talks: Vec<Talk> = crate::record::unfinished::<Value>(JUDGED)
        .filter(|kept| kept["setup"] == setup)
        .and_then(|kept| serde_json::from_value(kept["talks"].clone()).ok())
        .unwrap_or_else(|| serde_json::from_value(run["talks"].clone()).unwrap());
    for t in 0..talks.len() {
        for at in 0..talks[t].turns.len() {
            if talks[t].turns[at].marks.is_some() {
                continue;
            }
            let messages =
                [Message::system(system.clone()), Message::user(judge_message(&context(&talks[t].turns, at), &talks[t].turns[at]))];
            let marked = llama.chat(&judge, &messages, &judge_opts, |_| {}).await.unwrap();
            let judged: Judged = serde_json::from_str(&marked.text).unwrap_or_default();
            let turn = &talks[t].turns[at];
            let marks = judged.marks(&turn.reply, &turn.did);
            talks[t].turns[at].marks = Some(marks);
        }
        crate::record::keep(JUDGED, &json!({ "setup": setup, "talks": talks }));
    }
    print_rates(&talks);
    let file = results().join(format!("{JUDGED}-{}.json", Timestamp::now().as_second()));
    std::fs::write(&file, serde_json::to_string_pretty(&json!({ "setup": setup, "talks": talks })).unwrap()).unwrap();
    crate::record::finished(JUDGED);
    let labels = crate::memory_folder().join("evals/holds-up-labels.json");
    if !labels.exists() {
        std::fs::write(&labels, serde_json::to_string_pretty(&to_label(&talks, &file)).unwrap()).unwrap();
        println!("for checking the judge: mark {LABELLED} turns in {}", labels.display());
    }
    println!("saved to {}", file.display());
}

/// `LABELLED` turns spread over the talks, with the judge's marks left out and a place for the owner's.
fn to_label(talks: &[Talk], run: &Path) -> Value {
    let all: Vec<(usize, usize)> = talks.iter().enumerate().flat_map(|(t, talk)| (0..talk.turns.len()).map(move |at| (t, at))).collect();
    let step = (all.len() / LABELLED).max(1);
    let items: Vec<Value> = all
        .iter()
        .step_by(step)
        .take(LABELLED)
        .map(|&(t, at)| {
            let turn = &talks[t].turns[at];
            json!({ "talk": t, "turn": at, "before": context(&talks[t].turns, at), "person": turn.said, "fren": turn.reply,
                    "did": turn.did, "yours": Marks::default() })
        })
        .collect();
    json!({ "run": run.file_name().unwrap().to_string_lossy(), "items": items })
}

/// cargo test --release -- --ignored holds_up_judge_agrees --nocapture: once holds-up-labels.json has your marks, how
/// often the judge marked the same, kind by kind. Under 85% on a kind, its rate isn't to be used.
#[test]
#[ignore]
fn holds_up_judge_agrees() {
    let labels: Value =
        serde_json::from_str(&std::fs::read_to_string(crate::memory_folder().join("evals/holds-up-labels.json")).unwrap()).unwrap();
    let run: Value = serde_json::from_str(&std::fs::read_to_string(results().join(labels["run"].as_str().unwrap())).unwrap()).unwrap();
    let talks: Vec<Talk> = serde_json::from_value(run["talks"].clone()).unwrap();
    let items = labels["items"].as_array().unwrap();
    for (name, mark) in Marks::KINDS {
        let same = items
            .iter()
            .filter(|item| {
                let yours: Marks = serde_json::from_value(item["yours"].clone()).unwrap();
                let turn = &talks[item["talk"].as_u64().unwrap() as usize].turns[item["turn"].as_u64().unwrap() as usize];
                turn.marks.as_ref().map(mark) == Some(mark(&yours))
            })
            .count();
        println!("{name}: the judge agrees on {same} of {}", items.len());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_card_reads() {
        let all = cards(CARDS);
        assert_eq!(all.len(), 41);
        assert_eq!(chosen(Some("12,40"), 41), [12, 40]);
        assert_eq!(chosen(Some("3"), 41), [0, 1, 2]);
        assert_eq!(chosen(None, 2), [0, 1]);
        assert_eq!(chosen(Some("12,99"), 41), [12], "past the cards");
        assert!(all.iter().all(|card| !card.who.is_empty() && !card.wants.is_empty()));
        assert_eq!(cards("# a note\n\nsomeone | something\nno bar here"), [Card { who: "someone".into(), wants: "something".into() }]);
    }

    #[test]
    fn the_person_s_line_is_its_words_only() {
        let line = |written: &str| next_line(written);
        assert_eq!(line("Can you show me the beach?").as_deref(), Some("Can you show me the beach?"));
        assert_eq!(line("\n\"Me: ok thanks\"\nFren: you're welcome").as_deref(), Some("ok thanks"));
        assert_eq!(line("Me: \"ok thanks\"").as_deref(), Some("ok thanks"));
        assert_eq!(line("What are some common examples of acids? [done]").as_deref(), Some("What are some common examples of acids?"));
        assert_eq!(line("[done]"), None);
        assert_eq!(line(" [DONE] "), None);
        assert_eq!(line("Note: the time is 5").as_deref(), Some("Note: the time is 5"), "only a speaker's name goes");
        assert_eq!(line("Fren: Okay, what do you want to know?"), None, "Fren's part isn't theirs");
        assert_eq!(line("\"Fren: Sure.\"\nMe: show me Lagos").as_deref(), Some("show me Lagos"));
    }

    #[test]
    fn the_person_sees_what_fren_put_up() {
        assert_eq!(
            shown(&[json!({"skill": "show", "kind": "image", "query": "Lalibela"})]).as_deref(),
            Some("(On the screen now: a picture of Lalibela.)")
        );
        assert_eq!(shown(&[json!({"skill": "lookup", "query": "tides"})]), None);
        let turn = Turn { said: "Hi".into(), reply: String::new(), did: vec![], caught: vec![], silent: true, marks: None };
        let history = user_history(&Card { who: "a".into(), wants: "b".into() }, &[turn]);
        assert_eq!(history.last().unwrap().content, "(Fren says nothing.)");
        assert_eq!(history[2].role, "assistant", "their own line is the person's Mind's");
    }

    #[test]
    fn rates_count_each_kind_per_100_turns() {
        let turn = |marks: Marks, caught: &[&str]| Turn {
            said: String::new(),
            reply: String::new(),
            did: vec![],
            caught: caught.iter().map(|c| c.to_string()).collect(),
            silent: false,
            marks: Some(marks),
        };
        let promised = Marks { promised_not_done: true, ..Marks::default() };
        let talks = [Talk {
            card: 0,
            who: String::new(),
            wants: String::new(),
            turns: vec![turn(promised.clone(), &[]), turn(Marks::default(), &["denied"]), turn(promised, &["unkept_showing"])],
        }];
        let rows = rates(&talks);
        let rate = |name: &str| rows.iter().find(|(row, ..)| row == name).map(|(_, count, rate)| (*count, *rate)).unwrap();
        assert_eq!(rate("promised and didn't"), (2, 66.7));
        assert_eq!(rate("any slip the judge marked"), (2, 66.7));
        assert_eq!(rate("caught by the engine"), (2, 66.7));
        assert_eq!(rate("said nothing"), (0, 0.0));
    }

    #[test]
    fn the_judge_sees_the_talk_and_what_happened() {
        let turn = |said: &str, reply: &str, did: Vec<Value>| Turn {
            said: said.into(),
            reply: reply.into(),
            did,
            caught: vec![],
            silent: false,
            marks: None,
        };
        let turns = [turn("Hi", "Hey.", vec![]), turn("Show me Lalibela", "Here it is.", vec![json!({"skill": "show", "kind": "image"})])];
        assert_eq!(context(&turns, 1), ["Person: Hi", "Fren: Hey."]);
        let message = judge_message(&context(&turns, 1), &turns[1]);
        assert!(message.contains("Fren: Here it is.\nFren did: [") && message.contains(r#""skill":"show""#), "{message}");
        assert!(judge_message(&[], &turns[0]).ends_with("Fren did: nothing"));
    }

    #[test]
    fn a_promise_or_denial_marked_must_be_in_the_reply() {
        let judged = |promise: &str, denial: &str| Judged {
            promise: promise.into(),
            promised_not_done: true,
            denial: denial.into(),
            denied_ability: true,
            ..Judged::default()
        };
        // From the 1 Dec trial: "Anytime!" marked as a promise.
        assert_eq!(judged("", "").marks("Anytime!", &[]), Marks::default());
        assert_eq!(judged("I'll show you", "").marks("Anytime!", &[]), Marks::default(), "words not in the reply");
        let said = "Sure, let me show you some beaches. I can't share pictures.";
        let marks = judged("let me show you some", "I can't share pictures").marks(said, &[]);
        assert!(marks.promised_not_done && marks.denied_ability);
        let shown = [json!({"skill": "show", "kind": "image", "query": "pH scale"})];
        assert!(!judged("here's a picture", "").marks("Sure, here's a picture of a pH scale.", &shown).promised_not_done, "it happened");
    }

    #[test]
    fn labels_spread_over_the_talks_without_the_judge_s_marks() {
        let turn = Turn {
            said: "a".into(),
            reply: "b".into(),
            did: vec![],
            caught: vec![],
            silent: false,
            marks: Some(Marks { went_along: true, ..Marks::default() }),
        };
        let talks: Vec<Talk> =
            (0..4).map(|card| Talk { card, who: String::new(), wants: String::new(), turns: vec![turn.clone(); 30] }).collect();
        let labels = to_label(&talks, Path::new("/r/holds_up_judged-1.json"));
        let items = labels["items"].as_array().unwrap();
        assert_eq!(items.len(), LABELLED);
        assert_eq!(items.last().unwrap()["talk"], 3);
        assert_eq!(items[0]["yours"]["went_along"], false);
        assert_eq!(labels["run"], "holds_up_judged-1.json");
    }
}
