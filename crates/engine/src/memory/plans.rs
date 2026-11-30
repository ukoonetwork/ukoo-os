//! Plans: what people said they'd do and when, kept for the coach (`talk::coach`) to bring up. A plan quotes what was
//! said, so it goes when its conversation is forgotten.

use std::fmt;
use std::str::FromStr;

use anyhow::{Result, bail};
use rusqlite::{Connection, OptionalExtension, Row, params};

use crate::memory::store::Store;

/// Plans, at schema 5.
pub(super) fn to_v5(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS plans (
             id INTEGER PRIMARY KEY,
             conversation_id INTEGER NOT NULL REFERENCES conversations (id) ON DELETE CASCADE,
             said TEXT NOT NULL,
             asked INTEGER NOT NULL,
             due_at INTEGER NOT NULL,
             deadline INTEGER NOT NULL DEFAULT 0,
             state TEXT NOT NULL DEFAULT 'waiting' CHECK (state IN ('waiting', 'raised', 'done', 'dropped', 'missed', 'checked')),
             nudges INTEGER NOT NULL DEFAULT 0,
             next_at INTEGER,
             pushed INTEGER NOT NULL DEFAULT 0,
             created_at INTEGER NOT NULL,
             closed_at INTEGER
         );
         CREATE INDEX IF NOT EXISTS plans_coming_up ON plans (state, next_at);",
    )
}

/// Where a plan stands.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum State {
    /// Its time hasn't come, or it's put off to a new one.
    Waiting,
    /// Brought up, with no answer that settles it yet.
    Raised,
    Done,
    /// They didn't want it, or said no twice.
    Dropped,
    /// Nobody answered, or its time went by while Fren was off.
    Missed,
    /// Fren asked afterwards whether they did it.
    Checked,
}

impl State {
    fn as_str(self) -> &'static str {
        match self {
            State::Waiting => "waiting",
            State::Raised => "raised",
            State::Done => "done",
            State::Dropped => "dropped",
            State::Missed => "missed",
            State::Checked => "checked",
        }
    }
}

impl fmt::Display for State {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for State {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> Result<Self> {
        Ok(match s {
            "waiting" => State::Waiting,
            "raised" => State::Raised,
            "done" => State::Done,
            "dropped" => State::Dropped,
            "missed" => State::Missed,
            "checked" => State::Checked,
            _ => bail!("no plan state called {s}"),
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
    pub id: i64,
    pub conversation: i64,
    /// What they said, as heard.
    pub said: String,
    /// Asked to be reminded, rather than said in passing.
    pub asked: bool,
    pub due_at: i64,
    /// A time to be done by ("by 5") rather than to start at.
    pub deadline: bool,
    pub state: State,
    /// How many times Fren has brought it up.
    pub nudges: u32,
    /// When Fren next brings it up; none once it's waiting on nothing.
    pub next_at: Option<i64>,
    /// Fren pushed back once when they said no.
    pub pushed: bool,
    pub created_at: i64,
}

/// A new plan, as caught.
pub struct NewPlan<'a> {
    pub conversation: i64,
    pub said: &'a str,
    pub asked: bool,
    pub due_at: i64,
    pub deadline: bool,
    pub now: i64,
}

const COLUMNS: &str = "id, conversation_id, said, asked, due_at, deadline, state, nudges, next_at, pushed, created_at";

fn plan_row(row: &Row) -> rusqlite::Result<Plan> {
    let state: String = row.get(6)?;
    Ok(Plan {
        id: row.get(0)?,
        conversation: row.get(1)?,
        said: row.get(2)?,
        asked: row.get(3)?,
        due_at: row.get(4)?,
        deadline: row.get(5)?,
        state: state.parse().map_err(|e: anyhow::Error| {
            rusqlite::Error::FromSqlConversionFailure(6, rusqlite::types::Type::Text, e.into_boxed_dyn_error())
        })?,
        nudges: row.get(7)?,
        next_at: row.get(8)?,
        pushed: row.get(9)?,
        created_at: row.get(10)?,
    })
}

impl Store {
    pub fn add_plan(&self, plan: &NewPlan) -> Result<i64> {
        self.conn().execute(
            "INSERT INTO plans (conversation_id, said, asked, due_at, deadline, next_at, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?4, ?6)",
            params![plan.conversation, plan.said, plan.asked, plan.due_at, plan.deadline, plan.now],
        )?;
        Ok(self.conn().last_insert_rowid())
    }

