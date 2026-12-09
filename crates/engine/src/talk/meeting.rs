//! The first meeting's steps, run: its lines and its answers kept.

use anyhow::Result;
use jiff::Timestamp;
use ukoo_protocol::ToClient;

use crate::body::eyes;
use crate::memory::speech;
use crate::memory::store::{CONVERSATION_GAP, Speaker, Store};
use crate::talk::chat::Parts;
use crate::talk::chatty;
use crate::talk::onboarding::{self, Change, FirstMeeting};
use crate::talk::reply::say_line;
use crate::talk::screen::Screen;

/// Noted when the first conversation starts.
pub(super) const HOW: &str =
    "The first conversation: a few questions and a few lines in your voice. \"Skip\" moves on, \"not now\" leaves it for later.";

/// The first conversation, asked for with "set me up": on from where it was left, or from the start. Being made to do
/// it before asking felt forced, so it starts by itself only straight after the app's setup (`after_setup`).
pub(super) fn set_up(store: &Store, hears: bool) -> Result<FirstMeeting> {
    if let Some(steps) = after_setup(store, hears)? {
        return Ok(steps);
    }
    let progress = store.setting(onboarding::PROGRESS)?;
    Ok(progress.and_then(|progress| FirstMeeting::resume(&progress, hears)).unwrap_or_else(|| FirstMeeting::new(hears)))
}

/// The first conversation at Fren's first start after the app's setup, which the person went through to meet Fren:
/// greeting them by the name they typed. None at any other start.
pub(super) fn after_setup(store: &Store, hears: bool) -> Result<Option<FirstMeeting>> {
    if store.setting(onboarding::PROGRESS)?.as_deref() != Some(onboarding::AFTER_SETUP) {
        return Ok(None);
    }
    Ok(Some(FirstMeeting::after_setup(store.setting(chatty::OWNER_NAME)?.as_deref(), hears)))
}

/// The page's welcome card as the first conversation ends: what Fren now knows of the person.
pub(super) fn welcome(store: &Store, screen: &Screen) -> Result<()> {
    screen.to_page(ToClient::Welcome { name: store.setting(chatty::OWNER_NAME)?, keeps_speech: speech::is_on(store)? });
    Ok(())
}

/// Whether Fren offers the first conversation at its next wake: once, with a new memory.
pub(super) fn offer_due(store: &Store) -> Result<bool> {
    Ok(store.setting(onboarding::PROGRESS)?.is_none() && store.counts()?.0 == 0)
}

/// The page's sign for the first conversation, as it now stands.
pub(super) fn sign(store: &Store, screen: &Screen, running: Option<&FirstMeeting>, hears: bool) -> Result<()> {
    screen.to_page(onboarding::sign(store.setting(onboarding::PROGRESS)?.as_deref(), running, hears));
    Ok(())
}

/// Whether the first conversation takes these words: off script, they go to the Mind instead.
pub(super) fn takes(running: Option<&FirstMeeting>, said: &str) -> bool {
    running.is_some_and(|steps| !steps.off_script(said))
}

/// Left for later, by words off script or the page's Finish later: its progress is already kept.
pub(super) fn set_aside(store: &Store, screen: &Screen, mut steps: FirstMeeting, hears: bool) -> Result<()> {
    steps.set_aside();
    screen.note(PAUSED);
    sign(store, screen, Some(&steps), hears)
}

/// Noted when the first conversation is left for later without a word from Fren.
const PAUSED: &str = "Setup paused. \"Set me up\" or Continue at the top carries on.";

/// Says the first conversation's next line.
pub(super) fn meet(parts: Parts<'_>, steps: &FirstMeeting) {
    say_line(parts, &steps.line(), false);
}

/// What the first conversation changed, made so.
pub(super) fn settle(store: &Store, screen: &Screen, changes: Vec<Change>) -> Result<()> {
    for change in changes {
        match change {
            Change::OwnerName(name) => {
                store.set_setting(chatty::OWNER_NAME, &name)?;
                screen.note(&format!("Calls you {name}."));
            }
            Change::KeepSpeech(on) => {
                speech::switch(store, on)?;
                screen.note(if on { "Keeping speech: on, to learn your voice." } else { "Keeping speech: off." });
            }
            Change::Sight(on) => {
                eyes::switch(store, on)?;
                screen.note(if on { "Sight: on, from the next start." } else { "Sight: off." });
            }
            // The chat makes these, from the sound of each line.
            Change::VoiceLine | Change::VoiceDone => {}
        }
    }
    Ok(())
}

/// An answer in the first conversation, kept as a conversation like any other, so memory learns the name from it.
pub(super) fn remember_answer(store: &Store, asked: &str, said: &str) -> Result<()> {
    let at = Timestamp::now().as_second();
    let conversation = match store.open_conversation()? {
        Some(open) if at - open.last_turn_at < CONVERSATION_GAP => open.id,
        open => {
            if let Some(open) = open {
                store.end_conversation(open.id)?;
            }
            store.start_conversation(at)?
        }
    };
    store.add_turn(conversation, at, Speaker::Ukoo, asked, None)?;
    store.add_turn(conversation, at, Speaker::Person, said, None)?;
    Ok(())
}
