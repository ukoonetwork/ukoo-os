//! Training examples for the next UFren (ukoo-plans UFREN-0.2.md), written through the engine itself so what the student
//! learns from is what Fren really sends: a situation's talk played through Fren's own turns with the teacher as its
//! Mind, then the last line answered under a note naming the right choice, kept only when the engine's checks pass. The
//! note is left out of the example. A second job moves UFren 0.1's examples onto today's prompt.

use std::collections::HashSet;
use std::io::Write;
use std::path::PathBuf;
use std::time::Instant;

use jiff::Zoned;
use serde::Deserialize;
use serde_json::{Value, json};
use ukoo_core::Message;
use ukoo_core::contract::{Abilities, Body, Contract, REPLY_IN, message};
use ukoo_core::skills::Skill;

use crate::body::guardian::{self, Claim};
use crate::body::show::Lookups;
use crate::memory::store::Store;
use crate::mind::llama::Client;
use crate::mind::{Mind, chose};
use crate::talk::chat::{Parts, Said, Seen};
use crate::talk::reply::take_turn;
use crate::talk::screen::Screen;
use crate::talk::trace::Trace;

/// The teacher: Apache-2.0, so what it writes is ours to train on.
const TEACHER: &str = "qwen3:14b";
const TRIES: usize = 3;
const NOT_FOUND: &str = "I couldn't find";

/// One line to answer, after a talk of the person's lines; `want` as the skill-choice evals write it.
#[derive(Deserialize)]
struct Situation {
    id: String,
    part: String,
    #[serde(default)]
    talk: Vec<String>,
    said: String,
    want: String,
}

/// The note that tells the teacher the right choice, in words a reply can follow.
fn hint(want: &str) -> String {
    let first = want.split('|').next().unwrap_or_default();
    let skill = match first.split_once(' ') {
        _ if first.is_empty() => "no skill".to_string(),
        Some(("show", kind)) => format!("a \"show\" skill of kind \"{kind}\""),
        Some(("rule", lasts)) => format!("a \"rule\" skill that lasts \"{lasts}\""),
        Some((name, value)) => format!("a \"{name}\" skill with \"{value}\""),
        None if first == "sketch" => "a \"sketch\" skill of ideas from this talk".to_string(),
        None => format!("a \"{first}\" skill"),
    };
    format!("Engine note, for this reply only: \"do\" should have {skill}, and \"say\" should match what \"do\" does.")
}

/// Why a reply isn't worth learning from, or none: the wrong choice, a broken reply, or one the engine would correct.
fn faulted(mind: &Mind, want: &str, reply: &crate::mind::Reply) -> Option<String> {
    if let Some(problem) = &reply.problem {
        return Some(format!("broke: {problem}"));
    }
    let did: Vec<String> = reply.actions.iter().map(ToString::to_string).collect();
    if !chose(want, &did) {
        return Some(format!("chose {did:?}"));
    }
    // The engine adds these words after a show that wasn't found; a reply copying them from the history would teach it.
    if reply.say.contains(NOT_FOUND) {
        return Some("copied the engine's not-found line".into());
    }
    let shows = reply.actions.iter().any(|skill| matches!(skill, Skill::Show { .. }));
    if shows && reply.say.to_lowercase().contains("sketch") {
        return Some("says sketch, shows a picture".into());
    }
    if no_live_access(&reply.say) {
        return Some("says it has no live access".into());
    }
    if repeats(&reply.say) {
        return Some("repeats itself".into());
    }
    let offered = mind.contract.offered();
    let checked = [Claim::Showing, Claim::LookingUp];
    if let Some(claim) = guardian::unkept(&reply.say, &reply.actions, &mind.contract.places(), &checked) {
        return Some(format!("unkept {claim:?}"));
    }
    guardian::misstates(&reply.say, &offered).map(|misstated| format!("misstated {misstated:?}"))
}

/// What the student is sent with no body and the face page on, with or without the camera.
fn student(see: bool) -> Contract {
    Contract { model: crate::mind::pick::DEFAULT.to_string(), body: Body::Nothing, can: Abilities { hear: true, see, show: true } }
}

