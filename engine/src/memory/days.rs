//! A week of memory in simulated time, against the real models:
//! `cargo test --release -- --ignored a_week_of_memory --nocapture`

use std::time::Instant;

use jiff::Zoned;
use jiff::civil::date;
use jiff::tz::TimeZone;

use crate::memory::recall;
use crate::memory::store::{Speaker, Store};
use crate::memory::upkeep;
use crate::mind::{self, Abilities, Body, Mind};
use crate::ollama::{Client, Message};

const EMBEDDER: &str = "embeddinggemma";

fn at(day: i8, hour: i8) -> Zoned {
    date(2026, 11, day).at(hour, 0, 0, 0).to_zoned(TimeZone::system()).unwrap()
}

/// A finished conversation on a given day: each line and Pebble's answer, a minute apart.
fn talk(store: &Store, when: &Zoned, lines: &[(&str, &str)]) -> i64 {
    let start = when.timestamp().as_second();
    let id = store.start_conversation(start).unwrap();
    for (i, (person, pebble)) in lines.iter().enumerate() {
        let at = start + i as i64 * 60;
        store.add_turn(id, at, Speaker::Person, person, None).unwrap();
        store.add_turn(id, at + 5, Speaker::Ukoo, pebble, None).unwrap();
    }
    store.end_conversation(id).unwrap();
    id
}

async fn remembered(store: &Store, ollama: &Client, question: &str, now: &Zoned) -> String {
    let recall = recall::recall(store, ollama, EMBEDDER, question, now, None).await.unwrap();
    let lines = recall.lines.join(" | ");
    println!("{} · {question}\n    {lines}", now.strftime("%a %-d %b"));
    for s in recall.scored.iter().take(5) {
        println!("      {} {:.3} sim {:.3}{} {}", if s.picked { "→" } else { " " }, s.score, s.similarity, if s.in_time { " +time" } else { "" }, s.id);
    }
    lines.to_lowercase()
}

#[tokio::test]
#[ignore = "needs Ollama with qwen3:14b and embeddinggemma"]
async fn a_week_of_memory() {
    let ollama = Client::new("http://localhost:11434").unwrap();
    let mind = Mind::new(&ollama, "qwen3:14b", Body::Nothing, Abilities::default()).await.unwrap();
    let store = Store::in_memory().unwrap();

    let monday = talk(&store, &at(2, 9), &[
        ("My brother Baraka gets back from Mombasa on Saturday.", "Nice, I'll remember that."),
        ("He loves pilau, so we'll cook it for him.", "Pilau it is."),
        ("Please keep your answers short.", "Okay."),
    ]);
    let tuesday = talk(&store, &at(3, 18), &[
        ("The water tank behind the red tent leaks when it's more than half full.", "Noted: no more than half."),
        ("Also, the spare solar panel is in the blue tent.", "Got it."),
    ]);
    for id in [monday, tuesday] {
        let done = upkeep::summarize(&store, &ollama, &mind, EMBEDDER, id).await.unwrap();
        println!("c{id}: {} ({} facts, {} dropped)", done.gist, done.learned, done.dropped);
    }
    for fact in store.facts(20).unwrap() {
        println!("    {} {}: {}", fact.id, fact.kind, fact.text);
    }

    let yesterday = remembered(&store, &ollama, "What did we talk about yesterday?", &at(4, 8)).await;
    assert!(yesterday.contains("tank") || yesterday.contains("solar"), "Wednesday lost Tuesday");
    assert!(!yesterday.contains("pilau"), "Wednesday's yesterday brought back Monday");

    let next_week = at(9, 10);
    for (question, words) in [
        ("When does Baraka get back?", "saturday"),
        ("What does Baraka love to eat?", "pilau"),
        ("Where is the spare solar panel?", "blue tent"),
        ("How full can the water tank get?", "half"),
        ("What did I tell you last Monday?", "baraka"),
    ] {
        let lines = remembered(&store, &ollama, question, &next_week).await;
        assert!(lines.contains(words), "a week later, {question:?} didn't bring back {words:?}");
    }
    assert!(store.preferences(10).unwrap().iter().any(|p| p.to_lowercase().contains("short")), "the preference was lost");

    let question = "What should we cook for my brother?";
    let recall = recall::recall(&store, &ollama, EMBEDDER, question, &next_week, None).await.unwrap();
    let messages = [
        Message::system(mind.system_prompt(&next_week, &store.preferences(mind::MOST_PREFERENCES).unwrap(), &[])),
        Message::user(mind::message(question, &recall.lines, None)),
    ];
    let reply = mind.reply(&ollama, &messages, Instant::now(), |_| {}).await.unwrap();
    println!("Pebble: {}", reply.say);
    assert!(reply.say.to_lowercase().contains("pilau"), "the Mind didn't use the memory");
}
