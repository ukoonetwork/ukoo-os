//! What chatty mode changes the subject to once a conversation has run dry: the things a friend sitting with you might
//! bring up, in an order drawn afresh each time. What a hello opens on keeps its fixed order (`chatty::pick_with`).

use std::ops::Range;

use jiff::Zoned;
use ukoo_core::contract::SUBJECT_EXAMPLES;
use ukoo_core::lookup::{self, Sources};
use ukoo_core::research::Reading;

use crate::talk::chatty::{self, Kept};

const DAY: i64 = 24 * 60 * 60;
// Asked the same day it's told, a check-in is an echo; after a fortnight it's old news.
const CHECK_IN_AFTER: Range<i64> = DAY..14 * DAY;
// A lookup's subject is a name for a thing, not a sentence.
const SUBJECT_WORDS: usize = 4;
// Words for a hard time, as memory keeps them. A crude list: it will miss things.
const HARD: &[&str] = &[
    "sick",
    "ill",
    "illness",
    "hospital",
    "surgery",
    "injured",
    "injury",
    "accident",
    "died",
    "death",
    "funeral",
    "grief",
    "grieving",
    "mourning",
    "divorce",
    "heartbreak",
    "breakup",
    "stressed",
    "anxious",
    "anxiety",
    "depressed",
    "depression",
    "lonely",
    "struggling",
    "overwhelmed",
    "exhausted",
    "burnout",
    "worried",
    "upset",
    "sad",
    "fired",
    "redundant",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Fact,
    Reading,
    CheckIn,
    LookUp,
    Question,
}

/// How Fren brings up what it looked up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Manner {
    /// "Want to hear a fun fact about …?": told once they say yes.
    Ask,
    /// "Did you know …": told at once.
    Tell,
    /// "I looked up what's new in …. Want to hear it?"
    Offer,
}

impl Manner {
    /// What to look up about `subject`, and where.
    pub fn query(self, subject: &str) -> (String, Sources) {
        match self {
            Manner::Ask | Manner::Tell => (format!("interesting facts about {subject}"), Sources::General),
            Manner::Offer => (subject.to_string(), Sources::News),
        }
    }

