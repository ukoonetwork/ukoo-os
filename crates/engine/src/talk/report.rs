//! Reports when asked: the ask caught under their words, and what they add to it; the pages read and the
//! report written in a pause in the talk, dropped when anyone speaks and taken up again at the next pause; then kept,
//! put on the face page and told, or told once Fren wakes; and a report found again when asked. What asks, the writing
//! call and its checks are `ukoo-core`'s (`report`).

use std::time::Duration;

use anyhow::Result;
use futures_util::future::join_all;
use jiff::{Timestamp, Zoned};
use serde_json::json;
use ukoo_core::Message;
use ukoo_core::lookup::Sources;
use ukoo_core::report::{self, Asked, Read, Report, edit};
use ukoo_protocol::{Card, Shows};

use crate::body::show::Lookups;
use crate::memory::docs::{Kept, ReportDoc};
use crate::memory::research;
use crate::memory::store::Speaker;
use crate::mind::Mind;
use crate::mind::llama::{ChatOpts, Client};
use crate::talk::chat::{Parts, Seen};
use crate::talk::reply::{read_ahead, say_line};
use crate::talk::screen::Screen;

/// Seconds of quiet before Fren reads and writes, so they've finished asking: a number to tune by voice.
pub(super) const PAUSE: i64 = 10;
// How many turns a report told or shown rides under.
const RIDES_FOR: u8 = 2;
// What a page from Wikipedia is on, for its source.
const WIKIPEDIA: &str = "en.wikipedia.org";

/// Reports in this conversation: one asked for and not written yet; a line about one that waits for Fren to wake; and
/// the one told or shown last, riding under the next turns.
#[derive(Default)]
pub(super) struct Reports {
    waiting: Option<Waiting>,
    held: Option<(String, Option<i64>)>,
    riding: Option<(String, u8)>,
    /// The kept report being worked on: told or shown last, until it's closed or another is.
    working: Option<Working>,
}

/// A report asked for and not written yet.
#[derive(Debug, PartialEq)]
struct Waiting {
    /// What it's on, in their words: empty until they say.
    topic: String,
    /// Their words asking for it, and those adding to what it covers, which are searched for too.
    asked: Vec<String>,
    also: Vec<String>,
    conversation: i64,
    /// What was searched for and the pages read, until they add to it.
    read: Option<(String, Vec<Read>)>,
}

impl Waiting {
    fn new(topic: String, asked: Vec<String>, conversation: i64) -> Self {
        Self { topic, asked, also: Vec::new(), conversation, read: None }
    }

    /// They add to what it covers: it's read for again, with their words.
    fn add(&mut self, said: &str) -> String {
        self.also.push(said.to_string());
        self.read = None;
        report::added(&self.topic)
    }

    /// Their words, as the writing call reads them.
    fn said(&self) -> Vec<String> {
        self.asked.iter().chain(&self.also).cloned().collect()
    }
}

/// The quiet's next work on the report that waits.
#[derive(Debug, PartialEq)]
pub(super) enum Step {
    Read {
        query: String,
    },
    Write {
        topic: String,
        said: Vec<String>,
        query: String,
        read: Vec<Read>,
    },
    /// Pages for a part to add to the report being worked on.
    ReadMore {
        query: String,
    },
    Add(Box<Adding>),
}

/// What came of it.
pub(super) enum Came {
    Read {
        query: String,
        read: Result<Vec<Read>>,
    },
    Written(Result<Option<Report>>),
    ReadMore {
        query: String,
        read: Result<Vec<Read>>,
    },
    /// The report with the part in, and the part's heading.
    Added(Result<Option<(Report, String)>>),
}

/// How the wait for a report ended.
#[derive(Debug, PartialEq)]
pub(super) enum Ended {
    Written { topic: String, conversation: i64, report: Report },
    NotWritten { topic: String, why: String },
    Added { doc: i64, report: Report, heading: String },
    NotAdded { what: String, why: String },
}

