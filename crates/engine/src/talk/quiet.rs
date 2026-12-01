//! What Fren does in a quiet: keeps a conversation going, raises a topic, or takes a beat.

use std::time::Duration;

use anyhow::Result;
use jiff::{Timestamp, Zoned};
use serde_json::json;
use tokio::task::JoinHandle;
use ukoo_core::Message;
use ukoo_core::contract;
use ukoo_core::flourish;
use ukoo_core::lookup as found;
use ukoo_core::manners::{giving_room, said_in, says_again, spoken};
use ukoo_core::numbers::{Given, makes_up};
use ukoo_core::research::{self, Raised, Reading};

use crate::body::show::Lookups;
use crate::memory::aloud as place;
use crate::memory::plans::{Plan, State};
use crate::memory::store::{CONVERSATION_GAP, Speaker, Store};
use crate::memory::upkeep::{self, Summarized};
use crate::mind::Mind;
use crate::mind::llama::Client;
use crate::talk::aloud::Saved;
use crate::talk::chat::{Parts, Seen, profile};
use crate::talk::chatty::{self, Topic};
use crate::talk::coach::{self, Due, Room};
use crate::talk::lookup;
use crate::talk::reply::{read_ahead, say_line};
use crate::talk::screen::clock;
use crate::talk::topics::{self, Manner, Pick};

/// What chatty mode's line after a quiet spell came to.
pub(super) enum Going {
    Said(String),
    Nothing,
    /// Someone started talking while it was being written.
    Interrupted,
}

/// Chatty mode's line once a quiet spell follows Fren's: the Mind carries on what they were talking about, or else
/// something new to talk about. `fresh` after a line nobody answered: more on that would go unanswered too, so it goes
/// straight to something new. Like any line Fren starts, it's kept once someone answers it.
pub(super) async fn keep_going(
    parts: Parts<'_>,
    seen: &mut Seen,
    asked: bool,
    fresh: bool,
    interrupted: impl Fn() -> bool,
) -> Result<Going> {
    let Parts { store, llama, mind, screen, .. } = parts;
    let now = Zoned::now();
    let system = mind.contract.system_prompt(&now, &store.preferences(contract::MOST_PREFERENCES)?, &profile(store, seen.in_company)?);
    let history = &contract::history(&seen.messages);
    // A line of its own, not an answer: nothing of theirs to leave out.
    let carried = if fresh { None } else { mind.keep_going(llama, &system, history, asked).await? };
    let carried = carried.map(|line| spoken(&line, "", false, &said_in(history)));
    let numbers = given(&system, history);
    let line = match carried.filter(|line| !line.is_empty() && !says_again(history, line) && !makes_up(line, &numbers)) {
        Some(line) => line,
        // What Fren knows is the owner's, so nothing from it while others are here.
        None if seen.in_company => return Ok(Going::Nothing),
        None => {
            if std::env::var_os("UKOO_TRACE").is_some() {
                screen.note("trace: nothing more on that, so something new");
            }
            match raise_topic(parts, &system, &now, seen).await? {
                Some(line) => line,
                None => return Ok(Going::Nothing),
            }
        }
    };
    if interrupted() {
        screen.note("A line to keep it going was ready, but someone started talking: dropped.");
        return Ok(Going::Interrupted);
    }
    Ok(Going::Said(line))
}

/// Something new to talk about, in the Mind's words or Fren's own: the first of `topics::picks` that comes to a line,
/// marked so it isn't raised again. None when there's nothing left to raise.
async fn raise_topic(parts: Parts<'_>, system: &str, now: &Zoned, seen: &mut Seen) -> Result<Option<String>> {
    let Parts { store, screen, .. } = parts;
    let at = now.timestamp().as_second();
    let trace = std::env::var_os("UKOO_TRACE").is_some();
    if store.rules_for_today(at)? {
        if trace {
            screen.note("trace: a rule for today is on, so nothing from memory");
        }
        return Ok(None);
    }
    let facts = store.facts_to_raise(at - chatty::NOT_AGAIN)?;
    for pick in topics::picks(waiting(store, at)?, &facts, &questions_asked(store)?, now, roll(), seen.raised) {
        let kind = pick.kind();
        if trace {
            screen.note(&format!("trace: trying {kind:?}"));
        }
        if let Some(line) = say(parts, system, at, pick, &mut seen.reading).await? {
            seen.raised = Some(kind);
            return Ok(Some(line));
        }
    }
    Ok(None)
}

