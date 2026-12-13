//! The documents Fren makes and keeps: the plans it lays out and the reports it writes. One table, made on
//! first use, so a memory without it opens in any build. A document goes when its conversation is forgotten, and with the
//! export.

use std::collections::BTreeMap;

use anyhow::{Context, Result, ensure};
use jiff::tz::TimeZone;
use jiff::{Timestamp, Zoned};
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde_json::{Map, Value, json};
use ukoo_core::layout::{self, Layout};
use ukoo_core::report::Report;
use ukoo_core::steps::LaidOut;
use ukoo_protocol::{ListKind, PlanLayout};

use crate::memory::store::Store;

/// What a kept plan is, as the list shows it.
pub const PLAN: &str = "plan";
/// What a kept report is.
pub const REPORT: &str = "report";
// Where a report's body keeps it as it was before its last change, for an undo.
const BEFORE: &str = "before";

const TABLE: &str = "
CREATE TABLE IF NOT EXISTS docs (
    id INTEGER PRIMARY KEY,
    conversation_id INTEGER REFERENCES conversations (id) ON DELETE CASCADE,
    kind TEXT NOT NULL,
    topic TEXT NOT NULL,
    body TEXT NOT NULL,
    made_at INTEGER NOT NULL
);";

/// A kept plan.
#[derive(Debug, PartialEq)]
pub struct Doc {
    pub id: i64,
    pub kind: String,
    pub plan: LaidOut,
    pub made_at: i64,
    /// The steps ticked off, numbered from 1.
    pub done: Vec<usize>,
    /// The smaller steps of those they wanted more guidance with, by the step's number.
    pub parts: BTreeMap<usize, Parts>,
    /// How the Mind laid it out as a document; none until it has, or when what it wrote didn't hold. Boxed, as it's larger
    /// than the rest of a plan.
    pub layout: Option<Box<Layout>>,
    /// Each list's items ticked off, numbered from 1, by the list's key (`layout::list_key`).
    pub ticked: BTreeMap<String, Vec<usize>>,
    /// When each phase was reached, by its number from 1.
    pub reached: BTreeMap<usize, i64>,
}

/// A step's smaller steps, and those ticked off, numbered from 1.
#[derive(Debug, Default, PartialEq)]
pub struct Parts {
    pub steps: Vec<String>,
    pub done: Vec<usize>,
}

/// A kept report: what they asked for it on, in their words, and the report.
#[derive(Debug, PartialEq)]
pub struct ReportDoc {
    pub id: i64,
    pub topic: String,
    pub made_at: i64,
    pub report: Report,
}

impl ReportDoc {
    pub fn made(&self, format: &str) -> String {
        made(self.made_at, format)
    }

    /// How much is in it: "4 sources".
    pub fn size(&self) -> String {
        match self.report.sources.len() {
            1 => "1 source".to_string(),
            sources => format!("{sources} sources"),
        }
    }

    pub fn markdown(&self) -> String {
        self.report.markdown(&self.made("%-d %B %Y"))
    }
}

/// A kept document of either kind.
#[derive(Debug, PartialEq)]
pub enum Kept {
    Plan(Doc),
    Report(ReportDoc),
}

impl Kept {
    pub fn id(&self) -> i64 {
        match self {
            Kept::Plan(doc) => doc.id,
            Kept::Report(doc) => doc.id,
        }
    }

    pub fn kind(&self) -> &'static str {
        match self {
            Kept::Plan(_) => PLAN,
            Kept::Report(_) => REPORT,
        }
    }

    /// What it's on: a plan's name, or a report's title.
    pub fn topic(&self) -> &str {
        match self {
            Kept::Plan(doc) => &doc.plan.topic,
            Kept::Report(doc) => &doc.report.title,
        }
    }

    pub fn made(&self, format: &str) -> String {
        match self {
            Kept::Plan(doc) => doc.made(format),
            Kept::Report(doc) => doc.made(format),
        }
    }

    pub fn size(&self) -> String {
        match self {
            Kept::Plan(doc) => doc.size(),
            Kept::Report(doc) => doc.size(),
        }
    }

    pub fn markdown(&self) -> String {
        match self {
            Kept::Plan(doc) => doc.markdown(),
            Kept::Report(doc) => doc.markdown(),
        }
    }
}

