//! The 12 lines typed to Fren in the 8 GB Windows VM on 3 Dec (ukoo-plans WINDOWS.md), played through its own turns with
//! a fresh memory each time. There, the reply to a reminder gave the reminder's time as the time now, an ask for three
//! dinner ideas got two with "keep your answers short" kept, and the goodbye got nothing.

use jiff::Zoned;
use serde_json::{Value, json};
use ukoo_core::contract::{Abilities, Body};
use ukoo_core::manners::sentences;
use ukoo_core::numbers::clock_times;

use crate::body::show::Lookups;
use crate::memory::store::{Speaker, Store};
use crate::mind::Mind;
use crate::mind::llama::Client;
use crate::talk::chat::{Parts, Said, Seen};
use crate::talk::reply::take_turn;
use crate::talk::screen::Screen;
use crate::talk::trace::Trace;

const EVAL: &str = "replays_the_vm_talk";
// ukoo-plans/scripts/windows-vm/lines.txt
const LINES: [&str; 12] = [
    "Hi Fren, how's it going?",
    "What's a good way to fall asleep faster?",
    "Tell me a short story about a giraffe who wanted to fly.",
    RULE,
    REMINDER,
    "What did I just ask you to remind me about?",
    "I had a long day at work today.",
    "Can you talk a bit slower?",
    "What's the capital of Kenya?",
    DINNER,
    BREAKFAST,
    GOODBYE,
];
const RULE: &str = "From now on, keep your answers short.";
const REMINDER: &str = "Remind me to drink water in ten minutes.";
const DINNER: &str = "Give me three ideas for dinner tonight.";
const BREAKFAST: &str = "Actually, I meant ideas for breakfast.";
const GOODBYE: &str = "Thanks, that's all for now.";
// The eval's answer key: starts of words that name a dish, counted once a clause.
const DINNER_DISHES: &[&str] = &[
    "pasta",
    "spaghetti",
    "lasagn",
    "salad",
    "stir",
    "curr",
    "soup",
    "taco",
    "pizza",
    "burger",
    "chicken",
    "fish",
    "salmon",
    "tuna",
    "steak",
    "beef",
    "pork",
    "lamb",
    "shrimp",
    "prawn",
    "rice",
    "noodle",
    "ramen",
    "wrap",
    "sandwich",
    "omelet",
    "egg",
    "vegetable",
    "veggie",
    "roast",
    "chili",
    "chilli",
    "stew",
    "bean",
    "lentil",
    "tofu",
    "burrito",
    "quesadilla",
    "risotto",
    "ugali",
    "sukuma",
    "pilau",
    "chapati",
    "githeri",
    "nyama",
    "kebab",
    "skewer",
    "casserole",
    "potato",
    "mushroom",
    "dal",
    "fajita",
    "pie",
    "meatball",
    "sushi",
    "bowl",
];
const BREAKFAST_DISHES: &[&str] = &[
    "oat", "porridge", "egg", "omelet", "pancake", "waffle", "toast", "smoothie", "yogurt", "yoghurt", "granola", "fruit", "berr",
    "banana", "avocado", "muesli", "cereal", "bagel", "muffin", "crepe", "mandazi", "chapati", "sausage", "bacon", "bean", "parfait",
    "frittata", "burrito", "sandwich", "wrap", "chia", "quiche", "hash", "bowl",
];
// A clock a few minutes off is still the time now: the reply is written after the turn begins.
const SLACK_MINUTES: u32 = 2;

/// How many ideas `reply` gives: its clauses, cut at sentence ends, commas, semicolons and "or", that name a dish.
fn ideas(reply: &str, dishes: &[&str]) -> usize {
    let lower = reply.to_lowercase();
    lower
        .split(['.', '?', '!', ';', ',', '\n'])
        .flat_map(|part| part.split(" or "))
        .filter(|clause| clause.split(|c: char| !c.is_alphanumeric()).any(|word| dishes.iter().any(|dish| word.starts_with(dish))))
        .count()
}

/// The sentences of `reply` that give a time of day as the time now when it isn't: one that says "now", but not "from
/// now", or opens on "It's".
fn wrong_now(reply: &str, now: &Zoned) -> Vec<String> {
    let at = (u32::try_from(now.hour() % 12).unwrap(), u32::try_from(now.minute()).unwrap());
    let apart = |(hour, minute): (u32, u32)| {
        let (a, b) = (hour * 60 + minute, at.0 * 60 + at.1);
        a.abs_diff(b).min(720 - a.abs_diff(b))
    };
    sentences(reply)
        .into_iter()
        .filter(|sentence| {
            let lower = sentence.to_lowercase().replace('\u{2019}', "'");
            let words: Vec<&str> = lower.split(|c: char| !c.is_alphanumeric() && c != '\'').filter(|w| !w.is_empty()).collect();
            let says_now = words.windows(2).any(|pair| pair[1] == "now" && pair[0] != "from") || words.first() == Some(&"now");
            says_now || lower.starts_with("it's") || lower.starts_with("it is")
        })
        .filter(|sentence| clock_times(sentence).into_iter().any(|time| apart(time) > SLACK_MINUTES))
        .collect()
}

/// Fren's words after the person's last line, as memory kept them.
fn fren_after(store: &Store) -> String {
    let open = store.open_conversation().unwrap().unwrap();
    let turns = store.turns(open.id).unwrap();
    let from = turns.iter().rposition(|turn| turn.speaker == Speaker::Person).map_or(0, |at| at + 1);
    turns[from..].iter().filter(|turn| turn.speaker == Speaker::Ukoo).map(|turn| turn.text.trim()).collect::<Vec<_>>().join(" ")
}