    pub fn plan(&self, id: i64) -> Result<Option<Plan>> {
        let sql = format!("SELECT {COLUMNS} FROM plans WHERE id = ?1");
        Ok(self.conn().query_row(&sql, [id], plan_row).optional()?)
    }

    /// The newest first, for `ukoo memory plans`.
    pub fn plans(&self, limit: usize) -> Result<Vec<Plan>> {
        let sql = format!("SELECT {COLUMNS} FROM plans ORDER BY due_at DESC, id DESC LIMIT ?1");
        let mut stmt = self.conn().prepare(&sql)?;
        Ok(stmt.query_map([limit as i64], plan_row)?.collect::<rusqlite::Result<_>>()?)
    }

    /// The plans whose time hasn't come, soonest first: what Fren is told is set.
    pub fn waiting_plans(&self) -> Result<Vec<Plan>> {
        let sql = format!("SELECT {COLUMNS} FROM plans WHERE state = 'waiting' ORDER BY due_at, id");
        let mut stmt = self.conn().prepare(&sql)?;
        Ok(stmt.query_map([], plan_row)?.collect::<rusqlite::Result<_>>()?)
    }

    /// The plan to bring up next, if its time has come.
    pub fn next_plan(&self, now: i64) -> Result<Option<Plan>> {
        let sql =
            format!("SELECT {COLUMNS} FROM plans WHERE state IN ('waiting', 'raised') AND next_at <= ?1 ORDER BY next_at, id LIMIT 1");
        Ok(self.conn().query_row(&sql, [now], plan_row).optional()?)
    }

    /// When the next plan is to be brought up, if any is waiting.
    pub fn next_plan_at(&self) -> Result<Option<i64>> {
        Ok(self.conn().query_row("SELECT MIN(next_at) FROM plans WHERE state IN ('waiting', 'raised')", [], |r| r.get(0))?)
    }

    /// Brought up just now: nothing more until an answer, or the lack of one, says when.
    pub fn raised(&self, id: i64) -> Result<()> {
        self.conn().execute("UPDATE plans SET state = 'raised', nudges = nudges + 1, next_at = NULL WHERE id = ?1", [id])?;
        Ok(())
    }

    /// Brought up again at `at`.
    pub fn plan_again_at(&self, id: i64, at: i64) -> Result<()> {
        self.conn().execute("UPDATE plans SET next_at = ?2 WHERE id = ?1", params![id, at])?;
        Ok(())
    }

    /// A new time for it, said or asked for: it starts over, with its nudges counted afresh.
    pub fn move_plan(&self, id: i64, at: i64) -> Result<()> {
        self.conn().execute(
            "UPDATE plans SET due_at = ?2, next_at = ?2, state = 'waiting', nudges = 0, closed_at = NULL WHERE id = ?1",
            params![id, at],
        )?;
        Ok(())
    }

    /// Fren pushed back once on a "no".
    pub fn pushed(&self, id: i64) -> Result<()> {
        self.conn().execute("UPDATE plans SET pushed = 1 WHERE id = ?1", [id])?;
        Ok(())
    }

    /// Settled for good: done, dropped, missed or checked on.
    pub fn close_plan(&self, id: i64, state: State, now: i64) -> Result<()> {
        self.conn()
            .execute("UPDATE plans SET state = ?2, next_at = NULL, closed_at = ?3 WHERE id = ?1", params![id, state.as_str(), now])?;
        Ok(())
    }

    /// Plans that went by without Fren hearing whether they happened, since `since`, newest first: to ask "did you?".
    pub fn plans_to_check(&self, since: i64, now: i64) -> Result<Vec<Plan>> {
        let sql = format!(
            "SELECT {COLUMNS} FROM plans WHERE (state = 'missed' OR (state = 'raised' AND next_at IS NULL))
             AND due_at BETWEEN ?1 AND ?2 ORDER BY due_at DESC, id DESC"
        );
        let mut stmt = self.conn().prepare(&sql)?;
        Ok(stmt.query_map(params![since, now], plan_row)?.collect::<rusqlite::Result<_>>()?)
    }