/// When something was made, in `format` on this computer's clock.
fn made(at: i64, format: &str) -> String {
    Timestamp::from_second(at).map_or_else(|_| String::new(), |at| at.to_zoned(TimeZone::system()).strftime(format).to_string())
}

impl Doc {
    /// When it was made, in `format` on this computer's clock.
    pub fn made(&self, format: &str) -> String {
        made(self.made_at, format)
    }

    /// How far along it is: "6 steps", then "2 of 6 done" once any are ticked off.
    pub fn size(&self) -> String {
        match self.done.len() {
            0 => format!("{} steps", self.plan.steps.len()),
            done => format!("{done} of {} done", self.plan.steps.len()),
        }
    }

    /// The first step not done yet, numbered from 1.
    pub fn next(&self) -> Option<usize> {
        (1..=self.plan.steps.len()).find(|step| !self.done.contains(step))
    }

    /// Its layout as the card shows it on `now`'s clock; none until the Mind has laid it out.
    pub fn shown(&self, now: &Zoned) -> Option<PlanLayout> {
        let layout = self.layout.as_ref()?;
        let made = Timestamp::from_second(self.made_at).ok()?.to_zoned(now.time_zone().clone());
        Some(layout::shown(layout, &made, now, &layout::State { done: &self.done, ticked: &self.ticked, reached: &self.reached }))
    }

    /// The whole of it as Markdown, for a file of its own: a checklist, each step's smaller steps under it; laid out, what
    /// it's for and its facts first, its steps under each phase's heading with their times, places and notes, and its
    /// lists after.
    pub fn markdown(&self) -> String {
        self.markdown_on(&Zoned::now())
    }

    fn markdown_on(&self, now: &Zoned) -> String {
        let tick = |done: bool| if done { "x" } else { " " };
        let shown = self.shown(now);
        let mut markdown = format!("# {}\n\n", self.plan.topic);
        if let Some(shown) = &shown {
            if let Some(goal) = &shown.goal {
                markdown.push_str(&format!("{goal}\n\n"));
            }
            let facts: Vec<String> = shown.facts.iter().map(|fact| format!("{}: {}", fact.label, fact.value)).collect();
            if !facts.is_empty() {
                markdown.push_str(&format!("{}\n\n", facts.join(" · ")));
            }
        }
        let details = self.layout.as_ref().map(|layout| &layout.details);
        let day = |at: i64| Timestamp::from_second(at).map(|at| at.to_zoned(now.time_zone().clone()).strftime("%-d %b").to_string());
        let step_lines = |markdown: &mut String, steps: &[usize]| {
            for &n in steps {
                let Some(step) = self.plan.steps.get(n - 1) else { continue };
                let extra: Vec<&str> = details
                    .and_then(|details| details.get(&n))
                    .map(|detail| {
                        [detail.time.as_str(), detail.place.as_str(), detail.note.as_str()]
                            .into_iter()
                            .filter(|part| !part.is_empty())
                            .collect()
                    })
                    .unwrap_or_default();
                let extra = if extra.is_empty() { String::new() } else { format!(" ({})", extra.join(" · ")) };
                markdown.push_str(&format!("{n}. [{}] {step}{extra}\n", tick(self.done.contains(&n))));
                for (j, part) in self.parts.get(&n).map_or(&[][..], |parts| &parts.steps).iter().enumerate() {
                    markdown.push_str(&format!("   - [{}] {part}\n", tick(self.parts[&n].done.contains(&(j + 1)))));
                }
            }
        };
        match &shown {
            Some(shown) if !shown.phases.is_empty() => {
                for phase in &shown.phases {
                    let note = phase.note.as_ref().map_or(String::new(), |note| format!(": {note}"));
                    markdown.push_str(&format!("## {}{note}\n\n", phase.title));
                    step_lines(&mut markdown, &phase.steps);
                    if let Some(checkpoint) = &phase.checkpoint {
                        let by = checkpoint.by.and_then(|by| day(by).ok()).map_or(String::new(), |by| format!(", by {by}"));
                        let reached = checkpoint.reached.and_then(|at| day(at).ok()).map_or(String::new(), |at| format!(" (reached {at})"));
                        markdown.push_str(&format!("\nCheckpoint: {}{by}{reached}\n", checkpoint.text));
                    }
                    markdown.push('\n');
                }
                for list in &shown.lists {
                    markdown.push_str(&format!("## {}\n\n", list.title));
                    for item in &list.items {
                        let note = item.note.as_ref().map_or(String::new(), |note| format!(" ({note})"));
                        let ticks = matches!(list.kind, ListKind::Check | ListKind::Book);
                        let mark = if ticks { format!("[{}] ", tick(item.done)) } else { String::new() };
                        markdown.push_str(&format!("- {mark}{}{note}\n", item.text));
                    }
                    markdown.push('\n');
                }
                if let Some(check_in) = &shown.check_in {
                    markdown.push_str(&format!("## When to check in\n\n{check_in}\n\n"));
                }
            }
            _ => {
                let all: Vec<usize> = (1..=self.plan.steps.len()).collect();
                step_lines(&mut markdown, &all);
            }
        }
        if !self.plan.after.is_empty() {
            markdown.push_str(&format!("{}{}\n", if shown.is_some() { "" } else { "\n" }, self.plan.after));
        }
        markdown.push_str(&format!("\n_{}_\n", self.made("%-d %B %Y")));
        markdown
    }

