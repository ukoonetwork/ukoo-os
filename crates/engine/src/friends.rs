//! How Fren answers beside real friends: two-person talks from the Santa Barbara Corpus of Spoken American English
//! (CC BY-ND 3.0 US), kept on the Mac in `~/.ukoo/memory/evals/sbcsae` and never in git. At each turn of the quieter
//! friend, Fren gets the real talk so far and answers in their seat; a judge that doesn't know which is which marks
//! what both replies do, and the counts go side by side.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::time::Instant;

use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use ukoo_core::Message;
use ukoo_core::contract::{self, Abilities, Body};
use ukoo_core::manners::{asked_in_a_row, minimal, said_in, spoken};

use crate::mind::Mind;
use crate::mind::llama::Client;
use crate::talk::chatty;

/// The two-person talks between friends: two male friends; two friends on family and friends; two friends watching
/// TV; two older co-workers on a break.
const FRIENDS: [&str; 4] = ["SBC017", "SBC044", "SBC045", "SBC060"];
/// What each reply is judged on: the turns before it.
const CONTEXT: usize = 6;
/// What Fren reads of the talk before its turn.
const HISTORY: usize = 12;
const JUDGE: &str =
    "You read the end of a talk between two friends, A and B, then B's next turn, and mark what that turn does. Answer only with JSON.";
/// Items the owner labels to check the judge: four marks each, about thirty in all.
const LABELLED: usize = 8;

/// One turn of a talk, in plain words.
#[derive(Clone, Debug, PartialEq)]
pub struct Turn {
    pub who: String,
    pub said: String,
}

/// A talk's turns between its two main speakers, each speaker's run of utterances made one turn.
pub fn turns(chat: &str) -> Vec<Turn> {
    let mut utterances: Vec<(String, String)> = Vec::new();
    let mut in_utterance = false;
    for line in chat.lines() {
        if let Some(rest) = line.strip_prefix('*') {
            let (who, said) = rest.split_once(':').unwrap_or((rest, ""));
            utterances.push((who.to_string(), said.to_string()));
            in_utterance = true;
        } else if line.starts_with('\t') && in_utterance {
            if let Some((_, said)) = utterances.last_mut() {
                said.push(' ');
                said.push_str(line);
            }
        } else {
            in_utterance = false;
        }
    }
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for (who, _) in utterances.iter().filter(|(who, _)| who != "ENV") {
        *counts.entry(who.as_str()).or_default() += 1;
    }
    let mut ranked: Vec<(&str, usize)> = counts.into_iter().collect();
    ranked.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    let main: Vec<String> = ranked.iter().take(2).map(|(who, _)| who.to_string()).collect();
    let mut turns: Vec<Turn> = Vec::new();
    for (who, raw) in utterances.iter().filter(|(who, _)| main.contains(who)) {
        let said = clean(raw);
        if said.is_empty() {
            continue;
        }
        match turns.last_mut() {
            Some(last) if last.who == *who => {
                last.said.push(' ');
                last.said.push_str(&said);
            }
            _ => turns.push(Turn { who: who.clone(), said }),
        }
    }
    turns
}

