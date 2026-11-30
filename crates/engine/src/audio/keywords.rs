//! Fren's name and "stop", caught the moment they're said, without Parakeet or the Mind, by a detector learned from
//! many voices: Whisper tiny.en's encoder with a small head. It hears the last second every 0.1 s, asleep or awake, and
//! nothing it hears is kept.

use std::collections::VecDeque;
use std::path::Path;

use anyhow::{Context, Result};
use ort::session::Session;
use ort::value::Tensor;

use crate::audio::onnx::{self, MELS, Picture};

const RATE: usize = 16_000;
const EVERY: usize = RATE / 10;
const SURE: f32 = 0.9;
// Over this a word may have been said: a spell over it that never gets enough sure checks in a row is a near miss.
const NEAR: f32 = 0.5;
// Checks in a row over SURE before a word counts: real ones lasted 6 to 8, a near miss ("stable" for "Pebble", its name then) 3.
// "Stop" never fired wrongly in tests, and wants to be quick; while the rover moves, one check does, since stopping
// it by mistake is safe.
const CALL_RUN: usize = 4;
const STOP_RUN: usize = 2;
const MOVING_STOP_RUN: usize = 1;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Keyword {
    Call,
    Stop,
}

/// What a check of the detector came to.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Event {
    /// Sure of the word on enough checks in a row to act on it.
    Heard(Keyword),
    /// Over NEAR for a while, then under it again without ever being acted on: perhaps said, and missed.
    Missed(Keyword),
}

pub struct Keywords {
    session: Session,
    picture: Picture,
    recent: VecDeque<f32>,
    due: usize,
    runs: Runs,
}

impl Keywords {
    pub fn load(detector: &Path) -> Result<Keywords> {
        let session = onnx::session(detector).context("the keyword detector didn't load")?;
        Ok(Keywords { session, picture: Picture::new(), recent: VecDeque::from(vec![0.0; RATE]), due: EVERY, runs: Runs::default() })
    }

    /// Takes the next piece of 16 kHz sound; returns what a check in it came to: a word heard enough checks in a row
    /// (fewer for "stop" while something is `moving`), or a near miss.
    pub fn hear(&mut self, sound: &[f32], moving: bool) -> Result<Option<Event>> {
        let mut heard = None;
        for &sample in sound {
            self.recent.pop_front();
            self.recent.push_back(sample);
            self.due -= 1;
            if self.due == 0 {
                self.due = EVERY;
                let [_, call, stop] = self.chances()?;
                let stop_run = if moving { MOVING_STOP_RUN } else { STOP_RUN };
                let event = self.runs.check([call, stop], stop_run);
                heard = heard.or(event);
            }
        }
        Ok(heard)
    }

    /// The chance the last second is neither word, Fren's name, or "stop".
    fn chances(&mut self) -> Result<[f32; 3]> {
        let picture = self.picture.of(self.recent.make_contiguous(), RATE);
        let outputs = self.session.run(ort::inputs![Tensor::from_array(([1usize, MELS, RATE / 160], picture))?])?;
        let (_, chance) = outputs[0].try_extract_tensor::<f32>()?;
        Ok([chance[0], chance[1], chance[2]])
    }
}

/// Each word's run of sure checks, and whether it has been over NEAR since it last fell under it, and acted on since.
#[derive(Default)]
struct Runs {
    sure: [usize; 2],
    near: [bool; 2],
    acted: [bool; 2],
}

impl Runs {
    /// One check's chances of Fren's name and "stop". A word is heard once a spell, as soon as its run of sure checks is
    /// long enough, "stop" first; a spell over NEAR that ends without that is a near miss.
    fn check(&mut self, chances: [f32; 2], stop_run: usize) -> Option<Event> {
        let lengths = [CALL_RUN, stop_run];
        let (mut heard, mut missed) = ([false; 2], [false; 2]);
        for word in 0..2 {
            let chance = chances[word];
            self.sure[word] = if chance >= SURE { self.sure[word] + 1 } else { 0 };
            // At least, not exactly: "stop" needs a shorter run once the rover moves, and a run already past it still counts.
            if self.sure[word] >= lengths[word] && !self.acted[word] {
                (heard[word], self.acted[word]) = (true, true);
            }
            if chance >= NEAR {
                self.near[word] = true;
            } else if self.near[word] {
                missed[word] = !self.acted[word];
                (self.near[word], self.acted[word]) = (false, false);
            }
        }
        match (heard, missed) {
            ([_, true], _) => Some(Event::Heard(Keyword::Stop)),
            ([true, _], _) => Some(Event::Heard(Keyword::Call)),
            (_, [_, true]) => Some(Event::Missed(Keyword::Stop)),
            (_, [true, _]) => Some(Event::Missed(Keyword::Call)),
            _ => None,
        }
    }
}

/// The detector, learned from many voices, in the models folder.
pub const ANY_VOICE: &str = "keywords/any-voice.onnx";

#[cfg(test)]
mod tests {
    use super::*;

    use crate::audio::ears::read_wav;

    fn checks(runs: &mut Runs, chances: &[[f32; 2]], stop_run: usize) -> Vec<Option<Event>> {
        chances.iter().map(|&chance| runs.check(chance, stop_run)).collect()
    }

