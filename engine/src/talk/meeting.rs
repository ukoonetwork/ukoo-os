//! The first meeting's steps, run: its lines, its answers kept, and the tries of each word.

use std::time::Duration;

use anyhow::Result;
use jiff::Timestamp;
use tokio::sync::oneshot;

use crate::audio::ears::Ears;
use crate::audio::keywords::{Keyword, Learner};
use crate::body::eyes;
use crate::memory::speech;
use crate::memory::store::{CONVERSATION_GAP, Speaker, Store};
use crate::talk::chat::Parts;
use crate::talk::chatty;
use crate::talk::onboarding::{self, Change, FirstMeeting, TryStep, Word};
use crate::talk::reply::say_line;
use crate::talk::screen::Screen;

/// The first conversation's try going on: the word Fren's line asked for, until the line ends; then a try of its name
/// being recorded, or Fren counting for a stop, which the ears hear however short it is.
#[derive(Default)]
pub(super) struct Tries {
    pub(super) asked: Option<Word>,
    pub(super) recording: Option<oneshot::Receiver<Vec<f32>>>,
    pub(super) counting: bool,
}

impl Tries {
    /// Whether a try waits on Fren: for its line to end, or its count.
    pub(super) fn waiting(&self) -> bool {
        self.asked.is_some() || self.counting
    }
}

/// Noted when the first conversation starts.
pub(super) const HOW: &str = "The first conversation: a few questions, then its name and \"stop\" said a few times. \"Skip\" moves on, \"not now\" leaves it for later.";

/// The first conversation, asked for with "set me up": on from where it was left, or from the start. It never starts
/// by itself, since being made to do it before asking felt forced (14 Nov).
pub(super) fn set_up(store: &Store, hears: bool) -> Result<FirstMeeting> {
    let progress = store.setting(onboarding::PROGRESS)?;
    Ok(progress.and_then(|progress| FirstMeeting::resume(&progress, hears)).unwrap_or_else(|| FirstMeeting::new(hears)))
}

/// Whether Fren offers the first conversation at its next wake: once, with a new memory.
pub(super) fn offer_due(store: &Store) -> Result<bool> {
    Ok(store.setting(onboarding::PROGRESS)?.is_none() && store.counts()?.0 == 0)
}

/// Says the first conversation's next line, and asks for its try once the line ends.
pub(super) fn meet(parts: Parts<'_>, steps: &FirstMeeting, ears: &Option<Ears>, tries: &mut Tries) {
    let line = steps.line();
    say_line(parts, &line.text, false);
    *tries = Tries { asked: line.tries.filter(|_| ears.is_some()), ..Tries::default() };
}

/// A try waiting on Fren, looked at every so often: once its line ends, a try of its name is recorded, or Fren counts
/// for a stop; a count that ended with none heard is a miss.
pub(super) fn tick(
    parts: Parts<'_>,
    steps: &mut FirstMeeting,
    ears: &Option<Ears>,
    tries: &mut Tries,
    learner: &mut Learner,
) -> Result<()> {
    let quiet = parts.mouth.map_or(Duration::MAX, |mouth| mouth.quiet_for());
    match onboarding::try_step(tries.asked, tries.counting, quiet) {
        TryStep::Wait => {}
        TryStep::Record => {
            tries.asked = None;
            tries.recording = ears.as_ref().map(|ears| ears.record(onboarding::TRY_SECONDS));
        }
        TryStep::Count => {
            (tries.asked, tries.counting) = (None, true);
            parts.screen.clear_prompt();
            say_line(parts, onboarding::COUNT, false);
            parts.screen.prompt();
        }
        TryStep::Missed => {
            parts.screen.clear_prompt();
            tried(parts, steps, ears, tries, learner, Word::Stop, None)?;
            parts.screen.prompt();
        }
    }
    Ok(())
}

/// A try is over, with the sound of the word said in it, or none: kept, and Fren says what comes next.
pub(super) fn tried(
    parts: Parts<'_>,
    steps: &mut FirstMeeting,
    ears: &Option<Ears>,
    tries: &mut Tries,
    learner: &mut Learner,
    word: Word,
    sound: Option<&[f32]>,
) -> Result<()> {
    let (store, screen) = (parts.store, parts.screen);
    if let Some(sound) = sound
        && let Err(e) = learner.tried(keyword_of(word), sound)
    {
        screen.note(&format!("Couldn't keep that try: {e:#}"));
    }
    let changes = steps.tried(sound.is_some());
    settle(store, screen, learner, changes)?;
    store.set_setting(onboarding::PROGRESS, &steps.progress())?;
    meet(parts, steps, ears, tries);
    Ok(())
}

/// What the first conversation changed, made so.
pub(super) fn settle(store: &Store, screen: &Screen, learner: &mut Learner, changes: Vec<Change>) -> Result<()> {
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
            Change::Learn => learner.soon = true,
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

/// The try of its name being recorded, once it's done; never, with none.
pub(super) async fn recorded(recording: &mut Option<oneshot::Receiver<Vec<f32>>>) -> Option<Vec<f32>> {
    let Some(receiver) = recording.as_mut() else {
        return std::future::pending().await;
    };
    let sound = receiver.await.ok();
    *recording = None;
    sound
}

fn keyword_of(word: Word) -> Keyword {
    match word {
        Word::Name => Keyword::Call,
        Word::Stop => Keyword::Stop,
    }
}