/// A pick put into a line and marked as raised; none when it came to nothing, so the next pick gets its try.
async fn say(parts: Parts<'_>, system: &str, at: i64, pick: Pick, riding: &mut Option<Raised>) -> Result<Option<String>> {
    let Parts { store, llama, mind, .. } = parts;
    Ok(match pick {
        Pick::Reading(reading) => {
            let Some(line) = mind.after_quiet(llama, system, &[], research::bring_up(&reading)).await? else {
                return Ok(None);
            };
            store.told(reading.id, at)?;
            *riding = Some(Raised::new(&reading));
            Some(flourish::words(&line))
        }
        Pick::Fact { id, text } => {
            let line = mind.bring_up(llama, system, &text).await?;
            store.mark_raised(id, at)?;
            Some(flourish::words(&line))
        }
        Pick::CheckIn { id, text } => {
            let line = mind.check_in(llama, system, &text).await?;
            store.mark_raised(id, at)?;
            Some(flourish::words(&line))
        }
        Pick::LookUp { manner, id, about } => {
            let Some((line, raised)) = look_into(parts, system, manner, &about).await? else {
                return Ok(None);
            };
            store.mark_raised(id, at)?;
            *riding = Some(raised);
            Some(line)
        }
        Pick::Question(question) => {
            store.set_setting(&chatty::asked_setting(question), &at.to_string())?;
            Some(chatty::QUESTIONS[question].to_string())
        }
    })
}

/// Looks up something about a subject the Mind draws from `about`, a fact Fren knows, and puts it into a line: an offer
/// in Fren's own words, or the Mind telling it. With what rides with the next turns, so a "yes" gets what was found.
/// None when the fact names no subject fit to send out, or nothing came back. Only the subject leaves the computer.
async fn look_into(parts: Parts<'_>, system: &str, manner: Manner, about: &str) -> Result<Option<(String, Raised)>> {
    let Parts { store, llama, mind, lookups, screen, .. } = parts;
    if !crate::talk::lookup::unasked(store)? {
        return Ok(None);
    }
    let owner = store.setting(chatty::OWNER_NAME)?;
    let Some(subject) = mind.subject(llama, system, about).await?.and_then(|named| topics::subject(&named, about, owner.as_deref())) else {
        return Ok(None);
    };
    let (query, sources) = manner.query(&subject);
    let Some(found) = lookup::found(lookups, screen, &query, sources).await else {
        return Ok(None);
    };
    Ok(Some(match manner.asks(&subject) {
        Some(line) => {
            let note = found::offered(&query, &found);
            (line, Raised::looked_up(&query, found, note))
        }
        None => {
            let line = flourish::words(&mind.tell(llama, system, &found::did_you_know(&query, &found)).await?);
            let note = found::riding(&query, &found);
            (line, Raised::looked_up(&query, found, note))
        }
    }))
}

/// The newest story read lately and not told yet.
fn waiting(store: &Store, at: i64) -> Result<Option<Reading>> {
    Ok(store.untold(at, 1)?.into_iter().next())
}

/// When each of chatty mode's questions last went out.
fn questions_asked(store: &Store) -> Result<Vec<Option<i64>>> {
    (0..chatty::QUESTIONS.len()).map(|i| Ok(store.setting(&chatty::asked_setting(i))?.and_then(|at| at.parse().ok()))).collect()
}

/// What a new conversation opens on, as chatty mode picks a line: a plan to ask about, a reading to go on with, a fact
/// due soon or learned lately, or one of its questions, marked so it isn't brought up again for 30 days. None when
/// there's nothing left to raise.
pub(super) fn opening_topic(store: &Store, now: &Zoned) -> Result<Option<Topic>> {
    let at = now.timestamp().as_second();
    // What they said they'd do comes first: whether it happened is what a friend would ask. Private words said in
    // passing stay unasked, since anyone may be in the room.
    let plans = store.plans_to_check(at - coach::CHECK_WITHIN, at)?;
    if let Some(plan) = plans.into_iter().find(|plan| plan.asked || !chatty::private(&plan.said)) {
        store.close_plan(plan.id, State::Checked, at)?;
        let due = Timestamp::from_second(plan.due_at)?.to_zoned(now.time_zone().clone());
        return Ok(Some(Topic::Plan { said: plan.said, due: contract::day_and_time(&due, now) }));
    }
    // A reading that stopped partway is their own thread, offered once; "carry on reading" still finds it after.
    if let Some(saved) = place::saved(store)?.filter(|saved| !saved.offered) {
        place::keep(store, &Saved { offered: true, ..saved.clone() })?;
        return Ok(Some(Topic::Unfinished(saved)));
    }
    let topic =
        chatty::pick_with(waiting(store, at)?, &store.facts_to_raise(at - chatty::NOT_AGAIN)?, &questions_asked(store)?, now, roll());
    match &topic {
        Some(Topic::Reading(reading)) => store.told(reading.id, at)?,
        Some(Topic::Fact { id, .. }) => store.mark_raised(*id, at)?,
        Some(Topic::Question(question)) => store.set_setting(&chatty::asked_setting(*question), &at.to_string())?,
        Some(Topic::Plan { .. } | Topic::Unfinished(_)) | None => {}
    }
    Ok(topic)
}

