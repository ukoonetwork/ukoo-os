//! The plans Fren lays out, kept in memory and put on the face page: the card, a checklist the page gives a chip on the
//! line it came with, with the smaller steps written for a step when they wanted more guidance, and laid out as a trip, a
//! goal or steps once the Mind has, in a pause after it; and the list of what's kept, plans and reports, the page asks
//! for, and opens one from.

use std::collections::BTreeMap;
use std::time::Duration;

use anyhow::Result;
use jiff::civil::Date;
use jiff::{Timestamp, Zoned};
use ukoo_core::layout::{self, Layout};
use ukoo_core::steps::{self, LaidOut};
use ukoo_protocol::{Card, Listed, NextStep, PlanStep, Shows, ToClient};

use crate::memory::docs::{Doc, Kept};
use crate::memory::store::Store;
use crate::mind::Mind;
use crate::mind::llama::Client;
use crate::talk::chat::{Parts, Seen};
use crate::talk::report;
use crate::talk::screen::Screen;

/// Seconds of quiet before the Mind lays a plan out: by then it's on the screen, and the Mind has finished the reply.
const PAUSE: i64 = 2;

/// The title of the plan Fren just laid out, written by the Mind from `talk`, the talk it came from and the plan
/// (`steps::title_talk`): "Plan" when what it wrote names nothing.
pub(super) async fn title(parts: Parts<'_>, talk: &str) -> String {
    let Parts { llama, mind, screen, .. } = parts;
    match mind.title(llama, talk).await {
        Ok(written) => {
            if let Some(title) = written.as_deref().and_then(steps::title) {
                return title;
            }
            screen.note(&format!("The plan's title named nothing ({:?}), so it's \"{}\".", written.unwrap_or_default(), steps::UNNAMED));
        }
        Err(e) => screen.note(&format!("Couldn't title the plan: {e:#}")),
    }
    steps::UNNAMED.to_string()
}

/// Keeps the plan Fren just laid out in `conversation`, and shows it; its number.
pub(super) fn keep(store: &Store, screen: &Screen, conversation: i64, plan: LaidOut, at: i64) -> Result<i64> {
    let id = store.keep_plan(conversation, &plan, at)?;
    if let Some(doc) = store.doc(id)? {
        screen.show(card(&doc));
    }
    screen.note(&format!("Kept the plan as d{id}: `ukoo docs d{id}` prints it, and the Docs list on the page opens it."));
    Ok(id)
}

/// A plan kept and waiting for the Mind to lay it out: its number and steps, what the Mind reads for it
/// (`layout::to_write`), their words in the talk, and the day it was made.
#[derive(Clone)]
pub(super) struct Unlaid {
    pub(super) doc: i64,
    steps: usize,
    talk: String,
    theirs: String,
    made: Date,
}

impl Unlaid {
    pub(super) fn new(doc: i64, steps: usize, talk: String, theirs: String) -> Self {
        Self { doc, steps, talk, theirs, made: Zoned::now().date() }
    }
}

/// The quiet's work on the plan that waits to be laid out, once the talk has been quiet PAUSE seconds since
/// `quiet_since`: the Mind writes the layout, and the engine holds it to the talk; none when it didn't hold.
pub(super) async fn lay_out(llama: &Client, mind: &Mind, quiet_since: i64, unlaid: Unlaid) -> (Unlaid, Result<Option<Layout>>) {
    let wait = quiet_since + PAUSE - Timestamp::now().as_second();
    if wait > 0 {
        tokio::time::sleep(Duration::from_secs(wait as u64)).await;
    }
    let schema = layout::schema(unlaid.steps, &unlaid.theirs, unlaid.made);
    let written = mind.lay_out(llama, &unlaid.talk, schema).await;
    let laid = written.map(|written| layout::checked(&written, unlaid.steps, &unlaid.theirs, &unlaid.talk, unlaid.made));
    (unlaid, laid)
}

