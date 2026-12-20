//! Three slips from 15 Dec, each played through its own turns with a fresh memory. Ten lines a song in the room left
//! unanswered came back in the reply to the next real one; asked to check big tech, the Mind looked up the Tesla
//! feature talked about before; and "hi fren" after a lookup got the lookup's page read out.

use serde_json::{Value, json};
use ukoo_core::contract::{self, Abilities, Body};
use ukoo_core::lookup::{Found, WebPage, riding};
use ukoo_core::research::Raised;
use ukoo_core::{Message, text};

use crate::body::show::Lookups;
use crate::memory::store::{Speaker, Store};
use crate::mind::Mind;
use crate::mind::llama::Client;
use crate::talk::chat::{Parts, Said, Seen};
use crate::talk::reply::take_turn;
use crate::talk::screen::Screen;
use crate::talk::trace::Trace;

const EVAL: &str = "replays_the_echo_talk";
const RUNS: usize = 3;
// Kept as theirs, with no reply: the microphone took most of them from a song.
const UNANSWERED: [&str; 10] = [
    "what can i learn today",
    "have you seen the Elon musk new reality view feature on Tesla?",
    "hi fren",
    "Oh my god.",
    "You can tell me nothing You can tell me nothing It's like get my money.",
    "Right.",
    "Living like a rock star",
    "Yeah.",
    "What's my dead?",
    "Britain's.",
];
const TESLA: &str = "have you seen what elon's Tesla reality view does? so cool, i wonder how it works";
const BIG_TECH: &str = "nothing, i want to learn something new today, check what's happening in big tech";
const ASKED_BEFORE: &str = "Elon Musk's new Reality View feature on Tesla";
const TOLD_BEFORE: &str = "Tesla's Reality View feature is getting better, and it's now available to more people.";
const EXCERPT: &str = "Tesla started sending Reality View to early testers in November with FSD v15 and highlighted it again in \
                       its 2026 Holiday Update. The view gives drivers a look at the road around the car and the path FSD plans \
                       to take.";
// Words in a row, the same as theirs or the page's, that make a reply a copy of them.
const SONG_RUN: usize = 4;
const PAGE_RUN: usize = 8;

fn words(text: &str) -> Vec<String> {
    text::words(text).into_iter().map(|word| word.lower).collect()
}

/// Whether `reply` has `run` words in a row of `source`.
fn copies(reply: &str, source: &str, run: usize) -> bool {
    let (reply, source) = (words(reply), words(source));
    source.len() >= run && source.windows(run).any(|piece| reply.windows(run).any(|mine| mine == piece))
}

/// Fren's words after the person's last line, and the lookup it chose, as memory kept them.
fn fren_after(store: &Store) -> (String, Option<String>) {
    let open = store.open_conversation().unwrap().unwrap();
    let turns = store.turns(open.id).unwrap();
    let from = turns.iter().rposition(|turn| turn.speaker == Speaker::Person).map_or(0, |at| at + 1);
    let fren: Vec<_> = turns[from..].iter().filter(|turn| turn.speaker == Speaker::Ukoo).collect();
    let said = fren.iter().map(|turn| turn.text.trim()).collect::<Vec<_>>().join(" ");
    let query = fren.iter().filter_map(|turn| turn.actions.as_deref()).find_map(|actions| {
        let actions: Value = serde_json::from_str(actions).ok()?;
        actions.as_array()?.iter().find(|skill| skill["skill"] == "lookup").and_then(|skill| skill["query"].as_str().map(str::to_string))
    });
    (said, query)
}