    fn body(&self) -> String {
        let parts: Map<String, Value> =
            self.parts.iter().map(|(step, parts)| (step.to_string(), json!({ "steps": parts.steps, "done": parts.done }))).collect();
        let mut body = json!({ "steps": self.plan.steps, "after": self.plan.after, "done": self.done, "parts": parts });
        if let Some(layout) = &self.layout {
            body["layout"] = json!(layout);
            body["ticked"] = json!(self.ticked);
            body["reached"] = json!(self.reached);
        }
        body.to_string()
    }
}

/// Marks `n` done in `done`, or not.
fn set(done: &mut Vec<usize>, n: usize, on: bool) {
    done.retain(|&ticked| ticked != n);
    if on {
        done.push(n);
        done.sort_unstable();
    }
}

impl Store {
    fn docs_table(&self) -> rusqlite::Result<&Connection> {
        let conn = self.conn();
        conn.execute_batch(TABLE)?;
        Ok(conn)
    }

    /// Keeps a plan laid out in `conversation`; its number.
    pub fn keep_plan(&self, conversation: i64, plan: &LaidOut, at: i64) -> Result<i64> {
        let body = json!({ "steps": plan.steps, "after": plan.after }).to_string();
        self.docs_table()?.execute(
            "INSERT INTO docs (conversation_id, kind, topic, body, made_at) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![conversation, PLAN, plan.topic, body, at],
        )?;
        Ok(self.conn().last_insert_rowid())
    }

    /// Keeps a report written in `conversation` on `topic`, as they asked for it; its number.
    pub fn keep_report(&self, conversation: i64, topic: &str, report: &Report, at: i64) -> Result<i64> {
        self.docs_table()?.execute(
            "INSERT INTO docs (conversation_id, kind, topic, body, made_at) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![conversation, REPORT, topic, serde_json::to_string(report)?, at],
        )?;
        Ok(self.conn().last_insert_rowid())
    }

    /// Changes kept report `id`, keeping it as it was so the change can be undone. Whether there was one to change.
    pub fn change_report(&self, id: i64, report: &Report) -> Result<bool> {
        let Some(mut before) = self.report_body(id)? else { return Ok(false) };
        before.remove(BEFORE);
        self.keep_report_body(id, report, Value::Object(before))
    }

    /// Puts kept report `id` back as it was before its last change, keeping the one undone so undoing again redoes it.
    /// The report as it is now; none when it was never changed.
    pub fn undo_report(&self, id: i64) -> Result<Option<Report>> {
        let Some(mut now) = self.report_body(id)? else { return Ok(None) };
        let Some(before) = now.remove(BEFORE) else { return Ok(None) };
        let report: Report = serde_json::from_value(before).context("the report before its last change")?;
        self.keep_report_body(id, &report, Value::Object(now))?;
        Ok(Some(report))
    }

    fn report_body(&self, id: i64) -> Result<Option<Map<String, Value>>> {
        let body: Option<String> = self
            .docs_table()?
            .query_row("SELECT body FROM docs WHERE id = ?1 AND kind = ?2", params![id, REPORT], |row| row.get(0))
            .optional()?;
        Ok(body.and_then(|body| serde_json::from_str(&body).ok()))
    }

    fn keep_report_body(&self, id: i64, report: &Report, before: Value) -> Result<bool> {
        let mut body = serde_json::to_value(report)?;
        body[BEFORE] = before;
        let changed = self.docs_table()?.execute("UPDATE docs SET body = ?1 WHERE id = ?2", params![body.to_string(), id])?;
        Ok(changed == 1)
    }

