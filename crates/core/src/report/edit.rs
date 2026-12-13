//! Changing a kept report while it's the one being worked on: what asks to add to it, take a part out, undo the last
//! change or put it away; the notes under those words and the lines Fren says itself; the call that writes one more
//! section from the pages read, held to them as a report is; and the report with it in, or without a part.

use std::collections::HashSet;

use serde_json::{Value, json};
use ukoo_protocol::{ReportPoint, ReportSection, ReportSource};

use super::{BACK, KIND, ON, Read, Report, WrittenSection, head, held, kept_topic, numbers, request, sentence, words};
use crate::text::{self, Word};

/// A change asked for to the report being worked on.
#[derive(Debug, PartialEq)]
pub enum Edit {
    /// "Add that to the doc": what was just asked and answered, read up on and added.
    That,
    /// "Add a section on recovery", "expand the part on signing": read up on and added, to that part when one is on it.
    On(String),
    /// "Take out the part about Safe."
    Remove(String),
    /// "Undo that": the report as it was before the last change.
    Undo,
    /// "Close the doc": what's asked for after isn't added to it.
    Close,
}

// Verbs that put something in: "add that", "put this in the report". Not "write", which asks for a new report.
const ADD: &[&str] = &["add", "put", "include", "save", "stick"];
// Verbs that say more of a part: "expand the part on…", "extend the section about…".
const EXPAND: &[&str] = &["expand", "extend", "elaborate", "deepen"];
const REMOVE: &[&str] = &["remove", "delete", "drop", "cut"];
// What they call the document.
const DOCS: &[&str] = &["doc", "docs", "document", "report", "write-up", "writeup"];
// Words before it that say where: "to the doc", "from my report".
const WHERE: &[&str] = &["to", "in", "into", "onto", "from"];
// What they call a piece of it.
const PARTS: &[&str] = &["section", "part", "bit", "paragraph", "piece", "parts", "sections"];
// Words of what to add that name nothing: "add something more on…".
const FILLER: &[&str] = &["more", "something", "stuff", "some", "extra", "detail", "details", "info", "information", "new"];
// What points back at what was just said: "add what you just said", "put your answer in".
const SAID: &[&str] = &["said", "say", "told", "answer", "explained", "explanation", "mentioned"];
// The most words between the verb and where it goes.
const MOST_BETWEEN: usize = 12;

/// What their words ask to change in the report being worked on. None when they ask for no change, or don't say it's the
/// document they mean: "add salt to the soup", "I'll add that to my notes".
pub fn asked(said: &str) -> Option<Edit> {
    let words = text::words(said);
    let lower: Vec<&str> = words.iter().map(|word| word.lower.as_str()).collect();
    if undo(&words, &lower) {
        return Some(Edit::Undo);
    }
    if close(&lower) {
        return Some(Edit::Close);
    }
    let (verb, from) = changing(&words, &lower)?;
    let end = (from..words.len()).find(|&i| words[i].ends_sentence).map_or(words.len(), |i| i + 1);
    let rest = &words[from..end];
    let target = (0..rest.len()).find(|&i| {
        WHERE.contains(&rest[i].lower.as_str())
            && rest[i + 1..].iter().take(3).any(|word| DOCS.contains(&word.lower.as_str().trim_end_matches(['.', ',', '?', '!'])))
    });
    let object = &rest[..target.unwrap_or(rest.len())];
    if object.len() > MOST_BETWEEN {
        return None;
    }
    let parted = object.iter().any(|word| PARTS.contains(&word.lower.as_str()));
    if target.is_none() && !parted {
        return None;
    }
    let what = named(object);
    match verb {
        Verb::Remove if what.is_empty() => None,
        Verb::Remove => Some(Edit::Remove(what)),
        _ if what.is_empty() || object.iter().any(|word| SAID.contains(&word.lower.as_str())) => Some(Edit::That),
        _ => Some(Edit::On(what)),
    }
}

enum Verb {
    Add,
    Remove,
}

