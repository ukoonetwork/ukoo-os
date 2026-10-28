//! Pebble's voice: Kokoro through sherpa-onnx, spoken clause by clause while the Mind is still writing.

use std::collections::VecDeque;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use sherpa_onnx::{
    GenerationConfig, LinearResampler, OfflineTts, OfflineTtsConfig, OfflineTtsKokoroModelConfig, OfflineTtsModelConfig,
};

// af_heart, the voice the Day-0 tests used.
const VOICE: i32 = 3;
// Four leaves the other cores to the Mind: with eight, both slowed down while Pebble spoke.
const THREADS: i32 = 4;

pub struct Mouth {
    words: mpsc::Sender<String>,
    shared: Arc<Shared>,
    rate: u32,
}

struct Shared {
    /// Samples at the speaker's rate, waiting to be played.
    queue: Mutex<VecDeque<f32>>,
    /// Clauses handed over but not yet turned into sound.
    making: AtomicUsize,
    playing: AtomicBool,
    /// When sound last started after a silence, in nanoseconds since `epoch`; 0 for not yet.
    sound_at: AtomicU64,
    epoch: Instant,
}

impl Mouth {
    /// Opens the speakers and loads Kokoro from `models`.
    pub fn new(models: &Path) -> Result<Mouth> {
        let shared = Arc::new(Shared {
            queue: Mutex::new(VecDeque::new()),
            making: AtomicUsize::new(0),
            playing: AtomicBool::new(false),
            sound_at: AtomicU64::new(0),
            epoch: Instant::now(),
        });

        // cpal's stream can't move between threads, so one thread opens it and keeps it alive.
        let (opened, rate) = mpsc::channel();
        let playing = shared.clone();
        std::thread::spawn(move || match open_speakers(playing) {
            Ok((_stream, rate)) => {
                opened.send(Ok(rate)).ok();
                loop {
                    std::thread::park();
                }
            }
            Err(e) => {
                opened.send(Err(e)).ok();
            }
        });
        let rate = rate.recv().context("the speaker thread stopped")??;

        let dir = models.join("tts/kokoro-multi-lang-v1_0");
        let path = |name: &str| Some(dir.join(name).to_string_lossy().into_owned());
        let config = OfflineTtsConfig {
            model: OfflineTtsModelConfig {
                kokoro: OfflineTtsKokoroModelConfig {
                    model: path("model.onnx"),
                    voices: path("voices.bin"),
                    tokens: path("tokens.txt"),
                    data_dir: path("espeak-ng-data"),
                    lexicon: path("lexicon-us-en.txt"),
                    ..Default::default()
                },
                num_threads: THREADS,
                ..Default::default()
            },
            ..Default::default()
        };
        let kokoro = OfflineTts::create(&config).with_context(|| format!("Kokoro didn't load from {}", dir.display()))?;
        // The first sentence is slow while ONNX Runtime sets itself up, so it's spent on nobody.
        kokoro.generate_with_config("Hi.", &GenerationConfig { sid: VOICE, ..Default::default() }, None::<fn(&[f32], f32) -> bool>);
        let resampler = (kokoro.sample_rate() as u32 != rate)
            .then(|| LinearResampler::create(kokoro.sample_rate(), rate as i32))
            .flatten();

        let (words, clauses) = mpsc::channel::<String>();
        let making = shared.clone();
        std::thread::spawn(move || {
            let settings = GenerationConfig { sid: VOICE, ..Default::default() };
            for clause in clauses {
                if let Some(audio) = kokoro.generate_with_config(&clause, &settings, None::<fn(&[f32], f32) -> bool>) {
                    let samples = match &resampler {
                        Some(resampler) => {
                            let samples = resampler.resample(audio.samples(), true);
                            resampler.reset();
                            samples
                        }
                        None => audio.samples().to_vec(),
                    };
                    making.queue.lock().unwrap().extend(samples);
                }
                making.making.fetch_sub(1, Ordering::SeqCst);
            }
        });
        Ok(Mouth { words, shared, rate })
    }

    /// Speaks a clause once the ones before it are done.
    pub fn say(&self, clause: &str) {
        let clause = speakable(clause);
        if !clause.is_empty() {
            self.shared.making.fetch_add(1, Ordering::SeqCst);
            self.words.send(clause).ok();
        }
    }

