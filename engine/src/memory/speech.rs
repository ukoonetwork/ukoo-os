//! What people say to Pebble, kept as sound next to its memory, so a recognizer can later learn how they speak. Off
//! until `ukoo memory speech on`. Pebble can't tell voices apart yet, so while it's on, anyone it hears is kept.

use std::path::{Path, PathBuf};

use anyhow::Result;

use crate::ears;
use crate::memory::store::Store;

const SETTING: &str = "keep_speech";
/// Past this, the oldest conversations' sound goes first: about 17 hours of speech.
pub const SIZE_CAP: u64 = 2 << 30;

pub fn is_on(store: &Store) -> Result<bool> {
    Ok(store.setting(SETTING)?.as_deref() == Some("on"))
}

pub fn switch(store: &Store, on: bool) -> Result<()> {
    store.set_setting(SETTING, if on { "on" } else { "off" })
}

/// Keeps `sound`, at 16 kHz, as turn `turn` of `conversation`, when keeping speech is on.
pub fn keep(store: &Store, conversation: i64, turn: i64, sound: &[f32]) -> Result<()> {
    let Some(dir) = store.speech_of(conversation) else {
        return Ok(());
    };
    if is_on(store)? {
        std::fs::create_dir_all(&dir)?;
        std::fs::write(dir.join(format!("t{turn}.wav")), ears::wav(sound))?;
    }
    Ok(())
}

/// Each conversation's folder of sound, oldest first, with its size in bytes.
fn conversations(speech: &Path) -> Result<Vec<(i64, PathBuf, u64)>> {
    let mut found = Vec::new();
    let Ok(entries) = std::fs::read_dir(speech) else {
        return Ok(found);
    };
    for entry in entries {
        let path = entry?.path();
        let Some(id) = path.file_name().and_then(|name| name.to_str()?.strip_prefix('c')?.parse().ok()) else {
            continue;
        };
        let bytes = std::fs::read_dir(&path)?.filter_map(|file| file.ok()?.metadata().ok()).map(|meta| meta.len()).sum();
        found.push((id, path, bytes));
    }
    found.sort_by_key(|(id, _, _)| *id);
    Ok(found)
}

/// Each kept turn's sound, and whether it has a label beside it, oldest first.
fn sounds(store: &Store) -> Result<Vec<(i64, PathBuf, bool)>> {
    let Some(speech) = store.speech() else {
        return Ok(Vec::new());
    };
    let mut found = Vec::new();
    for (_, folder, _) in conversations(&speech)? {
        for entry in std::fs::read_dir(folder)? {
            let path = entry?.path();
            if path.extension().is_some_and(|e| e == "wav")
                && let Some(turn) = path.file_stem().and_then(|stem| stem.to_str()?.strip_prefix('t')?.parse().ok())
            {
                found.push((turn, path.clone(), path.with_extension("json").exists()));
            }
        }
    }
    found.sort_by_key(|(turn, _, _)| *turn);
    Ok(found)
}

/// The kept turns with no label yet: their ids and sound.
pub fn unlabelled(store: &Store) -> Result<Vec<(i64, PathBuf)>> {
    Ok(sounds(store)?.into_iter().filter(|(_, _, labelled)| !labelled).map(|(turn, path, _)| (turn, path)).collect())
}

/// How many turns are kept and labelled, how many seconds of sound and how many bytes.
pub fn kept(store: &Store) -> Result<(usize, usize, f64, u64)> {
    let sounds = sounds(store)?;
    let labelled = sounds.iter().filter(|(_, _, labelled)| *labelled).count();
    let bytes: u64 = sounds.iter().filter_map(|(_, path, _)| std::fs::metadata(path).ok()).map(|meta| meta.len()).sum();
    // 16-bit samples at 16 kHz after a 44-byte header.
    let seconds = bytes.saturating_sub(44 * sounds.len() as u64) as f64 / 32_000.0;
    Ok((sounds.len(), labelled, seconds, bytes))
}

/// Past `cap`, deletes the oldest conversations' sound until a tenth of the cap is free again.
pub fn keep_under(store: &Store, cap: u64) -> Result<usize> {
    let Some(speech) = store.speech() else {
        return Ok(0);
    };
    let found = conversations(&speech)?;
    let mut total: u64 = found.iter().map(|(_, _, bytes)| bytes).sum();
    if total <= cap {
        return Ok(0);
    }
    let mut cut = 0;
    for (_, path, bytes) in found {
        if total <= cap / 10 * 9 {
            break;
        }
        std::fs::remove_dir_all(path)?;
        total -= bytes;
        cut += 1;
    }
    Ok(cut)
}

/// Deletes all of it.
pub fn forget_all(store: &Store) -> Result<()> {
    match store.speech().map(std::fs::remove_dir_all) {
        Some(Err(e)) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::memory::store::{MemoryId, Speaker};

    fn store_in(name: &str) -> (Store, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("ukoo-speech-{name}-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        (Store::open(&dir.join("memory.sqlite")).unwrap(), dir)
    }

    #[test]
    fn keeps_speech_only_when_on_and_forgets_it_with_its_conversation() {
        let (store, dir) = store_in("keep");
        let conversation = store.start_conversation(0).unwrap();
        let turn = store.add_turn(conversation, 0, Speaker::Person, "Hi.", None).unwrap();
        keep(&store, conversation, turn, &[0.1; 16_000]).unwrap();
        assert_eq!(kept(&store).unwrap().0, 0, "off until switched on");
        switch(&store, true).unwrap();
        keep(&store, conversation, turn, &[0.1; 16_000]).unwrap();
        let (turns, labelled, seconds, _) = kept(&store).unwrap();
        assert_eq!((turns, labelled, seconds.round()), (1, 0, 1.0));
        assert_eq!(unlabelled(&store).unwrap().len(), 1);
        assert_eq!(store.with_before(turn).unwrap(), Some(("Hi.".to_string(), String::new())));
        store.forget(MemoryId::Conversation(conversation)).unwrap();
        assert_eq!(kept(&store).unwrap().0, 0, "forgetting the conversation deletes its sound");
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn the_oldest_sound_goes_first_past_the_cap() {
        let (store, dir) = store_in("cap");
        switch(&store, true).unwrap();
        for conversation in 1..=3 {
            keep(&store, conversation, conversation, &[0.1; 16_000]).unwrap();
        }
        assert_eq!(keep_under(&store, 100_000).unwrap(), 0);
        assert_eq!(keep_under(&store, 80_000).unwrap(), 1);
        assert!(!store.speech_of(1).unwrap().exists() && store.speech_of(3).unwrap().exists());
        std::fs::remove_dir_all(dir).ok();
    }
}
