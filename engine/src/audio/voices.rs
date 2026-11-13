//! Fren's own voice, picked with `ukoo voice`: the robot voice, or one of Kokoro's natural voices. The voices of the
//! people Fren hears are `speakers`.

use std::path::Path;
use std::time::Duration;

use anyhow::Result;
use clap::ValueEnum;

use crate::audio::melody::{CALM, Ending};
use crate::audio::mouth::Mouth;
use crate::memory::store::Store;
use crate::talk::chat::MODELS;

const SETTING: &str = "voice";
// What a voice says when it's picked.
const SAMPLE: &[&str] = &["Hi,", "this is how I'll sound from now on."];

/// A voice, as `ukoo voice` names it.
#[derive(Clone, Copy, Debug, Default, PartialEq, ValueEnum)]
pub enum Voice {
    /// A calm machine, neither a man nor a woman (the default)
    #[default]
    Robot,
    /// A woman's natural voice
    Woman,
    /// A man's natural voice
    Man,
}

impl Voice {
    /// The voice picked with `ukoo voice`, or the robot's.
    pub fn chosen(store: &Store) -> Result<Voice> {
        Ok(store.setting(SETTING)?.and_then(|name| Voice::from_str(&name, true).ok()).unwrap_or_default())
    }

    pub fn name(self) -> &'static str {
        match self {
            Voice::Robot => "robot",
            Voice::Woman => "woman",
            Voice::Man => "man",
        }
    }

    /// Kokoro's speaker: af_heart for the robot and the woman, am_puck for the man.
    pub(crate) fn speaker(self) -> i32 {
        match self {
            Voice::Robot | Voice::Woman => 3,
            Voice::Man => 18,
        }
    }

    /// Kokoro's sound for `clause` as this voice says it: the robot's sung again lower and steadier, a natural voice's
    /// as Kokoro made it. Each is turned down to the robot's loudness, so a new voice isn't a louder one.
    pub(crate) fn says(self, samples: &[f32], rate: u32, clause: &str) -> Vec<f32> {
        let (said, level) = match self {
            Voice::Robot => (CALM.apply(samples, rate, Ending::of(clause)), 1.0),
            Voice::Woman => (samples.to_vec(), 0.84),
            Voice::Man => (samples.to_vec(), 0.52),
        };
        said.into_iter().map(|sample| sample * level).collect()
    }
}

