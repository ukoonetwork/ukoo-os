//! Pebble's name and "stop", caught the moment they're said, without Whisper or the Mind, by a detector learned from its
//! owner's voice and Kokoro's (learn/keywords.py): Whisper tiny.en's encoder with a small head. It hears the last
//! second every 0.1 s, asleep or awake, and keeps nothing.

use std::collections::VecDeque;
use std::path::Path;

use anyhow::{Context, Result};
use ort::session::Session;
use ort::value::Tensor;

use crate::onnx::{self, MELS, Picture};

const RATE: usize = 16_000;
const EVERY: usize = RATE / 10;
const SURE: f32 = 0.9;
// Checks in a row over SURE before a word counts: real ones lasted 6 to 8, a near miss ("stable" for "Pebble") 3.
// "Stop" never fired wrongly in tests, and wants to be quick; while the rover moves, one check does, since stopping
// it by mistake is safe.
const PEBBLE_RUN: usize = 4;
const STOP_RUN: usize = 2;
const MOVING_STOP_RUN: usize = 1;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Keyword {
    Pebble,
    Stop,
}

pub struct Keywords {
    session: Session,
    picture: Picture,
    recent: VecDeque<f32>,
    due: usize,
    runs: [usize; 2],
}

impl Keywords {
    pub fn load(models: &Path, detector: &Path) -> Result<Keywords> {
        let session = onnx::session(models, detector).context("the keyword detector didn't load")?;
        Ok(Keywords { session, picture: Picture::new(), recent: VecDeque::from(vec![0.0; RATE]), due: EVERY, runs: [0, 0] })
    }

    /// Takes the next piece of 16 kHz sound; returns a keyword once it has been heard enough checks in a row, fewer for
    /// "stop" while something is `moving`.
    pub fn hear(&mut self, sound: &[f32], moving: bool) -> Result<Option<Keyword>> {
        let mut heard = None;
        for &sample in sound {
            self.recent.pop_front();
            self.recent.push_back(sample);
            self.due -= 1;
            if self.due == 0 {
                self.due = EVERY;
                let [_, pebble, stop] = self.chances()?;
                let stop_run = if moving { MOVING_STOP_RUN } else { STOP_RUN };
                heard = heard.or(counted(&mut self.runs, pebble, stop, stop_run));
            }
        }
        Ok(heard)
    }

    /// The chance the last second is neither word, Pebble's name, or "stop".
    fn chances(&mut self) -> Result<[f32; 3]> {
        let picture = self.picture.of(self.recent.make_contiguous(), RATE);
        let outputs = self.session.run(ort::inputs![Tensor::from_array(([1usize, MELS, RATE / 160], picture))?])?;
        let (_, chance) = outputs[0].try_extract_tensor::<f32>()?;
        Ok([chance[0], chance[1], chance[2]])
    }
}

/// Keeps each word's run of checks over SURE; a word counts once, as its run reaches its length.
fn counted(runs: &mut [usize; 2], pebble: f32, stop: f32, stop_run: usize) -> Option<Keyword> {
    for (run, chance) in runs.iter_mut().zip([pebble, stop]) {
        *run = if chance >= SURE { *run + 1 } else { 0 };
    }
    if runs[1] == stop_run {
        Some(Keyword::Stop)
    } else if runs[0] == PEBBLE_RUN {
        Some(Keyword::Pebble)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::ears::read_wav;

    #[test]
    fn a_word_counts_once_its_run_is_long_enough() {
        let mut runs = [0, 0];
        let heard: Vec<Option<Keyword>> = [0.95, 0.97, 0.99, 0.98, 0.99, 0.93].iter().map(|&pebble| counted(&mut runs, pebble, 0.0, STOP_RUN)).collect();
        assert_eq!(heard, [None, None, None, Some(Keyword::Pebble), None, None], "once, at the fourth");
        let mut runs = [0, 0];
        let heard: Vec<Option<Keyword>> = [0.95, 0.97, 0.5, 0.99, 0.99].iter().map(|&pebble| counted(&mut runs, pebble, 0.0, STOP_RUN)).collect();
        assert!(heard.iter().all(Option::is_none), "a dip starts the run again: {heard:?}");
        let mut runs = [0, 0];
        assert_eq!(counted(&mut runs, 0.0, 0.95, STOP_RUN), None);
        assert_eq!(counted(&mut runs, 0.0, 0.96, STOP_RUN), Some(Keyword::Stop));
        let mut runs = [0, 0];
        assert_eq!(counted(&mut runs, 0.0, 0.95, MOVING_STOP_RUN), Some(Keyword::Stop), "at once while moving");
        assert_eq!(counted(&mut runs, 0.0, 0.96, MOVING_STOP_RUN), None, "and once");
    }

    /// UKOO_CLIPS=<16 kHz WAVs> cargo test --release -- --ignored hears_keywords --nocapture: what the owner's detector
    /// (~/.ukoo/pebble/keywords/detector.onnx, or UKOO_DETECTOR) catches in each recording, fed 10 ms at a time
    #[test]
    #[ignore]
    fn hears_keywords() {
        let models = Path::new(env!("CARGO_MANIFEST_DIR")).join("../models");
        let detector = std::env::var("UKOO_DETECTOR").map_or_else(
            |_| PathBuf::from(std::env::var("HOME").unwrap()).join(".ukoo/pebble/keywords/detector.onnx"),
            PathBuf::from,
        );
        let mut files: Vec<PathBuf> = std::fs::read_dir(std::env::var("UKOO_CLIPS").expect("UKOO_CLIPS: recordings"))
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.extension().is_some_and(|e| e == "wav"))
            .collect();
        files.sort();
        // As in Pebble: the end-of-turn model shares the one ONNX Runtime.
        let mut turn = crate::turn::Turn::load(&models).unwrap();
        let mut took = Vec::new();
        for file in &files {
            let mut keywords = Keywords::load(&models, &detector).unwrap();
            let mut sound = read_wav(file).unwrap();
            sound.extend(vec![0.0; RATE / 2]);
            let mut heard = Vec::new();
            for (i, piece) in sound.chunks(160).enumerate() {
                let started = std::time::Instant::now();
                if let Some(word) = keywords.hear(piece, false).unwrap() {
                    heard.push(format!("{word:?} at {:.2} s", (i + 1) as f32 / 100.0));
                }
                if (i + 1) % 10 == 0 {
                    took.push(started.elapsed().as_secs_f64() * 1000.0);
                }
            }
            let done = turn.finished(&sound).unwrap();
            println!("{}: {} (finished {done:.2})", file.file_stem().unwrap().to_string_lossy(), if heard.is_empty() { "-".to_string() } else { heard.join(", ") });
        }
        took.sort_by(f64::total_cmp);
        println!("a check takes {:.1} ms (median)", took[took.len() / 2]);
    }
}
