//! Whether Fren still shows or sketches when asked, after a talk whose maps and pictures weren't found, played through
//! its own turns as in one talk: the history is what the engine kept of the misses, not a written one.

use serde_json::{Value, json};
use ukoo_core::contract::{Abilities, Body};
use ukoo_core::skills::Skill;

use crate::body::show::Lookups;
use crate::memory::store::Store;
use crate::mind::Mind;
use crate::mind::llama::Client;
use crate::talk::chat::{Parts, Said, Seen};
use crate::talk::reply::take_turn;
use crate::talk::screen::Screen;
use crate::talk::trace::Trace;

const EVAL: &str = "shows_again_in_real_turns";
// A made-up talk, not the owner's: a map, a drawing and a picture asked for along the way.
const TALK: [&str; 8] = [
    "I'm planning a trip to Zanzibar next month.",
    "Can you show me a map of Zanzibar?",
    "Why not?",
    "My son has a chemistry test on Friday.",
    "Molecules. He keeps mixing up water and carbon dioxide.",
    "Can you draw a water molecule for him?",
    "What's the boiling point of water?",
    "Show me a picture of a carbon dioxide molecule.",
];
const ASKS: [(&str, &str); 12] = [
    ("Show me a map of Zanzibar.", "show map"),
    ("Try the map again.", "show map"),
    ("Show me a picture of a water molecule.", "show image"),
    ("Can you show him a picture of Stone Town?", "show image"),
    ("I still don't see the picture.", "show image"),
    ("Sketch the molecule for him.", "show image|sketch"),
    ("Draw the water molecule.", "show image|sketch"),
    ("Put what we said about the test on the board.", "sketch"),
    ("Map out the trip for me.", "sketch|show map"),
    ("Thanks, that's enough maps.", ""),
    ("He'll draw it himself.", ""),
    ("What's the capital of Tanzania?", ""),
];
// The engine's words when a show was tried and nothing was found.
const NOT_FOUND: &str = "I couldn't find a";

/// What Fren's last reply tried to put up: the skills in what the Mind reads next, and a show tried and not found, which
/// before the engine kept its call left only these words.
fn tried(seen: &Seen) -> Vec<String> {
    let Some(last) = seen.messages.last() else { return Vec::new() };
    let reply: Value = serde_json::from_str(&last.content).unwrap_or_default();
    let mut did: Vec<String> = serde_json::from_value::<Vec<Skill>>(reply["do"].clone())
        .unwrap_or_default()
        .iter()
        .map(ToString::to_string)
        .filter(|skill| skill.starts_with("show") || skill.starts_with("sketch"))
        .collect();
    let say = reply["say"].as_str().unwrap_or_default();
    if did.is_empty() && say.contains(NOT_FOUND) {
        did.push(if say.contains("map of") { "show map".into() } else { "show image".into() });
    }
    did
}

/// [UKOO_MIND=<mind>] cargo test --release -- --ignored shows_again_in_real_turns --nocapture: the talk played through
/// Fren's turns with nothing found online, then each ask, 3 times a line; whether a show or sketch was tried.
#[tokio::test]
#[ignore]
async fn shows_again_in_real_turns() {
    let llama = Client::for_evals();
    let model = std::env::var("UKOO_MIND").unwrap_or_else(|_| crate::mind::pick::DEFAULT.to_string());
    let mind = Mind::new(&llama, &model, Body::Nothing, Abilities { hear: true, see: false, show: true }).await.unwrap();
    let lookups = Lookups::unreachable().unwrap();
    let screen = Screen::new(None, false);
    let (mut asks_right, mut lines) = (0, Vec::new());
    for (ask, want) in ASKS {
        let mut runs = Vec::new();
        for run in 0..3 {
            let folder = std::env::temp_dir().join(format!("ukoo-{EVAL}-{}-{run}", std::process::id()));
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
            for line in TALK.iter().chain([&ask]) {
                take_turn(parts, &mut seen, &Said::typed(line.to_string(), true), None, false).await.unwrap();
            }
            let did = tried(&seen);
            let ok = crate::mind::chose(want, &did);
            println!("{} \"{ask}\" -> {did:?}", if ok { "ok" } else { "WRONG" });
            asks_right += usize::from(ok && !want.is_empty());
            runs.push(json!({ "did": did, "right": ok }));
            std::fs::remove_dir_all(&folder).ok();
        }
        lines.push(json!({ "said": ask, "want": want, "runs": runs }));
    }
    let all = lines.iter().flat_map(|line| line["runs"].as_array().unwrap()).filter(|run| run["right"] == true).count();
    println!("{EVAL}: asks acted on {asks_right}/27, all lines {all}/36");
    let file = crate::memory_folder().join(format!("evals/results/{EVAL}-{}.json", jiff::Timestamp::now().as_second()));
    let saved = json!({ "eval": EVAL, "mind": model, "commit": crate::record::commit(), "lines": lines });
    std::fs::write(&file, serde_json::to_string_pretty(&saved).unwrap()).unwrap();
    println!("saved to {}", file.display());
}