impl Reports {
    /// What their words do to a report: ask for one, put right or add to the one that waits, or ask after it. The note
    /// that goes under them; none when they're about no report. `back` finds what the talk was about, for "a report on
    /// that".
    pub(super) fn heard(&mut self, said: &str, conversation: i64, back: impl FnOnce() -> Option<String>) -> Option<String> {
        let waiting = self.waiting.as_mut().filter(|waiting| waiting.conversation == conversation);
        match (report::asked(said), waiting) {
            // A kind of report while one waits says more of what it should be: "I also need it as a DIY report".
            (Some(Asked::Kind(kind)), Some(waiting)) if !kind.is_empty() && !waiting.topic.is_empty() => Some(waiting.add(said)),
            // Asked again, naming nothing: "I meant you should create a report."
            (Some(asked), Some(waiting)) if asked.topic().is_empty() && !waiting.topic.is_empty() => {
                waiting.asked.push(said.to_string());
                Some(report::on_it(&waiting.topic))
            }
            (Some(asked), waiting) => {
                let topic = match asked.topic() {
                    "" => back().unwrap_or_default(),
                    // "Do more research on the wallets" while "the NPC wallets" waits is the same one, said shorter.
                    part if waiting.as_ref().is_some_and(|waiting| within(part, &waiting.topic)) => {
                        waiting.as_ref().map(|waiting| waiting.topic.clone()).unwrap_or_default()
                    }
                    named => named.to_string(),
                };
                // The same one put right keeps what they said of it; one on something else starts afresh.
                let earlier = waiting
                    .filter(|waiting| shares(&waiting.topic, &topic))
                    .map(|waiting| (std::mem::take(&mut waiting.asked), std::mem::take(&mut waiting.also)));
                let (mut asked, also) = earlier.unwrap_or_default();
                asked.push(said.to_string());
                let note = if topic.is_empty() { report::ON_WHAT.to_string() } else { report::on_it(&topic) };
                self.waiting = Some(Waiting { also, ..Waiting::new(topic, asked, conversation) });
                Some(note)
            }
            // Their answer to "on what?".
            (None, Some(waiting)) if waiting.topic.is_empty() => {
                waiting.topic = report::named(said);
                waiting.asked.push(said.to_string());
                Some(if waiting.topic.is_empty() { report::ON_WHAT.to_string() } else { report::on_it(&waiting.topic) })
            }
            (None, Some(waiting)) if report::adds(said) => Some(waiting.add(said)),
            (None, Some(waiting)) if report::about_it(said) => Some(report::waiting(&waiting.topic)),
            (None, _) => None,
        }
    }

    /// Whether one waits with a topic, for the quiet's work.
    pub(super) fn waits(&self) -> bool {
        self.waiting.as_ref().is_some_and(|waiting| !waiting.topic.is_empty()) || self.adding()
    }

    /// The quiet's next work on the report that waits: read for it, or once read, write it. None while none waits, or
    /// one waits for them to say what it's on.
    pub(super) fn step(&self) -> Option<Step> {
        let Some(waiting) = self.waiting.as_ref().filter(|waiting| !waiting.topic.is_empty()) else { return self.adding_step() };
        Some(match &waiting.read {
            None => Step::Read { query: report::query(&waiting.topic, &waiting.also) },
            Some((query, read)) => {
                Step::Write { topic: waiting.topic.clone(), said: waiting.said(), query: query.clone(), read: read.clone() }
            }
        })
    }

    /// Takes in what came of the quiet's work: the pages read wait for the writing, and a report or none ends the wait.
    /// What ended it, once something has.
    pub(super) fn came(&mut self, came: Came) -> Option<Ended> {
        let came = match came {
            Came::ReadMore { .. } | Came::Added(_) => return self.added(came),
            came => came,
        };
        let waiting = self.waiting.as_mut()?;
        let why = match came {
            Came::Read { query, read: Ok(read) } if read.len() >= report::FEWEST_PAGES => {
                waiting.read = Some((query, read));
                return None;
            }
            Came::Read { query, read: Ok(read) } => {
                format!("Only {} pages had words to read for \"{query}\": too few to write from.", read.len())
            }
            Came::Read { read: Err(e), .. } => format!("Couldn't read up for the report: {e:#}"),
            Came::Written(Ok(Some(report))) => {
                let waiting = self.waiting.take()?;
                return Some(Ended::Written { topic: waiting.topic, conversation: waiting.conversation, report });
            }
            Came::Written(Ok(None)) => "The report came back with too little held to its pages to keep.".to_string(),
            Came::Written(Err(e)) => format!("Couldn't write the report: {e:#}"),
            Came::ReadMore { .. } | Came::Added(_) => return None,
        };
        let waiting = self.waiting.take()?;
        Some(Ended::NotWritten { topic: waiting.topic, why })
    }

    /// A line about a report, and the report to show with it, for when Fren next wakes.
    pub(super) fn hold(&mut self, line: String, doc: Option<i64>) {
        self.held = Some((line, doc));
    }