/// Keeps the layout the Mind wrote for the plan that waited, and shows the plan again laid out; a layout that didn't
/// hold, or a failed call, leaves it a checklist. Either way it waits no more.
pub(super) fn laid(store: &Store, screen: &Screen, seen: &mut Seen, unlaid: Unlaid, laid: Result<Option<Layout>>) -> Result<()> {
    seen.unlaid = None;
    let id = unlaid.doc;
    match laid {
        Ok(Some(layout)) => {
            let form = layout.form.name();
            match store.keep_layout(id, layout)? {
                Some(doc) => {
                    screen.show(card(&doc));
                    screen.note(&format!("Laid d{id} out as a {form} plan."));
                }
                None => screen.note(&format!("d{id} was forgotten before it was laid out.")),
            }
        }
        Ok(None) => screen.note(&format!("The layout written for d{id} didn't hold, so it stays a checklist.")),
        Err(e) => screen.note(&format!("Couldn't lay d{id} out: {e:#}")),
    }
    Ok(())
}

/// Keeps the smaller steps Fren just wrote for step `step` of plan `id` under it, and shows the plan again with them.
pub(super) fn keep_parts(store: &Store, screen: &Screen, id: i64, step: usize, parts: LaidOut) -> Result<()> {
    match store.keep_parts(id, step, parts.steps)? {
        Some(doc) => {
            screen.show(card(&doc));
            screen.note(&format!("Kept smaller steps for step {step} of d{id}."));
        }
        None => screen.note(&format!("There's no step {step} in d{id} to keep smaller steps under.")),
    }
    Ok(())
}

/// What opening step `step` of plan `id` on the page asks for them, as they'd say it: "Break down step 2: Practice the
/// chords." None when there's no such step.
pub(super) fn ask_for_smaller(store: &Store, id: i64, step: usize) -> Result<Option<String>> {
    let text = store.doc(id)?.and_then(|doc| step.checked_sub(1).and_then(|at| doc.plan.steps.get(at)).map(|text| steps::when(text).0));
    Ok(text.map(|text| format!("Break down step {step}: {text}.")))
}

/// A kept plan's card on the face page, laid out once the Mind has: its steps with their times, places and notes.
pub(super) fn card(doc: &Doc) -> Card {
    let checked = |step: &str, done: bool, parts: Vec<PlanStep>| {
        let (text, when) = steps::when(step);
        PlanStep { text, when, done, parts, time: None, place: None, note: None }
    };
    let filled = |text: &str| (!text.is_empty()).then(|| text.to_string());
    let details = doc.layout.as_ref().map(|layout| &layout.details);
    let steps = doc.plan.steps.iter().enumerate().map(|(i, step)| {
        let parts = doc.parts.get(&(i + 1)).map(|parts| {
            parts.steps.iter().enumerate().map(|(j, part)| checked(part, parts.done.contains(&(j + 1)), Vec::new())).collect()
        });
        let step = checked(step, doc.done.contains(&(i + 1)), parts.unwrap_or_default());
        match details.and_then(|details| details.get(&(i + 1))) {
            Some(detail) => PlanStep { time: filled(&detail.time), place: filled(&detail.place), note: filled(&detail.note), ..step },
            None => step,
        }
    });
    let shows = Shows::Plan {
        doc: doc.id,
        topic: doc.plan.topic.clone(),
        steps: steps.collect(),
        after: doc.plan.after.clone(),
        markdown: doc.markdown(),
        layout: doc.shown(&Zoned::now()),
    };
    Card { shows, title: "Plan".into(), caption: format!("{} · {}", doc.made("%-d %b, %H:%M"), doc.size()), source: None, link: None }
}

/// The documents kept, newest first, for the page's list.
pub(super) fn list(store: &Store) -> Result<ToClient> {
    let made_in = store.doc_conversations()?;
    Ok(ToClient::Docs { docs: store.docs()?.iter().map(|doc| listed(doc, &made_in)).collect() })
}

/// A kept document as the page lists it; `made_in` has the conversation each document was made in, by its number.
pub(super) fn listed(kept: &Kept, made_in: &BTreeMap<i64, i64>) -> Listed {
    let (made_at, plan, report) = match kept {
        Kept::Plan(doc) => (doc.made_at, Some(doc), None),
        Kept::Report(doc) => (doc.made_at, None, Some(&doc.report)),
    };
    Listed {
        doc: kept.id(),
        caption: format!("{} · {}", kept.made("%-d %b"), kept.size()),
        kind: kept.kind().to_string(),
        topic: kept.topic().to_string(),
        made_at: Some(made_at),
        conversation: made_in.get(&kept.id()).copied(),
        steps: plan.map(|doc| doc.plan.steps.len()),
        done: plan.map(|doc| doc.done.len()),
        next: plan.and_then(next_step),
        sections: report.map(|report| report.sections.len()),
        sources: report.map(|report| report.sources.len()),
    }
}