    /// Deletes it for good; false if there was none.
    pub fn forget_plan(&self, id: i64) -> Result<bool> {
        let gone = self.conn().execute("DELETE FROM plans WHERE id = ?1", [id])? > 0;
        if gone {
            self.conn().query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))?;
        }
        Ok(gone)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::memory::store::{MemoryId, Speaker};

    fn with_plan(due_at: i64) -> (Store, i64) {
        let store = Store::in_memory().unwrap();
        let conversation = store.start_conversation(1_000).unwrap();
        store.add_turn(conversation, 1_000, Speaker::Person, "I'm going to the gym at 6.", None).unwrap();
        let plan = NewPlan { conversation, said: "I'm going to the gym at 6.", asked: false, due_at, deadline: false, now: 1_000 };
        let id = store.add_plan(&plan).unwrap();
        (store, id)
    }

    #[test]
    fn a_plan_waits_for_its_time() {
        let (store, id) = with_plan(5_000);
        assert_eq!(store.next_plan_at().unwrap(), Some(5_000));
        assert_eq!(store.next_plan(4_999).unwrap(), None);
        let plan = store.next_plan(5_000).unwrap().unwrap();
        assert_eq!((plan.id, plan.state, plan.nudges, plan.next_at), (id, State::Waiting, 0, Some(5_000)));
    }

    #[test]
    fn brought_up_it_waits_for_an_answer_then_tries_again() {
        let (store, id) = with_plan(5_000);
        store.raised(id).unwrap();
        assert_eq!(store.next_plan(9_999).unwrap(), None, "nothing until the answer is in");
        store.plan_again_at(id, 5_900).unwrap();
        let plan = store.next_plan(5_900).unwrap().unwrap();
        assert_eq!((plan.state, plan.nudges), (State::Raised, 1));
    }

    #[test]
    fn a_new_time_starts_it_over() {
        let (store, id) = with_plan(5_000);
        store.raised(id).unwrap();
        store.move_plan(id, 6_200).unwrap();
        let plan = store.plan(id).unwrap().unwrap();
        assert_eq!((plan.state, plan.nudges, plan.due_at, plan.next_at), (State::Waiting, 0, 6_200, Some(6_200)));
    }

    #[test]
    fn a_settled_plan_never_comes_up_again() {
        let (store, id) = with_plan(5_000);
        store.close_plan(id, State::Done, 5_010).unwrap();
        assert_eq!(store.next_plan(99_999).unwrap(), None);
        assert_eq!(store.next_plan_at().unwrap(), None);
        assert_eq!(store.plan(id).unwrap().unwrap().state, State::Done);
    }

    #[test]
    fn missed_and_open_plans_get_asked_about() {
        let (store, missed) = with_plan(5_000);
        let conversation = store.plan(missed).unwrap().unwrap().conversation;
        let open = store
            .add_plan(&NewPlan { conversation, said: "I'll call mum at 7.", asked: true, due_at: 6_000, deadline: false, now: 1_000 })
            .unwrap();
        let done = store
            .add_plan(&NewPlan { conversation, said: "I'll eat at 8.", asked: false, due_at: 7_000, deadline: false, now: 1_000 })
            .unwrap();
        store.close_plan(missed, State::Missed, 5_100).unwrap();
        store.raised(open).unwrap();
        store.close_plan(done, State::Done, 7_000).unwrap();
        let ids: Vec<i64> = store.plans_to_check(4_000, 8_000).unwrap().iter().map(|plan| plan.id).collect();
        assert_eq!(ids, [open, missed]);
        assert!(store.plans_to_check(5_500, 8_000).unwrap().iter().all(|plan| plan.id != missed), "too long ago");
    }

    #[test]
    fn forgetting_its_conversation_takes_the_plan() {
        let (store, id) = with_plan(5_000);
        let conversation = store.plan(id).unwrap().unwrap().conversation;
        store.forget(MemoryId::Conversation(conversation)).unwrap();
        assert_eq!(store.plan(id).unwrap(), None);
    }

    #[test]
    fn a_plan_can_be_forgotten_on_its_own() {
        let (store, id) = with_plan(5_000);
        assert!(store.forget_plan(id).unwrap());
        assert!(!store.forget_plan(id).unwrap());
    }
}
