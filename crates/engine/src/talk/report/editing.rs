//! The report being worked on: the one told or shown last, until it's closed or another is. What's asked to go into it
//! is read up on and written as a part in the next pause, as a report is; a part is taken out, the last change undone
//! or the report closed at once. What asks, the adding call and the report with a part in or out are `ukoo-core`'s
//! (`report::edit`).

use anyhow::Result;
use ukoo_core::Message;
use ukoo_core::report::edit::{self, Edit};
use ukoo_core::report::{self, Read, Report};

use super::{Came, Ended, Reports, Step, card};
use crate::memory::docs::{Kept, ReportDoc};
use crate::memory::store::Speaker;
use crate::mind::Mind;
use crate::mind::llama::{ChatOpts, Client};
use crate::talk::chat::{Parts, Seen};

/// The kept report being worked on.
pub(super) struct Working {
    doc: i64,
    report: Report,
    /// What it was asked for on: what a part is read up on beside.
    topic: String,
    /// Changed since it was opened, so there's a change to undo.
    changed: bool,
    adding: Option<Adding>,
}

/// A part asked for and not added yet.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::talk) struct Adding {
    doc: i64,
    report: Report,
    /// What it's on, in their words, or their question when they said "add that".
    what: String,
    /// What they asked and were told, for "add that".
    that: Option<(String, String)>,
    /// The part it goes into, when one is on it already.
    into: Option<usize>,
    query: String,
    read: Option<Vec<Read>>,
}

impl Reports {
    /// The kept report `doc` is the one worked on from now; still the same one, it keeps what waits to go in.
    pub(super) fn work_on(&mut self, doc: &ReportDoc) {
        match self.working.as_mut().filter(|working| working.doc == doc.id) {
            Some(working) => working.report = doc.report.clone(),
            None => {
                self.working =
                    Some(Working { doc: doc.id, report: doc.report.clone(), topic: doc.topic.clone(), changed: false, adding: None })
            }
        }
    }

    pub(super) fn adding(&self) -> bool {
        self.working.as_ref().is_some_and(|working| working.adding.is_some())
    }

    /// The quiet's next work on a part that waits: read for it, then write it.
    pub(super) fn adding_step(&self) -> Option<Step> {
        let adding = self.working.as_ref()?.adding.as_ref()?;
        Some(match adding.read {
            None => Step::ReadMore { query: adding.query.clone() },
            Some(_) => Step::Add(Box::new(adding.clone())),
        })
    }

    /// Takes in what came of the quiet's work on a part: pages wait for the writing, and a report with it in, or none,
    /// ends the wait.
    pub(super) fn added(&mut self, came: Came) -> Option<Ended> {
        let working = self.working.as_mut()?;
        let adding = working.adding.as_mut()?;
        let why = match came {
            Came::ReadMore { read: Ok(read), .. } if read.len() >= edit::FEWEST_PAGES => {
                adding.read = Some(read);
                return None;
            }
            Came::ReadMore { query, read: Ok(_) } => format!("No page had words to read for \"{query}\"."),
            Came::ReadMore { read: Err(e), .. } => format!("Couldn't read up for the part: {e:#}"),
            Came::Added(Ok(Some((report, heading)))) => {
                let adding = working.adding.take()?;
                working.report = report.clone();
                working.changed = true;
                return Some(Ended::Added { doc: adding.doc, report, heading });
            }
            Came::Added(Ok(None)) => "Too little of the part held to its pages to add.".to_string(),
            Came::Added(Err(e)) => format!("Couldn't write the part: {e:#}"),
            Came::Read { .. } | Came::Written(_) => return None,
        };
        let adding = working.adding.take()?;
        Some(Ended::NotAdded { what: adding.what, why })
    }
}