    #[test]
    fn a_word_counts_once_its_run_is_long_enough() {
        let call = |chances: &[f32]| chances.iter().map(|&c| [c, 0.0]).collect::<Vec<_>>();
        let heard = checks(&mut Runs::default(), &call(&[0.95, 0.97, 0.99, 0.98, 0.99, 0.93]), STOP_RUN);
        assert_eq!(heard, [None, None, None, Some(Event::Heard(Keyword::Call)), None, None], "once, at the fourth");
        let heard = checks(&mut Runs::default(), &call(&[0.95, 0.97, 0.6, 0.99, 0.99]), STOP_RUN);
        assert!(heard.iter().all(Option::is_none), "a dip starts the run again: {heard:?}");
        let mut runs = Runs::default();
        assert_eq!(runs.check([0.0, 0.95], STOP_RUN), None);
        assert_eq!(runs.check([0.0, 0.96], STOP_RUN), Some(Event::Heard(Keyword::Stop)));
        let mut runs = Runs::default();
        assert_eq!(runs.check([0.0, 0.95], MOVING_STOP_RUN), Some(Event::Heard(Keyword::Stop)), "at once while moving");
        assert_eq!(runs.check([0.0, 0.96], MOVING_STOP_RUN), None, "and once");
        let both = checks(&mut Runs::default(), &[[0.97, 0.0], [0.97, 0.0], [0.97, 0.0], [0.97, 0.97]], 1);
        assert_eq!(both[3], Some(Event::Heard(Keyword::Stop)), "both at once: stop first");
    }

    #[test]
    fn a_stop_counts_when_the_rover_starts_moving_mid_word() {
        let mut runs = Runs::default();
        assert_eq!(runs.check([0.0, 0.95], STOP_RUN), None, "one sure check, one short");
        assert_eq!(runs.check([0.0, 0.96], MOVING_STOP_RUN), Some(Event::Heard(Keyword::Stop)), "moving now: two is past enough");
        assert_eq!(runs.check([0.0, 0.97], MOVING_STOP_RUN), None, "and once");
    }

    #[test]
    fn a_spell_near_the_word_that_never_counts_is_a_near_miss() {
        let call = |chances: &[f32]| chances.iter().map(|&c| [c, 0.0]).collect::<Vec<_>>();
        let heard = checks(&mut Runs::default(), &call(&[0.3, 0.7, 0.95, 0.92, 0.6, 0.2, 0.1]), STOP_RUN);
        assert_eq!(heard[5], Some(Event::Missed(Keyword::Call)), "missed once it falls under NEAR: {heard:?}");
        assert_eq!(heard.iter().flatten().count(), 1);
        let heard = checks(&mut Runs::default(), &call(&[0.95, 0.97, 0.99, 0.98, 0.7, 0.2]), STOP_RUN);
        assert_eq!(heard.iter().flatten().collect::<Vec<_>>(), [&Event::Heard(Keyword::Call)], "heard is no miss");
        let heard = checks(&mut Runs::default(), &call(&[0.3, 0.45, 0.2]), STOP_RUN);
        assert!(heard.iter().all(Option::is_none), "never near: {heard:?}");
        let mut runs = Runs::default();
        assert_eq!(checks(&mut runs, &[[0.0, 0.8], [0.0, 0.1]], STOP_RUN)[1], Some(Event::Missed(Keyword::Stop)));
    }

    /// UKOO_CLIPS=<16 kHz WAVs> cargo test --release -- --ignored hears_keywords --nocapture: what the detector
    /// (models/keywords/any-voice.onnx, or UKOO_DETECTOR) catches and nearly catches in each recording, fed 10 ms
    /// at a time
    #[test]
    #[ignore]
    fn hears_keywords() {
        let models = crate::models_folder();
        let detector = std::env::var("UKOO_DETECTOR").map_or_else(|_| models.join(ANY_VOICE), std::path::PathBuf::from);
        let mut files: Vec<std::path::PathBuf> = std::fs::read_dir(std::env::var("UKOO_CLIPS").expect("UKOO_CLIPS: recordings"))
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.extension().is_some_and(|e| e == "wav"))
            .collect();
        files.sort();
        // As in Fren: the end-of-turn model shares the one ONNX Runtime.
        let mut turn = crate::audio::turn::Turn::load(&models).unwrap();
        let mut took = Vec::new();
        for file in &files {
            let mut keywords = Keywords::load(&detector).unwrap();
            let mut sound = read_wav(file).unwrap();
            sound.extend(vec![0.0; RATE / 2]);
            let mut heard = Vec::new();
            for (i, piece) in sound.chunks(160).enumerate() {
                let started = std::time::Instant::now();
                if let Some(event) = keywords.hear(piece, false).unwrap() {
                    heard.push(format!("{event:?} at {:.2} s", (i + 1) as f32 / 100.0));
                }
                if (i + 1) % 10 == 0 {
                    took.push(started.elapsed().as_secs_f64() * 1000.0);
                }
            }
            let done = turn.finished(&sound).unwrap();
            println!(
                "{}: {} (finished {done:.2})",
                file.file_stem().unwrap().to_string_lossy(),
                if heard.is_empty() { "-".to_string() } else { heard.join(", ") }
            );
        }
        took.sort_by(f64::total_cmp);
        println!("a check takes {:.1} ms (median)", took[took.len() / 2]);
    }
}
