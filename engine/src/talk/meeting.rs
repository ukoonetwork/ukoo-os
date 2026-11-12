//! The first meeting's steps, run: its lines, its answers kept, and the tries of each word.

use std::time::Instant;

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
use crate::talk::onboarding::{self, Change, FirstMeeting, Word};
use crate::talk::reply::say_line;
use crate::talk::screen::Screen;

/// The first conversation's try going on: a word waiting for Pebble to finish its line, the recording, and when "stop"
/// was heard over it.
#[derive(Default)]
pub(super) struct Tries {
    pub(super) after_line: Option<Word>,
    pub(super) recording: Option<(Word, Instant, oneshot::Receiver<Vec<f32>>)>,
    pub(super) stop_at: Option<Instant>,
}

/// The first conversation, when it's due: with an empty memory, carrying on after a restart, or asked for (`--meet`).
pub(super) fn first_meeting(store: &Store, asked: bool, hears: bool) -> Result<Option<FirstMeeting>> {
    if asked {
        return Ok(Some(FirstMeeting::new(hears)));
    }
    Ok(match store.setting(onboarding::PROGRESS)? {
        Some(progress) => FirstMeeting::resume(&progress, hears),
        None if store.counts()?.0 == 0 => Some(FirstMeeting::new(hears)),
        None => None,
    })
}

/// Says the first conversation's next line and sets up its try: recorded after the line for Pebble's name, over it for
/// "stop".
pub(super) fn meet(parts: Parts<'_>, steps: &FirstMeeting, ears: &Option<Ears>, tries: &mut Tries) {
    let line = steps.line();
    say_line(parts, &line.text, false);
    *tries = Tries::default();
    match (line.tries, ears) {
        (Some(Word::Stop), Some(ears)) => tries.recording = Some((Word::Stop, Instant::now(), ears.record(onboarding::STOP_SECONDS))),
        (Some(word), Some(_)) => tries.after_line = Some(word),
        _ => {}
    }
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

/// A try being recorded, once it's done; never, with none.
pub(super) async fn recorded(recording: &mut Option<(Word, Instant, oneshot::Receiver<Vec<f32>>)>) -> Option<(Word, Instant, Vec<f32>)> {
    let Some((word, began, receiver)) = recording.as_mut() else {
        return std::future::pending().await;
    };
    let (word, began, sound) = (*word, *began, receiver.await.ok());
    *recording = None;
    sound.map(|sound| (word, began, sound))
}

pub(super) fn keyword_of(word: Word) -> Keyword {
    match word {
        Word::Name => Keyword::Pebble,
        Word::Stop => Keyword::Stop,
    }
}
