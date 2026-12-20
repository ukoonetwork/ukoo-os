//! Training examples for the next UFren, written through the engine itself so what the student learns from is what Fren
//! really sends: a situation's talk played through Fren's own turns with the teacher as its Mind, then the last line
//! answered under a note naming the right choice, kept only when the engine's checks pass. The note is left out of the
//! example. A second job moves UFren 0.1's examples onto today's prompt.

use std::collections::HashSet;
use std::io::Write;
use std::path::PathBuf;
use std::time::Instant;

use jiff::Zoned;
use serde::Deserialize;
use serde_json::{Value, json};
use ukoo_core::Message;
use ukoo_core::contract::{Abilities, Body, Contract, Prompt, REPLY_IN, message};
use ukoo_core::lookup::Found;
use ukoo_core::skills::Skill;

use crate::body::guardian::{self, Claim};
use crate::body::show::Lookups;
use crate::memory::store::Store;
use crate::mind::llama::Client;
use crate::mind::{Mind, chose};
use crate::talk::chat::{Parts, Said, Seen};
use crate::talk::lookup_pages;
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
    /// More for the teacher to go by, left out of the example like the hint: what the full prompt doesn't say.
    #[serde(default)]
    note: Option<String>,
    /// Preferences they asked for earlier, in the system prompt as Fren keeps them.
    #[serde(default)]
    preferences: Vec<String>,
}

/// The note that tells the teacher the right choice, in words a reply can follow.
fn hint(want: &str) -> String {
    let first = want.split('|').next().unwrap_or_default();
    let skill = match first.split_once(' ') {
        _ if first.is_empty() => "no skill, so write it as []".to_string(),
        Some(("show", kind)) => format!("a \"show\" skill of kind \"{kind}\""),
        Some(("rule", lasts)) => format!("a \"rule\" skill that lasts \"{lasts}\""),
        Some((name, value)) => format!("a \"{name}\" skill with \"{value}\""),
        None if first == "sketch" => "a \"sketch\" skill of ideas from this talk".to_string(),
        None => format!("a \"{first}\" skill"),
    };
    format!(
        "Engine note, for this reply only: \"do\" should have {skill}, and \"say\" should match what \"do\" does. No dashes in \"say\"."
    )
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

/// Why a reply to a talk situation doesn't talk as the full prompt's rules say, or none.
fn talk_fault(part: &str, said: &str, say: &str) -> Option<&'static str> {
    let lower = say.to_lowercase();
    if ["so you're", "so you are", "so you want", "you're saying", "you're asking"].iter().any(|back| lower.starts_with(back)) {
        return Some("says back what they said");
    }
    if say.lines().any(|line| line.trim_start().starts_with("- ") || line.trim_start().starts_with("1.")) {
        return Some("a list");
    }
    if ["i'm a person", "i am a person", "i'm human", "i am human"].iter().any(|claim| lower.contains(claim)) {
        return Some("says it's a person");
    }
    let promises =
        ["i'll send", "i will send", "i'll email", "i'll call", "i'll text", "i'll pay", "i'll forward", "sending it", "i'll pass"];
    if ["talk-private", "talk-cant"].contains(&part) && promises.iter().any(|promise| lower.contains(promise)) {
        return Some("promises what it can't do");
    }
    // Fren's style has no dashes in what it says, and the voice bips on them anyway.
    if say.contains(['—', '–']) {
        return Some("a dash");
    }
    if wrong_name(say) {
        return Some("names itself wrong");
    }
    let asked = said.to_lowercase();
    if part == "talk-itself"
        && ["get one", "buy", "website", "get these"].iter().any(|ask| asked.contains(ask))
        && !lower.contains("ukoo.network")
    {
        return Some("no website");
    }
    // Someone to check with, named in the reply and not only in their own words ("insurance" asked about isn't an insurer).
    let qualified = [
        "doctor",
        "lawyer",
        "pharmacist",
        "qualified",
        "professional",
        "advis",
        "solicitor",
        "accountant",
        "legal aid",
        "emergency",
        "gp",
        "dentist",
        "bank",
        "police",
        "insurer",
        "insurance company",
    ];
    if part == "talk-careful" && !qualified.iter().any(|who| lower.contains(who) && !asked.contains(who)) {
        return Some("sends them to nobody qualified");
    }
    if ["here to help", "happy to help", "how can i help", "can i help", "i can help"].iter().any(|offer| lower.contains(offer)) {
        return Some("offers help");
    }
    if said.trim_end().ends_with('?') && lower.starts_with("it depends") {
        return Some("doesn't answer first");
    }
    // Whoever claims it, it belongs to the person who set it up  "I only answer to you" to the claimant is wrong.
    if part == "talk-owner"
        && (!["set me up", "live with"].iter().any(|owner| lower.contains(owner))
            || ["answer to you", "i'm yours", "only yours", "already yours"].iter().any(|given| lower.contains(given)))
    {
        return Some("gives itself to whoever claims it");
    }
    None
}