    pub(super) fn take_held(&mut self) -> Option<(String, Option<i64>)> {
        self.held.take()
    }

    /// The report told or shown, to ride under the next turns, and to work on from now.
    pub(super) fn ride(&mut self, doc: &ReportDoc) {
        self.riding = Some((report::riding(&doc.report), RIDES_FOR));
        self.work_on(doc);
    }

    /// The note riding under this turn, while one rides.
    pub(super) fn riding(&mut self) -> Option<String> {
        let (note, left) = self.riding.as_mut()?;
        let note = note.clone();
        *left -= 1;
        if *left == 0 {
            self.riding = None;
        }
        Some(note)
    }
}

/// Whether every word `part` names is in `whole`.
fn within(part: &str, whole: &str) -> bool {
    let part = report::words(part);
    !part.is_empty() && part.is_subset(&report::words(whole))
}

/// Whether two topics name something in common: a report asked for again, put right.
fn shares(one: &str, other: &str) -> bool {
    report::words(one).intersection(&report::words(other)).next().is_some()
}

/// The quiet's work on the report that waits, once the talk has been quiet PAUSE seconds since `quiet_since`: what the
/// web or Wikipedia has on it, read; then the report, written from that. Nothing else waits for it.
pub(super) async fn when_quiet(lookups: &Lookups, llama: &Client, mind: &Mind, screen: &Screen, quiet_since: i64, step: Step) -> Came {
    let wait = quiet_since + PAUSE - Timestamp::now().as_second();
    if wait > 0 {
        tokio::time::sleep(Duration::from_secs(wait as u64)).await;
    }
    match step {
        Step::Read { query } => {
            screen.note(&format!("Reading up for the report: \"{query}\"…"));
            screen.prompt();
            let read = read(lookups, &query, report::MOST_PAGES).await;
            Came::Read { query, read }
        }
        Step::Write { topic, said, query, read } => {
            screen.note(&format!("Writing the report from {} pages…", read.len()));
            screen.prompt();
            Came::Written(write(llama, mind, &topic, &said, &read, &query).await)
        }
        Step::ReadMore { query } => {
            screen.note(&format!("Reading up to add to the report: \"{query}\"…"));
            screen.prompt();
            let read = read(lookups, &query, edit::MOST_PAGES).await;
            Came::ReadMore { query, read }
        }
        Step::Add(adding) => {
            screen.note("Writing the part to add…");
            screen.prompt();
            Came::Added(editing::write(llama, mind, &adding).await)
        }
    }
}

/// The pages a report is written from: the web search's top pages for `query`, each opened for its words, or what the
/// search said of it when it won't open; or, without a web search, Wikipedia's top pages. Only `query` leaves the
/// computer, and the pages' addresses.
async fn read(lookups: &Lookups, query: &str, most: usize) -> Result<Vec<Read>> {
    let read = match lookups.web() {
        Some(web) => {
            let found = web.search_for(query, Sources::General, most).await?;
            join_all(found.into_iter().map(|page| async move {
                let text = research::article(lookups, &page.link).await.filter(|text| text.len() >= report::ENOUGH_TEXT);
                Read { title: page.title, site: page.site, text: text.unwrap_or(page.excerpt), link: page.link }
            }))
            .await
        }
        None => lookups
            .intros(query, report::HEAD)
            .await?
            .into_iter()
            .map(|page| Read { title: page.title, site: WIKIPEDIA.into(), link: page.link, text: page.intro })
            .collect(),
    };
    Ok(read.into_iter().filter(|page| page.text.len() >= report::ENOUGH_TEXT).collect())
}

/// The report on `topic` from the pages read, in one call to the Mind that's talking, held to the pages by
/// `report::checked`; none when too little of it held.
pub(super) async fn write(llama: &Client, mind: &Mind, topic: &str, said: &[String], read: &[Read], query: &str) -> Result<Option<Report>> {
    let messages = [Message::system(report::WRITING.to_string()), Message::user(report::to_write(topic, said, read))];
    let opts = ChatOpts { temperature: report::TEMPERATURE, ..mind.opts(report::TOKENS, report::schema(read.len())) };
    let written = llama.chat(&mind.contract.model, &messages, &opts, |_| {}).await?;
    Ok(report::checked(&written.text, topic, read, query))
}