/// The part from the pages read, in one call to the Mind that's talking, and the report with it in, held to the pages
/// by `edit::with_part`; none when too little of it held.
pub(super) async fn write(llama: &Client, mind: &Mind, adding: &Adding) -> Result<Option<(Report, String)>> {
    let read = adding.read.as_deref().unwrap_or_default();
    let prompt = edit::to_add(&adding.report, &adding.what, adding.that.as_ref(), adding.into, read);
    let messages = [Message::system(report::WRITING.to_string()), Message::user(prompt)];
    let opts = ChatOpts { temperature: report::TEMPERATURE, ..mind.opts(edit::TOKENS, edit::schema(read.len())) };
    let written = llama.chat(&mind.contract.model, &messages, &opts, |_| {}).await?;
    Ok(edit::with_part(&adding.report, &written.text, read, &adding.query, adding.into))
}

/// What their words change in the report being worked on, and the note that goes under them; none when they change
/// nothing. A part to add waits for the pause; one to take out, an undo or a close happens now, and the report is shown
/// as it is after.
pub(in crate::talk) fn edited(parts: Parts<'_>, seen: &mut Seen, said: &str, conversation: i64) -> Result<Option<String>> {
    let Parts { store, screen, .. } = parts;
    let Some(asked) = edit::asked(said) else { return Ok(None) };
    let Some(working) = seen.reports.working.as_mut() else {
        // "Undo" and "close" with nothing open are about something else.
        return Ok(matches!(asked, Edit::That | Edit::On(_) | Edit::Remove(_)).then(|| edit::NO_DOC.to_string()));
    };
    let title = working.report.title.clone();
    let shown = match asked {
        Edit::That => {
            let lines: Vec<(bool, String)> =
                store.turns(conversation)?.into_iter().map(|turn| (matches!(turn.speaker, Speaker::Person), turn.text)).collect();
            let Some(that) = edit::that(&lines, said) else { return Ok(Some(edit::NOTHING_TO_ADD.to_string())) };
            let query = report::query(&working.topic, std::slice::from_ref(&that.0));
            let what = that.0.clone();
            working.adding = Some(adding(working, what.clone(), Some(that), None, query));
            return Ok(Some(edit::adding(&title, &what)));
        }
        Edit::On(what) => {
            let into = edit::part_on(&working.report, &what);
            let query = report::query(&format!("{} {what}", working.topic), &[]);
            working.adding = Some(adding(working, what.clone(), None, into, query));
            return Ok(Some(edit::adding(&title, &what)));
        }
        Edit::Remove(what) => {
            let headings: Vec<String> = working.report.sections.iter().map(|section| section.heading.clone()).collect();
            let Some(at) = edit::part_on(&working.report, &what) else { return Ok(Some(edit::no_part(&title, &what, &headings))) };
            let Some(next) = edit::without(&working.report, at) else { return Ok(Some(edit::only_part(&title))) };
            store.change_report(working.doc, &next)?;
            working.changed = true;
            edit::removed(&title, &headings[at])
        }
        Edit::Undo if !working.changed => return Ok(None),
        Edit::Undo => match store.undo_report(working.doc)? {
            Some(_) => edit::undone(&title),
            None => edit::NOTHING_TO_UNDO.to_string(),
        },
        Edit::Close => {
            seen.reports.working = None;
            screen.note("The report is closed: nothing more goes into it.");
            return Ok(Some(edit::closed(&title)));
        }
    };
    let doc = working.doc;
    if let Some(Kept::Report(doc)) = store.kept(doc)? {
        screen.show(card(&doc));
        seen.reports.ride(&doc);
    }
    Ok(Some(shown))
}

impl Adding {
    #[cfg(test)]
    pub(super) fn new(
        doc: i64,
        report: Report,
        what: String,
        that: Option<(String, String)>,
        into: Option<usize>,
        query: String,
        read: Vec<Read>,
    ) -> Self {
        Self { doc, report, what, that, into, query, read: Some(read) }
    }
}

fn adding(working: &Working, what: String, that: Option<(String, String)>, into: Option<usize>, query: String) -> Adding {
    Adding { doc: working.doc, report: working.report.clone(), what, that, into, query, read: None }
}