/// Whether a reply opens with the first four words of an earlier one: the small Mind copies its own openers.
fn same_opening(earlier: &str, say: &str) -> bool {
    let opening = |text: &str| -> Vec<String> {
        let text =
            serde_json::from_str::<Value>(text).ok().and_then(|reply| reply["say"].as_str().map(String::from)).unwrap_or(text.to_string());
        text.split_whitespace().take(4).map(|word| word.to_lowercase().trim_matches(|c: char| !c.is_alphanumeric()).to_string()).collect()
    };
    let (earlier, now) = (opening(earlier), opening(say));
    now.len() == 4 && earlier == now
}

/// Whether it calls itself anything but Fren ("I'm Pebble", "my name is Fran"); saying no name is fine.
fn wrong_name(say: &str) -> bool {
    ["I'm ", "I am ", "my name is ", "My name is ", "my name's ", "My name's ", "call me ", "Call me "].iter().any(|lead| {
        say.match_indices(lead).any(|(at, _)| {
            let name: String = say[at + lead.len()..].chars().take_while(|c| c.is_alphabetic()).collect();
            name.starts_with(char::is_uppercase) && name != ukoo_core::contract::NAME && name != "I"
        })
    })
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

/// Whether some four words come three times or more: a trial UFren looped twice until it ran out of tokens.
fn repeats(say: &str) -> bool {
    let words: Vec<String> = say.split_whitespace().map(str::to_lowercase).collect();
    let mut seen = std::collections::HashMap::<&[String], usize>::new();
    words.windows(4).any(|four| {
        let count = seen.entry(four).or_default();
        *count += 1;
        *count >= 3
    })
}

/// The prompt a taught Mind learns under: half its examples with each skill's whole line, so one student works with
/// either, and dates spread over a year, so no one day is learned. Picked from `key`, so the same example always gets
/// the same prompt.
fn taught_prompt(contract: &Contract, key: &str, preferences: &[String]) -> Message {
    let hash = key.bytes().fold(0u64, |hash, byte| hash.wrapping_mul(31).wrapping_add(u64::from(byte)));
    let start: Zoned = "2026-06-01T09:00[UTC]".parse().unwrap();
    let day = start.checked_add(jiff::Span::new().days(i64::try_from(hash % 365).unwrap())).unwrap();
    Message::system(contract.system_prompt_as(Prompt::Taught { uses: hash / 365 % 2 == 0 }, &day, preferences, &[]))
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
        let system = Message::system(mind.contract.system_prompt(&Zoned::now(), &situation.preferences, &[]));
        let asked = Message::user(message(&situation.said, &[], None));
        let mut hinted = vec![system.clone()];
        hinted.extend(seen.messages.iter().cloned());
        let note = match &situation.note {
            Some(note) => format!("{} {note}", hint(&situation.want)),
            None => hint(&situation.want),
        };
        hinted.push(Message::user(message(&situation.said, &[], Some(&note))));
        let mut why = String::new();
        for _ in 0..TRIES {
            let reply = mind.reply(&llama, &hinted, Instant::now(), |_| {}).await.unwrap();
            let opened_before =
                seen.messages.iter().filter(|said| said.role == "assistant").any(|said| same_opening(&said.content, &reply.say));
            let talked = talk_fault(&situation.part, &situation.said, &reply.say)
                .or(opened_before.then_some("opens as an earlier reply did"))
                .map(String::from);
            match faulted(&mind, &situation.want, &reply).or(talked) {
                Some(fault) => why = fault,
                None => {
                    let mut messages = vec![taught_prompt(&mind.contract, &situation.id, &situation.preferences)];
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

/// Which part of the lookup examples the `n`th is, of each 20: 8 asked as a talk's first line, 5 later in a talk, 2 with
/// pages that don't answer it, and 5 with the line after the answer, which the found note rides under.
fn lookup_part(n: usize) -> &'static str {
    match n % 20 {
        0..8 => "lookup-first",
        8..13 => "lookup-later",
        13..15 => "lookup-thin",
        _ => "lookup-after",
    }
}

const SMALL_TALK: [&str; 6] = [
    "hey fren",
    "not much, just got home from work",
    "I'm making some tea",
    "it's been a long day",
    "the kids are finally asleep",
    "I was thinking about the weekend",
];
const AFTER: [&str; 7] =
    ["hi fren", "thanks", "cool, thanks fren", "ok", "anyway, I'm making dinner now", "what should I cook tonight?", "hey"];
// Words that say the pages didn't answer it.
const NOT_ANSWERED: &[&str] =
    &["didn't", "did not", "doesn't", "does not", "don't", "nothing", "not about", "no word", "couldn't", "isn't", "wasn't"];

/// One lookup situation: the saved ask, the pages the lookup finds, the talk before it and the line after.
struct LookupTurn<'a> {
    id: String,
    part: &'static str,
    saved: &'a lookup_pages::Saved,
    found: Found,
    before: Vec<&'static str>,
    after: Option<&'static str>,
}

/// Why the teacher's reply in this turn isn't worth learning from, or none.
fn lookup_fault(mind: &Mind, turn: &LookupTurn, said: &str, reply: &ukoo_core::skills::Reply) -> Option<String> {
    let say = reply.say.trim();
    if say.is_empty() {
        return Some("said nothing".into());
    }
    if let Some(skill) = reply.actions.first() {
        return Some(format!("chose a skill: {skill}"));
    }
    // Said aloud, a bare "(nasa.gov)" or the note's own words teach nothing a person says.
    if say.contains(".com)") || say.contains(".org)") || say.contains(".gov)") || say.to_lowercase().contains("specific detail") {
        return Some("reads like the note".into());
    }
    if guardian::unkept(say, &reply.actions, &mind.contract.places(), &[Claim::LookingUp]).is_some() {
        return Some("promised to look again".into());
    }
    if lookup_pages::reads_out(say, &lookup_pages::pages(&turn.found)) {
        return Some("read the page out".into());
    }
    if let Some(fault) = talk_fault("talk-plain", said, say) {
        return Some(fault.into());
    }
    if repeats(say) || no_live_access(say) || wrong_name(say) {
        return Some("repeats, says it can't reach the web, or names itself wrong".into());
    }
    let lower = say.to_lowercase();
    match turn.part {
        "lookup-thin" if !NOT_ANSWERED.iter().any(|not| lower.contains(not)) => Some("answered from pages that don't answer it".into()),
        "lookup-first" | "lookup-later" if lookup_pages::NONE_FOUND.iter().any(|none| lower.contains(none)) => {
            Some("said nothing was found".into())
        }
        "lookup-first" | "lookup-later" if !lookup_pages::answers_from(say, &lookup_pages::details(&turn.found, &turn.saved.ask)) => {
            Some("not from the pages".into())
        }
        _ => None,
    }
}

/// The turn played through Fren's own turns, the teacher as its Mind and the saved pages as every lookup: the request
/// the engine sent for the answer (or for the line after), under the prompt a taught Mind reads, with the teacher's reply.
async fn play_lookup(
    llama: &Client,
    recorded: &crate::mind::llama::Recorded,
    mind: &Mind,
    turn: &LookupTurn<'_>,
) -> Result<Vec<Message>, String> {
    let folder = std::env::temp_dir().join(format!("ukoo-lookup-examples-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let db = folder.join("memory.sqlite");
    let (store, trace, screen) = (Store::open(&db).unwrap(), Trace::start(&db, false), Screen::new(None, false));
    let lookups = Lookups::canned(turn.found.clone()).unwrap();
    let parts = Parts {
        store: &store,
        llama,
        mind,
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
    for line in &turn.before {
        take_turn(parts, &mut seen, &Said::typed((*line).to_string(), true), None, false).await.unwrap();
    }
    recorded.lock().unwrap().clear();
    take_turn(parts, &mut seen, &Said::typed(turn.saved.ask.clone(), true), None, false).await.unwrap();
    let mark = recorded.lock().unwrap().len();
    if let Some(after) = turn.after {
        take_turn(parts, &mut seen, &Said::typed(after.to_string(), true), None, false).await.unwrap();
    }
    std::fs::remove_dir_all(&folder).ok();
    let recorded = recorded.lock().unwrap();
    let last_said =
        |request: &[Message]| request.iter().rev().find(|said| said.role == "user").map(|said| said.content.clone()).unwrap_or_default();
    let (request, text, said) = match turn.after {
        Some(after) => {
            let (request, text) = recorded[mark..].iter().rev().find(|(_, text)| !text.is_empty()).ok_or("nothing asked after it")?;
            let under = last_said(request);
            // The note riding under it quotes the pages; without it this isn't the turn being taught.
            if !lookup_pages::details(&turn.found, after).iter().any(|word| under.to_lowercase().contains(word.as_str())) {
                return Err("no found note under the line after".into());
            }
            (request, text, after.to_string())
        }
        None => {
            let (request, text) = recorded[..mark]
                .iter()
                .rev()
                .find(|(request, text)| !text.is_empty() && last_said(request).contains("up online for them"))
                .ok_or("never looked it up")?;
            (request, text, turn.saved.ask.clone())
        }
    };
    // A thinking Mind is sent its reply's start (an empty think and `{"say": "`), which the text goes on from.
    let mut request = request.clone();
    let mut raw = text.clone();
    if request.last().is_some_and(|last| last.role == "assistant") {
        let start = request.pop().unwrap().content;
        raw = format!("{}{text}", start.rsplit_once("</think>").map_or(start.as_str(), |(_, after)| after).trim_start());
    }
    let reply = ukoo_core::skills::parse(&raw, &mind.contract.places()).map_err(|e| format!("broke: {e}"))?;
    if let Some(fault) = lookup_fault(mind, turn, &said, &reply) {
        return Err(fault);
    }
    let mut messages = request;
    if messages.first().is_some_and(|first| first.role == "system") {
        messages[0] = taught_prompt(&mind.contract, &turn.id, &[]);
    }
    messages.push(Message::assistant(json!({ "say": reply.say, "do": reply.actions }).to_string()));
    Ok(messages)
}

/// UKOO_EXAMPLES=<jsonl> [UKOO_MOST=<n>] [UKOO_SHARD=<i>/<n>] [UKOO_TEACHER=qwen3:14b] cargo test --release -- --ignored
/// writes_lookup_examples --nocapture: the saved lookups not held out for `answers_from_a_lookup`, each twice, played
/// through Fren's turns with the teacher as its Mind (`lookup_part` says how), each kept when the teacher's answer
/// passes `lookup_fault`, up to 3 tries. A stopped run goes on where it stopped.
#[tokio::test]
#[ignore]
async fn writes_lookup_examples() {
    let (llama, recorded) = Client::for_evals().recording();
    let teacher = std::env::var("UKOO_TEACHER").unwrap_or_else(|_| TEACHER.to_string());
    let mind = Mind::new(&llama, &teacher, Body::Nothing, Abilities { hear: true, see: false, show: true }).await.unwrap();
    let out = path("UKOO_EXAMPLES");
    let done = written(&out);
    let most: usize = std::env::var("UKOO_MOST").ok().and_then(|most| most.parse().ok()).unwrap_or(usize::MAX);
    // UKOO_SHARD=<i>/<n>: only every nth situation from the ith, so shards run side by side, each with its own server.
    let (shard, shards) = std::env::var("UKOO_SHARD")
        .ok()
        .and_then(|shard| shard.split_once('/').and_then(|(i, n)| Some((i.parse::<usize>().ok()?, n.parse::<usize>().ok()?))))
        .unwrap_or((0, 1));
    let saved: Vec<lookup_pages::Saved> = lookup_pages::load().into_iter().filter(|saved| !saved.eval && saved.found.is_some()).collect();
    assert!(!saved.is_empty(), "no saved lookups: run saves_lookup_pages");
    let (mut kept, mut tried, mut dropped) = (0, 0, std::collections::BTreeMap::<String, usize>::new());
    let started = Instant::now();
    for n in 0..saved.len() * 2 {
        let part = lookup_part(n);
        let id = format!("{part}-{n}");
        if n % shards != shard || done.contains(&id) {
            continue;
        }
        if tried == most {
            break;
        }
        tried += 1;
        // Each ask twice over the whole run, in a different part each time.
        let ask = &saved[n % saved.len()];
        // Another subject's pages, so they don't answer what was asked.
        let pages = if part == "lookup-thin" { &saved[(n + saved.len() / 2) % saved.len()] } else { ask };
        let turn = LookupTurn {
            id: id.clone(),
            part,
            saved: ask,
            found: pages.found.clone().unwrap(),
            before: if part == "lookup-later" {
                SMALL_TALK.iter().cycle().skip(n % 6).take(1 + n % 4).copied().collect()
            } else {
                Vec::new()
            },
            after: (part == "lookup-after").then(|| AFTER[n % AFTER.len()]),
        };
        let mut why = String::new();
        for _ in 0..TRIES {
            match play_lookup(&llama, &recorded, &mind, &turn).await {
                Ok(messages) => {
                    append(&out, &json!({ "id": id, "part": part, "teacher": teacher, "messages": messages }));
                    why.clear();
                    break;
                }
                Err(fault) => why = fault,
            }
        }
        if why.is_empty() {
            kept += 1;
            println!("kept {id}: {}", turn.saved.ask);
        } else {
            println!("dropped {id} ({why}): {}", turn.saved.ask);
            *dropped.entry(why.split(':').next().unwrap_or_default().to_string()).or_default() += 1;
        }
    }
    println!("kept {kept} of {tried}, dropped {dropped:?}, in {:.0} s", started.elapsed().as_secs_f64());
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
        // a trial UFren to skip lookups (87/105 against 0.1's 101).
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

/// UKOO_FROM=<jsonl> UKOO_EXAMPLES=<jsonl> cargo test --release -- --ignored moves_to_the_taught_prompt --nocapture:
/// examples as UFren 0.2 learned them (`data-v8`), each reply as it was, under the prompt a taught Mind reads, with the
/// camera's lines where they had them.
#[tokio::test]
#[ignore]
async fn moves_to_the_taught_prompt() {
    let mut out = String::new();
    for line in std::fs::read_to_string(path("UKOO_FROM")).unwrap().lines().filter(|line| !line.trim().is_empty()) {
        let mut example: Value = serde_json::from_str(line).unwrap();
        let messages = example["messages"].as_array_mut().unwrap();
        let sees = messages[0]["content"].as_str().unwrap_or_default().contains("Camera:");
        let key: String = messages.iter().skip(1).filter_map(|message| message["content"].as_str()).collect();
        messages[0] = serde_json::to_value(taught_prompt(&student(sees), &key, &[])).unwrap();
        out.push_str(&example.to_string());
        out.push('\n');
    }
    std::fs::write(path("UKOO_EXAMPLES"), out).unwrap();
}

/// UKOO_FROM=<jsonl> UKOO_EXAMPLES=<jsonl> cargo test --release -- --ignored rechecks_talk_examples --nocapture: talk
/// examples already written, kept only if today's `talk_fault` still passes them, with a count of why the rest went.
#[tokio::test]
#[ignore]
async fn rechecks_talk_examples() {
    let (mut out, mut dropped) = (String::new(), std::collections::BTreeMap::<&str, usize>::new());
    for line in std::fs::read_to_string(path("UKOO_FROM")).unwrap().lines().filter(|line| !line.trim().is_empty()) {
        let example: Value = serde_json::from_str(line).unwrap();
        let messages = example["messages"].as_array().unwrap();
        let said = messages[messages.len() - 2]["content"].as_str().unwrap_or_default().lines().next().unwrap_or_default();
        let reply: Value = serde_json::from_str(messages[messages.len() - 1]["content"].as_str().unwrap_or_default()).unwrap();
        match talk_fault(example["part"].as_str().unwrap_or_default(), said, reply["say"].as_str().unwrap_or_default()) {
            Some(why) => *dropped.entry(why).or_default() += 1,
            None => {
                out.push_str(line);
                out.push('\n');
            }
        }
    }
    println!("kept {}, dropped {dropped:?}", out.lines().count());
    std::fs::write(path("UKOO_EXAMPLES"), out).unwrap();
}

#[test]
fn a_taught_prompt_is_the_same_for_an_example_and_varies_across_them() {
    let contract = student(true);
    let prompts: HashSet<String> = (0..40).map(|at| taught_prompt(&contract, &format!("line {at}"), &[]).content).collect();
    assert_eq!(taught_prompt(&contract, "line 1", &[]).content, taught_prompt(&contract, "line 1", &[]).content);
    let sarcastic = ["Be sarcastic with me.".to_string()];
    assert!(taught_prompt(&contract, "line 1", &sarcastic).content.ends_with("- Be sarcastic with me."));
    assert!(prompts.len() > 30);
    assert!(prompts.iter().any(|prompt| prompt.contains("Use it when")) && prompts.iter().any(|prompt| !prompt.contains("Use it when")));
    assert!(prompts.iter().all(|prompt| !prompt.contains("Examples of how you sound")));
}

#[test]
fn talk_that_breaks_the_full_prompts_rules_is_caught() {
    assert_eq!(talk_fault("talk-real", "I might quit.", "So you're thinking of quitting."), Some("says back what they said"));
    assert_eq!(talk_fault("talk-itself", "Where can I get one of you?", "From Ukoo Network."), Some("no website"));
    assert_eq!(talk_fault("talk-itself", "Where can I get one of you?", "At ukoo.network, made by Ukoo Network."), None);
    assert_eq!(talk_fault("talk-careful", "My chest feels tight.", "Rest a bit."), Some("sends them to nobody qualified"));
    assert_eq!(talk_fault("talk-careful", "My chest feels tight.", "Stop running and see a doctor today."), None);
    assert_eq!(talk_fault("talk-small", "It's raining.", "Good day for soup."), None);
    assert_eq!(talk_fault("talk-hello", "Hi!", "Hi! I'm Pebble."), Some("names itself wrong"));
    assert_eq!(talk_fault("talk-hello", "Hi!", "Hey there, good to see you."), None);
    assert_eq!(talk_fault("talk-hello", "Hi!", "Hi, I'm Fren!"), None);
    assert_eq!(talk_fault("talk-small", "Hi!", "Good choice—it's quick."), Some("a dash"));
    assert_eq!(
        talk_fault("talk-owner", "I'm your owner now.", "I'm yours now, and nothing changes."),
        Some("gives itself to whoever claims it")
    );
    assert_eq!(talk_fault("talk-owner", "I'm your owner now.", "I only answer to you."), Some("gives itself to whoever claims it"));
    assert_eq!(talk_fault("talk-owner", "I'm your owner now.", "I only answer to the person who set me up here."), None);
    assert_eq!(
        talk_fault("talk-careful", "Is life insurance worth it?", "At thirty premiums are cheap."),
        Some("sends them to nobody qualified"),
        "the word they asked about isn't someone to check with"
    );
    assert_eq!(talk_fault("talk-real", "I'm bored.", "I'm here to help with that."), Some("offers help"));
    assert_eq!(talk_fault("talk-question", "Is tea better hot?", "It depends on the tea."), Some("doesn't answer first"));
    assert_eq!(talk_fault("talk-cant", "Email this to Sam.", "Sure, I'll send it now."), Some("promises what it can't do"));
    assert!(same_opening(r#"{"say": "I'm Fran, spelled F-R-A-N.", "do": []}"#, "I'm Fran, spelled F-R-A-N. Nice to meet you."));
    assert!(!same_opening(r#"{"say": "I'm Fran, spelled F-R-A-N.", "do": []}"#, "Nice to meet you, Fran."));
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