    /// Fren's line when it asks before telling; none when the Mind tells it at once.
    pub fn asks(self, subject: &str) -> Option<String> {
        match self {
            Manner::Ask => Some(format!("Want to hear a fun fact about {subject}?")),
            Manner::Offer => Some(format!("I looked up what's new in {subject}. Want to hear it?")),
            Manner::Tell => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Pick {
    /// The Mind puts it into a question.
    Fact { id: i64, text: String },
    /// A story research mode read and hasn't told yet.
    Reading(Reading),
    /// A hard time they told of, to ask after.
    CheckIn { id: i64, text: String },
    /// Something to look up about a subject the Mind draws from this fact.
    LookUp { manner: Manner, id: i64, about: String },
    /// An index into `chatty::QUESTIONS`.
    Question(usize),
}

impl Pick {
    pub fn kind(&self) -> Kind {
        match self {
            Pick::Fact { .. } => Kind::Fact,
            Pick::Reading(_) => Kind::Reading,
            Pick::CheckIn { .. } => Kind::CheckIn,
            Pick::LookUp { .. } => Kind::LookUp,
            Pick::Question(_) => Kind::Question,
        }
    }
}

/// What to bring up, in the order to try: a pick that comes to nothing (no subject, nothing found) gives way to the
/// next. A fact with a date coming up always goes first; the rest are drawn by weight, and the kind raised `last` goes
/// to the back, so two fun facts never come running. `facts` are newest first, without the ones raised lately. Only
/// for when nobody else is here: a hard time is among them.
pub fn picks(reading: Option<Reading>, facts: &[Kept], asked: &[Option<i64>], now: &Zoned, roll: u32, last: Option<Kind>) -> Vec<Pick> {
    let at = now.timestamp().as_second();
    let mut draw = Draw(roll);
    let mut weighed: Vec<(usize, Pick)> = Vec::new();
    if let Some((id, text, _)) = facts.iter().find(|fact| hard(&fact.1) && CHECK_IN_AFTER.contains(&(at - fact.2))) {
        weighed.push((4, Pick::CheckIn { id: *id, text: text.clone() }));
    }
    if let Some(reading) = reading {
        weighed.push((3, Pick::Reading(reading)));
    }
    if let Some((id, text, _)) = chatty::to_ask(facts, now).filter(|fact| !hard(&fact.1)) {
        weighed.push((3, Pick::Fact { id: *id, text: text.clone() }));
    }
    let known: Vec<&Kept> = facts.iter().filter(|fact| !chatty::private(&fact.1) && !hard(&fact.1)).collect();
    if !known.is_empty() {
        let (id, about, _) = known[draw.below(known.len())];
        let manner = [Manner::Ask, Manner::Tell, Manner::Offer][draw.below(3)];
        weighed.push((3, Pick::LookUp { manner, id: *id, about: about.clone() }));
    }
    let free = chatty::rested(asked, now);
    if !free.is_empty() {
        weighed.push((1, Pick::Question(free[draw.below(free.len())])));
    }

    let mut order = Vec::with_capacity(weighed.len() + 1);
    while !weighed.is_empty() {
        let mut left = draw.below(weighed.iter().map(|(weight, _)| *weight).sum());
        let next = weighed.iter().position(|(weight, _)| {
            let here = left < *weight;
            left = left.saturating_sub(*weight);
            here
        });
        order.push(weighed.remove(next.unwrap_or(0)).1);
    }
    let (mut order, again): (Vec<Pick>, Vec<Pick>) = order.into_iter().partition(|pick| Some(pick.kind()) != last);
    order.extend(again);
    if let Some((id, text, _)) = chatty::due(facts, now) {
        order.insert(0, Pick::Fact { id: *id, text: text.clone() });
    }
    order
}

/// Whether a fact tells of a hard time: asked after with nobody else here, and never used for a fun fact.
pub fn hard(text: &str) -> bool {
    chatty::words(text).iter().any(|word| HARD.contains(&word.as_str()))
}

/// The subject the Mind named from the fact `about`, as it goes out to be looked up: a few words naming a thing, with
/// nothing private or about them in it, nor their name, and not one of the prompt's own examples said back. None when
/// it isn't one.
pub fn subject(named: &str, about: &str, owner: Option<&str>) -> Option<String> {
    let query = lookup::chosen(named, "")?.query;
    let words = chatty::words(&query);
    let names_them = owner.is_some_and(|owner| chatty::words(owner).iter().any(|name| words.contains(name)));
    let (lower, about) = (query.to_lowercase(), about.to_lowercase());
    let said_back = SUBJECT_EXAMPLES.iter().any(|example| lower == example.to_lowercase() && !about.contains(&lower));
    let fits = (1..=SUBJECT_WORDS).contains(&words.len()) && !chatty::private(&query) && !hard(&query) && !names_them && !said_back;
    fits.then_some(query)
}

/// Numbers drawn one after another from one roll of the clock.
struct Draw(u32);

impl Draw {
    fn below(&mut self, n: usize) -> usize {
        // Numerical Recipes' constants; the low bits repeat too soon to use.
        self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (self.0 >> 8) as usize % n.max(1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn noon() -> Zoned {
        "2026-11-02T12:00[UTC]".parse().unwrap()
    }

    fn fact(id: i64, text: &str, days_ago: i64) -> Kept {
        (id, text.to_string(), noon().timestamp().as_second() - days_ago * DAY)
    }

    fn reading() -> Reading {
        Reading {
            id: 4,
            topic: "cricket".into(),
            why: String::new(),
            title: "A record chase".into(),
            source: "Example".into(),
            link: "https://example.com".into(),
            note: "A side chased 400.".into(),
            read_at: 0,
        }
    }

    fn kinds(picks: &[Pick]) -> Vec<Kind> {
        picks.iter().map(Pick::kind).collect()
    }

    #[test]
    fn every_kind_gets_its_turn_and_the_order_changes() {
        let facts = [fact(1, "Grace is learning to sail.", 2), fact(2, "Baraka's mother was in hospital.", 3)];
        let mut firsts = Vec::new();
        for roll in 0..200 {
            let order = kinds(&picks(Some(reading()), &facts, &[], &noon(), roll, None));
            assert_eq!(order.len(), 5, "one of each: {order:?}");
            firsts.push(order[0]);
        }
        for kind in [Kind::Fact, Kind::Reading, Kind::CheckIn, Kind::LookUp, Kind::Question] {
            assert!(firsts.contains(&kind), "{kind:?} never came first in 200 rolls");
        }
        let questions = firsts.iter().filter(|kind| **kind == Kind::Question).count();
        assert!(questions < 40, "a stock question is the rare one: {questions} of 200");
    }

    #[test]
    fn the_kind_raised_last_goes_to_the_back() {
        let facts = [fact(1, "Grace is learning to sail.", 2)];
        for roll in 0..50 {
            let order = kinds(&picks(Some(reading()), &facts, &[], &noon(), roll, Some(Kind::LookUp)));
            assert_eq!(order.last(), Some(&Kind::LookUp), "{order:?}");
        }
        let only = picks(None, &[], &[], &noon(), 0, Some(Kind::Question));
        assert_eq!(kinds(&only), [Kind::Question], "still raised when there's nothing else");
    }

    #[test]
    fn a_date_coming_up_goes_first_whatever_the_roll() {
        let facts = [fact(1, "Grace is learning to sail.", 2), fact(3, "The demo is on 3 November.", 20)];
        for roll in 0..50 {
            let order = picks(Some(reading()), &facts, &[], &noon(), roll, Some(Kind::Fact));
            assert_eq!(order[0], Pick::Fact { id: 3, text: facts[1].1.clone() });
        }
    }

    #[test]
    fn a_hard_time_is_asked_after_from_the_next_day_for_a_fortnight() {
        let check_in = |days_ago| {
            let facts = [fact(7, "Their dad is in hospital after a fall.", days_ago)];
            picks(None, &facts, &[], &noon(), 0, None).into_iter().any(|pick| matches!(pick, Pick::CheckIn { id: 7, .. }))
        };
        assert!(!check_in(0), "told today: asking now would be an echo");
        assert!(check_in(1) && check_in(13));
        assert!(!check_in(15));
    }

    #[test]
    fn a_hard_time_is_never_a_plain_topic_or_a_fun_fact() {
        let facts = [fact(7, "They've been stressed about the launch.", 3)];
        for roll in 0..50 {
            let order = picks(None, &facts, &[], &noon(), roll, None);
            assert_eq!(kinds(&order).iter().filter(|kind| **kind != Kind::Question).collect::<Vec<_>>(), [&Kind::CheckIn]);
        }
        let private = [fact(8, "The Wi-Fi password is on the fridge.", 3)];
        assert_eq!(kinds(&picks(None, &private, &[], &noon(), 0, None)), [Kind::Question], "nothing private goes out to be looked up");
    }

    #[test]
    fn with_nothing_known_and_every_question_asked_it_stays_quiet() {
        let just = Some(noon().timestamp().as_second() - DAY);
        assert!(picks(None, &[], &vec![just; chatty::QUESTIONS.len()], &noon(), 3, None).is_empty());
    }

    #[test]
    fn a_subject_is_a_few_words_naming_a_thing() {
        let book = "The person is reading a book about octopuses.";
        assert_eq!(subject("Octopuses.", book, None).as_deref(), Some("Octopuses"));
        assert_eq!(subject("\"ESP32 microcontrollers\"", "", None).as_deref(), Some("ESP32 microcontrollers"));
        assert_eq!(subject("the history of sailing boats in East Africa", "", None), None, "a sentence, not a subject");
        assert_eq!(subject("my sister's wedding", "", None), None, "about them");
        assert_eq!(subject("bank loans", "", None), None, "private");
        assert_eq!(subject("hospital stays", "", None), None, "a hard time");
        assert_eq!(subject("Amara sailing", "", Some("Amara")), None, "their name stays home");
        assert_eq!(subject("", "", None), None);
        // UFren 0.1 named "Formula 1" for a sister's wedding, three times in three.
        assert_eq!(subject("Formula 1", "Their sister is getting married on Saturday.", None), None, "the prompt's example said back");
        assert!(subject("Formula 1", "The person loves Formula 1.", None).is_some(), "theirs when the fact names it");
    }

    #[test]
    fn each_manner_asks_or_tells() {
        assert_eq!(Manner::Ask.query("octopuses"), ("interesting facts about octopuses".to_string(), Sources::General));
        assert_eq!(Manner::Offer.query("octopuses"), ("octopuses".to_string(), Sources::News));
        assert_eq!(Manner::Ask.asks("octopuses").as_deref(), Some("Want to hear a fun fact about octopuses?"));
        assert!(Manner::Offer.asks("sailing").is_some_and(|line| line.ends_with("Want to hear it?")));
        assert_eq!(Manner::Tell.asks("octopuses"), None);
    }

    /// [UKOO_MIND=<model>] cargo test --release -- --ignored brings_up_something_new --nocapture: the three lines chatty
    /// mode's new topics ask of the Mind, three times each, with no memory and no network: a subject named from a fact
    /// and fit to look up, a check-in after a hard time that is one short question with no advice, and a found note
    /// told as "Did you know" or "I just found out".
    #[tokio::test]
    #[ignore]
    async fn brings_up_something_new() {
        use ukoo_core::contract::{Abilities, Body, MODEL};
        use ukoo_core::lookup::{Found, Page, did_you_know};

        use crate::mind::Mind;
        use crate::mind::ollama::Client;
        let ollama = Client::for_evals();
        let model = std::env::var("UKOO_MIND").unwrap_or_else(|_| MODEL.to_string());
        let mind = Mind::new(&ollama, &model, Body::Nothing, Abilities { hear: true, see: false, show: true }).await.unwrap();
        let system = mind.contract.system_prompt(&Zoned::now(), &[], &[]);

        let known = [
            "The person is building a small rover with an ESP32.",
            "Grace is learning to sail on Lake Victoria.",
            "The person loves Formula 1 and never misses a race.",
            "The person is reading a book about octopuses.",
            "Their sister is getting married on Saturday.",
            "The person wants to learn to bake sourdough bread.",
            "The person plays chess online most evenings.",
            "The person works on a crypto exchange's wallet code.",
        ];
        let (mut named, mut of) = (0, 0);
        println!("subjects:");
        for fact in known {
            for _ in 0..3 {
                let said = mind.subject(&ollama, &system, fact).await.unwrap();
                let fit = said.as_deref().and_then(|said| subject(said, fact, None));
                (named, of) = (named + usize::from(fit.is_some()), of + 1);
                println!("  {fact:?} -> {said:?} -> {fit:?}");
            }
        }

        let hard_times = [
            "Their dad is in hospital after a fall.",
            "The person has been stressed about the product launch.",
            "The person's dog died last week.",
            "The person is struggling to sleep since the move.",
        ];
        const ADVICE: &[&str] = &["should", "try", "remember", "advice"];
        let (mut gentle, mut asked) = (0, 0);
        println!("check-ins:");
        for fact in hard_times {
            for _ in 0..3 {
                let line = mind.check_in(&ollama, &system, fact).await.unwrap();
                let words = chatty::words(&line);
                let fine = line.trim_end().ends_with('?') && words.len() <= 16 && !words.iter().any(|word| ADVICE.contains(&word.as_str()));
                (gentle, asked) = (gentle + usize::from(fine), asked + 1);
                println!("  {fact:?} -> {line:?}{}", if fine { "" } else { "  (not one short question)" });
            }
        }

        let page = |title: &str, intro: &str| Found {
            page: Some(Page { title: title.into(), intro: intro.into(), link: "https://en.wikipedia.org/wiki/Example".into() }),
            news: Vec::new(),
            web: Vec::new(),
        };
        let found = [
            (
                "interesting facts about octopuses",
                page(
                    "Octopus",
                    "An octopus has three hearts and blue blood. Two hearts pump blood through the gills, and the third pumps it to the rest of the body.",
                ),
            ),
            (
                "interesting facts about sourdough",
                page(
                    "Sourdough",
                    "Sourdough is a bread made by fermenting dough with wild lactobacilli and yeast. One of the oldest sourdough breads dates from 3700 BCE and was dug up in Switzerland.",
                ),
            ),
        ];
        let (mut told, mut tells) = (0, 0);
        println!("tells:");
        for (query, found) in &found {
            for _ in 0..3 {
                let line = mind.tell(&ollama, &system, &did_you_know(query, found)).await.unwrap();
                let lower = line.to_lowercase();
                let opens = lower.starts_with("did you know") || lower.starts_with("i just found out");
                (told, tells) = (told + usize::from(opens), tells + 1);
                println!("  {query:?} -> {line:?}{}", if opens { "" } else { "  (opens another way)" });
            }
        }
        println!(
            "\n{model}: a subject fit to look up {named}/{of}; check-ins one short question {gentle}/{asked}; told as asked {told}/{tells}"
        );
        assert!(named * 2 >= of, "a subject named for under half the facts: looking things up unasked would mostly come to nothing");
    }
}