/// Whether the words say Fren can't reach what's live, which it can with a lookup on offer.
fn no_live_access(say: &str) -> bool {
    let say = say.to_lowercase();
    ["real-time", "real time", "access to the internet", "access to current", "can't browse", "cannot browse", "up-to-date information"]
        .iter()
        .any(|words| say.contains(words))
}

/// Whether some four words come three times or more: ufren-4b-v7 looped twice until it ran out of tokens.
fn repeats(say: &str) -> bool {
    let words: Vec<String> = say.split_whitespace().map(str::to_lowercase).collect();
    let mut seen = std::collections::HashMap::<&[String], usize>::new();
    words.windows(4).any(|four| {
        let count = seen.entry(four).or_default();
        *count += 1;
        *count >= 3
    })
}

fn path(var: &str) -> PathBuf {
    PathBuf::from(std::env::var(var).unwrap_or_else(|_| panic!("{var} names the file")))
}

/// The ids already written to `out`, so a stopped run goes on where it stopped.
fn written(out: &PathBuf) -> HashSet<String> {
    std::fs::read_to_string(out)
        .unwrap_or_default()
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok()?["id"].as_str().map(String::from))
        .collect()
}

fn append(out: &PathBuf, example: &Value) {
    let mut file = std::fs::OpenOptions::new().create(true).append(true).open(out).unwrap();
    writeln!(file, "{example}").unwrap();
}

