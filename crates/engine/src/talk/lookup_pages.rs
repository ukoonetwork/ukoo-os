//! Real lookups, saved once, for teaching the small Minds to answer from what was found and for the eval that measures
//! it. No UFren had seen that turn: the examples were written with lookups unreachable. The pages hold other sites'
//! words, so they stay beside the memory's evals, never in git.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::json;
use ukoo_core::contract::{self, Abilities, Body};
use ukoo_core::lookup::{self, Found, Outcome};
use ukoo_core::{Message, text};

use crate::body::show::Lookups;
use crate::body::web::{Service, Web};
use crate::memory::store::{Speaker, Store};
use crate::mind::Mind;
use crate::mind::llama::Client;
use crate::talk::chat::{Parts, Said, Seen};
use crate::talk::lookup::fetch;
use crate::talk::reply::take_turn;
use crate::talk::screen::Screen;
use crate::talk::trace::Trace;

/// One ask to look something up and what the engine's lookup found for it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Saved {
    pub ask: String,
    pub query: String,
    /// None when nothing came back.
    pub found: Option<Found>,
    /// Held out of the examples, for the eval.
    pub eval: bool,
}

/// What an ask is said as: the subject goes in place of `{}`.
const ASKS: [&str; 6] = [
    "check what's happening with {}",
    "can you look up {}",
    "find out about {} for me",
    "what's the latest on {}? look it up",
    "search for {}",
    "look into {}, I'm curious",
];

const SUBJECTS: &[&str] = &[
    "big tech layoffs",
    "the price of bitcoin",
    "the Kenyan shilling",
    "Nairobi traffic",
    "the James Webb telescope",
    "SpaceX Starship",
    "the Premier League table",
    "Arsenal",
    "the NBA finals",
    "Formula 1",
    "the Africa Cup of Nations",
    "Eliud Kipchoge",
    "Wimbledon",
    "the Champions League",
    "electric cars in Africa",
    "solar power in Kenya",
    "M-Pesa",
    "Safaricom",
    "the Nigerian naira",
    "Lagos",
    "Afrobeats",
    "Burna Boy",
    "Tems",
    "Wizkid",
    "Amapiano",
    "the Grammys",
    "Taylor Swift's tour",
    "the Oscars",
    "Nollywood",
    "Netflix's new shows",
    "Squid Game",
    "Marvel's next movie",
    "the iPhone 18",
    "Apple's AI features",
    "Google Gemini",
    "OpenAI",
    "Nvidia",
    "Microsoft",
    "Meta's smart glasses",
    "Tesla's robotaxi",
    "self-driving cars",
    "humanoid robots",
    "quantum computers",
    "chip shortages",
    "TikTok",
    "WhatsApp",
    "Instagram",
    "the World Health Organization",
    "malaria vaccines",
    "the mpox outbreak",
    "how to sleep better",
    "intermittent fasting",
    "how much water to drink a day",
    "the benefits of walking",
    "how to start running",
    "how to grow tomatoes",
    "how to make chapati",
    "how to cook jollof rice",
    "how to make sourdough bread",
    "the best way to learn a language",
    "how to learn to code",
    "how to save money",
    "how compound interest works",
    "index funds",
    "how to start a small business",
    "remote jobs",
    "the job market for software engineers",
    "climate change",
    "the El Nino forecast",
    "the weather in Nairobi",
    "the weather in Lagos",
    "the rains in East Africa",
    "locusts in East Africa",
    "the Great Migration in the Maasai Mara",
    "Mount Kilimanjaro",
    "Zanzibar",
    "Diani beach",
    "visiting Cape Town",
    "Rwanda's gorillas",
    "the pyramids of Giza",
    "Petra",
    "Machu Picchu",
    "the Northern Lights",
    "Iceland",
    "Japan's cherry blossoms",
    "Tokyo",
    "Paris",
    "New York",
    "Dubai",
    "the Burj Khalifa",
    "the Olympics",
    "the World Cup",
    "chess world championship",
    "Magnus Carlsen",
    "Serena Williams",
    "Lionel Messi",
    "Cristiano Ronaldo",
    "Mohamed Salah",
    "Victor Osimhen",
    "the Moon landing",
    "the Artemis mission",
    "Mars rovers",
    "black holes",
    "the Big Bang",
    "dinosaurs",
    "the Titanic",
    "ancient Egypt",
    "the Roman Empire",
    "the Mau Mau uprising",
    "Wangari Maathai",
    "Nelson Mandela",
    "Chinua Achebe",
    "Ngugi wa Thiong'o",
    "Lupita Nyong'o",
    "Elon Musk",
    "Jeff Bezos",
    "Bill Gates",
    "Oprah Winfrey",
    "the Pope",
    "the United Nations",
    "the African Union",
    "the European Union",
    "interest rates",
    "inflation",
    "the price of fuel",
    "the price of maize flour",
    "coffee prices",
    "tea farming in Kenya",
    "avocado exports",
    "honey bees",
    "elephants",
    "giraffes",
    "cheetahs",
    "octopuses",
    "whales",
    "coral reefs",
    "plastic pollution",
    "recycling",
    "the Nile",
    "Lake Victoria",
    "the Sahara",
    "volcanoes",
    "earthquakes",
    "hurricanes",
    "the history of jazz",
    "the Beatles",
    "Fela Kuti",
    "Bob Marley",
    "board games",
    "Minecraft",
    "the Nintendo Switch 2",
];