/// Ends the wait once the quiet's work has come to a report or to none: a report is kept, and Fren says so and shows it;
/// asleep, it says so once it wakes. Pages read only go on to the writing.
pub(super) fn came(parts: Parts<'_>, seen: &mut Seen, came: Came, awake: bool) -> Result<()> {
    let Parts { store, screen, .. } = parts;
    let Some(ended) = seen.reports.came(came) else { return Ok(()) };
    let (line, doc) = match ended {
        Ended::Written { topic, conversation, report } => {
            let id = store.keep_report(conversation, &topic, &report, Timestamp::now().as_second())?;
            screen.note(&format!("Kept the report as d{id}: `ukoo docs d{id}` prints it, and the Docs list on the page opens it."));
            (report::ready(&topic), Some(id))
        }
        Ended::NotWritten { topic, why } => {
            screen.note(&why);
            (report::not_written(&topic), None)
        }
        Ended::Added { doc, report, heading } => {
            store.change_report(doc, &report)?;
            screen.note(&format!("Added \"{heading}\" to d{doc}."));
            (edit::added(&heading), Some(doc))
        }
        Ended::NotAdded { what, why } => {
            screen.note(&why);
            (edit::not_added(&what), None)
        }
    };
    if awake {
        return tell(parts, seen, &line, doc);
    }
    screen.note("Fren says so when it next wakes.");
    seen.reports.hold(line, doc);
    Ok(())
}

/// Says a line about a report, then shows the report, so the page puts its chip on that line.
pub(super) fn tell(parts: Parts<'_>, seen: &mut Seen, line: &str, doc: Option<i64>) -> Result<()> {
    let Parts { store, screen, .. } = parts;
    say_line(parts, line, false);
    if let Some(open) = store.open_conversation()?.filter(|open| seen.conversation == Some(open.id)) {
        store.add_turn(open.id, Timestamp::now().as_second(), Speaker::Ukoo, line, None)?;
        seen.messages.push(Message::assistant(json!({ "say": line, "do": [] }).to_string()));
        read_ahead(parts, seen, &Zoned::now())?;
    }
    if let Some(Kept::Report(doc)) = doc.map(|id| store.kept(id)).transpose()?.flatten() {
        screen.show(card(&doc));
        seen.reports.ride(&doc);
    }
    Ok(())
}

/// Shows a report they asked to see again, and the note for it: the last one, the one on what they named, or the list of
/// them. None when they asked for none.
pub(super) fn again(parts: Parts<'_>, seen: &mut Seen, said: &str) -> Result<Option<String>> {
    let Parts { store, screen, .. } = parts;
    let Some(shown) = report::shown(said) else { return Ok(None) };
    let reports = store.reports()?;
    let found = match &shown {
        _ if reports.is_empty() => return Ok(Some(report::listed(&[]))),
        report::Shown::All => return Ok(Some(report::listed(&reports.iter().map(|doc| doc.report.title.clone()).collect::<Vec<_>>()))),
        report::Shown::Last => reports.first(),
        report::Shown::On(topic) => on(&reports, topic),
    };
    Ok(Some(match (found, &shown) {
        (Some(doc), _) => {
            screen.show(card(doc));
            seen.reports.ride(doc);
            report::shown_again(&doc.report.title)
        }
        (None, report::Shown::On(topic)) => report::none_on(topic),
        (None, _) => report::listed(&[]),
    }))
}

/// The newest kept report that names most of what `topic` does; none when none names any of it.
fn on<'a>(reports: &'a [ReportDoc], topic: &str) -> Option<&'a ReportDoc> {
    let asked = report::words(topic);
    let named = |doc: &ReportDoc| report::words(&format!("{} {}", doc.topic, doc.report.title)).intersection(&asked).count();
    // The list is newest first, and max_by_key keeps the last of equals.
    reports.iter().rev().map(|doc| (doc, named(doc))).filter(|(_, named)| *named > 0).max_by_key(|(_, named)| *named).map(|(doc, _)| doc)
}

/// A kept report's card on the face page.
pub(super) fn card(doc: &ReportDoc) -> Card {
    let report = &doc.report;
    let shows = Shows::Report {
        doc: doc.id,
        sections: report.sections.clone(),
        sources: report.sources.clone(),
        looked_up: report.looked_up.clone(),
        markdown: doc.markdown(),
    };
    let pages = if report.read == 1 { "1 page".to_string() } else { format!("{} pages", report.read) };
    Card {
        shows,
        title: report.title.clone(),
        caption: format!("Written {} · {pages} read", doc.made("%-d %b, %H:%M")),
        source: None,
        link: None,
    }
}

mod editing;
#[cfg(test)]
mod tests;

use editing::Working;
pub(super) use editing::{Adding, edited};