/// UKOO_SITUATIONS=<jsonl> UKOO_EXAMPLES=<jsonl> [UKOO_TEACHER=qwen3:14b] cargo test --release -- --ignored
/// writes_examples --nocapture: each situation's talk through Fren's turns with lookups offline (so maps and pictures
/// fail, as the histories should show), then its line answered under the hint, up to 3 tries. Kept examples are
/// appended with their id; the rest are counted by why.
#[tokio::test]
#[ignore]
async fn writes_examples() {
    let llama = Client::for_evals();
    let teacher = std::env::var("UKOO_TEACHER").unwrap_or_else(|_| TEACHER.to_string());
    let mind = Mind::new(&llama, &teacher, Body::Nothing, Abilities { hear: true, see: false, show: true }).await.unwrap();
    let lookups = Lookups::unreachable().unwrap();
    let screen = Screen::new(None, false);
    let out = path("UKOO_EXAMPLES");
    let done = written(&out);
    let situations: Vec<Situation> = std::fs::read_to_string(path("UKOO_SITUATIONS"))
        .unwrap()
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| serde_json::from_str(line).unwrap_or_else(|e| panic!("{e}: {line}")))
        .collect();
    let (mut kept, mut dropped) = (0, std::collections::BTreeMap::<String, usize>::new());
    let started = Instant::now();
    for situation in situations.iter().filter(|situation| !done.contains(&situation.id)) {
        let folder = std::env::temp_dir().join(format!("ukoo-examples-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let db = folder.join("memory.sqlite");
        let (store, trace) = (Store::open(&db).unwrap(), Trace::start(&db, false));
        let parts = Parts {
            store: &store,
            llama: &llama,
            mind: &mind,
            rover: None,
            eyes: None,
            lookups: &lookups,
            mouth: None,
            room: None,
            embedder: "embeddinggemma",
            screen: &screen,
            trace: &trace,
        };
        let mut seen = Seen::default();
        for line in &situation.talk {
            take_turn(parts, &mut seen, &Said::typed(line.clone(), true), None, false).await.unwrap();
        }
        std::fs::remove_dir_all(&folder).ok();
        let system = Message::system(mind.contract.system_prompt(&Zoned::now(), &[], &[]));
        let asked = Message::user(message(&situation.said, &[], None));
        let mut hinted = vec![system.clone()];
        hinted.extend(seen.messages.iter().cloned());
        hinted.push(Message::user(message(&situation.said, &[], Some(&hint(&situation.want)))));
        let mut why = String::new();
        for _ in 0..TRIES {
            let reply = mind.reply(&llama, &hinted, Instant::now(), |_| {}).await.unwrap();
            match faulted(&mind, &situation.want, &reply) {
                Some(fault) => why = fault,
                None => {
                    let mut messages = vec![system.clone()];
                    messages.extend(seen.messages.iter().cloned());
                    messages.push(asked.clone());
                    messages.push(Message::assistant(json!({ "say": reply.say, "do": reply.actions }).to_string()));
                    let example = json!({ "id": situation.id, "part": situation.part, "teacher": teacher, "messages": messages });
                    append(&out, &example);
                    why.clear();
                    break;
                }
            }
        }
        if why.is_empty() {
            kept += 1;
            println!("kept {}", situation.id);
        } else {
            println!("dropped {} ({why}): {:?}", situation.id, situation.said);
            *dropped.entry(why.split(':').next().unwrap_or_default().to_string()).or_default() += 1;
        }
    }
    println!("kept {kept}, dropped {dropped:?}, in {:.0} s", started.elapsed().as_secs_f64());
}

/// UKOO_V6=<data-v6 jsonl> UKOO_EXAMPLES=<jsonl> cargo test --release -- --ignored moves_v6_examples --nocapture: UFren
/// 0.1's examples under today's system prompt (with the camera's lines where they had them), their "action" key now
/// "skill", each reply read by today's parser and kept only when the engine's checks still pass.
#[tokio::test]
#[ignore]
async fn moves_v6_examples() {
    let out = path("UKOO_EXAMPLES");
    let done = written(&out);
    let prompt = |see: bool| {
        let contract = student(see);
        Message::system(contract.system_prompt(&Zoned::now(), &[], &[]))
    };
    let (sighted, blind) = (prompt(true), prompt(false));
    let (mut kept, mut dropped) = (0, 0);
    for (at, line) in std::fs::read_to_string(path("UKOO_V6")).unwrap().lines().enumerate() {
        let id = format!("v6-{at}");
        if done.contains(&id) {
            continue;
        }
        let old: Value = serde_json::from_str(line).unwrap();
        let messages = old["messages"].as_array().unwrap();
        let sees = messages[0]["content"].as_str().unwrap_or_default().contains("Camera:");
        let said = messages[1]["content"].as_str().unwrap_or_default();
        let said = said.trim_end().strip_suffix(REPLY_IN).unwrap_or(said).trim_end();
        let raw = messages[2]["content"].as_str().unwrap_or_default().replace("\"action\":", "\"skill\":");
        let system = if sees { &sighted } else { &blind };
        let contract = student(sees);
        let Ok(reply) = ukoo_core::skills::parse(&raw, &contract.places()) else {
            dropped += 1;
            continue;
        };
        let checked = [Claim::Showing, Claim::LookingUp];
        // From before the lookup skill: a question the engine's own phrases would look up, answered from memory, taught
        // ufren-4b-v7 to skip lookups (87/105 against 0.1's 101).
        let looks_up = reply.actions.iter().any(|skill| matches!(skill, Skill::Lookup { .. }));
        if guardian::unkept(&reply.say, &reply.actions, &contract.places(), &checked).is_some()
            || guardian::misstates(&reply.say, &contract.offered()).is_some()
            || (!looks_up && (ukoo_core::lookup::asked(said).is_some() || ukoo_core::lookup::asks_to_look(said)))
            || no_live_access(&reply.say)
            || repeats(&reply.say)
        {
            dropped += 1;
            continue;
        }
        let messages = vec![
            system.clone(),
            Message::user(message(said, &[], None)),
            Message::assistant(json!({ "say": reply.say, "do": reply.actions }).to_string()),
        ];
        append(&out, &json!({ "id": id, "part": "v6", "teacher": "qwen3:14b", "messages": messages }));
        kept += 1;
    }
    println!("kept {kept}, dropped {dropped}");
}

#[test]
fn loops_and_denials_of_live_access_are_caught() {
    assert!(repeats("I be the best of the best, and I be the best of the best, and I be the best of the best"));
    assert!(!repeats("Why did the scarecrow get a job? Because he was outstanding in his field."));
    assert!(no_live_access("I don't have access to real-time sports updates."));
    assert!(!no_live_access("Perseverance is exploring the Jezero Crater."));
}

#[test]
fn the_hint_names_the_choice() {
    assert!(hint("show map").contains("\"show\" skill of kind \"map\""));
    assert!(hint("show image|sketch").contains("kind \"image\""));
    assert!(hint("sketch").contains("ideas from this talk"));
    assert!(hint("").contains("no skill"));
    assert!(hint("rule today").contains("lasts \"today\""));
}