    /// The documents kept, newest first. One whose body no longer reads is left out.
    pub fn docs(&self) -> Result<Vec<Kept>> {
        let conn = self.docs_table()?;
        let mut stmt = conn.prepare("SELECT id, kind, topic, body, made_at FROM docs ORDER BY made_at DESC, id DESC")?;
        let rows = stmt.query_map([], kept_row)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?.into_iter().flatten().collect())
    }

    /// The conversation each kept document was made in, by the document's number.
    pub fn doc_conversations(&self) -> Result<BTreeMap<i64, i64>> {
        let conn = self.docs_table()?;
        let mut stmt = conn.prepare("SELECT id, conversation_id FROM docs WHERE conversation_id IS NOT NULL")?;
        let rows = stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// A kept document of either kind.
    pub fn kept(&self, id: i64) -> Result<Option<Kept>> {
        let found = self.docs_table()?.query_row("SELECT id, kind, topic, body, made_at FROM docs WHERE id = ?1", [id], kept_row);
        Ok(found.optional()?.flatten())
    }

    /// A kept plan; none when `id` is another kind.
    pub fn doc(&self, id: i64) -> Result<Option<Doc>> {
        let found = self.docs_table()?.query_row(
            "SELECT id, kind, topic, body, made_at FROM docs WHERE id = ?1 AND kind = ?2",
            params![id, PLAN],
            doc_row,
        );
        Ok(found.optional()?)
    }

    /// The reports kept, newest first.
    pub fn reports(&self) -> Result<Vec<ReportDoc>> {
        Ok(self
            .docs()?
            .into_iter()
            .filter_map(|kept| match kept {
                Kept::Report(doc) => Some(doc),
                Kept::Plan(_) => None,
            })
            .collect())
    }

    /// Ticks step `step` (from 1) of a plan off, or back on when not `done`, or its smaller step `part`; the plan as it is
    /// now, none when it has no such step. A step and its smaller steps agree: ticking one ticks all of them, and a step is
    /// done when all of them are.
    pub fn tick(&self, id: i64, step: usize, part: Option<usize>, done: bool) -> Result<Option<Doc>> {
        let Some(mut doc) = self.doc(id)? else { return Ok(None) };
        if step == 0 || step > doc.plan.steps.len() {
            return Ok(None);
        }
        match part {
            None => {
                set(&mut doc.done, step, done);
                if let Some(parts) = doc.parts.get_mut(&step) {
                    parts.done = if done { (1..=parts.steps.len()).collect() } else { Vec::new() };
                }
            }
            Some(part) => {
                let Some(parts) = doc.parts.get_mut(&step).filter(|parts| (1..=parts.steps.len()).contains(&part)) else {
                    return Ok(None);
                };
                set(&mut parts.done, part, done);
                let all = parts.done.len() == parts.steps.len();
                set(&mut doc.done, step, all);
            }
        }
        if let Some(layout) = &doc.layout {
            layout::reach(layout, &doc.done, &mut doc.reached, Timestamp::now().as_second());
        }
        self.save_doc(&doc)?;
        Ok(Some(doc))
    }

    /// Ticks item `item` of the card's list `list` (each from 1) off, or back on when not `done`; the plan as it is now,
    /// none when it has no such list that ticks off, or no such item.
    pub fn tick_item(&self, id: i64, list: usize, item: usize, done: bool) -> Result<Option<Doc>> {
        let Some(mut doc) = self.doc(id)? else { return Ok(None) };
        let Some(layout) = &doc.layout else { return Ok(None) };
        let Some(key) = layout::list_key(layout, list) else { return Ok(None) };
        if !(1..=layout::list_len(layout, key)).contains(&item) {
            return Ok(None);
        }
        let ticked = doc.ticked.entry(key.to_string()).or_default();
        set(ticked, item, done);
        self.save_doc(&doc)?;
        Ok(Some(doc))
    }

    /// Keeps how the Mind laid plan `id` out, in place of any layout it had, with its phases reached as its steps are;
    /// the plan as it is now, none when it's gone.
    pub fn keep_layout(&self, id: i64, layout: Layout) -> Result<Option<Doc>> {
        let Some(mut doc) = self.doc(id)? else { return Ok(None) };
        doc.ticked.clear();
        doc.reached.clear();
        layout::reach(&layout, &doc.done, &mut doc.reached, Timestamp::now().as_second());
        doc.layout = Some(Box::new(layout));
        self.save_doc(&doc)?;
        Ok(Some(doc))
    }

    /// Keeps the smaller steps written for step `step` (from 1), in place of any it had; the plan as it is now, none when it
    /// has no such step. Those of a step already done start done.
    pub fn keep_parts(&self, id: i64, step: usize, steps: Vec<String>) -> Result<Option<Doc>> {
        let Some(mut doc) = self.doc(id)? else { return Ok(None) };
        if step == 0 || step > doc.plan.steps.len() || steps.is_empty() {
            return Ok(None);
        }
        let done = if doc.done.contains(&step) { (1..=steps.len()).collect() } else { Vec::new() };
        doc.parts.insert(step, Parts { steps, done });
        self.save_doc(&doc)?;
        Ok(Some(doc))
    }

    fn save_doc(&self, doc: &Doc) -> Result<()> {
        self.docs_table()?.execute("UPDATE docs SET body = ?1 WHERE id = ?2", params![doc.body(), doc.id])?;
        Ok(())
    }

    /// Deletes one for good; false when there was none.
    pub fn forget_doc(&self, id: i64) -> Result<bool> {
        let found = self.docs_table()?.execute("DELETE FROM docs WHERE id = ?1", [id])? > 0;
        if found {
            // secure_delete has zeroed its pages in the file; this takes their older copies out of the WAL.
            self.conn().query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))?;
        }
        Ok(found)
    }
}