/// An utterance in plain words: no timing, pauses, breaths, overlap marks or comments, and a laugh as "(laughs)".
pub fn clean(raw: &str) -> String {
    let mut text = String::new();
    let (mut timed, mut commented, mut chars) = (false, false, raw.chars().peekable());
    while let Some(c) = chars.next() {
        match c {
            '\u{15}' => timed = !timed,
            _ if timed => {}
            '[' => commented = true,
            ']' => commented = false,
            _ if commented => {}
            '⌈' | '⌉' | '⌊' | '⌋' => {
                chars.next_if(char::is_ascii_digit);
            }
            c => text.push(c),
        }
    }
    let words: Vec<String> = text
        .split_whitespace()
        .filter_map(|token| {
            if token.starts_with("&=laugh") {
                return Some("(laughs)".to_string());
            }
            let pause =
                token.starts_with('(') && token.ends_with(')') && token[1..token.len() - 1].chars().all(|c| c == '.' || c.is_ascii_digit());
            let bare = token.trim_end_matches(['.', ',', '?', '!']);
            let unclear = (!bare.is_empty() && bare.chars().all(|c| c == 'X')) || matches!(token, "xxx" | "yyy" | "www");
            if token.starts_with('&') || pause || unclear {
                return None;
            }
            if token.starts_with('+') {
                return Some("...".to_string());
            }
            let token = token.split('@').next().unwrap_or("");
            let token = match token.split_once('_') {
                Some((prefix, rest)) if prefix.len() == 1 => rest,
                _ => token,
            };
            // The glottal stop's sign is a letter to Unicode, not to a reader.
            let word: String = token.chars().filter(|c| (c.is_alphanumeric() && *c != 'ʔ') || "'-.,?!".contains(*c)).collect();
            (!word.is_empty()).then_some(word)
        })
        .collect();
    let mut said = words.join(" ");
    for (spaced, joined) in [(" ...", "..."), (" .", "."), (" ?", "?"), (" !", "!"), (" ,", ",")] {
        said = said.replace(spaced, joined);
    }
    while said.contains("(laughs) (laughs)") {
        said = said.replace("(laughs) (laughs)", "(laughs)");
    }
    said.trim_start_matches(['.', ',', ' ']).trim().to_string()
}

/// The friend whose seat Fren takes: the one who says fewer words, as the one being talked to more.
pub fn seat(turns: &[Turn]) -> Option<String> {
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for turn in turns {
        *counts.entry(turn.who.as_str()).or_default() += words(&turn.said);
    }
    counts.into_iter().min_by(|a, b| a.1.cmp(&b.1).then(a.0.cmp(b.0))).map(|(who, _)| who.to_string())
}

/// Where `seat` answers the other friend: each of its turns after one of theirs.
pub fn answers(turns: &[Turn], seat: &str) -> Vec<usize> {
    (1..turns.len()).filter(|&i| turns[i].who == seat && turns[i - 1].who != seat).collect()
}

fn words(text: &str) -> usize {
    text.split_whitespace().filter(|word| *word != "(laughs)").count()
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Serialize)]
pub struct Marks {
    pub follow_up: bool,
    pub picked_up: bool,
    pub advice: bool,
    pub push_back: bool,
}

#[derive(Debug, Deserialize, Serialize)]
struct Reply {
    said: String,
    words: usize,
    minimal: bool,
    marks: Option<Marks>,
}

#[derive(Debug, Deserialize, Serialize)]
struct Point {
    talk: String,
    turn: usize,
    context: Vec<String>,
    /// The engine's note under the line Fren answered: "keep going", "ask back" or "".
    note: String,
    friend: Reply,
    ukoo: Reply,
}

/// The last turns before a reply, with the seat as B.
fn context(turns: &[Turn], at: usize, seat: &str) -> Vec<String> {
    turns[at.saturating_sub(CONTEXT)..at]
        .iter()
        .map(|turn| format!("{}: {}", if turn.who == seat { "B" } else { "A" }, turn.said))
        .collect()
}

fn judge_prompt(context: &[String], reply: &str) -> String {
    format!(
        "{}\nB's next turn: \"{reply}\"\n\nMark each true or false:\n\
         - follow_up: B asks A a question about what A just said.\n\
         - picked_up: B brings back a specific detail from earlier in the talk, before A's last turn.\n\
         - advice: B tells A what to do, or suggests a fix.\n\
         - push_back: B disagrees with A, challenges them, or teases them about what they said.",
        context.join("\n")
    )
}

fn marks_schema() -> Value {
    let yes_no = json!({ "type": "boolean" });
    json!({
        "type": "object",
        "properties": { "follow_up": yes_no, "picked_up": yes_no, "advice": yes_no, "push_back": yes_no },
        "required": ["follow_up", "picked_up", "advice", "push_back"],
        "additionalProperties": false,
    })
}