/// The verb asking for a change, said as a request, and where what it's about starts.
fn changing(words: &[Word], lower: &[&str]) -> Option<(Verb, usize)> {
    (0..words.len()).find_map(|at| {
        let next = lower.get(at + 1).copied();
        let (verb, from) = match lower[at] {
            "take" if matches!(next, Some("out" | "away")) => (Verb::Remove, at + 2),
            "go" if next == Some("deeper") => (Verb::Add, at + 2),
            word if REMOVE.contains(&word) => (Verb::Remove, at + 1),
            word if ADD.contains(&word) || EXPAND.contains(&word) => (Verb::Add, at + 1),
            _ => return None,
        };
        (!words[at].ends_clause && request(words, at)).then_some((verb, from))
    })
}

/// What the words between the verb and the document name: after "on" or "about" when they say one, else the words
/// themselves without the ones that only point back or call it a part. Empty when they name nothing.
fn named(object: &[Word]) -> String {
    let after = object.iter().position(|word| ON.contains(&word.lower.as_str())).map_or(object, |on| &object[on + 1..]);
    let kept: Vec<&Word> = after
        .iter()
        .filter(|word| {
            let lower = word.lower.as_str();
            ![KIND, BACK, PARTS, FILLER, SAID, &["what", "you", "just", "i", "we", "your", "my", "out", "away"]]
                .iter()
                .any(|list| list.contains(&lower))
        })
        .collect();
    kept_topic(kept)
}

/// Whether they ask to undo the last change: "undo that", "undo", "put it back how it was", "change it back".
fn undo(words: &[Word], lower: &[&str]) -> bool {
    let asked_undo = lower.iter().position(|&word| word == "undo").is_some_and(|at| request(words, at));
    // "Put it back the way it was", not "put it back in the fridge".
    let back = lower.windows(3).enumerate().any(|(at, three)| {
        matches!(three, ["put" | "change" | "set", "it", "back"])
            && lower.get(at + 3).is_none_or(|next| ["how", "the", "as", "like", "please", "now"].contains(next))
    });
    asked_undo || back
}

/// Whether they put the document away: "close the doc", "we're done with the report".
fn close(lower: &[&str]) -> bool {
    lower.iter().enumerate().any(|(at, &word)| {
        let soon = |from: usize| lower[from..].iter().take(3).any(|word| DOCS.contains(&word.trim_end_matches(['.', ',', '?', '!'])));
        match word {
            "close" | "shut" => soon(at + 1),
            "done" | "finished" if lower.get(at + 1) == Some(&"with") => soon(at + 2),
            _ => false,
        }
    })
}

/// The note under an ask to add to the report `title`, written at the next pause.
pub fn adding(title: &str, what: &str) -> String {
    format!(
        "(You'll read up on \"{what}\" and add it to the report \"{title}\" when the talk pauses, and tell them when it's in. \
         Nothing is read yet, so say only something like \"Okay: I'll add that to the report.\")"
    )
}

/// The note under an ask to change a report when none is open.
pub const NO_DOC: &str = "(No report is open to change. Say they can ask to see one, like \"show me the report on…\", or ask for a \
                          new one, in a few words.)";

/// The note once a part is taken out.
pub fn removed(title: &str, heading: &str) -> String {
    format!("(You took the part \"{heading}\" out of the report \"{title}\". It's on the screen. Say so in a few words.)")
}

/// The note when the report has no part on what they named, with the parts it has.
pub fn no_part(title: &str, what: &str, headings: &[String]) -> String {
    format!(
        "(The report \"{title}\" has no part on \"{what}\". Its parts are: {}. Say so and name them, in a few words.)",
        headings.iter().map(|heading| format!("\"{heading}\"")).collect::<Vec<_>>().join(", ")
    )
}

/// The note when the part they'd take out is all the report has.
pub fn only_part(title: &str) -> String {
    format!("(That part is all the report \"{title}\" has, so you left it in. Say so in a few words.)")
}

/// The note once the last change is undone.
pub fn undone(title: &str) -> String {
    format!("(You put the report \"{title}\" back as it was before the last change. It's on the screen. Say so in a few words.)")
}

/// The note when there's no change to undo.
pub const NOTHING_TO_UNDO: &str = "(There's no change to the report to undo. Say so plainly, in a few words.)";