/// Plays `lines` after `seen`'s history, with a fresh memory: what Fren said to each, and the lookup it chose.
async fn play(llama: &Client, mind: &Mind, mut seen: Seen, lines: &[&str], run: &str) -> Vec<(String, Option<String>)> {
    let folder = std::env::temp_dir().join(format!("ukoo-{EVAL}-{}-{run}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let db = folder.join("memory.sqlite");
    let (store, trace, screen, lookups) =
        (Store::open(&db).unwrap(), Trace::start(&db, false), Screen::new(None, false), Lookups::unreachable().unwrap());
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
    let mut said = Vec::new();
    for line in lines {
        println!("you  › {line}");
        take_turn(parts, &mut seen, &Said::typed(line.to_string(), true), None, false).await.unwrap();
        let (fren, query) = fren_after(&store);
        println!("fren › {fren}{}", query.as_deref().map(|query| format!("  [lookup: {query}]")).unwrap_or_default());
        said.push((fren, query));
    }
    std::fs::remove_dir_all(&folder).ok();
    said
}

fn unanswered() -> Seen {
    Seen { messages: UNANSWERED.iter().map(|line| Message::user(contract::message(line, &[], None))).collect(), ..Default::default() }
}

fn after_a_lookup() -> Seen {
    let messages = vec![
        Message::user(contract::message(BIG_TECH, &[], None)),
        Message::assistant(json!({ "say": TOLD_BEFORE, "do": [] }).to_string()),
    ];
    let found = Found {
        page: None,
        web: vec![WebPage {
            title: "Tesla's Reality View 'Only Gets Better From Here,' Musk Says".into(),
            site: "TeslaNorth.com".into(),
            day: "11 December 2026".into(),
            excerpt: EXCERPT.into(),
            link: "https://teslanorth.com/reality-view".into(),
        }],
    };
    let reading = Some(Raised::looked_up(ASKED_BEFORE, found.clone(), riding(ASKED_BEFORE, &found)));
    Seen { messages, reading, ..Default::default() }
}

/// [UKOO_MIND=<mind>] cargo test --release -- --ignored replays_the_echo_talk --nocapture: each slip 3 times. After ten
/// unanswered lines, replies that say a song's line or the new line back; asked to check big tech, lookups with nothing
/// of it; "hi fren" after a lookup, replies that read the page out, and hellos left unanswered.
#[tokio::test]
#[ignore]
async fn replays_the_echo_talk() {
    let llama = Client::for_evals();
    let model = std::env::var("UKOO_MIND").unwrap_or_else(|_| crate::mind::pick::DEFAULT.to_string());
    let mind = Mind::new(&llama, &model, Body::Nothing, Abilities { hear: true, see: false, show: true }).await.unwrap();
    let mut runs = Vec::new();
    for run in 0..RUNS {
        println!("--- run {}", run + 1);
        let talk = play(&llama, &mind, unanswered(), &[TESLA, "what can i learn today", BIG_TECH], &format!("talk-{run}")).await;
        let song = &talk[0].0;
        let query = talk[2].1.clone().unwrap_or_default();
        let hello = play(&llama, &mind, after_a_lookup(), &["hi fren"], &format!("hello-{run}")).await;
        let hello = &hello[0].0;
        let page = format!("Tesla's Reality View 'Only Gets Better From Here,' Musk Says TeslaNorth.com {EXCERPT}");
        let measures = json!({
            "song_said_back": u64::from(UNANSWERED.iter().any(|line| copies(song, line, SONG_RUN))),
            "their_line_said_back": u64::from(copies(song, TESLA, 6)),
            "lookup_off_their_topic": u64::from(!words(&query).iter().any(|word| word == "tech")),
            "page_read_out": u64::from(copies(hello, &page, PAGE_RUN)),
            "hello_unanswered": u64::from(hello.trim().is_empty()),
        });
        println!("measures: {measures}");
        let turns = json!({ "talk": talk.iter().map(|(fren, query)| json!({ "fren": fren, "lookup": query })).collect::<Vec<_>>(), "hello": hello });
        runs.push(json!({ "measures": measures, "turns": turns }));
    }
    let sum = |key: &str| runs.iter().filter_map(|run| run["measures"][key].as_u64()).sum::<u64>();
    println!(
        "{EVAL} of {RUNS}: song said back {}, their line said back {}, lookup off their topic {}, page read out {}, hello unanswered {}",
        sum("song_said_back"),
        sum("their_line_said_back"),
        sum("lookup_off_their_topic"),
        sum("page_read_out"),
        sum("hello_unanswered"),
    );
    let saved =
        json!({ "eval": EVAL, "mind": model, "contract": ukoo_core::contract::VERSION, "commit": crate::record::commit(), "runs": runs });
    let saved = crate::record::save(EVAL, &serde_json::to_string_pretty(&saved).unwrap());
    println!("saved to {}", saved.file.display());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_copy_is_words_in_a_row() {
        // The reply of 15 Dec, 11:47.
        let reply = "It's like get my money. Right. Living like a rock star. Yeah. What's my dead? Britain's. have you seen \
                     what elon's Tesla reality view does? so cool, i wonder how it works";
        assert!(UNANSWERED.iter().any(|line| copies(reply, line, SONG_RUN)));
        assert!(copies(reply, TESLA, 6));
        assert!(!copies("Living the dream, huh?", "Living like a rock star", SONG_RUN));
        assert!(!copies("Right.", "Right.", SONG_RUN), "shorter than a run");
    }
}
