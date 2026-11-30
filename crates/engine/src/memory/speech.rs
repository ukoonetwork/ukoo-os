//! What people say to Fren, kept as sound next to its memory, so a recognizer can later learn how they speak, and
//! Fren its owner's voice. Off until `ukoo memory speech on`. A guest who talks to Fren is kept too. A conversation's
//! sound goes a month after it started, or, asked to keep the owner's voice, everyone else's lines do
//! (`ukoo_core::keeping`). In an encrypted memory every file is sealed (`vault`).

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, Result, ensure};
use ukoo_core::keeping::{self, Keep, Sound};

use crate::audio::{speakers, wav};
use crate::memory::store::Store;
use crate::memory::vault::{self, Files};

const SETTING: &str = "keep_speech";
const KEEP_FOR: &str = "keep_speech_for";
// An empty file in a conversation's folder once only the owner's lines are left. An import doesn't carry it, and
// sorting again changes nothing.
const SORTED: &str = "sorted";
// The voice model reads every line of a conversation it sorts, and upkeep runs while Fren listens.
const SORT_AT_ONCE: usize = 2;

/// Tells whether a line's sound, at 16 kHz, is the owner's voice.
pub type Judge = Box<dyn Fn(&[f32]) -> bool>;
// 16-bit samples at 16 kHz, after a 44-byte header.
const HEADER: u64 = 44;
const BYTES_A_SECOND: f64 = 32_000.0;

pub fn is_on(store: &Store) -> Result<bool> {
    Ok(store.setting(SETTING)?.as_deref() == Some("on"))
}

pub fn switch(store: &Store, on: bool) -> Result<()> {
    store.set_setting(SETTING, if on { "on" } else { "off" })
}

/// What happens to a conversation's sound a month after it started.
pub fn keeps(store: &Store) -> Result<Keep> {
    Ok(Keep::from_setting(store.setting(KEEP_FOR)?.as_deref()))
}

pub fn keep_for(store: &Store, keep: Keep) -> Result<()> {
    store.set_setting(KEEP_FOR, keep.as_setting())
}

/// Keeps `sound`, at 16 kHz, as turn `turn` of `conversation`, when keeping speech is on.
pub fn keep(store: &Store, conversation: i64, turn: i64, sound: &[f32]) -> Result<()> {
    let (Some(dir), Some(files)) = (store.speech_of(conversation), store.files()) else {
        return Ok(());
    };
    if is_on(store)? {
        std::fs::create_dir_all(&dir)?;
        files.write(&dir.join(format!("t{turn}.wav")), &wav::wav(sound))?;
    }
    Ok(())
}

