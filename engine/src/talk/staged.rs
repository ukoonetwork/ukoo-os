//! A conversation timed through the engine's own turn, its trace on: what a live turn makes the Mind read, which
//! `voice_round_trip`'s one-message chats leave out (the history, the reply before, the engine's notes).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use jiff::Zoned;
use ukoo_core::contract::{self, Abilities, Body};

use crate::audio::clauses::Clauses;
use crate::audio::ears::read_wav;
use crate::audio::mouth::{KEPT_WORDS, OPENERS};
use crate::audio::parakeet::Parakeet;
use crate::body::show::Lookups;
use crate::memory::store::{Speaker, Store};
use crate::memory::upkeep;
use crate::mind::Mind;
use crate::mind::ollama::Client;
use crate::talk::chat::{Parts, Said, Seen};
use crate::talk::reply::take_turn;
use crate::talk::screen::Screen;
use crate::talk::trace::Trace;

/// UKOO_CLIPS=<16 kHz WAVs> UKOO_DB=<a copy of a memory> [UKOO_AHEAD=on] cargo test --release -- --ignored
/// a_conversation_by_stage --nocapture (needs Ollama): the recordings' words as one typed conversation, a turn each, with
/// a line of trace a turn beside the copy. UKOO_AHEAD=on has the Mind read each finished turn before the next one starts.
#[tokio::test]
#[ignore]
async fn a_conversation_by_stage() {
    let models = crate::models_folder();
    let clips = PathBuf::from(std::env::var("UKOO_CLIPS").expect("UKOO_CLIPS: a folder of recordings"));
    let db = PathBuf::from(std::env::var("UKOO_DB").expect("UKOO_DB: a copy of a memory"));
    let ahead = std::env::var("UKOO_AHEAD").is_ok_and(|on| on == "on");
    let store = Store::open(&db).unwrap();
    // The copy's last conversation may still be open: these lines aren't part of it.
    if let Some(open) = store.open_conversation().unwrap() {
        store.end_conversation(open.id).unwrap();
    }
    let parakeet = Parakeet::load(&models).unwrap();
    let mut files: Vec<PathBuf> =
        std::fs::read_dir(&clips).unwrap().map(|e| e.unwrap().path()).filter(|p| p.extension().is_some_and(|e| e == "wav")).collect();
    files.sort();
    let lines: Vec<String> = files
        .iter()
        .filter_map(|file| parakeet.hear(&read_wav(file).unwrap()).ok())
        .map(|heard| heard.text)
        .filter(|text| !text.is_empty())
        .collect();
    drop(parakeet);

    let ollama = Client::for_evals();
    let mind = Mind::new(&ollama, contract::MODEL, Body::Nothing, Abilities { hear: true, ..Abilities::default() }).await.unwrap();
    let system = || {
        mind.contract.system_prompt(
            &Zoned::now(),
            &store.preferences(contract::MOST_PREFERENCES).unwrap(),
            &upkeep::profile(&store).unwrap(),
        )
    };
    mind.warm_up(&ollama, &system(), &[]).await.unwrap();
    let (screen, lookups, trace) = (Screen::new(None, false), Lookups::new().unwrap(), Trace::start(&db, true));
    println!("trace: {}", trace.path().unwrap().display());
    let mut seen = Seen::default();
    for line in &lines {
        let parts = Parts {
            store: &store,
            ollama: &ollama,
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
        take_turn(parts, &mut seen, &Said::typed(line.clone(), true), None, false).await.unwrap();
        if ahead {
            let (model, messages, opts) = mind.read_ahead(system(), &seen.messages[contract::history_start(&seen.messages)..]);
            ollama.chat(&model, &messages, &opts, |_| {}).await.unwrap();
        }
        // Live, they talk for a while before the next turn: the engine's own read-ahead has that long.
        tokio::time::sleep(Duration::from_millis(1500)).await;
    }
}

/// UKOO_DB=<a copy of a memory> cargo test --release -- --ignored first_clauses_said --nocapture: how Fren's kept
/// replies open, cut as its voice cuts them: how many openings are short enough to keep as sound, how many of those
/// are the ready-made openers, and how many the commonest ones would cover.
#[test]
#[ignore]
fn first_clauses_said() {
    let store = Store::open(Path::new(&std::env::var("UKOO_DB").expect("UKOO_DB: a copy of a memory"))).unwrap();
    let (mut replies, mut short, mut ready) = (0usize, 0usize, 0usize);
    let mut counts: HashMap<String, usize> = HashMap::new();
    for conversation in store.conversations(usize::MAX >> 1).unwrap() {
        for turn in store.turns(conversation.id).unwrap().into_iter().filter(|turn| turn.speaker == Speaker::Ukoo) {
            let mut clauses = Clauses::default();
            let Some(first) = clauses.push(&format!("{} ", turn.text)).into_iter().next().or_else(|| clauses.finish()) else { continue };
            replies += 1;
            if first.split_whitespace().count() <= KEPT_WORDS {
                short += 1;
                ready += usize::from(OPENERS.contains(&first.as_str()));
                *counts.entry(first).or_default() += 1;
            }
        }
    }
    let mut common: Vec<(String, usize)> = counts.into_iter().collect();
    common.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    let share = |n: usize| 100.0 * n as f64 / replies.max(1) as f64;
    println!(
        "{replies} replies: {short} ({:.0}%) open on a clause of {KEPT_WORDS} words or fewer, {ready} ({:.0}%) on a ready-made opener",
        share(short),
        share(ready)
    );
    for most in [20, 50, 100, 200] {
        let covered: usize = common.iter().take(most).map(|(_, n)| n).sum();
        println!("the {most} commonest short openings start {covered} replies ({:.0}%)", share(covered));
    }
    let said_again: usize = common.iter().filter(|(_, n)| *n >= 2).map(|(_, n)| n - 1).sum();
    println!("{said_again} replies ({:.0}%) open on a short clause said before", share(said_again));
    for (clause, n) in common.iter().take(40) {
        println!("{n:>4}  {clause}{}", if OPENERS.contains(&clause.as_str()) { "  (ready-made)" } else { "" });
    }
}