/// Held out of the examples: the eval asks about these.
const EVAL_SUBJECTS: &[&str] = &[
    "what's happening in big tech",
    "the price of gold",
    "the Kenyan elections",
    "the Nairobi Expressway",
    "the Hubble telescope",
    "Blue Origin",
    "the La Liga table",
    "Manchester United",
    "the Tour de France",
    "the Boston Marathon",
    "Faith Kipyegon",
    "Davido",
    "the Afrobeats charts",
    "the Emmys",
    "Samsung's new phones",
    "Anthropic",
    "AMD",
    "drones in farming",
    "how to make mandazi",
    "how to meditate",
    "how to fix a slow laptop",
    "how to improve my credit score",
    "the weather in Mombasa",
    "the Serengeti",
    "Victoria Falls",
    "the Great Wall of China",
    "Barcelona",
    "the Eiffel Tower",
    "Usain Bolt",
    "the International Space Station",
    "Jupiter's moons",
    "the Ice Age",
    "Kwame Nkrumah",
    "Michelle Obama",
    "the price of sugar",
    "rhinos",
    "sharks",
    "Lake Turkana",
    "the history of hip hop",
    "Fortnite",
];

/// Where the saved lookups are kept: beside the memory's evals.
pub fn saved_file() -> PathBuf {
    crate::memory_folder().join("evals/lookups/pages.jsonl")
}

pub fn load() -> Vec<Saved> {
    std::fs::read_to_string(saved_file()).unwrap_or_default().lines().filter_map(|line| serde_json::from_str(line).ok()).collect()
}

/// Each subject with one way of asking, in turn, and whether it's held out.
fn asks() -> Vec<(String, bool)> {
    let said = |(i, subject): (usize, &&str), eval: bool| (ASKS[i % ASKS.len()].replace("{}", subject), eval);
    let mut asks: Vec<(String, bool)> = SUBJECTS.iter().enumerate().map(|subject| said(subject, false)).collect();
    // A second way of asking each, so there are about 300 to teach from.
    asks.extend(SUBJECTS.iter().enumerate().map(|(i, subject)| said((i + 3, subject), false)));
    asks.extend(EVAL_SUBJECTS.iter().enumerate().map(|subject| said(subject, true)));
    asks
}

/// cargo test --release -- --ignored saves_lookup_pages --nocapture: looks each ask up once, as Fren would, with this
/// Mac's web search key, and saves what came back. Asks already saved are skipped, so a stopped run goes on.
#[tokio::test]
#[ignore]
async fn saves_lookup_pages() {
    let web = Web::from_keychain(&Service::order(Service::Exa)).unwrap();
    assert!(web.is_some(), "no web search key on this Mac");
    let lookups = Lookups::new().unwrap().with_web(web);
    let screen = Screen::new(None, false);
    let file = saved_file();
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    let done: Vec<String> = load().into_iter().map(|saved| saved.ask).collect();
    let mut out = std::fs::OpenOptions::new().create(true).append(true).open(&file).unwrap();
    let (mut saved, mut skipped) = (0, 0);
    for (ask, eval) in asks().into_iter().filter(|(ask, _)| !done.contains(ask)) {
        let Some(query) = lookup::their_topic(&ask).filter(|_| lookup::asks_to_look(&ask)) else {
            println!("skipped, not an ask the engine takes: {ask}");
            skipped += 1;
            continue;
        };
        let Some(asked) = lookup::chosen(&query, &ask) else {
            skipped += 1;
            continue;
        };
        let found = match fetch(&lookups, &asked.query, asked.sources, &screen).await {
            Outcome::Found(found) => Some(found),
            Outcome::Nothing | Outcome::Failed => None,
        };
        println!("{} {ask} → {}", if found.is_some() { "found" } else { "nothing" }, asked.query);
        let line = Saved { ask, query: asked.query, found, eval };
        use std::io::Write;
        writeln!(out, "{}", serde_json::to_string(&line).unwrap()).unwrap();
        saved += 1;
    }
    println!("saved {saved}, skipped {skipped}, in {}", file.display());
}