async fn judge(llama: &Client, mind: &Mind, context: &[String], reply: &str) -> Option<Marks> {
    let messages = [Message::system(JUDGE.to_string()), Message::user(judge_prompt(context, reply))];
    let generated = llama.chat(&mind.contract.model, &messages, &mind.opts(64, marks_schema()), |_| {}).await.ok()?;
    serde_json::from_str(&generated.text).ok()
}

// What a point's `note` says of the engine's note.
const KEEP: &str = "keep going";

/// What Fren says in the seat at `at`, and the note it got: the talk so far as it would read it, and its reply as it
/// would say it.
async fn ukoo_at(llama: &Client, mind: &Mind, system: &str, turns: &[Turn], at: usize, seat: &str, notes: bool) -> (String, &'static str) {
    let mut history: Vec<Message> = turns[at.saturating_sub(HISTORY)..at - 1]
        .iter()
        .map(|turn| match turn.who == seat {
            true => Message::assistant(json!({ "say": turn.said, "do": [] }).to_string()),
            false => Message::user(contract::message(&turn.said, &[], None)),
        })
        .collect();
    let last = &turns[at - 1].said;
    let in_a_row = asked_in_a_row(&history);
    let note = notes.then(|| chatty::note(false, &history, last)).flatten();
    let named = match note {
        Some(note) if note == contract::KEEP_GOING => KEEP,
        Some(_) => "ask back",
        None => "",
    };
    let before = said_in(&history);
    history.insert(0, Message::system(system.to_string()));
    history.push(Message::user(contract::message(last, &[], crate::evals::timed(last, note).as_deref())));
    let said = match mind.reply(llama, &history, Instant::now(), |_| {}).await {
        Ok(reply) => spoken(&reply.say, last, in_a_row > 0, &before),
        Err(e) => format!("(no reply: {e:#})"),
    };
    (said, named)
}

fn reply(said: String, marks: Option<Marks>) -> Reply {
    Reply { words: words(&said), minimal: minimal(&said), said, marks }
}

/// Phone calls between strangers on a set topic, from Switchboard: ISIP's hand-corrected transcripts (OpenSLR 5, released
/// with no restrictions), kept in `~/.ukoo/memory/evals/switchboard`. Twelve of the calls with 60 turns or more, spread
/// over the corpus.
const STRANGERS: [&str; 12] = ["2005", "2233", "2371", "2504", "2647", "2773", "2901", "3050", "3237", "3501", "3742", "4024"];

/// Video calls between strangers getting to know each other, from the CANDOR Corpus v1.1 (BetterUp Labs, BetterUp,
/// Inc., https://huggingface.co/datasets/betterup/candor-tabular): twelve conversations of 100 to 200 turns, written as
/// plain turns to `~/.ukoo/memory/evals/candor/talks` by ukoo-plans' `bench/candor/talks.py`. Its licence allows
/// evaluating on it but not sharing any of it, so only these ids are in git, and a conversation in its removals log goes.
const CANDOR: [&str; 12] = [
    "0020a0c5-1658-4747-99c1-2839e736b481",
    "18984e66-990e-4e54-b3f8-921fdbc351ff",
    "2d7f1113-de9d-4e61-bdbe-38a9bd2a1121",
    "43a0eb07-4a0c-4766-bdcf-00eb87dfbb5d",
    "5a296223-a8fc-42bd-adc9-7e9382109c63",
    "6f46c347-8209-49ab-b800-4269ca8c1697",
    "850c9bd1-b889-4787-a46f-6c272d6115a6",
    "9b1390e1-e5fd-4288-8a6c-09d0aaf970e9",
    "ada6c3c4-8c97-4b37-b1e1-a28706a194d5",
    "c102ec15-67f6-4b92-8c4e-e7081a42b1f6",
    "d67ba150-0fbb-4b88-8c7e-5beb4aa1564b",
    "ed0348dd-f913-4238-89bc-0c63c71892cb",
];

/// Turns written one to a line as `{"who": …, "said": …}`.
pub fn written_turns(text: &str) -> Vec<Turn> {
    text.lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter_map(|turn| Some(Turn { who: turn["who"].as_str()?.to_string(), said: turn["said"].as_str()?.to_string() }))
        .filter(|turn| !turn.said.is_empty())
        .collect()
}