    /// The short rising tone for "I'm listening now".
    pub fn beep(&self) {
        self.play(tone(self.rate, &[(660.0, 0.07), (990.0, 0.09)], 0.25));
    }

    /// The soft falling tone for "I've stopped listening".
    pub fn soft_tone(&self) {
        self.play(tone(self.rate, &[(660.0, 0.12), (440.0, 0.18)], 0.12));
    }

    fn play(&self, samples: Vec<f32>) {
        self.shared.queue.lock().unwrap().extend(samples);
    }

    /// Whether anything is being said or is about to be; the ears ignore the room meanwhile.
    pub fn busy(&self) -> bool {
        self.shared.making.load(Ordering::SeqCst) > 0
            || self.shared.playing.load(Ordering::SeqCst)
            || !self.shared.queue.lock().unwrap().is_empty()
    }

    /// Forgets when sound last started, so the next start can be timed.
    pub fn mark(&self) {
        self.shared.sound_at.store(0, Ordering::SeqCst);
    }

    /// How long after `start` the first sound came, if it has since the last mark.
    pub fn first_sound(&self, start: Instant) -> Option<Duration> {
        let at = self.shared.sound_at.load(Ordering::SeqCst);
        (at > 0).then(|| (self.shared.epoch + Duration::from_nanos(at)).saturating_duration_since(start))
    }
}

fn open_speakers(shared: Arc<Shared>) -> Result<(cpal::Stream, u32)> {
    let device = cpal::default_host().default_output_device().context("no speaker found")?;
    let supported = device.default_output_config()?;
    if supported.sample_format() != cpal::SampleFormat::F32 {
        bail!("the speaker wants {} samples; only f32 is handled", supported.sample_format());
    }
    let config = supported.config();
    let channels = config.channels as usize;
    let stream = device.build_output_stream(
        config,
        move |data: &mut [f32], _: &cpal::OutputCallbackInfo| {
            let mut queue = shared.queue.lock().unwrap();
            let had_sound = !queue.is_empty();
            for frame in data.chunks_mut(channels) {
                frame.fill(queue.pop_front().unwrap_or(0.0));
            }
            drop(queue);
            let was_playing = shared.playing.swap(had_sound, Ordering::SeqCst);
            if had_sound && !was_playing && shared.sound_at.load(Ordering::SeqCst) == 0 {
                shared.sound_at.store(shared.epoch.elapsed().as_nanos().max(1) as u64, Ordering::SeqCst);
            }
        },
        // A glitch while the CPU is busy with Kokoro isn't worth a line on the screen.
        |e| {
            if e.kind() != cpal::ErrorKind::Xrun {
                eprintln!("speaker: {e}");
            }
        },
        None,
    )?;
    stream.play().map_err(|e| anyhow!("the speaker wouldn't start: {e}"))?;
    Ok((stream, config.sample_rate))
}

/// Sine notes one after another, each faded in and out so it doesn't click.
fn tone(rate: u32, notes: &[(f32, f32)], volume: f32) -> Vec<f32> {
    let mut samples = Vec::new();
    for &(frequency, seconds) in notes {
        let n = (seconds * rate as f32) as usize;
        let fade = (rate as f32 * 0.01) as usize;
        samples.extend((0..n).map(|i| {
            let envelope = (i.min(n - i) as f32 / fade as f32).min(1.0);
            volume * envelope * (std::f32::consts::TAU * frequency * i as f32 / rate as f32).sin()
        }));
    }
    samples
}