/// `ukoo docs`: the documents kept, newest first, or one of them (d3) as Markdown.
pub fn command(store: &Store, doc: Option<String>) -> Result<()> {
    let Some(doc) = doc else {
        let docs = store.docs()?;
        if docs.is_empty() {
            println!("No documents yet. Ask Fren for a plan or a report, and it keeps what it writes.");
        }
        for doc in docs {
            println!("  d{:<4} {}  {:<6} {} · {}", doc.id(), doc.made("%-d %b %H:%M"), doc.kind(), doc.topic(), doc.size());
        }
        return Ok(());
    };
    let id: i64 = doc.strip_prefix(['d', 'D']).unwrap_or(&doc).parse().with_context(|| format!("expected an id like d3, not {doc}"))?;
    let kept = store.kept(id)?;
    ensure!(kept.is_some(), "there's no d{id}");
    print!("{}", kept.map(|doc| doc.markdown()).unwrap_or_default());
    Ok(())
}

/// A kept document from its row; none when a report's body doesn't read as one.
fn kept_row(row: &Row) -> rusqlite::Result<Option<Kept>> {
    if row.get::<_, String>(1)? != REPORT {
        return doc_row(row).map(|doc| Some(Kept::Plan(doc)));
    }
    let Ok(report) = serde_json::from_str(&row.get::<_, String>(3)?) else { return Ok(None) };
    Ok(Some(Kept::Report(ReportDoc { id: row.get(0)?, topic: row.get(2)?, made_at: row.get(4)?, report })))
}

