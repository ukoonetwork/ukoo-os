//! Whether someone has finished their turn, judged from how their voice sounds rather than from Whisper's punctuation,
//! which it sometimes leaves out. Pipecat's Smart Turn v3.2 (BSD-2), a Whisper Tiny encoder with a classifier,
//! hears the last 8 s and gives the chance that they're done; it runs on the ONNX Runtime sherpa-onnx ships.

use std::path::Path;

use anyhow::{Context, Result};
use ort::session::Session;
use ort::value::Tensor;

use crate::audio::onnx::{self, MELS, Picture};

const SAMPLES: usize = 8 * 16_000;

pub struct Turn {
    session: Session,
    picture: Picture,
}

impl Turn {
    pub fn load(models: &Path) -> Result<Turn> {
        let session = onnx::session(models, &models.join("turn/smart-turn-v3.2-cpu.onnx")).context("the end-of-turn model didn't load")?;
        Ok(Turn { session, picture: Picture::new() })
    }

    /// The chance, 0 to 1, that someone who said `sound` (16 kHz) has finished; 0.5 and over counts as done.
    pub fn finished(&mut self, sound: &[f32]) -> Result<f32> {
        let picture = self.picture.of(sound, SAMPLES);
        let outputs = self.session.run(ort::inputs![Tensor::from_array(([1usize, MELS, SAMPLES / 160], picture))?])?;
        let (_, chance) = outputs[0].try_extract_tensor::<f32>()?;
        chance.first().copied().context("the end-of-turn model gave nothing back")
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::audio::ears::read_wav;

    /// UKOO_CLIPS=<16 kHz WAVs> UKOO_FEATURES=<dir> cargo test --release -- --ignored hears_turns_end --nocapture: the
    /// chance each recording is a finished turn, whole and cut off part way; with UKOO_FEATURES, writes each whole
    /// recording's features there as raw f32, to check against the Python feature extractor
    #[test]
    #[ignore]
    fn hears_turns_end() {
        let models = Path::new(env!("CARGO_MANIFEST_DIR")).join("../models");
        // In Fren, sherpa-onnx has started ONNX Runtime by the time this loads.
        let _detector = sherpa_onnx::VoiceActivityDetector::create(&crate::audio::ears::detector(&models), 30.0).unwrap();
        let mut turn = Turn::load(&models).unwrap();
        let mut files: Vec<PathBuf> = std::fs::read_dir(std::env::var("UKOO_CLIPS").expect("UKOO_CLIPS: recordings"))
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.extension().is_some_and(|e| e == "wav"))
            .collect();
        files.sort();
        let (mut whole, mut cut, mut took) = (0, 0, Vec::new());
        for file in &files {
            let sound = read_wav(file).unwrap();
            if let Ok(dir) = std::env::var("UKOO_FEATURES") {
                let bytes: Vec<u8> = turn.picture.of(&sound, SAMPLES).iter().flat_map(|x| x.to_le_bytes()).collect();
                std::fs::write(Path::new(&dir).join(file.file_name().unwrap()).with_extension("f32"), bytes).unwrap();
            }
            let started = std::time::Instant::now();
            let done = turn.finished(&sound).unwrap();
            took.push(started.elapsed().as_millis());
            // Cut 60% of the way through what's loud: mid-word or mid-sentence.
            let loud: Vec<usize> = sound
                .chunks(160)
                .enumerate()
                .filter(|(_, c)| c.iter().map(|x| x * x).sum::<f32>() / 160.0 > 1e-4)
                .map(|(i, _)| i)
                .collect();
            let (first, last) = (loud.first().copied().unwrap_or(0), loud.last().copied().unwrap_or(0));
            let at = (first + (last - first) * 6 / 10) * 160;
            let mut part = sound[..at].to_vec();
            part.extend(vec![0.0; 8_000]);
            let unfinished = turn.finished(&part).unwrap();
            whole += usize::from(done >= 0.5);
            cut += usize::from(unfinished < 0.5);
            println!("{}: whole {done:.2}, cut at 60% {unfinished:.2}", file.file_stem().unwrap().to_string_lossy());
        }
        took.sort_unstable();
        println!(
            "{whole} of {} whole recordings heard as finished, {cut} of {} cut ones as unfinished; median {} ms",
            files.len(),
            files.len(),
            took[took.len() / 2]
        );
    }
}