/// The words without the marks Markdown adds, which Kokoro would otherwise read out.
fn speakable(clause: &str) -> String {
    let words: String = clause
        .chars()
        .map(|c| if matches!(c, '*' | '#' | '`' | '_' | '|' | '>' | '[' | ']') { ' ' } else { c })
        .collect();
    let words = words.trim_start().trim_start_matches(['-', '•']).trim();
    words.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Cuts a streamed reply into clauses for the voice, so speech starts before the whole reply is written.
#[derive(Default)]
pub struct Clauses {
    text: String,
}

impl Clauses {
    /// Adds a piece of the reply and returns the clauses it finished.
    pub fn push(&mut self, piece: &str) -> Vec<String> {
        self.text.push_str(piece);
        let mut done = Vec::new();
        while let Some(end) = clause_end(&self.text) {
            let clause: String = self.text.drain(..end).collect();
            if !clause.trim().is_empty() {
                done.push(clause.trim().to_string());
            }
        }
        done
    }

    /// Whatever is left once the reply is complete.
    pub fn finish(&mut self) -> Option<String> {
        let rest = std::mem::take(&mut self.text);
        let rest = rest.trim();
        (!rest.is_empty()).then(|| rest.to_string())
    }
}

/// Where the first finished clause ends: at the space after a sentence's end, a colon or a semicolon, at a line
/// break, or after a comma once there are a few words to say. A lone "1." or "Hi!" waits for more.
fn clause_end(text: &str) -> Option<usize> {
    let mut previous = None;
    for (i, c) in text.char_indices() {
        if c == '\n' && !text[..i].trim().is_empty() {
            return Some(i + 1);
        }
        if c.is_whitespace()
            && let Some(mark) = previous
        {
            let words = text[..i].split_whitespace().count();
            match mark {
                '.' | '!' | '?' | ';' | ':' if words >= 2 => return Some(i),
                ',' if words >= 6 => return Some(i),
                _ => {}
            }
        }
        previous = Some(c);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speaks_each_clause_as_soon_as_it_ends() {
        let mut clauses = Clauses::default();
        assert!(clauses.push("Hi! I'm Peb").is_empty());
        assert_eq!(clauses.push("ble. First, boil the water"), ["Hi! I'm Pebble."]);
        assert!(clauses.push(" for 3.5 minutes").is_empty());
        assert_eq!(clauses.push(", then add the tea leaves and stir.\n1. Wash"), [
            "First, boil the water for 3.5 minutes,",
            "then add the tea leaves and stir.",
        ]);
        assert_eq!(clauses.push(" the egusi. "), ["1. Wash the egusi."]);
        assert_eq!(clauses.finish(), None);
    }

    #[test]
    fn leaves_out_the_markdown() {
        assert_eq!(speakable("**Ingredients:**"), "Ingredients:");
        assert_eq!(speakable("- 1 cup of `egusi`"), "1 cup of egusi");
    }
}

#[cfg(test)]
mod speed {
    use super::*;

    /// cargo test --release -- --ignored kokoro_speed --nocapture
    #[test]
    #[ignore]
    fn kokoro_speed() {
        let models = Path::new(env!("CARGO_MANIFEST_DIR")).join("../models/tts");
        // Core ML was tried on 28 Oct: 1.9 s for a 1.1 s clause, against 0.3 s on the CPU.
        for (dir, model, provider) in [("kokoro-multi-lang-v1_0", "model.onnx", "cpu"), ("kokoro-int8-multi-lang-v1_0", "model.int8.onnx", "cpu")] {
            for threads in [4, 8] {
                let dir = models.join(dir);
                let path = |name: &str| Some(dir.join(name).to_string_lossy().into_owned());
                let config = OfflineTtsConfig {
                    model: OfflineTtsModelConfig {
                        kokoro: OfflineTtsKokoroModelConfig {
                            model: path(model),
                            voices: path("voices.bin"),
                            tokens: path("tokens.txt"),
                            data_dir: path("espeak-ng-data"),
                            lexicon: path("lexicon-us-en.txt"),
                            ..Default::default()
                        },
                        num_threads: threads,
                        provider: Some(provider.to_string()),
                        ..Default::default()
                    },
                    ..Default::default()
                };
                let Some(kokoro) = OfflineTts::create(&config) else {
                    println!("{model} {provider}: didn't load");
                    continue;
                };
                let settings = GenerationConfig { sid: VOICE, ..Default::default() };
                let mut took = Vec::new();
                for clause in ["Hi.", "Hi, I'm Pebble!", "I can drive to known places and turn on the spot.", "Hi, I'm Pebble!"] {
                    let start = Instant::now();
                    let audio = kokoro.generate_with_config(clause, &settings, None::<fn(&[f32], f32) -> bool>).unwrap();
                    took.push(format!("{:.2}s for {:.1}s", start.elapsed().as_secs_f64(), audio.samples().len() as f64 / audio.sample_rate() as f64));
                }
                println!("{model} {provider} {threads} threads: {}", took.join(" | "));
            }
        }
    }
}