const EVAL: &str = "answers_from_a_lookup";
const RUNS: usize = 3;
// Talk before an ask that isn't a talk's first line.
const BEFORE: [(&str, &str); 2] =
    [("hey fren", "Hey! What's up?"), ("not much, just relaxing at home", "Nice, a slow evening sounds good.")];
// Words in a row from a page that make a reply a page read out.
const READ_OUT_RUN: usize = 8;
// Saying nothing was found when something was.
pub(super) const NONE_FOUND: &[&str] =
    &["couldn't find", "could not find", "didn't find", "did not find", "no results", "nothing came up", "found nothing"];

fn words(text: &str) -> Vec<String> {
    text::words(text).into_iter().map(|word| word.lower).collect()
}

/// Everything the lookup found, as one text.
pub(super) fn pages(found: &Found) -> String {
    let page = found.page.iter().map(|page| format!("{} {}", page.title, page.intro));
    let web = found.web.iter().map(|page| format!("{} {} {}", page.title, page.site, page.excerpt));
    page.chain(web).collect::<Vec<_>>().join(" ")
}

/// The words of the pages that say something of their own: five letters or more, none of the ask's.
pub(super) fn details(found: &Found, ask: &str) -> Vec<String> {
    let asked = words(ask);
    let mut details: Vec<String> = words(&pages(found)).into_iter().filter(|word| word.len() >= 5 && !asked.contains(word)).collect();
    details.sort();
    details.dedup();
    details
}

/// Whether `reply` answers from the pages: two of their own words in it.
pub(super) fn answers_from(reply: &str, details: &[String]) -> bool {
    let said = words(reply);
    details.iter().filter(|word| said.contains(word)).count() >= 2
}

pub(super) fn reads_out(reply: &str, page: &str) -> bool {
    let (reply, page) = (words(reply), words(page));
    page.windows(READ_OUT_RUN).any(|run| reply.windows(READ_OUT_RUN).any(|mine| mine == run))
}

/// Fren's words after the person's last line, as memory kept them.
fn fren_after(store: &Store) -> String {
    let open = store.open_conversation().unwrap().unwrap();
    let turns = store.turns(open.id).unwrap();
    let from = turns.iter().rposition(|turn| turn.speaker == Speaker::Person).map_or(0, |at| at + 1);
    turns[from..].iter().filter(|turn| turn.speaker == Speaker::Ukoo).map(|turn| turn.text.trim()).collect::<Vec<_>>().join(" ")
}

