//! The plans Fren lays out, kept in memory and put on the face page: the card, a checklist the page gives a chip on the
//! line it came with, with the smaller steps written for a step when they wanted more guidance; and the list the page
//! asks for.

use anyhow::Result;
use ukoo_core::steps::{self, LaidOut};
use ukoo_protocol::{Card, Listed, PlanStep, Shows, ToClient};

use crate::memory::docs::{Doc, PLAN};
use crate::memory::store::Store;
use crate::talk::screen::Screen;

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
    let docs = store
        .docs()?
        .into_iter()
        .map(|doc| Listed {
            doc: doc.id,
            caption: format!("{} · {}", doc.made("%-d %b"), doc.size()),
            kind: doc.kind,
            topic: doc.plan.topic,
        })
        .collect();
    Ok(ToClient::Docs { docs })
}
