//! The room's last 10 s, held in memory while Fren is awake and never written anywhere, and what the sound model
//! (CED-tiny, Apache-2.0, through sherpa-onnx) hears in them when someone asks about the music.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use anyhow::{Context, Result, anyhow};
use sherpa_onnx::{AudioTagging, AudioTaggingConfig, AudioTaggingModelConfig};
use ukoo_core::music;

use crate::audio::ears::RATE;

pub const MODEL: &str = "tagging/sherpa-onnx-ced-tiny-audio-tagging-2024-04-19";
// The sound model was trained on 10 s clips, and on more than 30 s it aborts the whole process.
const KEPT: usize = RATE as usize * 10;
// Under a second it has too little to go on.
const SHORTEST: usize = RATE as usize;

/// The last 10 s the microphone heard, with Fren's own voice taken out.
#[derive(Clone, Default)]
pub struct RoomSound(Arc<Mutex<VecDeque<f32>>>);

impl RoomSound {
    pub fn push(&self, sound: &[f32]) {
        let mut kept = self.0.lock().unwrap();
        kept.extend(sound);
        let over = kept.len().saturating_sub(KEPT);
        kept.drain(..over);
    }

    /// Asleep, nothing is kept.
    pub fn forget(&self) {
        self.0.lock().unwrap().clear();
    }

    fn last(&self) -> Vec<f32> {
        self.0.lock().unwrap().iter().copied().collect()
    }

    /// What Fren hears playing, as the Mind is told it.
    pub async fn music_note(&self, models: &Path) -> Result<String> {
        let (sound, models) = (self.last(), models.to_path_buf());
        let heard = tokio::task::spawn_blocking(move || Tagger::get(&models).map(|tagger| tagger.hear(&sound))).await?;
        Ok(music::note(&heard.map_err(|e| anyhow!(e))?))
    }
}

/// The sound model, loaded the first time it's needed: about 6 MB, and 2 ms for each second of sound.
struct Tagger(AudioTagging);

impl Tagger {
    fn get(models: &Path) -> Result<&'static Tagger, String> {
        static TAGGER: OnceLock<Result<Tagger, String>> = OnceLock::new();
        TAGGER.get_or_init(|| Tagger::load(models).map_err(|e| format!("{e:#}"))).as_ref().map_err(Clone::clone)
    }

    fn load(models: &Path) -> Result<Tagger> {
        let dir: PathBuf = models.join(MODEL);
        let path = |name: &str| Some(dir.join(name).to_string_lossy().into_owned());
        AudioTagging::create(&AudioTaggingConfig {
            model: AudioTaggingModelConfig { ced: path("model.int8.onnx"), num_threads: 1, ..Default::default() },
            labels: path("class_labels_indices.csv"),
            top_k: 527,
        })
        .map(Tagger)
        .with_context(|| format!("no sound model in {}", dir.display()))
    }

    /// The classes heard in the last 10 s of `sound` at 16 kHz: (AudioSet index, name, chance); none in under a second.
    fn hear(&self, sound: &[f32]) -> Vec<(usize, String, f32)> {
        if sound.len() < SHORTEST {
            return Vec::new();
        }
        let stream = self.0.create_stream();
        stream.accept_waveform(RATE, &sound[sound.len().saturating_sub(KEPT)..]);
        self.0.compute(&stream, 527).into_iter().map(|event| (event.index as usize, event.name, event.prob)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_only_the_last_10_s() {
        let room = RoomSound::default();
        room.push(&vec![0.1; KEPT - 5]);
        room.push(&[0.2; 10]);
        let kept = room.last();
        assert_eq!(kept.len(), KEPT);
        assert_eq!(kept[KEPT - 1], 0.2);
        assert_eq!(kept[0], 0.1);
        room.forget();
        assert!(room.last().is_empty());
    }

    /// cargo test --release -- --ignored hears_music_in_the_model_clips --nocapture: the note for each of the sound
    /// model's own test clips, and how long each took; its a cappella clip (3) is music, its cat (1) isn't
    #[tokio::test]
    #[ignore]
    async fn hears_music_in_the_model_clips() {
        let models = &crate::models_folder();
        let clips = models.join(MODEL).join("test_wavs");
        for n in 1..=13 {
            let room = RoomSound::default();
            room.push(&crate::audio::wav::read_wav(&clips.join(format!("{n}.wav"))).unwrap());
            let started = std::time::Instant::now();
            let note = room.music_note(models).await.unwrap();
            println!("{n:>2}: {note} ({} ms)", started.elapsed().as_millis());
            match n {
                1 => assert!(note.starts_with("(No music"), "a cat: {note}"),
                3 => assert!(note.starts_with("(Music is playing"), "a cappella: {note}"),
                _ => {}
            }
        }
    }
}