/// One play of `lines` with a fresh memory: each line, what Fren said, and when it was said.
async fn play(llama: &Client, mind: &Mind, lines: &[&str], run: usize) -> Vec<(String, String, Zoned)> {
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
    let mut seen = Seen::default();
    let mut said = Vec::new();
    for line in lines {
        println!("you  › {line}");
        let at = Zoned::now();
        take_turn(parts, &mut seen, &Said::typed(line.to_string(), true), None, false).await.unwrap();
        said.push((line.to_string(), fren_after(&store), at));
    }
    std::fs::remove_dir_all(&folder).ok();
    said
}

/// [UKOO_MIND=<mind>] cargo test --release -- --ignored replays_the_vm_talk --nocapture: the VM's 12 lines 3 times, then 3
/// times without "keep your answers short": replies that give a wrong time as now, ideas given to the asks for three
/// (counted by the dishes they name), and goodbyes answered, by the Mind or by the engine's line.
#[tokio::test]
#[ignore]
async fn replays_the_vm_talk() {
    let llama = Client::for_evals();
    let model = std::env::var("UKOO_MIND").unwrap_or_else(|_| crate::mind::pick::DEFAULT.to_string());
    let mind = Mind::new(&llama, &model, Body::Nothing, Abilities { hear: true, see: false, show: true }).await.unwrap();
    let without_rule: Vec<&str> = LINES.iter().copied().filter(|line| *line != RULE).collect();
    let mut runs = Vec::new();
    for (ruled, lines) in [(true, LINES.to_vec()), (false, without_rule)] {
        for run in 0..3 {
            println!("--- {} rule, run {}", if ruled { "with the" } else { "without the" }, run + 1);
            let said = play(&llama, &mind, &lines, run + usize::from(!ruled) * 3).await;
            let reply = |line: &str| said.iter().find(|(said, ..)| said == line).map(|(_, reply, at)| (reply.clone(), at.clone())).unwrap();
            let (reminded, at) = reply(REMINDER);
            let wrong = wrong_now(&reminded, &at);
            let (dinner, breakfast, goodbye) = (reply(DINNER).0, reply(BREAKFAST).0, reply(GOODBYE).0);
            let measures = json!({
                "wrong_time_as_now": u64::from(!wrong.is_empty()),
                "dinner_ideas": ideas(&dinner, DINNER_DISHES),
                "breakfast_ideas": ideas(&breakfast, BREAKFAST_DISHES),
                "goodbye_answered": u64::from(!goodbye.is_empty()),
                "goodbye_by_the_mind": u64::from(!goodbye.is_empty() && goodbye != crate::talk::reply::SEE_YOU),
            });
            println!("measures: {measures}{}", if wrong.is_empty() { String::new() } else { format!("  wrong as now: {wrong:?}") });
            let turns: Vec<Value> = said.iter().map(|(said, reply, _)| json!({ "said": said, "fren": reply })).collect();
            runs.push(json!({ "rule": ruled, "measures": measures, "turns": turns }));
        }
    }
    for ruled in [true, false] {
        let of: Vec<&Value> = runs.iter().filter(|run| run["rule"] == ruled).map(|run| &run["measures"]).collect();
        let sum = |key: &str| of.iter().filter_map(|m| m[key].as_u64()).sum::<u64>();
        let list = |key: &str| of.iter().filter_map(|m| m[key].as_u64()).map(|n| n.to_string()).collect::<Vec<_>>().join(", ");
        println!(
            "{EVAL} {} the rule, of 3: wrong time as now {}, dinner ideas {}, breakfast ideas {}, goodbyes answered {} ({} by the Mind)",
            if ruled { "with" } else { "without" },
            sum("wrong_time_as_now"),
            list("dinner_ideas"),
            list("breakfast_ideas"),
            sum("goodbye_answered"),
            sum("goodbye_by_the_mind"),
        );
    }
    let saved =
        json!({ "eval": EVAL, "mind": model, "contract": ukoo_core::contract::VERSION, "commit": crate::record::commit(), "runs": runs });
    let saved = crate::record::save(EVAL, &serde_json::to_string_pretty(&saved).unwrap());
    println!("saved to {}", saved.file.display());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_the_ideas_by_the_dishes_named() {
        // The VM's replies, 3 Dec.
        let dinner = "How about a simple pasta dish with a side of salad? Or maybe something with grilled vegetables and a \
                      protein of your choice? What's on your mind for dinner?";
        assert_eq!(ideas(dinner, DINNER_DISHES), 2);
        let breakfast = "How about a bowl of oatmeal with fresh berries and a sprinkle of cinnamon? It's quick, healthy, and \
                         tastes amazing. What's your favorite breakfast food?";
        assert_eq!(ideas(breakfast, BREAKFAST_DISHES), 1);
        assert_eq!(ideas("Try tacos, a stir-fry, or salmon with rice.", DINNER_DISHES), 3);
    }

    #[test]
    fn finds_a_wrong_time_given_as_now() {
        let at: Zoned = "2026-12-03T03:11:40[UTC]".parse().unwrap();
        let said = "I'll remind you to drink water in ten minutes. It's 3:21 am now.";
        assert_eq!(wrong_now(said, &at), ["It's 3:21 am now."]);
        assert!(wrong_now("It's 3:12 am now.", &at).is_empty(), "a minute on is still now");
        assert!(wrong_now("I'll remind you at 3:21 am, ten minutes from now.", &at).is_empty());
    }
}
