//! Takes Fren's own voice out of what the microphone hears, so it can listen while it talks. It's WebRTC's echo
//! canceller (AEC3), through sonora's pure-Rust port: it learns how sound gets from the speaker to the microphone and
//! subtracts what it predicts.

use sonora::config::EchoCanceller;
use sonora::{AudioProcessing, Config, StreamConfig};

pub const RATE: u32 = 16_000;
// The canceller works on 10 ms at a time.
const FRAME: usize = (RATE / 100) as usize;

pub struct Canceller {
    apm: AudioProcessing,
    played: Vec<f32>,
    heard: Vec<f32>,
}

impl Canceller {
    pub fn new() -> Self {
        let stream = StreamConfig::new(RATE, 1);
        let config = Config { echo_canceller: Some(EchoCanceller::default()), ..Default::default() };
        let apm = AudioProcessing::builder().config(config).capture_config(stream).render_config(stream).build();
        Canceller { apm, played: Vec::new(), heard: Vec::new() }
    }

    /// What went to the speaker, silence included, at 16 kHz. It must arrive before the microphone hears it.
    pub fn played(&mut self, samples: &[f32]) {
        self.played.extend_from_slice(samples);
        let mut out = [0.0; FRAME];
        while self.played.len() >= FRAME {
            let frame: Vec<f32> = self.played.drain(..FRAME).collect();
            self.apm.process_render_f32(&[&frame], &mut [&mut out]).ok();
        }
    }

    /// What the microphone heard at 16 kHz, back without Fren's voice, in whole 10 ms frames.
    pub fn heard(&mut self, samples: &[f32]) -> Vec<f32> {
        self.heard.extend_from_slice(samples);
        let mut cleaned = Vec::with_capacity(self.heard.len());
        let mut out = [0.0; FRAME];
        while self.heard.len() >= FRAME {
            let frame: Vec<f32> = self.heard.drain(..FRAME).collect();
            match self.apm.process_capture_f32(&[&frame], &mut [&mut out]) {
                Ok(()) => cleaned.extend_from_slice(&out),
                Err(_) => cleaned.extend_from_slice(&frame),
            }
        }
        cleaned
    }

    /// How many dB of echo it removes, and the delay it found between the speaker and the microphone, in ms.
    #[cfg(test)]
    pub fn measured(&self) -> (Option<f64>, Option<i32>) {
        let stats = self.apm.statistics();
        (stats.echo_return_loss_enhancement, stats.delay_ms)
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    use sherpa_onnx::VoiceActivityDetector;

    use super::*;
    use crate::audio::ears::{self, Resampler};
    use crate::audio::mouth::Mouth;
    use crate::audio::voices::Voice;

    const READING: &[&str] = &[
        "Quantum computers use qubits instead of ordinary bits.",
        "An ordinary bit is either a zero or a one, but a qubit can be in a mix of both until you measure it.",
        "That mix is called superposition.",
        "Qubits can also be entangled, so measuring one tells you something about the other, however far apart they are.",
        "Together, these let a quantum computer explore many possibilities at once for certain problems.",
        "It isn't faster at everything.",
        "For most everyday tasks, like browsing or writing, an ordinary computer is still the better tool.",
        "But for simulating molecules, or for some kinds of search, a quantum computer could one day be far faster.",
        "The hard part is keeping qubits stable, because heat and noise knock them out of superposition.",
        "That is why today's machines are cooled to just above absolute zero.",
    ];

    /// The parts of `samples` the voice detector takes for speech: how many, and how many seconds in all.
    fn speech(models: &Path, samples: &[f32]) -> (usize, f32) {
        let vad = VoiceActivityDetector::create(&ears::detector(models), 30.0).unwrap();
        let (mut parts, mut seconds) = (0, 0.0);
        let silence = vec![0.0; RATE as usize];
        for piece in samples.chunks(512).chain(silence.chunks(512)) {
            vad.accept_waveform(piece);
            while !vad.is_empty() {
                if let Some(segment) = vad.front() {
                    parts += 1;
                    seconds += segment.samples().len() as f32 / RATE as f32;
                }
                vad.pop();
            }
        }
        (parts, seconds)
    }

    fn power(samples: &[f32]) -> f64 {
        samples.iter().map(|&s| (s as f64) * (s as f64)).sum::<f64>() / samples.len().max(1) as f64
    }

    /// Fren reads a paragraph out loud while the microphone listens, and the voice detector runs on what the
    /// microphone heard with and without the canceller. Keep the room quiet; the recordings go to the temp folder.
    /// cargo test --release -- --ignored cancels_its_own_voice --nocapture (plays about 45 s out loud)
    #[test]
    #[ignore]
    fn cancels_its_own_voice() {
        let models = Path::new(env!("CARGO_MANIFEST_DIR")).join("../models");
        let mouth = Mouth::new(&models, Voice::default()).unwrap();
        let played = mouth.played();
        let (mic_in, mic) = mpsc::channel();
        let (_stream, mic_rate, name) = ears::open_microphone(mic_in, Default::default()).unwrap();
        println!("Microphone: {name} at {mic_rate} Hz; speaker at {} Hz", mouth.rate());

        let mut from_mic = Resampler::new(mic_rate, RATE);
        let mut from_speaker = Resampler::new(mouth.rate(), RATE);
        let mut canceller = Canceller::new();
        let (mut raw, mut cleaned) = (Vec::new(), Vec::new());
        for sentence in READING {
            mouth.say(sentence);
        }
        let start = Instant::now();
        let mut quiet_since = None;
        while start.elapsed() < Duration::from_secs(120) {
            let Ok(chunk) = mic.recv_timeout(Duration::from_millis(200)) else { continue };
            for piece in played.try_iter() {
                canceller.played(&from_speaker.push(&piece));
            }
            let heard = from_mic.push(&chunk);
            raw.extend_from_slice(&heard);
            cleaned.extend(canceller.heard(&heard));
            if mouth.busy() {
                quiet_since = None;
            } else if quiet_since.get_or_insert_with(Instant::now).elapsed() > Duration::from_secs(1) {
                break;
            }
        }

        let (erle, delay) = canceller.measured();
        let (raw_parts, raw_seconds) = speech(&models, &raw);
        let (clean_parts, clean_seconds) = speech(&models, &cleaned);
        let removed = 10.0 * (power(&raw) / power(&cleaned).max(1e-12)).log10();
        let dir = std::env::temp_dir();
        std::fs::write(dir.join("echo-raw.wav"), ears::wav(&raw)).unwrap();
        std::fs::write(dir.join("echo-cleaned.wav"), ears::wav(&cleaned)).unwrap();
        println!(
            "Recorded {:.1} s; the canceller found a delay of {delay:?} ms and reports {erle:?} dB removed",
            raw.len() as f32 / RATE as f32
        );
        println!("Loudness removed overall: {removed:.1} dB");
        println!("Taken for speech without the canceller: {raw_parts} parts, {raw_seconds:.1} s");
        println!("Taken for speech with it:               {clean_parts} parts, {clean_seconds:.1} s");
        println!("Recordings: {}", dir.join("echo-*.wav").display());
        assert!(clean_seconds <= raw_seconds / 4.0, "the canceller left {clean_seconds:.1} s of Fren's voice of {raw_seconds:.1} s");
    }
}