/// A plan's first step not done, numbered from 1, with what to do and when; none once every step is done.
fn next_step(doc: &Doc) -> Option<NextStep> {
    let step = doc.next()?;
    let (text, when) = steps::when(&doc.plan.steps[step - 1]);
    Some(NextStep { step, text, when: Some(when).filter(|when| !when.is_empty()) })
}

/// Shows a kept document again, opened from the page's list: a plan becomes the one "the second step" means, and a
/// report rides under the next turns.
pub(super) fn open(store: &Store, screen: &Screen, seen: &mut Seen, id: i64) -> Result<()> {
    match store.kept(id)? {
        Some(Kept::Plan(doc)) => {
            seen.plan = Some(id);
            screen.show(card(&doc));
        }
        Some(Kept::Report(doc)) => {
            screen.show(report::card(&doc));
            seen.reports.ride(&doc.report);
        }
        None => screen.note(&format!("There's no d{id} to open: it was forgotten.")),
    }
    Ok(())
}

/// Ticks a plan's step, or its smaller step `part`, off or back on as the page asked, and shows the plan as it is now.
pub(super) fn tick(store: &Store, screen: &Screen, seen: &mut Seen, id: i64, step: usize, part: Option<usize>, done: bool) -> Result<()> {
    match store.tick(id, step, part, done)? {
        Some(doc) => {
            seen.plan = Some(id);
            screen.show(card(&doc));
        }
        None => screen.note(&format!("There's no step {step} in d{id} to tick.")),
    }
    Ok(())
}

