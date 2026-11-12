//! What Pebble does in a quiet: keeps a conversation going, raises a topic, or takes a beat.

use std::time::Duration;

use anyhow::Result;
use jiff::{Timestamp, Zoned};
use serde_json::json;

use crate::memory::store::{CONVERSATION_GAP, Speaker, Store};
use crate::memory::upkeep::{self, Summarized};
use crate::mind::ollama::{Client, Message};
use crate::mind::{self, Mind};
use crate::talk::chat::{Parts, Seen};
use crate::talk::chatty::{self, Chatty, Topic};
use crate::talk::flourish;
use crate::talk::manners::{giving_room, said_in, says_again, spoken};
use crate::talk::reply::{read_ahead, say_line};
use crate::talk::screen::Screen;

/// What chatty mode's line after a quiet spell came to.
pub(super) enum Going {
    Said(String),
    Nothing,
    /// Someone started talking while it was being written.
    Interrupted,
}

/// Chatty mode's line once a quiet spell follows Pebble's: the Mind carries on what they were talking about, or else a
/// topic from memory. Like any line Pebble starts, it's kept once someone answers it.
pub(super) async fn keep_going(parts: Parts<'_>, seen: &mut Seen, asked: bool, interrupted: impl Fn() -> bool) -> Result<Going> {
    let Parts { store, ollama, mind, screen, .. } = parts;
    let now = Zoned::now();
    let system = mind.system_prompt(&now, &store.preferences(mind::MOST_PREFERENCES)?, &upkeep::profile(store)?);
    let from = mind::history_start(&seen.messages);
    seen.read_from = Some(from);
    let history = &seen.messages[from..];
    let carried = mind.keep_going(ollama, &system, history, asked).await?.map(|line| spoken(&line, false, &said_in(history)));
    let line = match carried.filter(|line| !line.is_empty() && !says_again(history, line)) {
        Some(line) => line,
        None => {
            if std::env::var_os("UKOO_TRACE").is_some() {
                screen.note("trace: nothing more on that, so a topic from memory");
            }
            match raise_topic(parts, &system, &now).await? {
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

/// A topic from memory to change the subject to: a fact the Mind puts into a question, or one of chatty mode's
/// questions, marked so it isn't raised again for 30 days. None when there's nothing left to raise.
async fn raise_topic(parts: Parts<'_>, system: &str, now: &Zoned) -> Result<Option<String>> {
    let Parts { store, ollama, mind, screen, .. } = parts;
    let at = now.timestamp().as_second();
    if store.rules_for_today(at)? {
        if std::env::var_os("UKOO_TRACE").is_some() {
            screen.note("trace: a rule for today is on, so nothing from memory");
        }
        return Ok(None);
    }
    match chatty::pick(&store.facts_to_raise(at - chatty::NOT_AGAIN)?, &questions_asked(store)?, now, roll()) {
        Some(Topic::Fact { id, text }) => {
            let line = mind.bring_up(ollama, system, &text).await?;
            store.mark_raised(id, at)?;
            Ok(Some(flourish::words(&line)))
        }
        Some(Topic::Question(question)) => {
            store.set_setting(&chatty::asked_setting(question), &at.to_string())?;
            Ok(Some(chatty::QUESTIONS[question].to_string()))
        }
        None => Ok(None),
    }
}

/// Stopped while chatty mode is on, it takes the hint: keeping the conversation going would only start it again.
pub(super) fn stopped_chatty(chatty: &mut Option<Chatty>, screen: &Screen) {
    if chatty.take().is_some() {
        screen.note("Chatty mode off: you stopped it.");
    }
}

/// When each of chatty mode's questions last went out.
fn questions_asked(store: &Store) -> Result<Vec<Option<i64>>> {
    (0..chatty::QUESTIONS.len()).map(|i| Ok(store.setting(&chatty::asked_setting(i))?.and_then(|at| at.parse().ok()))).collect()
}

/// What a new conversation opens on, as chatty mode picks a line: a fact due soon or learned lately, or one of its
/// questions, marked so it isn't brought up again for 30 days. None when there's nothing left to raise.
pub(super) fn opening_topic(store: &Store, now: &Zoned) -> Result<Option<Topic>> {
    let at = now.timestamp().as_second();
    let topic = chatty::pick(&store.facts_to_raise(at - chatty::NOT_AGAIN)?, &questions_asked(store)?, now, roll());
    match &topic {
        Some(Topic::Fact { id, .. }) => store.mark_raised(*id, at)?,
        Some(Topic::Question(question)) => store.set_setting(&chatty::asked_setting(*question), &at.to_string())?,
        None => {}
    }
    Ok(topic)
}

/// One more beat after a quiet spell: the Mind's, if it has something worth saying, and not once they've started talking.
pub(super) async fn take_beat(parts: Parts<'_>, seen: &mut Seen, asked: bool, interrupted: impl Fn() -> bool) -> Result<()> {
    let Parts { store, ollama, mind, screen, .. } = parts;
    let Some(open) = store.open_conversation()?.filter(|open| seen.conversation == Some(open.id)) else {
        return Ok(());
    };
    let now = Zoned::now();
    let system = mind.system_prompt(&now, &store.preferences(mind::MOST_PREFERENCES)?, &upkeep::profile(store)?);
    let from = mind::history_start(&seen.messages);
    seen.read_from = Some(from);
    let history = &seen.messages[from..];
    let trace = std::env::var_os("UKOO_TRACE").is_some();
    match mind.beat(ollama, &system, history, asked).await?.and_then(|beat| giving_room(&beat, asked)) {
        None if trace => screen.note("trace: a quiet spell, and nothing worth adding"),
        None => {}
        Some(beat) if says_again(history, &beat) => {
            if trace {
                screen.note(&format!("trace: left unsaid, as it says an earlier line again: {beat}"));
            }
        }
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

/// A little chance for chatty mode's timing, from the clock.
pub(super) fn roll() -> u32 {
    Timestamp::now().subsec_nanosecond() as u32
}

pub(super) async fn upkeep_when_quiet(
    store: &Store,
    ollama: &Client,
    mind: &Mind,
    embedder: &str,
    quiet_since: i64,
) -> Result<Vec<Result<Summarized>>> {
    let wait = quiet_since + CONVERSATION_GAP - Timestamp::now().as_second();
    if wait > 0 {
        tokio::time::sleep(Duration::from_secs(wait as u64)).await;
    }
    upkeep::catch_up(store, ollama, mind, embedder).await
}
