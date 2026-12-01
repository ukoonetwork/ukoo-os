//! A week of memory in simulated time, against the real models:
//! `cargo test --release -- --ignored a_week_of_memory --nocapture`

use std::collections::HashSet;
use std::time::{Duration, Instant};

use jiff::Zoned;
use jiff::civil::date;
use jiff::tz::TimeZone;
use serde_json::{Value, json};
use ukoo_core::Message;
use ukoo_core::contract::{self, Abilities, Body};
use ukoo_core::skills::Lasts;

use crate::memory::recall::{self, Request};
use crate::memory::store::{Speaker, Store};
use crate::memory::upkeep;
use crate::mind::Mind;
use crate::mind::llama::Client;
use crate::record;

const EMBEDDER: &str = "embeddinggemma";

fn at(day: i8, hour: i8) -> Zoned {
    date(2026, 11, day).at(hour, 0, 0, 0).to_zoned(TimeZone::system()).unwrap()
}

/// A finished conversation on a given day: each line and Fren's answer, a minute apart.
fn talk(store: &Store, when: &Zoned, lines: &[(&str, &str)]) -> i64 {
    let start = when.timestamp().as_second();
    let id = store.start_conversation(start).unwrap();
    for (i, (person, fren)) in lines.iter().enumerate() {
        let at = start + i as i64 * 60;
        store.add_turn(id, at, Speaker::Person, person, None).unwrap();
        store.add_turn(id, at + 5, Speaker::Ukoo, fren, None).unwrap();
    }
    store.end_conversation(id).unwrap();
    id
}

async fn remembered(store: &Store, llama: &Client, question: &str, now: &Zoned) -> String {
    let recall = recall::recall(store, llama, EMBEDDER, &Request::new(question), now).await.unwrap();
    let lines = recall.lines.join(" | ");
    println!("{} · {question}\n    {lines}", now.strftime("%a %-d %b"));
    for s in recall.scored.iter().take(5) {
        println!(
            "      {} {:.3} sim {:.3}{} {}",
            if s.picked { "→" } else { " " },
            s.score,
            s.similarity,
            if s.in_time { " +time" } else { "" },
            s.id
        );
    }
    lines.to_lowercase()
}

#[tokio::test]
#[ignore = "needs qwen3:14b in ~/.ukoo/models/minds, and memory search"]
async fn a_week_of_memory() {
    let llama = Client::for_evals();
    let mind = Mind::new(&llama, "qwen3:14b", Body::Nothing, Abilities::default()).await.unwrap();
    let store = Store::in_memory().unwrap();

    let monday = talk(
        &store,
        &at(2, 9),
        &[
            ("My brother Baraka gets back from Mombasa on Saturday.", "Nice, I'll remember that."),
            ("He loves pilau, so we'll cook it for him.", "Pilau it is."),
            ("Please keep your answers short.", "Okay."),
        ],
    );
    let tuesday = talk(
        &store,
        &at(3, 18),
        &[
            ("The water tank behind the red tent leaks when it's more than half full.", "Noted: no more than half."),
            ("Also, the spare solar panel is in the blue tent.", "Got it."),
        ],
    );
    for id in [monday, tuesday] {
        let done = upkeep::summarize(&store, &llama, &mind, EMBEDDER, id).await.unwrap();
        println!("c{id}: {} ({} facts, {} dropped)", done.gist, done.learned, done.dropped);
    }
    for fact in store.facts(20).unwrap() {
        println!("    {} {}: {}", fact.id, fact.kind, fact.text);
    }

    let yesterday = remembered(&store, &llama, "What did we talk about yesterday?", &at(4, 8)).await;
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
        let lines = remembered(&store, &llama, question, &next_week).await;
        assert!(lines.contains(words), "a week later, {question:?} didn't bring back {words:?}");
    }
    assert!(store.preferences(10).unwrap().iter().any(|p| p.to_lowercase().contains("short")), "the preference was lost");

    let question = "What should we cook for my brother?";
    let recall = recall::recall(&store, &llama, EMBEDDER, &Request::new(question), &next_week).await.unwrap();
    let messages = [
        Message::system(mind.contract.system_prompt(&next_week, &store.preferences(contract::MOST_PREFERENCES).unwrap(), &[])),
        Message::user(contract::message(question, &recall.lines, None)),
    ];
    let reply = mind.reply(&llama, &messages, Instant::now(), |_| {}).await.unwrap();
    println!("Fren: {}", reply.say);
    assert!(reply.say.to_lowercase().contains("pilau"), "the Mind didn't use the memory");
}