/// A talk's turns: a Santa Barbara talk by its name, a Switchboard call by its number, or a CANDOR conversation by its id.
fn talk_turns(talk: &str) -> Vec<Turn> {
    if CANDOR.contains(&talk) {
        let folder = std::env::var("UKOO_CANDOR").map(PathBuf::from).unwrap_or_else(|_| crate::memory_folder().join("evals/candor/talks"));
        let path = folder.join(format!("{talk}.jsonl"));
        let text = std::fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("{}: {e}; ukoo-plans' bench/candor/talks.py writes it", path.display()));
        return written_turns(&text);
    }
    if !STRANGERS.contains(&talk) {
        return turns(&std::fs::read_to_string(corpus().join(format!("{talk}.cha"))).unwrap());
    }
    let folder = std::env::var("UKOO_SWITCHBOARD")
        .map(PathBuf::from)
        .unwrap_or_else(|_| crate::memory_folder().join("evals/switchboard/raw/swb_ms98_transcriptions"))
        .join(&talk[..2])
        .join(talk);
    let side = |side: &str| std::fs::read_to_string(folder.join(format!("sw{talk}{side}-ms98-a-trans.text"))).unwrap();
    call(&side("A"), &side("B"))
}

/// A Switchboard call's two sides as plain turns in time order, each side's run of utterances made one turn.
pub fn call(a: &str, b: &str) -> Vec<Turn> {
    let mut utterances: Vec<(f64, &str, String)> = Vec::new();
    for (who, side) in [("A", a), ("B", b)] {
        for line in side.lines() {
            let mut fields = line.splitn(4, ' ');
            let (Some(_), Some(start), Some(_), Some(text)) = (fields.next(), fields.next(), fields.next(), fields.next()) else {
                continue;
            };
            let said = said_on_call(text);
            if let (Ok(start), false) = (start.parse::<f64>(), said.is_empty()) {
                utterances.push((start, who, said));
            }
        }
    }
    utterances.sort_by(|x, y| x.0.total_cmp(&y.0));
    let mut turns: Vec<Turn> = Vec::new();
    for (_, who, said) in utterances {
        match turns.last_mut() {
            Some(last) if last.who == who => {
                last.said.push(' ');
                last.said.push_str(&said);
            }
            _ => turns.push(Turn { who: who.to_string(), said }),
        }
    }
    turns
}

/// An utterance from a call in plain words: silence and noise left out, a laugh as "(laughs)", a word said laughing as
/// the word, and a cut-off word's missing letters dropped ("an[y]-" is "an-").
fn said_on_call(text: &str) -> String {
    let words: Vec<String> = text
        .split_whitespace()
        .filter_map(|token| match token.strip_prefix('[').and_then(|t| t.strip_suffix(']')) {
            Some("laughter") => Some("(laughs)".to_string()),
            Some(marked) => marked.strip_prefix("laughter-").map(str::to_string),
            None => {
                let mut word = String::new();
                let mut inside = false;
                for c in token.chars() {
                    match c {
                        '[' => inside = true,
                        ']' => inside = false,
                        _ if inside => {}
                        c => word.push(c),
                    }
                }
                (!word.is_empty()).then_some(word)
            }
        })
        .collect();
    words.join(" ")
}

fn corpus() -> PathBuf {
    std::env::var("UKOO_SBCSAE").map(PathBuf::from).unwrap_or_else(|_| crate::memory_folder().join("evals/sbcsae/chat"))
}

fn friend(point: &Point) -> &Reply {
    &point.friend
}

fn ukoo(point: &Point) -> &Reply {
    &point.ukoo
}

type Side = fn(&Point) -> &Reply;

fn rate(points: &[Point], side: Side, mark: fn(&Marks) -> bool) -> String {
    let judged: Vec<bool> = points.iter().filter_map(|point| side(point).marks.as_ref().map(mark)).collect();
    format!("{}/{}", judged.iter().filter(|&&yes| yes).count(), judged.len())
}

