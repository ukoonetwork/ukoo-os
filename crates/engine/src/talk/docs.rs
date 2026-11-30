//! The plans Fren lays out, kept in memory and put on the face page: the card, a checklist the page gives a chip on the
//! line it came with, with the smaller steps written for a step when they wanted more guidance; and the list of what's
//! kept, plans and reports, the page asks for, and opens one from.

use std::collections::BTreeMap;

use anyhow::Result;
use ukoo_core::steps::{self, LaidOut};
use ukoo_core::{Message, contract};
use ukoo_protocol::{Card, Listed, NextStep, PlanStep, Shows, ToClient};

use crate::memory::docs::{Doc, Kept, PLAN};
use crate::memory::store::Store;
use crate::talk::chat::{Parts, Seen};
use crate::talk::report;
use crate::talk::screen::Screen;

/// The title of the plan Fren just laid out in `say`, written by the Mind from the talk it came from: "Plan" when what it
/// wrote names nothing.
pub(super) async fn title(parts: Parts<'_>, history: &[Message], said: &str, say: &str) -> String {
    let Parts { ollama, mind, screen, .. } = parts;
    match mind.title(ollama, &steps::title_talk(&contract::history(history), said, say)).await {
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
    let doc = Doc { id, kind: PLAN.into(), plan, made_at: at, done: Vec::new(), parts: Default::default() };
    screen.show(card(&doc));
    screen.note(&format!("Kept the plan as d{id}: `ukoo docs d{id}` prints it, and the Docs list on the page opens it."));
    Ok(id)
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

/// A kept plan's card on the face page.
pub(super) fn card(doc: &Doc) -> Card {
    let checked = |step: &str, done: bool, parts: Vec<PlanStep>| {
        let (text, when) = steps::when(step);
        PlanStep { text, when, done, parts }
    };
    let steps = doc.plan.steps.iter().enumerate().map(|(i, step)| {
        let parts = doc.parts.get(&(i + 1)).map(|parts| {
            parts.steps.iter().enumerate().map(|(j, part)| checked(part, parts.done.contains(&(j + 1)), Vec::new())).collect()
        });
        checked(step, doc.done.contains(&(i + 1)), parts.unwrap_or_default())
    });
    let shows = Shows::Plan {
        doc: doc.id,
        topic: doc.plan.topic.clone(),
        steps: steps.collect(),
        after: doc.plan.after.clone(),
        markdown: doc.markdown(),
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
}