/// Forgets a turn's kept sound, if any.
pub fn forget_turn(store: &Store, conversation: i64, turn: i64) -> Result<()> {
    if let Some(dir) = store.speech_of(conversation) {
        for kind in ["wav", "json"] {
            let path = dir.join(format!("t{turn}.{kind}"));
            if path.exists() {
                std::fs::remove_file(&path)?;
            }
        }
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

/// Every file kept for the turns, their sound and their labels, oldest conversation first.
pub fn kept_files(store: &Store) -> Result<Vec<PathBuf>> {
    let Some(speech) = store.speech() else {
        return Ok(Vec::new());
    };
    let mut found = Vec::new();
    for (_, folder, _) in conversations(&speech)? {
        for entry in std::fs::read_dir(folder)? {
            let path = entry?.path();
            if path.extension().is_some_and(|e| e == "wav" || e == "json") {
                found.push(path);
            }
        }
    }
    Ok(found)
}

/// Each kept turn's conversation, turn and sound, and whether it has a label beside it, oldest first.
fn sounds(store: &Store) -> Result<Vec<(i64, i64, PathBuf, bool)>> {
    let mut found: Vec<(i64, i64, PathBuf, bool)> = kept_files(store)?
        .into_iter()
        .filter(|path| path.extension().is_some_and(|e| e == "wav"))
        .filter_map(|path| {
            let turn = path.file_stem()?.to_str()?.strip_prefix('t')?.parse().ok()?;
            let conversation = path.parent()?.file_name()?.to_str()?.strip_prefix('c')?.parse().ok()?;
            let labelled = path.with_extension("json").exists();
            Some((conversation, turn, path, labelled))
        })
        .collect();
    found.sort_by_key(|(_, turn, _, _)| *turn);
    Ok(found)
}

/// Seconds of sound in a kept file `bytes` long.
fn seconds(bytes: u64, sealed: bool) -> f64 {
    let overhead = HEADER + if sealed { vault::OVERHEAD } else { 0 };
    bytes.saturating_sub(overhead) as f64 / BYTES_A_SECOND
}

/// One kept turn's sound, which can be read without the memory open: Fren learns its owner's voice from these on
/// another thread.
pub struct Kept {
    pub conversation: i64,
    pub turn: i64,
    pub seconds: f32,
    path: PathBuf,
    files: Arc<Files>,
}

impl Kept {
    pub fn sound(&self) -> Result<Vec<f32>> {
        wav::samples(&self.files.read(&self.path)?).with_context(|| format!("reading the sound of turn {}", self.turn))
    }
}

/// Each kept turn's sound, newest first.
pub fn newest_first(store: &Store) -> Result<Vec<Kept>> {
    let Some(files) = store.files() else {
        return Ok(Vec::new());
    };
    let (sealed, files) = (files.sealed(), Arc::new(files));
    let bytes = |path: &Path| std::fs::metadata(path).map_or(0, |meta| meta.len());
    Ok(sounds(store)?
        .into_iter()
        .rev()
        .map(|(conversation, turn, path, _)| Kept {
            conversation,
            turn,
            seconds: seconds(bytes(&path), sealed) as f32,
            path,
            files: files.clone(),
        })
        .collect())
}

/// How many turns are kept and labelled, how many seconds of sound and how many bytes.
pub fn kept(store: &Store) -> Result<(usize, usize, f64, u64)> {
    let sounds = sounds(store)?;
    let labelled = sounds.iter().filter(|(_, _, _, labelled)| *labelled).count();
    let sizes: Vec<u64> = sounds.iter().filter_map(|(_, _, path, _)| std::fs::metadata(path).ok()).map(|meta| meta.len()).collect();
    let sealed = store.files().is_some_and(|files| files.sealed());
    Ok((sounds.len(), labelled, sizes.iter().map(|&bytes| seconds(bytes, sealed)).sum(), sizes.iter().sum()))
}

/// Deletes the sound that's no longer needed (`ukoo_core::keeping`): a conversation's, a month after it started, unless
/// the owner's voice is learned from it, and past the cap the oldest. Its words stay. Asked to keep the owner's voice,
/// it sorts month-old conversations instead, a few at a time: `owners_lines` gets the kept pieces, newest first, and
/// gives a judge of whose a line is, or none while Fren doesn't know its owner's voice, and then they wait. Returns
/// how many conversations' sound went.
pub fn tidy(store: &Store, now: i64, owners_lines: impl FnOnce(&[Kept]) -> Option<Judge>) -> Result<usize> {
    let Some(speech) = store.speech() else {
        return Ok(0);
    };
    let (found, keep) = (conversations(&speech)?, keeps(store)?);
    let started = store.conversation_starts()?;
    let sound: Vec<Sound> = found
        .iter()
        .map(|(conversation, folder, bytes)| Sound {
            conversation: *conversation,
            started_at: started.get(conversation).copied(),
            bytes: *bytes,
            sorted: folder.join(SORTED).exists(),
        })
        .collect();
    let pieces: Vec<(i64, f32)> = newest_first(store)?.iter().map(|piece| (piece.conversation, piece.seconds)).collect();
    let voice: HashSet<i64> = speakers::chosen(&pieces).into_iter().map(|i| pieces[i].0).collect();
    let gone: HashSet<i64> = keeping::to_forget(&sound, &voice, keep, now, keeping::SIZE_CAP).into_iter().collect();
    for (conversation, folder, _) in &found {
        if gone.contains(conversation) {
            vault::remove_folder(folder)?;
        }
    }
    let due: Vec<i64> = keeping::to_sort(&sound, keep, now).into_iter().filter(|c| !gone.contains(c)).take(SORT_AT_ONCE).collect();
    if !due.is_empty() {
        let pieces = newest_first(store)?;
        if let Some(mine) = owners_lines(&pieces) {
            for piece in pieces.iter().filter(|piece| due.contains(&piece.conversation)) {
                // A line that can't be read stays: it may be the owner's.
                if piece.sound().is_ok_and(|samples| !mine(&samples)) {
                    std::fs::remove_file(&piece.path)?;
                    std::fs::remove_file(piece.path.with_extension("json")).ok();
                }
            }
            for (_, folder, _) in found.iter().filter(|(conversation, _, _)| due.contains(conversation)) {
                std::fs::write(folder.join(SORTED), b"")?;
            }
        }
    }
    Ok(gone.len())
}

/// Where the keyword examples heard since are kept (ONBOARDING.md): people's voices too, so they go with the speech.
pub const HEARD: &str = "keywords/heard";

/// Deletes all of it, and the keyword examples heard since.
pub fn forget_all(store: &Store) -> Result<()> {
    let Some(files) = store.files() else {
        return Ok(());
    };
    vault::remove_folder(&files.folder().join("speech"))?;
    vault::remove_folder(&files.folder().join(HEARD))
}

/// Writes the kept speech unsealed into a new folder laid out as `speech/` is, for training tools that can't open sealed
/// files, such as a voice-learning round. Each turn's words go beside its sound in t<turn>.json: its label when it
/// has one, which says what Fren heard too, otherwise {"heard": …}. Returns how many turns it wrote.
pub fn copy(store: &Store, to: &Path) -> Result<usize> {
    let (Some(speech), Some(files)) = (store.speech(), store.files()) else {
        return Ok(0);
    };
    let to = std::path::absolute(to)?;
    ensure!(!to.starts_with(files.folder()), "a plain copy belongs outside the memory's folder");
    ensure!(std::fs::read_dir(&to).map_or(true, |mut entries| entries.next().is_none()), "{} isn't empty", to.display());
    std::fs::create_dir_all(&to)?;
    vault::set_mode(&to, 0o700)?;
    let mut turns = 0;
    for (_, turn, path, labelled) in sounds(store)? {
        let out = to.join(path.strip_prefix(&speech)?);
        std::fs::create_dir_all(out.parent().context("a kept file outside a conversation's folder")?)?;
        vault::write_whole(&out, &files.read(&path)?, false)?;
        turns += 1;
        let words = if labelled {
            files.read(&path.with_extension("json"))?
        } else if let Some((heard, _)) = store.with_before(turn)? {
            serde_json::to_vec(&serde_json::json!({ "heard": heard }))?
        } else {
            continue;
        };
        vault::write_whole(&out.with_extension("json"), &words, false)?;
    }
    Ok(turns)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::memory::store::{MemoryId, Speaker};
    use crate::memory::vault::MemoryKey;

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
        assert_eq!(store.with_before(turn).unwrap(), Some(("Hi.".to_string(), String::new())));
        store.forget(MemoryId::Conversation(conversation)).unwrap();
        assert_eq!(kept(&store).unwrap().0, 0, "forgetting the conversation deletes its sound");
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn forgetting_all_speech_takes_the_keyword_examples_too() {
        let (store, dir) = store_in("forget-all");
        switch(&store, true).unwrap();
        keep(&store, 1, 1, &[0.1; 16_000]).unwrap();
        std::fs::create_dir_all(dir.join(HEARD).join("call")).unwrap();
        std::fs::write(dir.join(HEARD).join("call/1.wav"), b"RIFF").unwrap();
        std::fs::write(dir.join("keywords/stop.wav"), b"RIFF").unwrap();
        forget_all(&store).unwrap();
        assert!(!dir.join("speech").exists() && !dir.join(HEARD).exists());
        assert!(dir.join("keywords/stop.wav").exists(), "the owner's recordings stay; forget everything takes them");
        forget_all(&store).unwrap();
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn kept_sound_comes_newest_first() {
        let (store, dir) = store_in("newest");
        switch(&store, true).unwrap();
        for conversation in 1..=3 {
            keep(&store, conversation, conversation, &[0.1; 16_000]).unwrap();
        }
        let newest: Vec<(i64, f32)> = newest_first(&store).unwrap().into_iter().map(|kept| (kept.conversation, kept.seconds)).collect();
        assert_eq!(newest, [(3, 1.0), (2, 1.0), (1, 1.0)]);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn sound_goes_a_month_on_but_its_words_and_the_voices_pieces_stay() {
        let (store, dir) = store_in("month");
        switch(&store, true).unwrap();
        let now = 1_800_000_000;
        let said = |days_ago: i64, seconds: usize| {
            let at = now - days_ago * 24 * 60 * 60;
            let conversation = store.start_conversation(at).unwrap();
            let turn = store.add_turn(conversation, at, Speaker::Person, "Hi.", None).unwrap();
            keep(&store, conversation, turn, &vec![0.1; seconds * 16_000]).unwrap();
            conversation
        };
        let (short, voices, recent) = (said(40, 1), said(40, 3), said(1, 1));
        keep(&store, 99, 99, &[0.1; 16_000]).unwrap();
        assert_eq!(tidy(&store, now, |_| None).unwrap(), 1);
        assert!(!store.speech_of(short).unwrap().exists(), "too short to learn a voice from, and over a month old");
        assert!(store.speech_of(voices).unwrap().exists(), "the owner's voice is learned from it");
        assert!(store.speech_of(recent).unwrap().exists());
        assert!(store.speech_of(99).unwrap().exists(), "a conversation this memory doesn't hold may be newer than it");
        assert_eq!(store.turns(short).unwrap().len(), 1, "its words stay");
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn an_encrypted_memory_keeps_its_speech_sealed() {
        let dir = std::env::temp_dir().join(format!("ukoo-speech-sealed-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        let store = Store::open_with(&dir.join("memory.sqlite"), Some(&MemoryKey::new())).unwrap();
        switch(&store, true).unwrap();
        let turn = store.add_turn(store.start_conversation(0).unwrap(), 0, Speaker::Person, "Hi.", None).unwrap();
        keep(&store, 1, turn, &[0.25; 16_000]).unwrap();
        let file = store.speech_of(1).unwrap().join(format!("t{turn}.wav"));
        assert!(vault::is_sealed(&std::fs::read(&file).unwrap()));
        assert_eq!(kept(&store).unwrap().2.round(), 1.0, "the sealing isn't counted as sound");
        let newest = newest_first(&store).unwrap();
        assert_eq!((newest[0].turn, newest[0].seconds), (turn, 1.0));
        assert!(newest[0].sound().unwrap().iter().all(|&x| (x - 0.25).abs() < 1e-3));

        store.files().unwrap().write(&file.with_extension("json"), br#"{"heard": "Hi.", "label": "Hi."}"#).unwrap();
        let unlabelled = store.add_turn(1, 1, Speaker::Person, "Stop there.", None).unwrap();
        keep(&store, 1, unlabelled, &[0.25; 16_000]).unwrap();
        let out = std::env::temp_dir().join(format!("ukoo-speech-copy-{}", std::process::id()));
        std::fs::remove_dir_all(&out).ok();
        assert_eq!(copy(&store, &out).unwrap(), 2);
        let copied = out.join("c1").join(format!("t{turn}.wav"));
        assert_eq!(wav::read_wav(&copied).unwrap().len(), 16_000, "plain, for the training tools");
        assert_eq!(std::fs::read(copied.with_extension("json")).unwrap(), br#"{"heard": "Hi.", "label": "Hi."}"#);
        let words: serde_json::Value =
            serde_json::from_slice(&std::fs::read(out.join("c1").join(format!("t{unlabelled}.json"))).unwrap()).unwrap();
        assert_eq!(words, serde_json::json!({ "heard": "Stop there." }), "what Fren heard, with no label yet");
        assert!(copy(&store, &out).is_err(), "never over an earlier copy");
        assert!(copy(&store, &dir.join("plain")).is_err(), "never into the memory's folder");
        std::fs::remove_dir_all(dir).ok();
        std::fs::remove_dir_all(out).ok();
    }

    #[test]
    fn keeping_the_owners_voice_sorts_a_month_old_conversation_down_to_their_lines() {
        const DAY: i64 = 24 * 60 * 60;
        let (store, dir) = store_in("sort");
        switch(&store, true).unwrap();
        let (old, new) = (store.start_conversation(0).unwrap(), store.start_conversation(40 * DAY).unwrap());
        // The owner's lines are the loud ones here.
        for (conversation, turn, level) in [(old, 1, 0.5), (old, 2, 0.1), (new, 3, 0.1)] {
            keep(&store, conversation, turn, &[level; 16_000]).unwrap();
        }
        std::fs::write(store.speech_of(old).unwrap().join("t2.json"), b"{}").unwrap();
        let loud = |_: &[Kept]| Some(Box::new(|samples: &[f32]| samples[0] > 0.3) as Judge);
        let left = |store: &Store| newest_first(store).unwrap().iter().map(|piece| piece.turn).collect::<Vec<_>>();

        assert_eq!(keeps(&store).unwrap(), Keep::Month);
        keep_for(&store, Keep::MyVoice).unwrap();
        tidy(&store, 41 * DAY, |_| None).unwrap();
        assert_eq!(left(&store), [3, 2, 1], "nothing is sorted before Fren knows its owner's voice");
        assert_eq!(tidy(&store, 41 * DAY, loud).unwrap(), 0);
        assert_eq!(left(&store), [3, 1], "the guest's line went, the new conversation waits its month");
        assert!(!store.speech_of(old).unwrap().join("t2.json").exists(), "its label went with it");
        tidy(&store, 41 * DAY, |_| panic!("a sorted conversation isn't sorted again")).unwrap();

        keep_for(&store, Keep::Month).unwrap();
        assert_eq!(tidy(&store, 41 * DAY, |_| None).unwrap(), 1, "back to a month, what's left of the old one goes");
        assert_eq!(left(&store), [3]);
        std::fs::remove_dir_all(dir).ok();
    }
}