/// The note once the report is put away.
pub fn closed(title: &str) -> String {
    format!("(You closed the report \"{title}\": nothing more goes into it unless they open it again. Say so in a few words.)")
}

/// What Fren says once a part is added, in the engine's words.
pub fn added(heading: &str) -> String {
    format!("I added \"{heading}\" to the report. It's on the screen.")
}

/// The note under "add that" when nothing was asked and answered yet.
pub const NOTHING_TO_ADD: &str = "(Nothing was asked and answered yet to add to the report. Ask what they want added, in a few words.)";

/// The most pages read for a part, and the fewest worth writing one from.
pub const MOST_PAGES: usize = 4;
pub const FEWEST_PAGES: usize = 1;
/// What the adding call may write.
pub const TOKENS: i32 = 600;

/// What Fren says when nothing could be added.
pub fn not_added(what: &str) -> String {
    format!("I couldn't find enough to add {what} to the report.")
}

/// What was just asked and answered, from the talk's lines oldest first (`true` for theirs), leaving out a last line of
/// theirs that is `said`: the ask to add it.
pub fn that(lines: &[(bool, String)], said: &str) -> Option<(String, String)> {
    let mut lines = lines;
    if let Some(((true, last), before)) = lines.split_last()
        && last.trim() == said.trim()
    {
        lines = before;
    }
    let answer = lines.iter().rposition(|(theirs, _)| !theirs)?;
    let asked = lines[..answer].iter().rposition(|(theirs, _)| *theirs)?;
    Some((lines[asked].1.clone(), lines[answer].1.clone()))
}

/// The part of `report` that's on `what`: the one whose heading names most of it. None when none names half of it.
pub fn part_on(report: &Report, what: &str) -> Option<usize> {
    let asked = words(what);
    if asked.is_empty() {
        return None;
    }
    let share = |section: &ReportSection| words(&section.heading).intersection(&asked).count();
    let (at, best) = report.sections.iter().enumerate().map(|(at, section)| (at, share(section))).max_by_key(|(_, share)| *share)?;
    (best * 2 >= asked.len() && best > 0).then_some(at)
}

/// What the call adding a part reads: the report's parts so far, what to add, what they asked and were told when they
/// said "add that", or the part's points so far when it adds to one, and the pages, numbered.
pub fn to_add(report: &Report, what: &str, that: Option<&(String, String)>, into: Option<usize>, read: &[Read]) -> String {
    let sources: Vec<String> =
        read.iter().enumerate().map(|(i, page)| format!("[{}] {}: {}", i + 1, page.title, head(&page.text))).collect();
    let headings: Vec<String> = report.sections.iter().map(|section| format!("\"{}\"", section.heading)).collect();
    let cut = |line: &str| text::cut(line.trim(), super::MOST_SAID);
    let context = match (that, into.and_then(|at| report.sections.get(at))) {
        (_, Some(part)) => {
            let points: Vec<String> = part.points.iter().map(|point| point.text.clone()).collect();
            format!(
                "Add to its part \"{}\", which says: {} Use that heading, and give only facts it doesn't have yet.",
                part.heading,
                points.join(" ")
            )
        }
        (Some((asked, answer)), None) => format!(
            "They asked \"{}\" and were told \"{}\". Write what the sources say about their question, not what they were told.",
            cut(asked),
            cut(answer)
        ),
        (None, None) => format!("They want a part on \"{what}\"."),
    };
    format!(
        "Sources:\n{}\n\nThe report \"{}\" has these parts: {}. {context}\n\nWrite one part: a heading of a few words, \"lead\": one \
         sentence that states its point, and \"points\": 2 to 5 facts from the sources, one sentence each in your own words, \
         with the specifics they give (names, numbers), each with the number of the source it comes from.",
        sources.join("\n"),
        report.title,
        headings.join(", ")
    )
}

// The most points a part holds, after being added to.
const MOST_PART_POINTS: usize = 8;
const MOST_NEW_POINTS: usize = 5;

