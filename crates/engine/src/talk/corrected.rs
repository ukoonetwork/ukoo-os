//! A corrected ask sent to a live Mind as before (the correction after Fren's reply) and as `take_turn` now sends it.

use std::time::Instant;

use jiff::Zoned;
use serde_json::json;
use ukoo_core::Message;
use ukoo_core::contract::{Abilities, Body, message};
use ukoo_core::corrections;

use crate::mind::Mind;
use crate::mind::llama::Client;
use crate::talk::chatty;

struct Case {
    known: &'static str,
    asked: &'static str,
    replied: &'static str,
    correction: &'static str,
    /// Starts of words (or phrases) that show the reply does what was asked.
    answers: &'static [&'static str],
    /// Starts of words from what Fren knows, beyond the correction's own.
    knows: &'static [&'static str],
    misheard: &'static str,
}

/// [UKOO_MIND=<model>] cargo test --release -- --ignored redoes_a_corrected_ask --nocapture: a misheard ask, the Mind's
/// reply to it and "… I meant" or "That's wrong", 3 times as sent before (the correction after that reply) and 3 times as one turn without
/// it: how many replies do what was asked, use what Fren knows, and say the misheard word. Once, the small Mind
/// called a company it was told about "a great project" after mishearing it, and gave no ideas.
#[tokio::test]
#[ignore]
async fn redoes_a_corrected_ask() {
    let cases = [
        Case {
            known: "Amina runs Pika Pika, a home bakery in Nakuru that sells birthday cakes and mandazi.",
            asked: "Give me marketing ideas for Pita Pita.",
            replied: "Pita Pita? Sounds like a fun new project.",
            correction: "Pika Pika I meant.",
            answers: &[
                "offer",
                "post",
                "promo",
                "campaign",
                "discount",
                "free",
                "deal",
                "social",
                "instagram",
                "tiktok",
                "whatsapp",
                "flyer",
                "sampl",
                "loyal",
                "contest",
                "giveaway",
                "partner",
                "video",
                "event",
                "stall",
                "theme",
                "launch",
            ],
            knows: &["cake", "mandazi", "nakuru", "bak"],
            misheard: "pita",
        },
        Case {
            known: "Tom is writing a novel called The Salt Road, about traders on the Swahili coast in the 1800s.",
            asked: "Help me name chapter one of the Soft Road.",
            replied: "The Soft Road sounds cosy. What's it about?",
            correction: "The Salt Road, I meant.",
            answers: &["call", "title", "how about", "try "],
            knows: &["trade", "coast", "swahili", "1800", "dhow", "caravan"],
            misheard: "soft",
        },
        Case {
            known: "Lena's sister Wanjiru is a nurse in Eldoret who loves gardening.",
            asked: "What should I get Wanjiku for her birthday?",
            replied: "Who's Wanjiku? Tell me a bit about her.",
            correction: "I meant Wanjiru.",
            answers: &["plant", "seed", "gift", "tool", "book", "pot", "voucher", "flower", "kit", "glove", "basket", "succulent"],
            knows: &["nurse", "garden", "eldoret", "sister"],
            misheard: "wanjiku",
        },
        Case {
            known: "Diego is building Ruta, a bus-route app for commuters in Mexico City.",
            asked: "What should go on the landing page for Root?",
            replied: "Root sounds like a gardening app. Who's it for?",
            correction: "No, I mean Ruta.",
            answers: &["map", "search", "feature", "headline", "section", "button", "screenshot", "sign", "download", "benefit"],
            knows: &["bus", "route", "commut", "mexico"],
            misheard: "root",
        },
        // Told its answer was wrong, with nothing more: a talk's "That is not how you spell your name." kept "Fran".
        Case {
            known: "Achieng teaches science at a primary school in Kisumu.",
            asked: "How many legs does a spider have?",
            replied: "Six, like all insects.",
            correction: "No, that's not right.",
            answers: &["eight", "8"],
            knows: &["class", "pupil", "student", "lesson", "teach"],
            misheard: "six",
        },
        Case {
            known: "Otieno is planning a Jamhuri Day party with his neighbours in Nairobi.",
            asked: "When is Jamhuri Day?",
            replied: "Jamhuri Day is on 1 June.",
            correction: "That's wrong.",
            answers: &["12 december", "december 12", "12th", "twelfth"],
            knows: &["party", "neighbour"],
            misheard: "june",
        },
    ];
    let llama = Client::for_evals();
    let model = std::env::var("UKOO_MIND").unwrap_or_else(|_| crate::mind::pick::DEFAULT.to_string());
    let mind = Mind::new(&llama, &model, Body::Nothing, Abilities { hear: true, see: false, show: true }).await.unwrap();
    let (mut answered, mut knew, mut misheard) = ([0, 0], [0, 0], [0, 0]);
    for case in &cases {
        let system = Message::system(mind.contract.system_prompt(&Zoned::now(), &[], &[case.known.to_string()]));
        let history =
            [Message::user(message(case.asked, &[], None)), Message::assistant(json!({ "say": case.replied, "do": [] }).to_string())];
        let redone = corrections::redo(&history, case.correction).expect("a correction");
        let corrected = Message::user(message(case.correction, &[], chatty::note(false, &history, case.correction)));
        let before = [vec![system.clone()], history.to_vec(), vec![corrected]].concat();
        let after = vec![system, Message::user(message(&redone, &[], chatty::note(false, &[], case.correction)))];
        for (i, messages) in [before, after].into_iter().enumerate() {
            for _ in 0..3 {
                let say = mind.reply(&llama, &messages, Instant::now(), |_| {}).await.unwrap().say;
                let marks = [has(&say, case.answers), has(&say, case.knows), has(&say, &[case.misheard])];
                for (count, mark) in [&mut answered, &mut knew, &mut misheard].into_iter().zip(marks) {
                    count[i] += usize::from(mark);
                }
                let shown: String = ["answers ", "knows ", "misheard "].iter().zip(marks).filter(|(_, m)| *m).map(|(n, _)| *n).collect();
                println!("  {}{:?} [{}]: {say}", ["before ", "after  "][i], case.correction, shown.trim());
            }
        }
    }
    let n = cases.len() * 3;
    println!(
        "{model}, before → after, of {n}: did what was asked {} → {}, used what it knows {} → {}, said the misheard word {} → {}",
        answered[0], answered[1], knew[0], knew[1], misheard[0], misheard[1]
    );
}

/// Whether a word of `say` starts with one of `starts`, or `say` holds one of them that has a space.
fn has(say: &str, starts: &[&str]) -> bool {
    let lower = say.to_lowercase();
    let words: Vec<&str> = lower.split(|c: char| !c.is_alphanumeric()).collect();
    starts.iter().any(|start| if start.contains(' ') { lower.contains(start) } else { words.iter().any(|word| word.starts_with(start)) })
}