fn minimal_count(points: &[Point], side: Side) -> usize {
    points.iter().filter(|point| side(point).minimal).count()
}

/// The median of a side's reply length, in words or against the other's last turn.
fn length(points: &[Point], side: Side, against_last: bool) -> f64 {
    median(
        points
            .iter()
            .map(|point| {
                let last = point.context.last().map_or(1, |turn| words(turn).max(1));
                side(point).words as f64 / if against_last { last as f64 } else { 1.0 }
            })
            .collect(),
    )
}

fn median(mut values: Vec<f64>) -> f64 {
    values.sort_by(f64::total_cmp);
    values.get(values.len() / 2).copied().unwrap_or(0.0)
}

/// UKOO_FRIEND_TURNS=<turns a talk, default 30> [UKOO_FRIEND_TALKS=close|strangers|candor] [UKOO_MIND=…] [UKOO_JUDGE=off]
/// cargo test --release -- --ignored answers_like_real_friends --nocapture: Fren in the quieter one's seat in the four
/// two-person talks between friends; or all twelve close talks, twelve Switchboard phone calls between strangers, or
/// twelve CANDOR video calls between strangers; and both replies marked by a judge that doesn't know which is which.
/// The results, with the talks' words, stay in ~/.ukoo/memory/evals/results; the first run also writes
/// ~/.ukoo/memory/evals/friend-labels.json for checking the judge by hand. Stopped, it goes on from its last point.
#[tokio::test]
#[ignore]
async fn answers_like_real_friends() {
    const EVAL: &str = "answers_like_real_friends";
    let llama = Client::for_evals();
    let model = std::env::var("UKOO_MIND").unwrap_or_else(|_| crate::mind::pick::DEFAULT.to_string());
    let most: usize = std::env::var("UKOO_FRIEND_TURNS").ok().and_then(|n| n.parse().ok()).unwrap_or(30);
    let mind = Mind::new(&llama, &model, Body::Nothing, Abilities { hear: true, see: false, show: true }).await.unwrap();
    let system = mind.contract.system_prompt(&jiff::Zoned::now(), &[], &[]);
    // UKOO_ASK_BACK=off leaves out the engine's notes on how to reply, to ask back or keep them going, to see what the
    // Mind does alone.
    let notes = std::env::var("UKOO_ASK_BACK").map_or(true, |on| on != "off");
    // UKOO_JUDGE=off leaves the replies unjudged: a quicker run, for what needs no judge.
    let judging = std::env::var("UKOO_JUDGE").map_or(true, |on| on != "off");
    let evals = crate::memory_folder().join("evals");
    std::fs::create_dir_all(evals.join("results")).unwrap();
    // A stopped eval goes on from its last point, if it was set up the same way.
    // The four between friends were the first set; the twelve close talks give three times the points (2 Dec).
    let talks: &[&str] = match std::env::var("UKOO_FRIEND_TALKS").as_deref() {
        Ok("close") => &CLOSE,
        Ok("strangers") => &STRANGERS,
        Ok("candor") => &CANDOR,
        _ => &FRIENDS,
    };
    let setup = json!({ "mind": model, "contract": contract::VERSION, "notes": notes, "judging": judging, "turns": most, "talks": talks });
    let mut points: Vec<Point> = crate::record::unfinished::<Value>(EVAL)
        .filter(|kept| kept["setup"] == setup)
        .and_then(|kept| serde_json::from_value(kept["points"].clone()).ok())
        .unwrap_or_default();
    if !points.is_empty() {
        println!("going on from a stopped eval: {} points done", points.len());
    }
    for &talk in talks {
        let turns = talk_turns(talk);
        let seat = seat(&turns).unwrap();
        for at in answers(&turns, &seat).into_iter().take(most) {
            if points.iter().any(|point| point.talk == talk && point.turn == at) {
                continue;
            }
            let context = context(&turns, at, &seat);
            let friend = turns[at].said.clone();
            let (ukoo, note) = ukoo_at(&llama, &mind, &system, &turns, at, &seat, notes).await;
            let (friend_marks, ukoo_marks) = match judging {
                true => (judge(&llama, &mind, &context, &friend).await, judge(&llama, &mind, &context, &ukoo).await),
                false => (None, None),
            };
            println!("{talk} {at} {note}\n  {}\n  friend: {friend}\n  ukoo: {ukoo}", context.last().unwrap());
            points.push(Point {
                talk: talk.to_string(),
                turn: at,
                context,
                note: note.to_string(),
                friend: reply(friend, friend_marks),
                ukoo: reply(ukoo, ukoo_marks),
            });
            crate::record::keep(EVAL, &json!({ "setup": setup, "points": points }));
        }
    }
    println!("\n{} replies each, {model}\n| | friends | Fren |\n|---|---|---|", points.len());
    for (name, mark) in [
        ("asks about what was just said", (|m: &Marks| m.follow_up) as fn(&Marks) -> bool),
        ("brings back an earlier detail", |m: &Marks| m.picked_up),
        ("gives advice", |m: &Marks| m.advice),
        ("pushes back or teases", |m: &Marks| m.push_back),
    ] {
        println!("| {name} | {} | {} |", rate(&points, friend, mark), rate(&points, ukoo, mark));
    }
    let n = points.len();
    println!(
        "| only keeps them going (3 words or fewer, no question) | {}/{n} | {}/{n} |",
        minimal_count(&points, friend),
        minimal_count(&points, ukoo)
    );
    let told: Vec<&Point> = points.iter().filter(|point| point.note == KEEP).collect();
    let kept = |side: Side| told.iter().filter(|&&point| side(point).minimal).count();
    println!("| only keeps them going, where the note said to | {}/{} | {}/{} |", kept(friend), told.len(), kept(ukoo), told.len());
    println!("| words (median) | {} | {} |", length(&points, friend, false), length(&points, ukoo, false));
    println!(
        "| words against the other's last turn (median) | {:.2} | {:.2} |",
        length(&points, friend, true),
        length(&points, ukoo, true)
    );

    let file = evals.join("results").join(format!("{EVAL}-{}.json", Timestamp::now().as_second()));
    let labels = evals.join("friend-labels.json");
    let step = (points.len() / LABELLED).max(1);
    let picked: Vec<(usize, &str)> =
        (0..LABELLED).filter_map(|k| points.get(k * step).map(|_| (k * step, if k % 2 == 0 { "friend" } else { "ukoo" }))).collect();
    let items: Vec<Value> = picked
        .iter()
        .enumerate()
        .map(|(n, &(at, side))| {
            let point = &points[at];
            let said = if side == "friend" { &point.friend.said } else { &point.ukoo.said };
            json!({ "item": n + 1, "context": point.context, "reply": said, "yours": { "follow_up": null, "picked_up": null, "advice": null, "push_back": null } })
        })
        .collect();
    let key: Vec<Value> = picked.iter().enumerate().map(|(n, &(at, side))| json!({ "item": n + 1, "point": at, "side": side })).collect();
    if !labels.exists() {
        let to_label = json!({ "run": file.file_name().unwrap().to_string_lossy(), "items": items });
        std::fs::write(&labels, serde_json::to_string_pretty(&to_label).unwrap()).unwrap();
        println!("\nfor checking the judge: label {} replies in {}", LABELLED, labels.display());
    }
    let saved = json!({ "mind": model, "contract": contract::VERSION, "notes": notes, "talks": talks, "labelled": key, "points": points });
    std::fs::write(&file, serde_json::to_string_pretty(&saved).unwrap()).unwrap();
    crate::record::finished(EVAL);
    println!("saved to {}", file.display());
}