/// The plan whose time has come, put into a line by the Mind, if the room is ready for it; one whose time went by while
/// Fren couldn't say it is marked missed instead, to be asked about later. With the plan's id.
pub(super) async fn plan_due(parts: Parts<'_>, room: &Room) -> Result<Option<(i64, String)>> {
    let Parts { store, screen, .. } = parts;
    let now = Zoned::now();
    let at = now.timestamp().as_second();
    while let Some(plan) = store.next_plan(at)? {
        match coach::due(plan.next_at.unwrap_or(plan.due_at), plan.due_at, plan.nudges, at) {
            Due::Waiting => return Ok(None),
            Due::Missed => {
                store.close_plan(plan.id, State::Missed, at)?;
                screen.note(&format!(
                    "Plan p{} for {} went by while Fren couldn't say it: it asks about it next time.",
                    plan.id,
                    clock(plan.due_at)
                ));
            }
            Due::Raise if !coach::may_raise(room) => return Ok(None),
            Due::Raise => {
                let line = nudge(parts, &plan, &now).await;
                store.raised(plan.id)?;
                return Ok(Some((plan.id, line)));
            }
        }
    }
    Ok(None)
}

/// A plan's line in the Mind's words, or plain ones if the Mind can't give it. Private words said in passing stay out of
/// it, since Fren can't tell who's in the room.
async fn nudge(parts: Parts<'_>, plan: &Plan, now: &Zoned) -> String {
    let Parts { store, llama, mind, screen, .. } = parts;
    let zoned = |secs: i64| Timestamp::from_second(secs).map_or_else(|_| now.clone(), |at| at.to_zoned(now.time_zone().clone()));
    let said = (plan.asked || !chatty::private(&plan.said)).then_some(plan.said.as_str());
    let asked = contract::nudge(said, &zoned(plan.created_at), &zoned(plan.due_at), now, plan.deadline, plan.nudges);
    let worded = async {
        let system = mind.contract.system_prompt(now, &store.preferences(contract::MOST_PREFERENCES)?, &upkeep::profile(store)?);
        mind.nudge(llama, &system, asked).await
    };
    match worded.await {
        Ok(line) => flourish::words(&line),
        Err(e) => {
            screen.note(&format!("The Mind couldn't word the plan, so Fren says it plainly: {e:#}"));
            format!("It's {}: time for what you said you'd do.", contract::clock(now))
        }
    }
}

/// After nobody answered a plan's line or its call: when it comes up again, or missed after three tries. What happened,
/// for the screen.
pub(super) fn plan_unanswered(store: &Store, id: i64) -> Result<String> {
    let now = Timestamp::now().as_second();
    let Some(plan) = store.plan(id)? else {
        return Ok("No answer.".to_string());
    };
    Ok(match coach::try_again(plan.nudges, now) {
        Some(at) => {
            store.plan_again_at(id, at)?;
            format!("No answer: Fren brings plan p{id} up again at {}.", clock(at))
        }
        None => {
            store.close_plan(id, State::Missed, now)?;
            format!("No answer three times: plan p{id} is missed, and Fren asks about it next time.")
        }
    })
}