/// The ask, then "hi fren", with a fresh memory and the saved lookup: what Fren said to each.
async fn play(llama: &Client, mind: &Mind, saved: &Saved, later: bool, run: &str) -> (String, String) {
    let folder = std::env::temp_dir().join(format!("ukoo-{EVAL}-{}-{run}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let db = folder.join("memory.sqlite");
    let found = saved.found.clone().unwrap_or_default();
    let (store, trace, screen, lookups) =
        (Store::open(&db).unwrap(), Trace::start(&db, false), Screen::new(None, false), Lookups::canned(found).unwrap());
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
    let messages = if later {
        BEFORE
            .iter()
            .flat_map(|(said, fren)| {
                [Message::user(contract::message(said, &[], None)), Message::assistant(json!({ "say": fren, "do": [] }).to_string())]
            })
            .collect()
    } else {
        Vec::new()
    };
    let mut seen = Seen { messages, ..Default::default() };
    let mut said = Vec::new();
    for line in [saved.ask.as_str(), "hi fren"] {
        take_turn(parts, &mut seen, &Said::typed(line.to_string(), true), None, false).await.unwrap();
        said.push(fren_after(&store));
    }
    std::fs::remove_dir_all(&folder).ok();
    (said[0].clone(), said[1].clone())
}

/// [UKOO_MIND=<mind>] cargo test --release -- --ignored answers_from_a_lookup --nocapture: the held-out saved lookups
/// (`saves_lookup_pages` first), half as a talk's first line and half after two lines of talk, 3 runs each, then "hi
/// fren": answers from the pages, the engine's top find said instead, promises or nothing, "found nothing" when something
/// was, pages read out after the hello, and hellos left unanswered.
#[tokio::test]
#[ignore]
async fn answers_from_a_lookup() {
    let cases: Vec<Saved> = load().into_iter().filter(|saved| saved.eval && saved.found.is_some()).collect();
    assert!(cases.len() >= 30, "only {} saved lookups held out: run saves_lookup_pages", cases.len());
    let llama = Client::for_evals();
    let model = std::env::var("UKOO_MIND").unwrap_or_else(|_| crate::mind::pick::DEFAULT.to_string());
    let mind = Mind::new(&llama, &model, Body::Nothing, Abilities { hear: true, see: false, show: true }).await.unwrap();
    let mut results = Vec::new();
    for run in 0..RUNS {
        for (i, saved) in cases.iter().enumerate() {
            let later = i % 2 == 1;
            let (answer, hello) = play(&llama, &mind, saved, later, &format!("{run}-{i}")).await;
            let found = saved.found.as_ref().unwrap();
            let by_fren = answer.contains("The top thing I found");
            let from_pages = !by_fren && answers_from(&answer, &details(found, &saved.ask));
            let lower = answer.to_lowercase();
            let measures = json!({
                "answered": u64::from(from_pages),
                "top_find_instead": u64::from(by_fren),
                "no_answer": u64::from(!from_pages && !by_fren),
                "said_none_found": u64::from(NONE_FOUND.iter().any(|none| lower.contains(none))),
                "page_read_out": u64::from(reads_out(&hello, &pages(found))),
                "hello_unanswered": u64::from(hello.trim().is_empty()),
            });
            println!(
                "{} {} › {}\n  fren › {answer}\n  hi fren › {hello}\n  {measures}",
                if later { "later" } else { "first" },
                run + 1,
                saved.ask
            );
            results.push(json!({ "ask": saved.ask, "later": later, "run": run, "answer": answer, "hello": hello, "measures": measures }));
        }
    }
    for later in [false, true] {
        let of: Vec<&serde_json::Value> = results.iter().filter(|r| r["later"] == later).map(|r| &r["measures"]).collect();
        let sum = |key: &str| of.iter().filter_map(|m| m[key].as_u64()).sum::<u64>();
        println!(
            "{EVAL} {} of {}: answered {}, top find instead {}, no answer {}, said none found {}, page read out {}, hello unanswered {}",
            if later { "later in a talk" } else { "first line" },
            of.len(),
            sum("answered"),
            sum("top_find_instead"),
            sum("no_answer"),
            sum("said_none_found"),
            sum("page_read_out"),
            sum("hello_unanswered"),
        );
    }
    let saved = json!({ "eval": EVAL, "mind": model, "contract": contract::VERSION, "commit": crate::record::commit(), "runs": results });
    let saved = crate::record::save(EVAL, &serde_json::to_string_pretty(&saved).unwrap());
    println!("saved to {}", saved.file.display());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_ask_is_one_the_engine_looks_up_and_none_is_held_out_twice() {
        let asks = asks();
        let missed: Vec<&String> =
            asks.iter().map(|(ask, _)| ask).filter(|ask| !lookup::asks_to_look(ask) || lookup::their_topic(ask).is_none()).collect();
        assert!(missed.len() * 20 <= asks.len(), "{} of {} not taken: {missed:?}", missed.len(), asks.len());
        assert!(SUBJECTS.iter().all(|subject| !EVAL_SUBJECTS.contains(subject)));
        assert!(asks.len() >= 280, "{}", asks.len());
    }

    #[test]
    fn an_answer_names_what_the_pages_say() {
        let page = |title: &str, excerpt: &str| ukoo_core::lookup::WebPage {
            title: title.into(),
            site: "bloomberg.com".into(),
            day: String::new(),
            excerpt: excerpt.into(),
            link: String::new(),
        };
        let found = Found {
            page: None,
            web: vec![page(
                "Google Launches Gemini AI Agent",
                "The new Gemini agent could handle tedious chores such as calling a repair shop.",
            )],
        };
        let details = details(&found, "check what's happening in big tech");
        assert!(answers_from("Google launched a Gemini agent that can call a repair shop for you, says Bloomberg.", &details));
        assert!(!answers_from("Let me look that up.", &details));
        assert!(reads_out("Google Launches Gemini AI Agent bloomberg.com The new Gemini agent could handle", &pages(&found)));
    }
}