/// `ukoo voice`: picks the voice for the next `ukoo talk` and lets it say a line, or lists the voices.
pub async fn command(store: &Store, voice: Option<Voice>) -> Result<()> {
    let Some(voice) = voice else {
        let now = Voice::chosen(store)?;
        for each in Voice::value_variants() {
            let about = each.to_possible_value().and_then(|value| value.get_help().map(ToString::to_string)).unwrap_or_default();
            println!("{} {:<5}  {about}", if *each == now { "*" } else { " " }, each.name());
        }
        println!("`ukoo voice <name>` picks one, from the next `ukoo talk`.");
        return Ok(());
    };
    store.set_setting(SETTING, voice.name())?;
    println!("The {} voice, from the next `ukoo talk`.", voice.name());
    match Mouth::new(Path::new(MODELS), voice) {
        Ok(mouth) => {
            for clause in SAMPLE {
                mouth.say(clause);
            }
            while mouth.busy() {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            // The speaker's own buffer still holds the end of the line.
            tokio::time::sleep(Duration::from_millis(300)).await;
        }
        Err(e) => println!("It couldn't say a line: {e:#}"),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::time::Instant;

    use sherpa_onnx::{GenerationConfig, LinearResampler};

    use super::*;
    use crate::audio::clauses::for_kokoro;
    use crate::audio::mouth::{SPEED, THREADS, kokoro};

    #[test]
    fn the_robot_is_the_default() {
        assert_eq!(Voice::default(), Voice::Robot);
        assert_eq!(Voice::chosen(&Store::in_memory().unwrap()).unwrap(), Voice::Robot);
    }

    #[test]
    fn keeps_the_voice_picked_but_not_one_it_doesnt_know() {
        let store = Store::in_memory().unwrap();
        store.set_setting(SETTING, "man").unwrap();
        assert_eq!(Voice::chosen(&store).unwrap(), Voice::Man);
        store.set_setting(SETTING, "squeaky").unwrap();
        assert_eq!(Voice::chosen(&store).unwrap(), Voice::Robot);
    }

    #[test]
    fn its_names_are_what_ukoo_voice_takes() {
        for voice in Voice::value_variants() {
            assert_eq!(Voice::from_str(voice.name(), true), Ok(*voice));
        }
        assert_eq!(Voice::from_str("Woman", true), Ok(Voice::Woman));
    }

    #[test]
    fn every_voice_speaks_english() {
        // Kokoro's first 28 speakers are its American and British ones.
        assert!(Voice::value_variants().iter().all(|voice| (0..28).contains(&voice.speaker())));
    }

    #[test]
    fn a_natural_voice_is_kokoros_turned_down() {
        let sound: Vec<f32> = (0..2400).map(|i| (i as f32 * 0.05).sin() * 0.5).collect();
        for voice in [Voice::Woman, Voice::Man] {
            let said = voice.says(&sound, 24_000, "Hi.");
            let level = said[100] / sound[100];
            assert!(level > 0.0 && level <= 1.0, "{voice:?} at {level}");
            assert!(said.iter().zip(&sound).all(|(s, o)| (s - o * level).abs() < 1e-6), "{voice:?}");
        }
    }

    #[test]
    fn only_the_robot_is_sung_again() {
        let hum: Vec<f32> = (0..12_000).map(|i| (std::f32::consts::TAU * 200.0 * i as f32 / 24_000.0).sin() * 0.5).collect();
        let sung = Voice::Robot.says(&hum, 24_000, "Hi.");
        assert_eq!(sung.len(), hum.len());
        assert_ne!(sung, hum);
    }

    /// UKOO_MADE=<dir> cargo test --release -- --ignored says_a_sample --nocapture: a few lines in each voice, clause by
    /// clause as Fren speaks them, as sample-<voice>.wav (16 kHz), to hear a change to a voice without starting Fren
    #[test]
    #[ignore]
    fn says_a_sample() {
        let models = Path::new(env!("CARGO_MANIFEST_DIR")).join("../models/tts");
        let out = std::env::var("UKOO_MADE").map_or_else(|_| Path::new(env!("CARGO_MANIFEST_DIR")).join("../learn/made"), PathBuf::from);
        let kokoro = kokoro(&models.join("kokoro-multi-lang-v1_0"), "model.onnx", THREADS).unwrap();
        let resampler = LinearResampler::create(kokoro.sample_rate(), 16_000).unwrap();
        std::fs::create_dir_all(&out).unwrap();
        for voice in Voice::value_variants() {
            let settings = GenerationConfig { sid: voice.speaker(), speed: SPEED, ..Default::default() };
            let mut said = Vec::new();
            for clause in [
                "Hi,",
                "I'm Fren.",
                "I run on Ukoo OS.",
                "Skipping the gym is how it starts,",
                "so go for ten minutes, then decide.",
                "Did you sleep well?",
            ] {
                let audio = kokoro.generate_with_config(&for_kokoro(clause), &settings, None::<fn(&[f32], f32) -> bool>).unwrap();
                said.extend(resampler.resample(&voice.says(audio.samples(), kokoro.sample_rate() as u32, clause), true));
                resampler.reset();
            }
            let file = out.join(format!("sample-{}.wav", voice.name()));
            std::fs::write(&file, crate::audio::ears::wav(&said)).unwrap();
            println!("{:.1} s of speech in {}", said.len() as f64 / 16_000.0, file.display());
        }
    }

    /// cargo test --release -- --ignored kokoro_speed --nocapture
    #[test]
    #[ignore]
    fn kokoro_speed() {
        let models = Path::new(env!("CARGO_MANIFEST_DIR")).join("../models/tts");
        // Core ML was tried on 28 Oct: 1.9 s for a 1.1 s clause, against 0.3 s on the CPU.
        // The int8 model was tried on 3 Nov: about twice as slow on the CPU, 0.67 s against 0.31 s for a 1.1 s clause.
        for (dir, model) in [("kokoro-multi-lang-v1_0", "model.onnx"), ("kokoro-int8-multi-lang-v1_0", "model.int8.onnx")] {
            for threads in [4, 8] {
                let Some(kokoro) = kokoro(&models.join(dir), model, threads) else {
                    println!("{model}: didn't load");
                    continue;
                };
                let settings = GenerationConfig { sid: Voice::Robot.speaker(), ..Default::default() };
                let mut took = Vec::new();
                for clause in ["Hi.", "Hi, I'm Fren!", "I can drive to known places and turn on the spot.", "Hi, I'm Fren!"] {
                    let start = Instant::now();
                    let audio = kokoro.generate_with_config(clause, &settings, None::<fn(&[f32], f32) -> bool>).unwrap();
                    let made = start.elapsed();
                    Voice::Robot.says(audio.samples(), audio.sample_rate() as u32, clause);
                    let sung = start.elapsed() - made;
                    took.push(format!(
                        "{:.2}s + {:.1} ms melody for {:.1}s",
                        made.as_secs_f64(),
                        sung.as_secs_f64() * 1000.0,
                        audio.samples().len() as f64 / audio.sample_rate() as f64
                    ));
                }
                println!("{model} {threads} threads: {}", took.join(" | "));
            }
        }
    }
}