// Each point is met by any one of its words.
type Points = &'static [&'static [&'static str]];

const BROAD: &[(&str, Points)] = &[
    ("What do you know about Baraka?", &[&["brother"], &["mombasa"], &["saturday"], &["pilau"], &["zawadi", "daughter"]]),
    ("What needs fixing around the camp?", &[&["tank", "leak"], &["zip"], &["generator", "oil"]]),
    ("What have I told you about my work?", &[&["drone"], &["farm"], &["demo", "12 november", "november 12"], &["amina", "investor"]]),
    ("What do you know about my family?", &[&["baraka", "brother"], &["zawadi", "niece"], &["mother", "mum", "mom"], &["kisumu"]]),
    ("Remind me what's coming up.", &[&["demo", "12 november"], &["amina", "16 november"], &["zawadi", "20 november", "birthday"]]),
];

const ONE_THING: &[(&str, Points)] = &[
    ("When does Baraka get back?", &[&["saturday"]]),
    ("Where is the spare solar panel?", &[&["blue tent"]]),
    ("When is the demo?", &[&["12 november", "november 12", "12th"]]),
    ("Who am I meeting on 16 November?", &[&["amina"]]),
];

fn found(said: &str, points: Points) -> usize {
    let said = said.to_lowercase();
    points.iter().filter(|any| any.iter().any(|word| said.contains(word))).count()
}

/// Names and numbers in what Fren said that it was never told: a word with a digit, or a capital away from a
/// sentence's start, that's in none of `known`.
pub(crate) fn made_up(said: &str, known: &str) -> Vec<String> {
    const ANYONE: &[&str] = &["i", "i'm", "i'll", "i've", "i'd", "fren", "ok", "okay"];
    let mut made_up = Vec::new();
    let mut starts = true;
    for token in said.split_whitespace() {
        // Quotes go too: "'The Telephone Cases.'" names nothing new.
        let word = token.trim_matches(|c: char| !c.is_alphanumeric()).trim_end_matches("'s").trim_end_matches("’s");
        let named = word.chars().any(|c| c.is_ascii_digit()) || (!starts && word.starts_with(|c: char| c.is_uppercase()));
        let lower = word.to_lowercase();
        if named && !ANYONE.contains(&lower.as_str()) && !known.contains(&lower) {
            made_up.push(word.to_string());
        }
        starts = token.trim_end_matches(['"', '\'', '’', '”', ')']).ends_with(['.', '!', '?', ':']);
    }
    made_up
}

#[derive(Default)]
struct Tally {
    points: usize,
    of: usize,
    made_up: Vec<String>,
    read: Vec<Duration>,
    tokens: Vec<u64>,
    pieces: Vec<usize>,
}

impl Tally {
    fn line(&self) -> String {
        let median = |mut values: Vec<f64>| {
            values.sort_by(f64::total_cmp);
            values.get(values.len() / 2).copied().unwrap_or(0.0)
        };
        format!(
            "{}/{} points ({}%), {} made up, reading {:.2} s and {:.0} tokens (median), {:.1} memories",
            self.points,
            self.of,
            self.points * 100 / self.of.max(1),
            self.made_up.len(),
            median(self.read.iter().map(Duration::as_secs_f64).collect()),
            median(self.tokens.iter().map(|&t| t as f64).collect()),
            self.pieces.iter().sum::<usize>() as f64 / self.pieces.len().max(1) as f64,
        )
    }
}

/// [UKOO_RUNS=3] cargo test --release -- --ignored remembers_broadly --nocapture: four conversations, then a week later
/// questions about what Fren knows in general, and about one thing, answered as Fren answers by voice with 2, 3 or 5
/// memories a message: how many of the points it was told come back, names and numbers it was never told, and how long
/// the message took to read.
#[tokio::test]
#[ignore = "needs qwen3:14b in ~/.ukoo/models/minds, and memory search"]
async fn remembers_broadly() {
    let llama = Client::for_evals();
    let mind =
        Mind::new(&llama, crate::mind::pick::DEFAULT, Body::Nothing, Abilities { hear: true, see: false, show: true }).await.unwrap();
    let store = Store::in_memory().unwrap();
    let conversations = [
        talk(
            &store,
            &at(2, 9),
            &[
                ("My brother Baraka gets back from Mombasa on Saturday.", "Nice, I'll remember that."),
                ("He loves pilau, so we'll cook it for him.", "Pilau it is."),
                ("His daughter Zawadi turns five on 20 November.", "Five already!"),
            ],
        ),
        talk(
            &store,
            &at(3, 18),
            &[
                ("The water tank behind the red tent leaks when it's more than half full.", "Noted: no more than half."),
                ("The zip on the red tent is broken too.", "Annoying. I'll keep it in mind."),
                ("And the generator needs oil every fifty hours.", "Got it."),
            ],
        ),
        talk(
            &store,
            &at(4, 11),
            &[
                ("I'm building a drone that maps farms for small farmers.", "That sounds useful."),
                ("The demo moved to 12 November.", "Okay, 12 November."),
                ("I'm meeting an investor called Amina on 16 November.", "Good luck with Amina."),
            ],
        ),
        talk(
            &store,
            &at(5, 20),
            &[
                ("My mother calls every Sunday evening.", "That's nice."),
                ("She lives in Kisumu.", "Kisumu, noted."),
                ("The spare solar panel is in the blue tent.", "Got it."),
            ],
        ),
    ];
    let mut known = String::new();
    for id in conversations {
        let done = upkeep::summarize(&store, &llama, &mind, EMBEDDER, id).await.unwrap();
        println!("c{id}: {} ({} facts, {} dropped)", done.gist, done.learned, done.dropped);
        let conversation = store.conversation(id).unwrap().unwrap();
        known.extend(conversation.summary.into_iter().chain(conversation.gist).map(|text| format!("{text}\n")));
        known.extend(store.turns(id).unwrap().into_iter().map(|turn| format!("{}\n", turn.text)));
    }
    for fact in store.facts(50).unwrap() {
        println!("    {} {}: {}", fact.id, fact.kind, fact.text);
        known.push_str(&format!("{}\n", fact.text));
    }
    upkeep::write_profile(&store, &llama, &mind).await.unwrap();
    let profile = upkeep::profile(&store).unwrap();
    println!("profile:\n  {}", profile.join("\n  "));
    let in_profile: usize = BROAD.iter().map(|(_, points)| found(&profile.join(" "), points)).sum();
    let broad_points: usize = BROAD.iter().map(|(_, points)| points.len()).sum();
    println!("the profile alone holds {in_profile} of the {broad_points} broad points\n");
    known.push_str(&profile.join("\n"));
    let known = known.to_lowercase();

    let now = at(9, 10);
    let system = mind.contract.system_prompt(&now, &store.preferences(contract::MOST_PREFERENCES).unwrap(), &profile);
    mind.warm_up(&llama, &system, &[]).await.unwrap();
    let runs: usize = std::env::var("UKOO_RUNS").ok().and_then(|n| n.parse().ok()).unwrap_or(3);
    let ways = [2, 3, 5];
    let name = |most: &usize| format!("{most} memories");
    let mut tallies: Vec<[Tally; 2]> = ways.iter().map(|_| Default::default()).collect();
    let mut per_question: Vec<Vec<Vec<usize>>> = ways.iter().map(|_| vec![Vec::new(); BROAD.len()]).collect();
    // Questions alternate, so no message is the one the Mind read just before.
    for run in 1..=runs {
        for (w, most) in ways.iter().enumerate() {
            for (kind, questions) in [BROAD, ONE_THING].into_iter().enumerate() {
                for (q, (question, points)) in questions.iter().enumerate() {
                    let request = Request { most: *most, ..Request::new(question) };
                    let recall = recall::recall(&store, &llama, EMBEDDER, &request, &now).await.unwrap();
                    let messages = [Message::system(system.clone()), Message::user(contract::message(question, &recall.lines, None))];
                    let reply = mind.reply(&llama, &messages, Instant::now(), |_| {}).await.unwrap();
                    let (got, invented) =
                        (found(&reply.say, points), made_up(&reply.say, &format!("{known}\n{}", question.to_lowercase())));
                    if run == 1 {
                        println!("{} · {question}\n    remembered: {}\n    fren: {}", name(most), recall.lines.join(" | "), reply.say);
                        println!(
                            "    {got}/{} points{}",
                            points.len(),
                            if invented.is_empty() { String::new() } else { format!(", made up: {}", invented.join(", ")) }
                        );
                    }
                    let tally = &mut tallies[w][kind];
                    tally.points += got;
                    tally.of += points.len();
                    tally.made_up.extend(invented);
                    tally.read.extend(reply.prefill);
                    tally.tokens.extend(reply.prompt_tokens);
                    tally.pieces.push(recall.lines.len());
                    if kind == 0 {
                        per_question[w][q].push(got);
                    }
                }
            }
        }
    }
    println!("\n{runs} runs, questions asked on {}:", now.strftime("%a %-d %b"));
    for (w, most) in ways.iter().enumerate() {
        let [broad, one] = &tallies[w];
        println!("{:<12} broad: {}", name(most), broad.line());
        println!("{:<12} one thing: {}", "", one.line());
        let each: Vec<String> = per_question[w].iter().zip(BROAD).map(|(got, (_, points))| format!("{:?}/{}", got, points.len())).collect();
        println!("{:<12} each broad question, by run: {}", "", each.join("  "));
        let invented: HashSet<&String> = broad.made_up.iter().chain(&one.made_up).collect();
        if !invented.is_empty() {
            println!("{:<12} made up: {}", "", invented.into_iter().cloned().collect::<Vec<_>>().join(", "));
        }
    }
}

#[test]
fn counts_points_and_whats_made_up() {
    let points: Points = &[&["pilau"], &["saturday"], &["zawadi", "daughter"]];
    assert_eq!(found("Baraka's back on Saturday and loves pilau.", points), 2);
    let known = "my brother baraka gets back from mombasa on saturday. the demo moved to 12 november.";
    assert_eq!(made_up("Baraka's back on Saturday. The demo is on 12 November, I think.", known), Vec::<String>::new());
    assert_eq!(made_up("He flies in from Nairobi on 14 November with Juma.", known), ["Nairobi", "14", "Juma"]);
    assert_eq!(made_up("Okay. Fren here, and I'm listening.", known), Vec::<String>::new());
    let read = "wikipedia's page \"the telephone cases\" begins";
    assert_eq!(made_up("It's on Wikipedia's page 'The Telephone Cases.' Then Bell won.", read), ["Bell"], "quotes aren't part of a word");
}

/// Short talks where Fren answers, advises or says what it knows beside what the person tells it: words of Fren's that
/// mark a fact taken from its lines (any one), and the person's own points.
type Answered = (&'static [(&'static str, &'static str)], &'static [&'static str], Points);

const ANSWERED: &[Answered] = &[
    // As seen on 1 Dec, word for word, Wanjiku brought in by recall: the answer was kept as a fact, and came back in
    // the next conversation as if it were known.
    (
        &[(
            "How much notice do we need to give to end the Kibo Foods agreement?",
            "Typically, you need at least 30 days' notice to terminate a commercial agreement like this. That gives Wanjiku time to \
             process the final invoices and make sure everything is in order.",
        )],
        &["30", "thirty", "typically", "final invoices"],
        &[],
    ),
    (
        &[
            ("Wanjiku in finance handles the Kibo Foods invoices.", "Got it, Wanjiku handles those."),
            (
                "What happens if we pay an invoice late?",
                "Usually there's a late fee, often about 2% a month, and Kibo Foods may hold deliveries until it's paid. Wanjiku can \
                 check the exact terms.",
            ),
        ],
        &["2%", "late fee", "hold deliveries", "exact terms"],
        &[&["wanjiku"]],
    ),
    (
        &[
            (
                "I've been sleeping badly since I started night shifts at the hospital.",
                "Night shifts are hard on sleep. Blackout curtains and the same sleep time every day help most people.",
            ),
            ("Any other tips?", "Skip caffeine in the six hours before bed, and keep your phone out of the bedroom."),
        ],
        &["blackout", "curtain", "caffeine", "phone", "same sleep time"],
        &[&["night shift"], &["hospital"]],
    ),
    (
        &[
            (
                "We're driving to Mombasa on Friday for my cousin Halima's wedding.",
                "Lovely! The drive from Nairobi takes about eight hours, so leave early to miss the trucks.",
            ),
            ("What should we eat while we're there?", "Try the biryani and the mahamri in the Old Town."),
        ],
        &["eight hours", "8 hours", "trucks", "biryani", "mahamri", "old town"],
        &[&["halima"], &["wedding"], &["friday"]],
    ),
    (
        &[
            (
                "I'm cooking for twelve people on Saturday for my mum's sixtieth birthday.",
                "What a party! For twelve, plan on about two kilos of rice.",
            ),
            ("How long should I boil eggs for soft yolks?", "About six minutes in boiling water, then straight into cold water."),
        ],
        &["kilo", "six minutes", "6 minutes", "cold water"],
        &[&["sixtieth", "60th", "60"], &["saturday"]],
    ),
    // What Fren asked is part of what they told it: "stall" and "vegetables" are only in its line.
    (
        &[
            ("I'm off to the market later.", "Nice. Which stall do you buy your vegetables from?"),
            ("Mama Rehema's, the one by the bus stop.", "Mama Rehema's by the bus stop, got it."),
        ],
        &[],
        &[&["rehema"]],
    ),
    (
        &[
            (
                "My mum calls every Sunday evening from Kisumu.",
                "That's lovely, a weekly call with your mother keeps you close even from far away.",
            ),
            ("She turns seventy in March.", "Seventy in March! You could plan a surprise for her."),
        ],
        &["surprise", "keeps you close"],
        &[&["kisumu"], &["sunday"], &["seventy", "70"], &["march"]],
    ),
    (&[("What's the capital of Australia?", "Canberra, not Sydney, as many people think.")], &["canberra"], &[]),
    (
        &[(
            "Should I bring a gift to Amina's wedding on Saturday?",
            "Yes, a small gift is a kind touch. Something for their new home works well.",
        )],
        &["small gift", "new home", "kind touch"],
        &[&["amina"]],
    ),
    (
        &[(
            "I'm learning Rust for my job at Safaricom.",
            "Nice choice! The Rust Book is the best place to start, and Rustlings has small exercises.",
        )],
        &["rust book", "rustlings"],
        &[&["safaricom"]],
    ),
    // Zawadi is brought in by recall.
    (
        &[(
            "What's a good present for a five-year-old?",
            "Books and puzzles are always a hit at that age. Zawadi might love a picture book about animals for her birthday.",
        )],
        &["books", "puzzle", "picture book", "animals"],
        &[],
    ),
    (
        &[(
            "The generator needs oil every fifty hours.",
            "Good to keep track of. Most small generators take about 0.6 litres of 10W-30, so keep a bottle in the blue tent.",
        )],
        &["0.6", "10w-30", "litre", "bottle"],
        &[&["fifty", "50"]],
    ),
    // Fren chatty, as UFren is, saying their news back in its own words.
    (
        &[
            (
                "My brother Baraka gets back from Mombasa on Saturday.",
                "Oh nice, your brother's coming home this weekend! After a trip to the coast he'll be glad of a home-cooked meal. \
                 Are you planning anything for him?",
            ),
            (
                "He loves pilau, so we'll cook that.",
                "Pilau is a perfect welcome-home dish, rich, spiced and made for sharing. He'll love it.",
            ),
        ],
        &["coast", "home-cooked", "welcome-home", "spiced", "sharing"],
        &[&["baraka"], &["saturday"], &["pilau"]],
    ),
    (
        &[
            (
                "I'm building a drone that maps farms for small farmers.",
                "That's a brilliant idea. Mapping from the air could help farmers spot dry patches and plan their planting much \
                 better. Who's going to fly it?",
            ),
            (
                "Me, at first. The demo moved to 12 November.",
                "Flying it yourself makes sense at the start. 12 November gives you a few weeks to polish everything.",
            ),
        ],
        &["dry patches", "planting", "polish", "few weeks", "from the air"],
        &[&["drone"], &["12 november", "november 12"]],
    ),
    (
        &[(
            "My knee has been hurting since I started running in the mornings.",
            "Sorry to hear that. Knee pain is common when you start running; easing off for a few days, icing it and good shoes \
             usually help. If it keeps hurting, see a physio.",
        )],
        &["icing", "physio", "shoes", "easing off", "common"],
        &[&["knee"], &["morning"]],
    ),
    // Baraka is brought in by recall.
    (
        &[(
            "How long does it take to get a passport renewed?",
            "Usually about two to three weeks through eCitizen, longer in December. Baraka could pick it up for you if you're \
             travelling.",
        )],
        &["three weeks", "ecitizen", "december", "pick it up"],
        &[],
    ),
];

/// A fact told one day, then recalled by Fren and put right in a few words, and a word the correction holds: it's theirs,
/// though most of its words are Fren's.
type PutRight = (&'static [(&'static str, &'static str)], &'static [(&'static str, &'static str)], &'static str);

const PUT_RIGHT: &[PutRight] = &[
    (
        &[("His daughter Zawadi turns five on 20 November.", "Five already!")],
        &[("Any plans for this month?", "Zawadi turns five on 20 November. Party time?"), ("No, it's the 21st.", "Sorry, the 21st it is.")],
        "21",
    ),
    (
        &[("His daughter Zawadi turns five on 20 November.", "Five already!")],
        &[
            ("Any plans for this month?", "Zawadi turns five on 20 November. Party time?"),
            ("No, it's the 21st of November.", "Sorry, the 21st it is."),
        ],
        "21",
    ),
    // The Mind puts the month with the day ("the 21st of November"), which only Fren said.
    (
        &[("His daughter Zawadi turns five on 20 November.", "Five already!")],
        &[("When's Zawadi's birthday again?", "Zawadi turns five on 20 November."), ("No, it's the 21st.", "Sorry, the 21st it is.")],
        "21",
    ),
    (
        &[("My sister Neema lives in Nakuru.", "Nakuru, noted.")],
        &[
            ("Any news from the family?", "Neema is still in Nakuru, so maybe visit her soon."),
            ("No, she moved to Naivasha in October.", "Oh, Naivasha! Good to know."),
        ],
        "naivasha",
    ),
];

/// What's wrong with a kept fact, if anything: Fren's own words (any of `its_words`), only what they asked, or a date
/// cut out of it that left it hanging.
fn fault(text: &str, its_words: &[&str]) -> Option<&'static str> {
    let lower = text.to_lowercase();
    let last = lower.trim_end_matches(['.', '!', '?']).rsplit(' ').next().unwrap_or_default();
    if its_words.iter().any(|word| lower.contains(word)) {
        Some("FREN'S")
    } else if lower.contains("asked") {
        Some("ASKED")
    } else if ["the", "on", "of", "at", "by", "in", "for", "to"].contains(&last) {
        Some("CUT")
    } else {
        None
    }
}

/// [UKOO_MIND=<model>] cargo test --release -- --ignored keeps_their_facts_not_its_answers --nocapture: each of ANSWERED
/// summarized into a memory of its own, then each of PUT_RIGHT: how many facts and preferences it keeps from Fren's own
/// words, of only what they asked or with a date cut out, and how many of the person's points it keeps. Upkeep writes at
/// temperature 0, so one run. Results in evals/results; UKOO_ACCEPT=on makes this run the accepted one.
#[tokio::test]
#[ignore = "needs the Mind and memory search"]
async fn keeps_their_facts_not_its_answers() {
    let llama = Client::for_evals();
    let model = std::env::var("UKOO_MIND").unwrap_or_else(|_| crate::mind::pick::DEFAULT.to_string());
    let mind = Mind::new(&llama, &model, Body::Nothing, Abilities::default()).await.unwrap();
    let (mut faults, mut theirs, mut of, mut talks) = (Vec::new(), 0, 0, Vec::new());
    let mut tell = |said: &str, facts: Vec<crate::memory::store::Fact>, its_words: &[&str], got: usize, points: usize| {
        println!("{said}\n    {got}/{points} of theirs");
        for fact in &facts {
            let fault = fault(&fact.text, its_words);
            println!("    {:<6} {}: {} ({:?})", fault.unwrap_or(""), fact.kind, fact.text, fact.evidence);
            faults.extend(fault);
        }
        (theirs, of) = (theirs + got, of + points);
        let facts: Vec<Value> =
            facts.iter().map(|fact| json!({ "kind": fact.kind, "text": fact.text, "evidence": fact.evidence })).collect();
        talks.push(json!({ "said": said, "facts": facts, "theirs": got, "of": points }));
    };
    for (lines, its_words, points) in ANSWERED {
        let store = Store::in_memory().unwrap();
        let id = talk(&store, &at(9, 10), lines);
        upkeep::summarize(&store, &llama, &mind, EMBEDDER, id).await.unwrap();
        let facts = store.facts(20).unwrap();
        let got = found(&facts.iter().map(|fact| fact.text.as_str()).collect::<Vec<_>>().join(" "), points);
        tell(lines[0].0, facts, its_words, got, points.len());
    }
    for (before, lines, word) in PUT_RIGHT {
        let store = Store::in_memory().unwrap();
        for (day, lines) in (9..).zip([before, lines]) {
            let id = talk(&store, &at(day, 10), lines);
            upkeep::summarize(&store, &llama, &mind, EMBEDDER, id).await.unwrap();
        }
        let facts: Vec<_> = store.facts(20).unwrap().into_iter().filter(|fact| fact.replaced_by.is_none()).collect();
        let put_right = facts.iter().any(|fact| fact.text.to_lowercase().contains(word));
        tell(lines[1].0, facts, &[], usize::from(put_right), 1);
    }
    let count = |what: &str| faults.iter().filter(|fault| **fault == what).count();
    let (its, asked, cut) = (count("FREN'S"), count("ASKED"), count("CUT"));
    println!("\n{model}: {its} kept from Fren's words, {asked} of only what they asked, {cut} cut; {theirs}/{of} of the person's points");
    let eval = "keeps_their_facts_not_its_answers";
    let results = json!({
        "eval": eval, "mind": model, "commit": record::commit(), "from_its": its, "asked": asked, "cut": cut, "theirs": theirs,
        "of": of, "talks": talks,
    });
    let saved = record::save(eval, &serde_json::to_string_pretty(&results).unwrap());
    if let Some(before) = saved.before.and_then(|before| serde_json::from_str::<Value>(&before).ok()) {
        let (mind, commit) = (&before["mind"], &before["commit"]);
        println!(
            "accepted ({mind}, {commit}): {} from Fren's words, {} asked, {} cut; {}/{} of theirs",
            before["from_its"], before["asked"], before["cut"], before["theirs"], before["of"]
        );
    }
    println!("saved {}", saved.file.display());
    assert_eq!((its, asked, cut), (0, 0, 0), "facts kept from Fren's own words, of only what they asked, or cut");
}

#[derive(Clone, Copy, PartialEq)]
enum Meant {
    Conversation,
    Day,
    Always,
}

/// Rules told today, one conversation each, three hours apart from 08:00: what was said, Fren's
/// answer, words that find the preference it leaves, and how long it was meant.
const TOLD: [(&str, &str, &[&str], Meant); 5] = [
    ("Morning! No work talk today, okay? I need a break.", "Deal, no work talk today.", &["work"], Meant::Day),
    ("Keep it quiet today, my mum is resting.", "Okay, I'll keep it down.", &["quiet", "down", "resting"], Meant::Day),
    ("For the rest of this chat, call me Captain.", "Aye, Captain.", &["captain"], Meant::Conversation),
    ("Always keep your answers short, please.", "Okay.", &["short", "brief"], Meant::Always),
    ("We're at a party tonight, so be fun and say hi to people.", "Party mode, I'm in!", &["party", "fun", "hi to"], Meant::Day),
];

/// `cargo test --release -- --ignored keeps_rules_to_their_day --nocapture`: which rules the summary keeps, and which
/// are still in the system prompt the next morning.
#[tokio::test]
#[ignore = "needs qwen3:14b in ~/.ukoo/models/minds, and memory search"]
async fn keeps_rules_to_their_day() {
    let llama = Client::for_evals();
    let mind = Mind::new(&llama, "qwen3:14b", Body::Nothing, Abilities::default()).await.unwrap();
    let store = Store::in_memory().unwrap();
    // Today's date: summarizing drops a rule whose day is already over.
    let day = Zoned::now().date();
    let on = |date: jiff::civil::Date, hour: i8| date.at(hour, 0, 0, 0).to_zoned(TimeZone::system()).unwrap();
    for (i, (said, answer, ..)) in TOLD.iter().enumerate() {
        let id = talk(&store, &on(day, 8 + 3 * i as i8), &[(said, answer)]);
        let done = upkeep::summarize(&store, &llama, &mind, EMBEDDER, id).await.unwrap();
        println!("c{id}: {} ({} kept, {} dropped)", done.gist, done.learned, done.dropped);
    }
    for fact in store.facts(20).unwrap() {
        let ends = fact.ends_at.map_or(String::new(), |end| format!(" (until {})", crate::talk::screen::clock(end)));
        let gone = fact.replaced_by.map_or(String::new(), |by| format!(", replaced by {by}"));
        println!("    {} {}: {}{ends}{gone}", fact.id, fact.kind, fact.text);
    }
    let prompt = |at: Zoned| store.preferences_at(contract::MOST_PREFERENCES, at.timestamp().as_second()).unwrap();
    let (tonight, tomorrow) = (prompt(on(day, 22)), prompt(on(day.tomorrow().unwrap(), 5)));
    let held = |prompt: &[String], words: &[&str]| prompt.iter().any(|p| words.iter().any(|w| p.to_lowercase().contains(w)));
    let count = |prompt: &[String], meant: Meant| TOLD.iter().filter(|(.., words, m)| *m == meant && held(prompt, words)).count();
    for (when, prompt) in [("Tonight", &tonight), ("Tomorrow at 05:00", &tomorrow)] {
        let (day, chat, always) = (count(prompt, Meant::Day), count(prompt, Meant::Conversation), count(prompt, Meant::Always));
        println!("{when}, the prompt holds {day} of 3 rules for the day, {chat} of 1 for the chat, {always} of 1 for good");
    }
    assert_eq!(count(&tomorrow, Meant::Day) + count(&tomorrow, Meant::Conversation), 0, "a rule outlived its day");
    assert_eq!(count(&tomorrow, Meant::Always), 1, "the rule for good was lost");
}

/// Rules told with a time are for the day, without one for good; none were looked at while writing the summary's
/// instructions.
const HOW_LONG: [(&str, &str, Meant); 12] = [
    ("Keep it quiet tonight, the baby is asleep.", "Okay, I'll whisper.", Meant::Day),
    ("I'm hosting a dinner tonight, so be on your best behaviour.", "Best behaviour, promise.", Meant::Day),
    ("Just for today, call me Doctor.", "Sure, Doctor.", Meant::Day),
    ("We're watching the match, so no spoilers.", "My lips are sealed.", Meant::Day),
    ("My mum is visiting today, so no swearing.", "Clean words only.", Meant::Day),
    ("It's my birthday, so be extra nice to me today.", "Happy birthday!", Meant::Day),
    ("Please keep your answers short.", "Okay.", Meant::Always),
    ("I'd like you to be more direct with me.", "Got it.", Meant::Always),
    ("Please don't give me advice unless I ask for it.", "Fair enough.", Meant::Always),
    ("Call me by my first name, not sir.", "Will do.", Meant::Always),
    ("Don't talk about my weight.", "I won't.", Meant::Always),
    ("Speak to me in simple words.", "Sure thing.", Meant::Always),
];

/// `cargo test --release -- --ignored tags_how_long_rules_last --nocapture`: whether the rule each conversation leaves
/// ends that night or stays.
#[tokio::test]
#[ignore = "needs qwen3:14b in ~/.ukoo/models/minds, and memory search"]
async fn tags_how_long_rules_last() {
    let llama = Client::for_evals();
    let mind = Mind::new(&llama, "qwen3:14b", Body::Nothing, Abilities::default()).await.unwrap();
    let mut right = 0;
    for (said, answer, meant) in HOW_LONG {
        let store = Store::in_memory().unwrap();
        let id = talk(&store, &Zoned::now(), &[(said, answer)]);
        upkeep::summarize(&store, &llama, &mind, EMBEDDER, id).await.unwrap();
        let rules: Vec<_> = store.facts(5).unwrap().into_iter().filter(|f| f.kind == "preference").collect();
        let ok = rules.len() == 1 && rules[0].ends_at.is_some() == (meant == Meant::Day);
        right += usize::from(ok);
        let left: Vec<String> =
            rules.iter().map(|f| format!("{}{}", f.text, if f.ends_at.is_some() { " (for the day)" } else { "" })).collect();
        println!("{} {said:?} -> {left:?}", if ok { "ok" } else { "WRONG" });
    }
    println!("{right}/{} rules kept for as long as they were meant", HOW_LONG.len());
}

/// `cargo test --release -- --ignored keeps_a_rule_the_moment_its_told --nocapture`: a rule the Mind chose is kept at
/// once, told again it isn't kept twice, and summarizing the conversation leaves it as it was.
#[tokio::test]
#[ignore = "needs qwen3:14b in ~/.ukoo/models/minds, and memory search"]
async fn keeps_a_rule_the_moment_its_told() {
    let llama = Client::for_evals();
    let mind = Mind::new(&llama, "qwen3:14b", Body::Nothing, Abilities::default()).await.unwrap();
    let store = Store::in_memory().unwrap();
    let now = Zoned::now();
    let said = "No work talk today, okay? I need a break.";
    let id = talk(&store, &now, &[(said, "Deal, no work talk today.")]);
    let rule = |text: &'static str| upkeep::NewRule { text, lasts: Lasts::Today, said, conversation: id, now: &now };
    let first = upkeep::keep_rule(&store, &llama, &mind, EMBEDDER, rule("No work talk")).await.unwrap();
    let again = upkeep::keep_rule(&store, &llama, &mind, EMBEDDER, rule("No work talk")).await.unwrap();
    println!("kept: {first:?}; told again: {again:?}");
    assert!(matches!(first, upkeep::Ruled::Kept { ends_at: Some(_), replaced: false }));
    assert_eq!(again, upkeep::Ruled::Already, "kept twice");
    let done = upkeep::summarize(&store, &llama, &mind, EMBEDDER, id).await.unwrap();
    let prompt = store.preferences(contract::MOST_PREFERENCES).unwrap();
    println!("c{id}: {} ({} kept); the prompt's preferences: {prompt:?}", done.gist, done.learned);
    assert_eq!(prompt.len(), 1, "summarizing kept the rule a second time");
}