/// One more beat after a quiet spell: the Mind's, if it has something worth saying, and not once they've started talking.
pub(super) async fn take_beat(parts: Parts<'_>, seen: &mut Seen, asked: bool, interrupted: impl Fn() -> bool) -> Result<()> {
    let Parts { store, llama, mind, screen, .. } = parts;
    let Some(open) = store.open_conversation()?.filter(|open| seen.conversation == Some(open.id)) else {
        return Ok(());
    };
    let now = Zoned::now();
    let system = mind.contract.system_prompt(&now, &store.preferences(contract::MOST_PREFERENCES)?, &profile(store, seen.in_company)?);
    let history = &contract::history(&seen.messages);
    let trace = std::env::var_os("UKOO_TRACE").is_some();
    match mind.beat(llama, &system, history, asked).await?.and_then(|beat| giving_room(&beat, asked)) {
        None if trace => screen.note("trace: a quiet spell, and nothing worth adding"),
        None => {}
        // A line of its own with a phone number nobody gave: "Tunde's number is 0712 345 678." Once, made up.
        Some(beat) if makes_up(&beat, &given(&system, history)) => {
            screen.note("A line was ready with a phone number nobody gave: left unsaid.");
        }
        Some(beat) if trace && says_again(history, &beat) => {
            screen.note(&format!("trace: left unsaid, as it says an earlier line again: {beat}"))
        }
        Some(beat) if says_again(history, &beat) => {}
        Some(_) if interrupted() => screen.note("A beat was ready, but you started talking: dropped."),
        Some(beat) => {
            say_line(parts, &beat, false);
            store.add_turn(open.id, Timestamp::now().as_second(), Speaker::Ukoo, &beat, None)?;
            seen.messages.push(Message::assistant(json!({ "say": beat, "do": [] }).to_string()));
            read_ahead(parts, seen, &now)?;
        }
    }
    Ok(())
}

/// The numbers the Mind was given for a line of its own: in the system prompt and the history.
fn given(system: &str, history: &[Message]) -> Given {
    let mut read = vec![Message::system(system.to_string())];
    read.extend_from_slice(history);
    Given::from(&read)
}

/// A little chance for chatty mode's timing, from the clock.
pub(super) fn roll() -> u32 {
    Timestamp::now().subsec_nanosecond() as u32
}

/// What a quiet spell's upkeep came to: each conversation summarized, and what came of each topic's news.
pub(super) type Upkept = Result<(Vec<Result<Summarized>>, Vec<String>)>;

pub(super) async fn upkeep_when_quiet(
    store: &Store,
    llama: &Client,
    mind: &Mind,
    embedder: &str,
    lookups: &Lookups,
    quiet_since: i64,
) -> Upkept {
    let wait = quiet_since + CONVERSATION_GAP - Timestamp::now().as_second();
    if wait > 0 {
        tokio::time::sleep(Duration::from_secs(wait as u64)).await;
    }
    let summarized = upkeep::catch_up(store, llama, mind, embedder).await?;
    // The news is read in the same quiet, after what was said is kept; anything said stops both.
    let due = store.due_topics(Timestamp::now().as_second())?;
    Ok((summarized, crate::memory::research::read(store, llama, mind, lookups, &due).await?))
}

/// Says what the upkeep did, then starts the Mind afresh if it read for it and nobody is talking; nothing waits for that task.
pub(super) fn after_upkeep(parts: Parts<'_>, done: Upkept) -> Result<Option<JoinHandle<()>>> {
    let Parts { store, screen, .. } = parts;
    let (summarized, read) = match done {
        Ok((summarized, read)) => (Ok(summarized), read),
        Err(e) => (Err(e), Vec::new()),
    };
    let read_for = summarized.as_ref().map_or(0, Vec::len) + read.len();
    screen.upkept(summarized);
    for line in read {
        screen.note(&line);
    }
    let talking = store.open_conversation()?.is_some();
    unloads_after(read_for, talking).then(|| unload_and_read_ahead(parts)).transpose()
}

/// The Mind's server keeps what it reads, up to its cache's cap, until it unloads, and upkeep's reading is never asked again; mid-talk, a reply would wait.
fn unloads_after(read_for: usize, talking: bool) -> bool {
    read_for > 0 && !talking
}

/// Unloads the Mind, then has it read the system prompt again so the next hello doesn't wait, on a task of its own.
fn unload_and_read_ahead(parts: Parts<'_>) -> Result<JoinHandle<()>> {
    let Parts { store, llama, mind, .. } = parts;
    let system = mind.contract.system_prompt(&Zoned::now(), &store.preferences(contract::MOST_PREFERENCES)?, &upkeep::profile(store)?);
    let (model, messages, opts) = mind.read_ahead(system, &[]);
    let llama = llama.clone();
    Ok(tokio::spawn(async move {
        if llama.unload(&model).await.is_ok() {
            llama.chat(&model, &messages, &opts, |_| {}).await.ok();
        }
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mind_is_unloaded_after_upkeep_that_read_with_nobody_talking() {
        assert!(unloads_after(1, false));
        assert!(!unloads_after(0, false), "nothing was read, so nothing is held for it");
        assert!(!unloads_after(2, true), "their next reply would wait for the reload");
    }
}