/// The adding call's schema: one part, whose points can only name a page it was shown.
pub fn schema(pages: usize) -> Value {
    let ids: Vec<usize> = (1..=pages).collect();
    json!({
        "type": "object",
        "properties": {
            "heading": { "type": "string" },
            "lead": { "type": "string" },
            "points": {
                "type": "array",
                "minItems": 2,
                "maxItems": MOST_NEW_POINTS,
                "items": {
                    "type": "object",
                    "properties": { "text": { "type": "string" }, "source": { "type": "integer", "enum": ids } },
                    "required": ["text", "source"],
                    "additionalProperties": false
                }
            }
        },
        "required": ["heading", "lead", "points"],
        "additionalProperties": false
    })
}

/// The report with the part the Mind `written` in: held to the pages `read` as a report is, a point the report says
/// already dropped, its new pages added to the sources and every point numbered again. Added to the part `into`, or to
/// the part of the same heading, or as a new part at the end. Also the part's heading. None when no point held.
pub fn with_part(report: &Report, written: &str, read: &[Read], looked_up: &str, into: Option<usize>) -> Option<(Report, String)> {
    let section: WrittenSection = serde_json::from_str(crate::skills::first_value(written.trim())).ok()?;
    let heading = section.heading.trim().trim_matches('#').trim().to_string();
    let pages: Vec<(HashSet<String>, HashSet<String>)> =
        read.iter().map(|page| (words(head(&page.text)), numbers(head(&page.text)))).collect();
    let all_words: HashSet<String> = pages.iter().flat_map(|(words, _)| words.iter().cloned()).collect();
    let mut said: Vec<HashSet<String>> =
        report.sections.iter().flat_map(|section| section.points.iter().map(|point| words(&point.text))).collect();
    let (lead, points) = held(section, &pages, &all_words, &mut said, MOST_NEW_POINTS)?;
    let mut next = report.clone();
    let mut sources = next.sources.clone();
    let mut numbered = |page: usize| {
        let page = &read[page - 1];
        match sources.iter().position(|source| source.link == page.link) {
            Some(at) => at + 1,
            None => {
                sources.push(ReportSource { title: page.title.clone(), site: page.site.clone(), link: page.link.clone() });
                sources.len()
            }
        }
    };
    let points: Vec<ReportPoint> = points.into_iter().map(|(text, page)| ReportPoint { text, source: numbered(page) }).collect();
    let same = next.sections.iter().position(|part| part.heading.eq_ignore_ascii_case(&heading));
    let heading = match into.or(same).and_then(|at| next.sections.get_mut(at)) {
        Some(part) => {
            let room = MOST_PART_POINTS.saturating_sub(part.points.len());
            if room == 0 {
                return None;
            }
            part.points.extend(points.into_iter().take(room));
            part.heading.clone()
        }
        None if heading.is_empty() => return None,
        None => {
            next.sections.push(ReportSection { heading: heading.clone(), lead: sentence(&lead), points });
            heading
        }
    };
    next.sources = sources;
    next.read += read.len();
    next.looked_up = if next.looked_up.is_empty() { looked_up.to_string() } else { format!("{}; {looked_up}", next.looked_up) };
    Some((renumbered(next), heading))
}

/// The report without its part `at`, its sources no part names any more dropped and the rest numbered again. None when
/// it's the only part.
pub fn without(report: &Report, at: usize) -> Option<Report> {
    if report.sections.len() <= 1 || at >= report.sections.len() {
        return None;
    }
    let mut next = report.clone();
    next.sections.remove(at);
    Some(renumbered(next))
}

/// The report's sources in the order its points first name them, unnamed ones dropped, and the points numbered so.
fn renumbered(mut report: Report) -> Report {
    let mut order: Vec<usize> = Vec::new();
    for point in report.sections.iter().flat_map(|section| &section.points) {
        if !order.contains(&point.source) {
            order.push(point.source);
        }
    }
    for point in report.sections.iter_mut().flat_map(|section| section.points.iter_mut()) {
        point.source = order.iter().position(|&source| source == point.source).map_or(0, |at| at + 1);
    }
    report.sources = order.iter().filter_map(|&source| report.sources.get(source.wrapping_sub(1)).cloned()).collect();
    report
}

#[cfg(test)]
mod tests;