fn doc_row(row: &Row) -> rusqlite::Result<Doc> {
    let body: Value = serde_json::from_str(&row.get::<_, String>(3)?).unwrap_or_default();
    let texts = |value: &Value| -> Vec<String> {
        value.as_array().map(|items| items.iter().filter_map(|item| item.as_str().map(String::from)).collect()).unwrap_or_default()
    };
    let numbers = |value: &Value| -> Vec<usize> {
        value.as_array().map(|items| items.iter().filter_map(|item| item.as_u64().map(|n| n as usize)).collect()).unwrap_or_default()
    };
    let parts = body["parts"].as_object().map(|parts| {
        parts
            .iter()
            .filter_map(|(step, part)| Some((step.parse().ok()?, Parts { steps: texts(&part["steps"]), done: numbers(&part["done"]) })))
            .collect()
    });
    Ok(Doc {
        id: row.get(0)?,
        kind: row.get(1)?,
        plan: LaidOut { topic: row.get(2)?, steps: texts(&body["steps"]), after: body["after"].as_str().unwrap_or_default().into() },
        made_at: row.get(4)?,
        done: numbers(&body["done"]),
        parts: parts.unwrap_or_default(),
        // A layout that no longer reads is left out, and the plan shows as its checklist.
        layout: serde_json::from_value(body["layout"].clone()).ok(),
        ticked: serde_json::from_value(body["ticked"].clone()).unwrap_or_default(),
        reached: serde_json::from_value(body["reached"].clone()).unwrap_or_default(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::memory::store::MemoryId;

    fn plan(topic: &str) -> LaidOut {
        LaidOut { topic: topic.into(), steps: vec!["Bake.".into(), "Price.".into(), "Sell.".into()], after: "A guess.".into() }
    }

    #[test]
    fn a_plan_is_kept_listed_newest_first_and_forgotten() {
        let store = Store::in_memory().unwrap();
        let talk = store.start_conversation(100).unwrap();
        let first = store.keep_plan(talk, &plan("Your bakery"), 200).unwrap();
        let second = store.keep_plan(talk, &plan("Half marathon"), 300).unwrap();
        assert_eq!(store.docs().unwrap().iter().map(|doc| doc.id()).collect::<Vec<_>>(), [second, first]);
        assert_eq!(store.doc(first).unwrap().unwrap().plan, plan("Your bakery"));
        assert!(store.forget_doc(first).unwrap());
        assert!(!store.forget_doc(first).unwrap(), "gone already");
        assert_eq!(store.doc(first).unwrap(), None);
    }

    #[test]
    fn forgetting_a_conversation_takes_its_plans() {
        let store = Store::in_memory().unwrap();
        let talk = store.start_conversation(100).unwrap();
        let kept = store.keep_plan(talk, &plan("Your bakery"), 200).unwrap();
        store.forget(MemoryId::Conversation(talk)).unwrap();
        assert_eq!(store.doc(kept).unwrap(), None);
    }

    #[test]
    fn a_plan_says_its_size_and_writes_itself_as_markdown() {
        let doc = Doc {
            id: 1,
            kind: PLAN.into(),
            plan: plan("Your bakery"),
            made_at: 0,
            done: Vec::new(),
            parts: BTreeMap::new(),
            layout: None,
            ticked: BTreeMap::new(),
            reached: BTreeMap::new(),
        };
        assert_eq!((doc.size(), doc.next()), ("3 steps".to_string(), Some(1)));
        assert!(doc.markdown().starts_with("# Your bakery\n\n1. [ ] Bake.\n2. [ ] Price.\n3. [ ] Sell.\n\nA guess.\n\n_"));
        assert!(doc.made("%-d %B %Y").ends_with("1970"), "{}", doc.made("%-d %B %Y"));
    }

    #[test]
    fn a_step_is_ticked_off_and_back_on() {
        let store = Store::in_memory().unwrap();
        let talk = store.start_conversation(100).unwrap();
        let kept = store.keep_plan(talk, &plan("Your bakery"), 200).unwrap();
        assert_eq!(store.tick(kept, 2, None, true).unwrap().unwrap().done, [2]);
        let ticked = store.tick(kept, 1, None, true).unwrap().unwrap();
        assert_eq!((ticked.size(), ticked.next()), ("2 of 3 done".to_string(), Some(3)));
        assert_eq!(store.doc(kept).unwrap().unwrap().done, [1, 2], "kept in memory");
        assert_eq!(store.tick(kept, 2, None, false).unwrap().unwrap().done, [1]);
        assert!(store.tick(kept, 4, None, true).unwrap().is_none() && store.tick(kept, 0, None, true).unwrap().is_none(), "no such step");
        assert!(store.tick(kept + 1, 1, None, true).unwrap().is_none(), "no such plan");
        assert!(store.doc(kept).unwrap().unwrap().markdown().contains("1. [x] Bake.\n2. [ ] Price."));
    }

    #[test]
    fn a_step_and_its_smaller_steps_agree() {
        let store = Store::in_memory().unwrap();
        let talk = store.start_conversation(100).unwrap();
        let kept = store.keep_plan(talk, &plan("Your bakery"), 200).unwrap();
        let parts = vec!["List three breads.".to_string(), "Bake one a day.".to_string()];
        assert_eq!(store.keep_parts(kept, 1, parts.clone()).unwrap().unwrap().parts[&1], Parts { steps: parts.clone(), done: Vec::new() });
        assert!(store.tick(kept, 1, Some(1), true).unwrap().unwrap().done.is_empty(), "one of two smaller steps");
        assert_eq!(store.tick(kept, 1, Some(2), true).unwrap().unwrap().done, [1], "all of them: the step is done");
        assert!(store.tick(kept, 1, Some(2), false).unwrap().unwrap().done.is_empty());
        let all = store.tick(kept, 1, None, true).unwrap().unwrap();
        assert_eq!(all.parts[&1].done, [1, 2], "ticking the step ticks its smaller steps");
        assert!(
            store.tick(kept, 1, Some(3), true).unwrap().is_none() && store.tick(kept, 2, Some(1), true).unwrap().is_none(),
            "no such part"
        );
        assert!(store.keep_parts(kept, 4, parts).unwrap().is_none());
        let markdown = store.doc(kept).unwrap().unwrap().markdown();
        assert!(markdown.contains("1. [x] Bake.\n   - [x] List three breads.\n   - [x] Bake one a day.\n2. [ ] Price."), "{markdown}");
    }

    #[test]
    fn a_memory_without_plans_lists_none() {
        assert!(Store::in_memory().unwrap().docs().unwrap().is_empty());
    }

    fn report(title: &str) -> Report {
        use ukoo_protocol::{ReportPoint, ReportSection, ReportSource};
        Report {
            title: title.into(),
            sections: vec![ReportSection {
                heading: "Hive".into(),
                lead: String::new(),
                points: vec![ReportPoint { text: "A hive holds one queen.".into(), source: 1 }],
            }],
            sources: vec![ReportSource { title: "Hive".into(), site: "example.org".into(), link: "https://example.org/hive".into() }],
            looked_up: "bees".into(),
            read: 5,
        }
    }

    #[test]
    fn a_changed_report_can_be_undone_and_redone() {
        let store = Store::in_memory().unwrap();
        let talk = store.start_conversation(100).unwrap();
        let kept = store.keep_report(talk, "bees", &report("Bees"), 300).unwrap();
        assert_eq!(store.undo_report(kept).unwrap(), None, "never changed");
        assert!(store.change_report(kept, &report("Bees and honey")).unwrap());
        let now = |store: &Store| match store.kept(kept).unwrap() {
            Some(Kept::Report(doc)) => doc.report.title,
            _ => panic!("a report"),
        };
        assert_eq!(now(&store), "Bees and honey");
        assert!(store.change_report(kept, &report("Bees, honey and wax")).unwrap());
        assert_eq!(store.undo_report(kept).unwrap().unwrap().title, "Bees and honey", "one change back");
        assert_eq!(store.undo_report(kept).unwrap().unwrap().title, "Bees, honey and wax", "undone again, it's redone");
        assert!(!store.change_report(kept + 1, &report("None")).unwrap(), "no such report");
    }

    #[test]
    fn a_report_is_kept_beside_the_plans_and_forgotten_with_its_conversation() {
        let store = Store::in_memory().unwrap();
        let talk = store.start_conversation(100).unwrap();
        let plan = store.keep_plan(talk, &plan("Your bakery"), 200).unwrap();
        let kept = store.keep_report(talk, "how bees make honey", &report("How Bees Make Honey"), 300).unwrap();
        let docs = store.docs().unwrap();
        assert_eq!(docs.iter().map(|doc| (doc.id(), doc.kind())).collect::<Vec<_>>(), [(kept, REPORT), (plan, PLAN)]);
        assert_eq!((docs[0].topic(), docs[0].size()), ("How Bees Make Honey", "1 source".to_string()));
        let Some(Kept::Report(doc)) = store.kept(kept).unwrap() else { panic!("a report") };
        assert_eq!((doc.topic.as_str(), &doc.report), ("how bees make honey", &report("How Bees Make Honey")));
        assert!(doc.markdown().starts_with("# How Bees Make Honey\n\n## Hive\n\nA hive holds one queen [1]."));
        assert_eq!(store.doc(kept).unwrap(), None, "not a plan");
        assert!(store.tick(kept, 1, None, true).unwrap().is_none(), "nothing to tick");
        assert_eq!(store.reports().unwrap().len(), 1);
        store.forget(MemoryId::Conversation(talk)).unwrap();
        assert!(store.docs().unwrap().is_empty());
    }

    // The bakery plan laid out as a trip of two days would be: Bake before going, then Price and Sell a day each.
    fn laid() -> Layout {
        use ukoo_core::layout::{Booking, Detail, Form, Phase};
        let day = |name: &str, step: usize, day: u32| Phase { name: name.into(), steps: vec![step], day, ..Phase::default() };
        Layout {
            form: Form::Trip,
            goal: "Two days at the market.".into(),
            start: "2027-03-10".into(),
            place: "Lamu, Kenya".into(),
            phases: vec![Phase { name: "Before you go".into(), steps: vec![1], ..Phase::default() }, day("Price", 2, 1), day("Sell", 3, 2)],
            details: BTreeMap::from([(2, Detail { time: "09:40".into(), place: "Manda jetty".into(), note: String::new() })]),
            bring: vec!["Trays".into(), "Boxes".into()],
            bookings: vec![Booking { what: "A stall".into(), when: String::new() }],
            watch: vec!["Rain empties the market.".into()],
            ..Layout::default()
        }
    }

    #[test]
    fn a_layout_is_kept_with_its_ticks_and_the_day_each_phase_was_reached() {
        let store = Store::in_memory().unwrap();
        let talk = store.start_conversation(100).unwrap();
        let kept = store.keep_plan(talk, &plan("Your bakery"), 200).unwrap();
        store.tick(kept, 1, None, true).unwrap();
        let doc = store.keep_layout(kept, laid()).unwrap().unwrap();
        assert_eq!(doc.layout, Some(Box::new(laid())));
        assert_eq!(doc.reached.keys().copied().collect::<Vec<_>>(), [1], "its first phase was done already");
        assert_eq!(store.doc(kept).unwrap().unwrap().layout, Some(Box::new(laid())), "kept in memory");

        // Bookings is the card's first list, what to bring the second, and what to watch out for doesn't tick off.
        assert_eq!(store.tick_item(kept, 2, 2, true).unwrap().unwrap().ticked["bring"], [2]);
        assert_eq!(store.tick_item(kept, 1, 1, true).unwrap().unwrap().ticked["bookings"], [1]);
        assert!(store.tick_item(kept, 3, 1, true).unwrap().is_none(), "watch out for");
        assert!(store.tick_item(kept, 2, 3, true).unwrap().is_none(), "no third thing to bring");
        assert_eq!(store.tick_item(kept, 2, 2, false).unwrap().unwrap().ticked["bring"], Vec::<usize>::new());

        let ticked = store.tick(kept, 2, None, true).unwrap().unwrap();
        assert_eq!(ticked.reached.keys().copied().collect::<Vec<_>>(), [1, 2]);
        assert_eq!(
            store.tick(kept, 1, None, false).unwrap().unwrap().reached.keys().copied().collect::<Vec<_>>(),
            [2],
            "undone, not reached"
        );

        let unlaid = store.keep_plan(talk, &plan("Half marathon"), 300).unwrap();
        assert!(store.tick_item(unlaid, 1, 1, true).unwrap().is_none(), "no lists before it's laid out");
        assert!(store.keep_layout(unlaid + 1, laid()).unwrap().is_none(), "no such plan");
    }

    #[test]
    fn a_laid_out_plan_writes_its_phases_and_lists_as_markdown() {
        let doc = Doc {
            id: 1,
            kind: PLAN.into(),
            plan: plan("Your bakery"),
            made_at: Timestamp::from_second(1_795_000_000).unwrap().as_second(),
            done: vec![1],
            parts: BTreeMap::new(),
            layout: Some(Box::new(laid())),
            ticked: BTreeMap::from([("bring".to_string(), vec![1])]),
            reached: BTreeMap::new(),
        };
        let now: Zoned = "2026-11-30T09:00[UTC]".parse().unwrap();
        let markdown = doc.markdown_on(&now);
        let expected = "# Your bakery\n\nTwo days at the market.\n\nWhen: Wed 10 – Thu 11 Mar · Where: Lamu, Kenya\n\n## Before you go\n\n1. [x] Bake.\n\n\
                        ## Day 1 · Wed 10 Mar: Price\n\n2. [ ] Price. (09:40 · Manda jetty)\n\n## Day 2 · Thu 11 Mar: Sell\n\n3. [ ] Sell.\n\n\
                        ## Bookings\n\n- [ ] A stall\n\n## What to bring\n\n- [x] Trays\n- [ ] Boxes\n\n## Watch out for\n\n- Rain empties the market.\n\n\
                        A guess.\n\n_";
        assert!(markdown.starts_with(expected), "{markdown}");
    }
}