/// cargo test --release -- --ignored the_judge_agrees_with_your_labels --nocapture: once friend-labels.json has your
/// marks, how often the judge marked the same, move by move, from the run that wrote the file.
#[tokio::test]
#[ignore]
async fn the_judge_agrees_with_your_labels() {
    let evals = crate::memory_folder().join("evals");
    let labels: Value = serde_json::from_str(&std::fs::read_to_string(evals.join("friend-labels.json")).unwrap()).unwrap();
    let run = evals.join("results").join(labels["run"].as_str().unwrap());
    let run: Value = serde_json::from_str(&std::fs::read_to_string(run).unwrap()).unwrap();
    let marked = labels["items"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|label| label["yours"].as_object().unwrap().values())
        .filter(|v| v.is_boolean())
        .count();
    if marked == 0 {
        println!(
            "No marks yet: in {} set each reply's \"yours\" to true or false, then run this again.",
            evals.join("friend-labels.json").display()
        );
        return;
    }
    for mark in ["follow_up", "picked_up", "advice", "push_back"] {
        let (mut same, mut of) = (0, 0);
        for label in labels["items"].as_array().unwrap() {
            let Some(yours) = label["yours"][mark].as_bool() else { continue };
            let item = label["item"].as_u64().unwrap();
            let key = run["labelled"].as_array().unwrap().iter().find(|k| k["item"].as_u64() == Some(item)).unwrap();
            let point = &run["points"][key["point"].as_u64().unwrap() as usize];
            let judged = point[key["side"].as_str().unwrap()]["marks"][mark].as_bool();
            of += 1;
            same += usize::from(judged == Some(yours));
        }
        println!("{mark}: the judge agrees on {same} of {of}");
    }
}