/// Ticks item `item` of a plan's list `list` off or back on as the page asked, and shows the plan as it is now.
pub(super) fn tick_item(store: &Store, screen: &Screen, id: i64, list: usize, item: usize, done: bool) -> Result<()> {
    match store.tick_item(id, list, item, done)? {
        Some(doc) => {
            screen.show(card(&doc));
        }
        None => screen.note(&format!("There's no item {item} on list {list} of d{id} to tick.")),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    use ukoo_core::report::Report;
    use ukoo_protocol::{ReportPoint, ReportSection, ReportSource};

    fn section(heading: &str) -> ReportSection {
        let point = ReportPoint { text: format!("{heading} rose this year."), source: 1 };
        ReportSection { heading: heading.into(), lead: String::new(), points: vec![point] }
    }

    fn listed_now(store: &Store) -> Vec<Listed> {
        let ToClient::Docs { docs } = list(store).unwrap() else { unreachable!() };
        docs
    }

    #[test]
    fn the_list_says_how_far_each_plan_has_got_and_what_each_report_holds() {
        let store = Store::in_memory().unwrap();
        let talk = store.start_conversation(100).unwrap();
        let steps = ["Book the ferry.", "Pack light: sandals, hat, sunscreen by the end of this week.", "Swim at Shela."];
        let plan = LaidOut { topic: "Trip to Lamu in March".into(), steps: steps.map(String::from).to_vec(), after: String::new() };
        let trip = store.keep_plan(talk, &plan, 1_763_971_200).unwrap();
        store.keep_parts(trip, 1, vec!["Compare the ferry times.".into(), "Pay for the tickets.".into()]).unwrap();
        store.tick(trip, 1, None, true).unwrap();
        let report = Report {
            title: "Housing prices in Nairobi".into(),
            sections: vec![section("Rents"), section("Prices")],
            sources: vec![ReportSource { title: "Rents".into(), site: "example.org".into(), link: "https://example.org/rents".into() }],
            looked_up: "housing prices in Nairobi".into(),
            read: 3,
        };
        let housing = store.keep_report(talk, "housing prices in Nairobi", &report, 1_763_798_400).unwrap();

        let docs = listed_now(&store);
        let next = NextStep { step: 2, text: "Pack light: sandals, hat, sunscreen".into(), when: Some("This week".into()) };
        let plan = Listed {
            doc: trip,
            kind: "plan".into(),
            topic: "Trip to Lamu in March".into(),
            caption: docs[0].caption.clone(),
            made_at: Some(1_763_971_200),
            conversation: Some(talk),
            steps: Some(3),
            done: Some(1),
            next: Some(next),
            sections: None,
            sources: None,
        };
        assert_eq!(docs[0], plan, "the smaller steps of the first aren't counted");
        assert!(docs[0].caption.ends_with(" · 1 of 3 done"), "{}", docs[0].caption);
        let report = Listed {
            doc: housing,
            kind: "report".into(),
            topic: "Housing prices in Nairobi".into(),
            caption: docs[1].caption.clone(),
            made_at: Some(1_763_798_400),
            conversation: Some(talk),
            steps: None,
            done: None,
            next: None,
            sections: Some(2),
            sources: Some(1),
        };
        assert_eq!(docs[1], report);

        store.tick(trip, 2, None, true).unwrap();
        assert_eq!(listed_now(&store)[0].next, Some(NextStep { step: 3, text: "Swim at Shela".into(), when: None }), "a step with no time");
        store.tick(trip, 3, None, true).unwrap();
        let done = listed_now(&store).remove(0);
        assert_eq!((done.done, done.next), (Some(3), None), "every step done");
    }

    /// An ask for a plan, the talk before it, and the forms that would do for it ("|" between them).
    type Ask = (&'static [(&'static str, &'static str)], &'static str, &'static str);

    // Trips with their dates and budget said before the ask, or none; goals; and plans of other steps.
    const ASKS: [Ask; 11] = [
        (
            &[
                ("I'm going to Lamu from the 10th to the 14th of March.", "Lamu in March is hot and slow, which is the point."),
                ("I've got about 80,000 shillings for all of it, flights included.", "That's comfortable for Lamu if you stay in Shela."),
            ],
            "Can you make me a plan for the trip?",
            "trip",
        ),
        (
            &[(
                "My partner and I are spending a weekend in Zanzibar, Friday to Sunday.",
                "Stone Town for a day and a beach day fit that well.",
            )],
            "Plan it out for us.",
            "trip",
        ),
        (&[], "Make me a plan for three days in Kyoto in April.", "trip"),
        (
            &[("I can run about 2 km before I have to stop.", "That's a real start. Most people can't run one.")],
            "Make me a plan to run 10 km in eight weeks.",
            "goal",
        ),
        (&[], "Give me a plan to learn conversational Spanish in three months.", "goal"),
        (
            &[("I want to save 300,000 shillings by June for a motorbike.", "Doable if you start now and never touch it.")],
            "Can you make me a plan for that?",
            "goal",
        ),
        (
            &[(
                "I signed up for a half marathon in April.",
                "Five months is enough if you build up slowly. Most first-timers get hurt doing too much in the first month.",
            )],
            "Give me a training roadmap.",
            "goal",
        ),
        (
            &[("I'm starting guitar from zero.", "Your fingertips will hurt for two weeks, then they won't. Everyone quits in week two.")],
            "Make me a plan with milestones for the next three months.",
            "goal|steps",
        ),
        (
            &[(
                "I want to open a small bakery.",
                "Start smaller than a shop: a market stall tells you what sells before you sign a lease.",
            )],
            "Write a plan for it.",
            "steps",
        ),
        (
            &[("I'm moving to Berlin next year for work.", "Good city to be broke in, terrible city to find a flat in.")],
            "Break it down into steps for me.",
            "steps",
        ),
        (
            &[(
                "I want to build software for a self-driving car, and test it in a simulator first.",
                "Smart order: crashes in a simulator are free. CARLA gives you roads, traffic and weather to test against.",
            )],
            "Can you create a plan for me so we can work through it step by step?",
            "steps",
        ),
    ];

    /// [UKOO_MIND=<model>] cargo test --release -- --ignored lays_out_each_plan --nocapture: a plan for each ask above,
    /// three as Fren writes them, each laid out in a request of its own (contract v2.48) and held to the talk: how many
    /// layouts hold, how many take a form that would do, how many group the steps in more than one phase, how many trips
    /// are laid out by day and goals by week, whether the budget said is kept, and how long a layout takes to write. Saved
    /// with each plan's card as the page gets it, or what was written when it didn't hold.
    #[tokio::test]
    #[ignore]
    async fn lays_out_each_plan() {
        use std::time::Instant;

        use serde_json::json;
        use ukoo_core::Message;
        use ukoo_core::contract::{self, Abilities, Body, message};
        use ukoo_core::layout::Form;

        use crate::mind::Mind;
        use crate::mind::llama::Client;
        use crate::record::{Line, Results, Run};

        let llama = Client::for_evals();
        let model = std::env::var("UKOO_MIND").unwrap_or_else(|_| crate::mind::pick::DEFAULT.to_string());
        let mind = Mind::new(&llama, &model, Body::Nothing, Abilities { hear: true, see: false, show: true }).await.unwrap();
        let system = mind.contract.system_prompt(&Zoned::now(), &[], &[]);
        let mut results = Results::start("lays_out_each_plan", &model, "");
        results.lines.retain(|line| ASKS.iter().any(|(_, said, want)| line.said == *said && line.want == *want));
        let mut took = Vec::new();
        for (before, said, want) in ASKS {
            if results.lines.iter().any(|line| line.said == said) {
                continue;
            }
            let last = before.last().map_or("", |(_, say)| *say);
            assert!(steps::asked(said, last), "{said}");
            let mut history = vec![Message::system(system.clone())];
            for (theirs, say) in before {
                history.push(Message::user(message(theirs, &[], None)));
                history.push(Message::assistant(json!({ "say": say, "do": [] }).to_string()));
            }
            let mut runs = Vec::new();
            // Three plans laid out by the reply; one that lays out none isn't the layout's to count.
            for _ in 0..6 {
                if runs.len() == 3 {
                    break;
                }
                let mut messages = history.clone();
                messages.push(Message::user(message(said, &[], Some(steps::NOTE))));
                let say = mind.reply(&llama, &messages, Instant::now(), |_| {}).await.unwrap().say;
                let Some(plan) = steps::laid_out(&say) else {
                    println!("  {said:?}: no plan in the reply | {say}");
                    continue;
                };
                let past = contract::history(&history);
                let talk = layout::to_write(&past, said, &say);
                let started = Instant::now();
                let theirs = layout::theirs(&past, said);
                let schema = layout::schema(plan.steps.len(), &theirs, Zoned::now().date());
                let written = mind.lay_out(&llama, &talk, schema).await.unwrap();
                took.push(started.elapsed());
                let now = Zoned::now();
                let Some(laid) = layout::checked(&written, plan.steps.len(), &theirs, &talk, now.date()) else {
                    println!("NOT HELD {said:?} | {say}\n  {written}");
                    runs.push(Run { did: vec!["didn't hold".into(), written], right: false, broke: true });
                    continue;
                };
                let shown = layout::shown(&laid, &now, &now, &layout::State::default());
                let right = want.split('|').any(|form| form == laid.form.name());
                // Kept and shown as Fren would, so the run keeps each plan's card as the page gets it.
                let store = Store::in_memory().unwrap();
                let at = now.timestamp().as_second();
                let id = store.keep_plan(store.start_conversation(at).unwrap(), &LaidOut { topic: said.to_string(), ..plan }, at).unwrap();
                let shown_card =
                    serde_json::to_string(&ToClient::Show(card(&store.keep_layout(id, laid.clone()).unwrap().unwrap()))).unwrap();
                let by_time = match laid.form {
                    Form::Trip => "by day",
                    Form::Goal if shown.week.is_some() => "by week",
                    Form::Goal => "no weeks",
                    Form::Steps => "",
                };
                println!(
                    "{} {said:?} -> {} {by_time} | {}\n  {}\n  {}",
                    if right { "ok   " } else { "WRONG" },
                    laid.form.name(),
                    serde_json::to_string(&shown).unwrap(),
                    say,
                    written
                );
                runs.push(Run { did: vec![laid.form.name().into(), shown_card], right, broke: false });
            }
            results.lines.push(Line { said: said.to_string(), want: want.to_string(), runs });
            results.keep();
        }
        let runs: Vec<(&Line, &Run)> = results.lines.iter().flat_map(|line| line.runs.iter().map(move |run| (line, run))).collect();
        let held = runs.iter().filter(|(_, run)| !run.broke).count();
        let right = runs.iter().filter(|(_, run)| run.right).count();
        let timed = |form: &str, by: &str| {
            let of: Vec<&&Run> = runs.iter().filter(|(line, _)| line.want == form).map(|(_, run)| run).collect();
            let with = of
                .iter()
                .filter(|run| run.did.first().is_some_and(|did| did == form) && run.did.get(1).is_some_and(|shown| shown.contains(by)));
            format!("{}/{}", with.count(), of.len())
        };
        let budget = runs
            .iter()
            .filter(|(line, _)| line.said == ASKS[0].1)
            .filter(|(_, run)| run.did.get(1).is_some_and(|shown| shown.contains("80,000") || shown.contains("80000")))
            .count();
        // UFren grouped all of a plan's steps under its first in 24 layouts of 31 (30 Nov).
        let grouped = runs
            .iter()
            .filter_map(|(_, run)| run.did.get(1).and_then(|shown| serde_json::from_str::<serde_json::Value>(shown).ok()))
            .filter(|shown| shown["phases"].as_array().is_some_and(|phases| phases.len() > 1))
            .count();
        took.sort_unstable();
        println!(
            "{model}: {held}/{} layouts held, {right} in a form that would do, {grouped} in more than one phase; trips by day {}, \
             goals by week {}; the budget kept {budget}/3; {} ms to write one (median)",
            runs.len(),
            timed("trip", "\"Day 1"),
            timed("goal", "\"week\""),
            took.get(took.len() / 2).map_or(0, |took| took.as_millis())
        );
        println!("{}", results.save_and_compare());
        assert!(held * 10 >= runs.len() * 9, "too few layouts held: {held} of {}", runs.len());
        assert!(right * 10 >= runs.len() * 8, "too few in a form that would do: {right} of {}", runs.len());
    }

    // What Fren remembers of Kibo Foods in the demo's memory.
    const KIBO: &[&str] = &["Wanjiku in finance handles the Kibo Foods contract.", "Kibo Foods charges 1,150 shillings a crate."];

    /// Asks for a plan with a deadline, as said on Tuesday 1 December 2026, and what Fren remembers under them: by a time
    /// from then, or by a date, two of them days away. None runs past April 2027.
    const DEADLINES: [(&str, &[&str]); 20] = [
        ("Make me a plan to renew the Kibo Foods contract by the end of the year.", KIBO),
        ("Make me a plan to agree new prices with Kibo Foods before Christmas.", KIBO),
        ("Make me a plan to renew this contract by the end of the year.", &[]),
        ("Make me a plan to get my taxes in order before the new year.", &[]),
        ("Give me a plan to finish my thesis draft by the end of the month.", &[]),
        ("Make me a plan to move into my new flat in three weeks.", &[]),
        ("Make me a plan to launch my online shop before Christmas.", &[]),
        ("Can you make a plan to hire two engineers by the end of next month?", &[]),
        ("Make me a plan to get ready for my exams in six weeks.", &[]),
        ("Make me a plan to lose five kilos by the end of January.", &[]),
        ("Make me a plan to pay off my credit card in the next four months.", &[]),
        ("Make me a plan to finish the quarterly report by Friday.", &[]),
        ("Make me a plan to agree new prices with Kibo Foods by 18 December.", KIBO),
        ("Make me a plan to submit the grant application by 4 December.", &[]),
        ("Make me a plan to open the bakery on 15 January.", &[]),
        ("Make me a plan to get ready for the investor meeting on 3 December.", &[]),
        ("Make me a plan to have the house painted by 20 December.", &[]),
        ("Make me a plan to run a 10K on 1 March.", &[]),
        ("Make me a plan to launch the new website by 31 January.", &[]),
        ("Make me a plan for my sister's wedding on 12 February.", &[]),
    ];

    /// Whether a step names a time before 1 December 2026, read on its own words rather than as the engine reads a step's
    /// time: a year before 2026, or a month from June to November without 2027, as no ask above runs past April 2027.
    fn before_december(step: &str) -> bool {
        const GONE: [&str; 13] =
            ["june", "jun", "july", "jul", "august", "aug", "september", "sept", "sep", "october", "oct", "november", "nov"];
        let words: Vec<String> =
            step.split(|c: char| !c.is_alphanumeric()).filter(|word| !word.is_empty()).map(str::to_lowercase).collect();
        let next_year = words.iter().any(|word| word == "2027");
        words.iter().any(|word| {
            let year_before = word.len() == 4 && word.parse::<u16>().is_ok_and(|year| (2000..2026).contains(&year));
            year_before || (GONE.contains(&word.as_str()) && !next_year)
        })
    }

    #[test]
    fn the_eval_finds_steps_dated_before_december() {
        for step in
            ["Review the terms by the end of November.", "By 30 Nov, call Wanjiku.", "Sign by mid-October.", "File the 2025 return."]
        {
            assert!(before_december(step), "{step}");
        }
        for step in ["Sign by 18 December.", "Run 5K by the end of January.", "Book the venue by June 2027.", "Order the junction box."] {
            assert!(!before_december(step), "{step}");
        }
    }

    /// [UKOO_MIND=<model>] cargo test --release -- --ignored dates_no_step_before_today --nocapture: a plan for each ask
    /// above, five times, written as Fren writes one on Tuesday 1 December 2026 (contract v2.48) and kept as Fren keeps it:
    /// how many are laid out, and how many keep a step dated before today. On 1 Dec, asked to renew a contract by the end
    /// of the year, UFren dated a step in November in 2 plans of 10.
    #[tokio::test]
    #[ignore]
    async fn dates_no_step_before_today() {
        use std::time::Instant;

        use jiff::civil::date;
        use jiff::tz::TimeZone;
        use ukoo_core::Message;
        use ukoo_core::contract::{Abilities, Body, message};
        use ukoo_core::steps::NoGoneTimes;

        use crate::mind::Mind;
        use crate::mind::llama::Client;
        use crate::record::{Line, Results, Run};

        let today = date(2026, 12, 1).at(10, 0, 0, 0).to_zoned(TimeZone::system()).unwrap();
        let llama = Client::for_evals();
        let model = std::env::var("UKOO_MIND").unwrap_or_else(|_| crate::mind::pick::DEFAULT.to_string());
        let mind = Mind::new(&llama, &model, Body::Nothing, Abilities { hear: true, see: false, show: true }).await.unwrap();
        let system = mind.contract.system_prompt(&today, &[], &[]);
        let mut results = Results::new("dates_no_step_before_today", &model, "on 1 Dec 2026");
        // As the Mind wrote them and as Fren keeps them: plans laid out, plans with a step dated before today, such steps.
        let (mut laid_out, mut plans_before, mut steps_before) = ([0; 2], [0; 2], [0; 2]);
        const RUNS: usize = 5;
        for (said, remembered) in DEADLINES {
            assert!(steps::asked(said, ""), "{said}");
            let remembered: Vec<String> = remembered.iter().map(ToString::to_string).collect();
            let messages = [Message::system(system.clone()), Message::user(message(said, &remembered, Some(steps::NOTE)))];
            let mut runs = Vec::new();
            for _ in 0..RUNS {
                // Streamed as Fren streams a plan, leaving out the times already gone.
                let (mut gone, mut kept) = (NoGoneTimes::new(true, today.date()), String::new());
                let written = mind.reply(&llama, &messages, Instant::now(), |piece| kept.push_str(&gone.push(piece))).await.unwrap().say;
                kept.push_str(&gone.finish().unwrap_or_default());
                let mut before = Vec::new();
                for (i, say) in [&written, &kept].into_iter().enumerate() {
                    let plan = steps::laid_out(say);
                    before = plan.iter().flat_map(|plan| plan.steps.iter()).filter(|step| before_december(step)).cloned().collect();
                    laid_out[i] += usize::from(plan.is_some());
                    plans_before[i] += usize::from(!before.is_empty());
                    steps_before[i] += before.len();
                }
                let laid = steps::laid_out(&kept).is_some();
                let mark = if !laid {
                    "NONE "
                } else if before.is_empty() {
                    "ok   "
                } else {
                    "PAST "
                };
                println!("{mark} {said:?}: {before:?}\n  kept: {kept}");
                if kept != written {
                    println!("  written: {written}");
                }
                runs.push(Run {
                    did: before.iter().map(|step| format!("past: {step}")).collect(),
                    right: laid && before.is_empty(),
                    broke: !laid,
                });
            }
            results.lines.push(Line { said: said.to_string(), want: String::new(), runs });
        }
        for (i, name) in ["as written", "as kept"].into_iter().enumerate() {
            println!(
                "{model} {name}: {} of {} laid out, {} with a step dated before today ({} steps)",
                laid_out[i],
                DEADLINES.len() * RUNS,
                plans_before[i],
                steps_before[i]
            );
        }
        println!("{}", results.save_and_compare());
        assert_eq!(plans_before[1], 0, "plans kept with a step dated before today");
        assert_eq!(laid_out[1], laid_out[0], "plans no longer laid out once kept");
    }
}