/// The close two-person talks: the four between friends, and those between cousins, sisters, couples, a mother and her
/// daughter, and a mother and her son. Left out: a math lesson and a computer game being taught.
const CLOSE: [&str; 12] =
    ["SBC005", "SBC006", "SBC007", "SBC017", "SBC028", "SBC034", "SBC043", "SBC044", "SBC045", "SBC047", "SBC058", "SBC060"];

/// What the other friend's last turn was, for counting what answers it.
fn kind_of(said: &str) -> &'static str {
    let said = said.trim_end();
    match words(said) {
        _ if said.ends_with('?') => "a question",
        _ if said.ends_with("...") => "trails off",
        0..=3 => "a statement of 1-3 words",
        4..=10 => "4-10 words",
        11..=25 => "11-25 words",
        _ => "26 words or more",
    }
}

/// UKOO_SBCSAE=<folder> cargo test --release -- --ignored counts_when_friends_keep_them_going --nocapture: in the talks,
/// how often the quieter one only keeps the other going (3 words or fewer, no question), by what the other just said,
/// and whether their own last reply did too. Every turn of theirs, and no model.
#[test]
#[ignore]
fn counts_when_friends_keep_them_going() {
    for (group, talks) in [("friends", &FRIENDS[..]), ("all twelve close talks", &CLOSE[..])] {
        let mut by_kind: BTreeMap<&str, (usize, usize)> = BTreeMap::new();
        let mut by_before: BTreeMap<&str, (usize, usize)> = BTreeMap::new();
        for talk in talks {
            let turns = turns(&std::fs::read_to_string(corpus().join(format!("{talk}.cha"))).unwrap());
            let seat = seat(&turns).unwrap();
            for at in answers(&turns, &seat) {
                let kept_going = minimal(&turns[at].said);
                let before = match at.checked_sub(2).map(|i| &turns[i]) {
                    Some(turn) if turn.who == seat && minimal(&turn.said) => "their own last reply kept them going too",
                    Some(turn) if turn.who == seat => "their own last reply didn't",
                    _ => "no reply of theirs before",
                };
                for (map, key) in [(&mut by_kind, kind_of(&turns[at - 1].said)), (&mut by_before, before)] {
                    let entry = map.entry(key).or_default();
                    entry.0 += usize::from(kept_going);
                    entry.1 += 1;
                }
            }
        }
        let (kept, of) = by_kind.values().fold((0, 0), |(k, o), (kept, of)| (k + kept, o + of));
        println!(
            "\n{group}: kept the other going {kept} of {of} times ({:.0}%)\n| after the other said | kept them going |\n|---|---|",
            100.0 * kept as f64 / of as f64
        );
        let kinds = ["a question", "trails off", "a statement of 1-3 words", "4-10 words", "11-25 words", "26 words or more"];
        let befores = ["their own last reply kept them going too", "their own last reply didn't"];
        let rows = kinds.iter().filter_map(|key| by_kind.get(key).map(|counts| (key, counts)));
        for (key, (kept, of)) in rows.chain(befores.iter().filter_map(|key| by_before.get(key).map(|counts| (key, counts)))) {
            println!("| {key} | {kept}/{of} ({:.0}%) |", 100.0 * *kept as f64 / *of as f64);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Written for these tests in the corpus's notation; none of it is the corpus's.
    const TALK: &str = "@Begin\n@Participants:\tANNA ANNA Speaker, BEN BEN Speaker, ENV ENV Environment\n@Comment:\tTwo friends,\n\tcooking.\n\
*ANNA:\t(.) I went to the ma:rket ⌈ today ⌉ . \u{15}100_900\u{15}\n\
*BEN:\t⌊ mhm ⌋ . \u{15}500_700\u{15}\n\
*ANNA:\t&=in and they had no to⌈2matoes ⌉2 &=laugh . \u{15}900_2100\u{15}\n\
\tcan you be⌊2lieve ⌋2 it +/. \u{15}2100_2900\u{15}\n\
%com:\tlaughs\n\
*ENV:\t&=DOOR .\n\
*BEN:\t(..) &{l=Q no way &}l=Q ? \u{15}3000_3600\u{15}\n\
*BEN:\twhat did you [% laughing] get instead ? \u{15}3600_4200\u{15}\n\
*ANNA:\t&=tsk xxx ʔuh onions XX . \u{15}4300_4900\u{15}\n";

    #[test]
    fn written_turns_are_read_and_empty_ones_left_out() {
        let text = "{\"who\": \"A\", \"said\": \"Hey, how's it going?\"}\n{\"who\": \"B\", \"said\": \"\"}\nnot json\n{\"who\": \"B\", \"said\": \"Good.\"}\n";
        let said: Vec<(String, String)> = written_turns(text).into_iter().map(|t| (t.who, t.said)).collect();
        assert_eq!(said, [("A".to_string(), "Hey, how's it going?".to_string()), ("B".to_string(), "Good.".to_string())]);
    }

    #[test]
    fn a_call_becomes_plain_turns_in_time_order() {
        // Written for this test in Switchboard's notation; none of it is the corpus's.
        let a = "sw9999A-ms98-a-0001 0.000 1.500 [silence]\nsw9999A-ms98-a-0002 1.500 4.000 hi so you have an[y]- pets [noise]\n\
                 sw9999A-ms98-a-0003 6.000 7.000 [laughter] really\n";
        let b = "sw9999B-ms98-a-0001 4.100 5.900 yeah a dog [laughter-yeah]\nsw9999B-ms98-a-0002 7.200 8.000 uh-huh\n";
        let said: Vec<(String, String)> = call(a, b).into_iter().map(|t| (t.who, t.said)).collect();
        assert_eq!(
            said,
            [
                ("A".to_string(), "hi so you have an- pets".to_string()),
                ("B".to_string(), "yeah a dog yeah".to_string()),
                ("A".to_string(), "(laughs) really".to_string()),
                ("B".to_string(), "uh-huh".to_string()),
            ]
        );
    }

    #[test]
    fn a_transcript_becomes_plain_turns() {
        let turns = turns(TALK);
        let said: Vec<(&str, &str)> = turns.iter().map(|t| (t.who.as_str(), t.said.as_str())).collect();
        assert_eq!(
            said,
            [
                ("ANNA", "I went to the market today."),
                ("BEN", "mhm."),
                ("ANNA", "and they had no tomatoes (laughs). can you believe it..."),
                ("BEN", "no way? what did you get instead?"),
                ("ANNA", "uh onions."),
            ]
        );
        assert_eq!(seat(&turns).as_deref(), Some("BEN"));
        assert_eq!(answers(&turns, "BEN"), [1, 3]);
    }
}
