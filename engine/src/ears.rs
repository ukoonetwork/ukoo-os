//! Pebble's hearing: the microphone, the Silero voice detector, and Whisper through whisper-server.

use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc as sync_mpsc};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use reqwest::multipart::{Form, Part};
use serde::Deserialize;
use sherpa_onnx::{SileroVadModelConfig, VadModelConfig, VoiceActivityDetector};
use tokio::sync::mpsc;

use crate::mouth::Mouth;

const WHISPER: &str = "http://127.0.0.1:8178";
const RATE: i32 = 16_000;
/// The silence that ends what someone is saying.
pub const END_OF_SPEECH: Duration = Duration::from_millis(350);
// The room still rings with Pebble's voice for a moment after it stops.
const ECHO: Duration = Duration::from_millis(400);

pub enum Heard {
    Words { text: String, ended: Instant, took: Duration },
    Failed(String),
}

pub struct Ears {
    /// Asleep, nothing from the microphone reaches the voice detector, so nothing is transcribed or kept.
    pub awake: Arc<AtomicBool>,
    pub microphone: String,
    whisper: Option<Child>,
}

impl Drop for Ears {
    fn drop(&mut self) {
        if let Some(whisper) = &mut self.whisper {
            whisper.kill().ok();
        }
    }
}

impl Ears {
    /// Starts whisper-server if it isn't running, opens the microphone and listens while awake and while
    /// `mouth` is quiet. What it hears comes out of the receiver.
    pub async fn start(models: &Path, mouth: Arc<Mouth>) -> Result<(Ears, mpsc::UnboundedReceiver<Heard>)> {
        let http = reqwest::Client::new();
        let whisper = start_whisper(&http, &models.join("whisper/ggml-large-v3-turbo.bin")).await?;

        // cpal's stream can't move between threads, so one thread opens it and keeps it alive.
        let (chunks_in, chunks) = sync_mpsc::channel::<Vec<f32>>();
        let (opened, rate) = sync_mpsc::channel();
        std::thread::spawn(move || match open_microphone(chunks_in) {
            Ok((_stream, rate, name)) => {
                opened.send(Ok((rate, name))).ok();
                loop {
                    std::thread::park();
                }
            }
            Err(e) => {
                opened.send(Err(e)).ok();
            }
        });
        let (rate, microphone) = rate.recv().context("the microphone thread stopped")??;
        let ears = Ears { awake: Arc::new(AtomicBool::new(false)), microphone, whisper };

        let detector = VoiceActivityDetector::create(&detector(models), 30.0).context("the voice detector didn't load")?;
        let mut resampler = Resampler::new(rate, RATE as u32);
        let (segments_in, mut segments) = mpsc::unbounded_channel::<(Vec<f32>, Instant)>();
        let awake = ears.awake.clone();
        std::thread::spawn(move || {
            let mut quiet_since = Some(Instant::now());
            for chunk in chunks {
                if mouth.busy() {
                    quiet_since = None;
                } else if quiet_since.is_none() {
                    quiet_since = Some(Instant::now());
                }
                let echoing = quiet_since.is_none_or(|since| since.elapsed() < ECHO);
                if !awake.load(Ordering::SeqCst) || echoing {
                    detector.clear();
                    continue;
                }
                detector.accept_waveform(&resampler.push(&chunk));
                while !detector.is_empty() {
                    if let Some(segment) = detector.front() {
                        segments_in.send((segment.samples().to_vec(), Instant::now())).ok();
                    }
                    detector.pop();
                }
            }
        });

        let (heard_in, heard) = mpsc::unbounded_channel();
        tokio::spawn(async move {
            while let Some((samples, ended)) = segments.recv().await {
                let start = Instant::now();
                let heard = match transcribe(&http, &samples).await {
                    Ok(text) if text.is_empty() => continue,
                    Ok(text) => Heard::Words { text, ended, took: start.elapsed() },
                    Err(e) => Heard::Failed(format!("{e:#}")),
                };
                heard_in.send(heard).ok();
            }
        });
        Ok((ears, heard))
    }
}

fn detector(models: &Path) -> VadModelConfig {
    VadModelConfig {
        silero_vad: SileroVadModelConfig {
            model: Some(models.join("vad/silero_vad.onnx").to_string_lossy().into_owned()),
            threshold: 0.5,
            min_silence_duration: END_OF_SPEECH.as_secs_f32(),
            min_speech_duration: 0.25,
            window_size: 512,
            max_speech_duration: 20.0,
        },
        sample_rate: RATE,
        num_threads: 1,
        ..Default::default()
    }
}

/// Uses the whisper-server already listening, or starts one with the Day-0 settings: a 10 s window and no
/// language probabilities, which took a command from 1.5 s to 0.34 s.
async fn start_whisper(http: &reqwest::Client, model: &Path) -> Result<Option<Child>> {
    if http.get(WHISPER).send().await.is_ok() {
        return Ok(None);
    }
    let mut child = Command::new("whisper-server")
        .arg("--model")
        .arg(model)
        .args(["--host", "127.0.0.1", "--port", "8178", "--no-language-probabilities", "--audio-ctx", "512"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .context("whisper-server didn't start; is whisper-cpp installed?")?;
    stop_with_engine(child.id());
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        if http.get(WHISPER).send().await.is_ok() {
            return Ok(Some(child));
        }
        if let Some(status) = child.try_wait()? {
            bail!("whisper-server stopped: {status}");
        }
        if Instant::now() > deadline {
            child.kill().ok();
            bail!("whisper-server didn't answer within a minute");
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

/// Ctrl-C or a kill would otherwise leave whisper-server holding 1.6 GB, since the engine never drops it.
fn stop_with_engine(pid: u32) {
    tokio::spawn(async move {
        let Ok(mut terminate) = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) else {
            return;
        };
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = terminate.recv() => {}
        }
        // SAFETY: kill only sends a signal, to the process this engine started.
        unsafe { libc::kill(pid as i32, libc::SIGTERM) };
        std::process::exit(130);
    });
}

fn open_microphone(chunks: sync_mpsc::Sender<Vec<f32>>) -> Result<(cpal::Stream, u32, String)> {
    let device = cpal::default_host().default_input_device().context("no microphone found")?;
    let supported = device.default_input_config()?;
    if supported.sample_format() != cpal::SampleFormat::F32 {
        bail!("the microphone gives {} samples; only f32 is handled", supported.sample_format());
    }
    let config = supported.config();
    let channels = config.channels as usize;
    let name = device.description().map(|d| d.name().to_string()).unwrap_or_else(|_| "the microphone".to_string());
    let stream = device.build_input_stream(
        config,
        move |data: &[f32], _: &cpal::InputCallbackInfo| {
            let mono = data.chunks(channels).map(|frame| frame.iter().sum::<f32>() / channels as f32).collect();
            chunks.send(mono).ok();
        },
        |e| {
            if e.kind() != cpal::ErrorKind::Xrun {
                eprintln!("microphone: {e}");
            }
        },
        None,
    )?;
    stream.play().map_err(|e| anyhow!("the microphone wouldn't start: {e}"))?;
    Ok((stream, config.sample_rate, name))
}

async fn transcribe(http: &reqwest::Client, samples: &[f32]) -> Result<String> {
    #[derive(Deserialize)]
    struct Said {
        text: String,
    }
    let file = Part::bytes(wav(samples)).file_name("speech.wav").mime_str("audio/wav")?;
    let form = Form::new()
        .part("file", file)
        .text("response_format", "json")
        .text("temperature", "0")
        .text("language", "en");
    let said: Said =
        http.post(format!("{WHISPER}/inference")).multipart(form).send().await?.error_for_status()?.json().await?;
    Ok(words_only(&said.text))
}

/// From the microphone's rate down to 16 kHz, keeping its place between the small pieces the microphone sends.
struct Resampler {
    step: f64,
    /// Where the next output sample falls, in input samples from the start of the next piece; -1 is `last`.
    at: f64,
    last: f32,
    smooth: f32,
    smoothing: f32,
}

impl Resampler {
    fn new(from: u32, to: u32) -> Self {
        // A gentle low-pass a little under the new Nyquist rate, so hiss above it doesn't fold down into speech.
        let cutoff = 0.45 * to as f32;
        let smoothing = 1.0 - (-std::f32::consts::TAU * cutoff / from as f32).exp();
        Self { step: from as f64 / to as f64, at: 0.0, last: 0.0, smooth: 0.0, smoothing }
    }

    fn push(&mut self, piece: &[f32]) -> Vec<f32> {
        let piece: Vec<f32> = piece
            .iter()
            .map(|&x| {
                self.smooth += self.smoothing * (x - self.smooth);
                self.smooth
            })
            .collect();
        let mut out = Vec::with_capacity((piece.len() as f64 / self.step) as usize + 1);
        let n = piece.len() as f64;
        while self.at < n - 1.0 {
            let i = self.at.floor();
            let a = if i < 0.0 { self.last } else { piece[i as usize] };
            let b = piece[(i + 1.0) as usize];
            out.push(a + (b - a) * (self.at - i) as f32);
            self.at += self.step;
        }
        self.at -= n;
        if let Some(&last) = piece.last() {
            self.last = last;
        }
        out
    }
}

/// Whisper's text without the "[BLANK_AUDIO]" and "(music)" it writes for sounds that aren't words.
fn words_only(text: &str) -> String {
    let mut words = String::new();
    let mut depth = 0;
    for c in text.chars() {
        match c {
            '[' | '(' => depth += 1,
            ']' | ')' => depth = (depth - 1).max(0),
            _ if depth == 0 => words.push(c),
            _ => {}
        }
    }
    let words = words.split_whitespace().collect::<Vec<_>>().join(" ");
    if words.chars().any(char::is_alphanumeric) { words } else { String::new() }
}

/// Whether the words ask Pebble to stop listening.
pub fn asks_for_quiet(text: &str) -> bool {
    let plain: String = text.to_lowercase().chars().map(|c| if c.is_alphanumeric() { c } else { ' ' }).collect();
    let plain = plain.split_whitespace().collect::<Vec<_>>().join(" ");
    ["mind your business", "mind your own business", "stop listening", "go to sleep"].iter().any(|p| plain.contains(p))
}

/// 16-bit mono WAV at 16 kHz, the format whisper-server reads.
fn wav(samples: &[f32]) -> Vec<u8> {
    let bytes = samples.len() as u32 * 2;
    let mut wav = Vec::with_capacity(44 + bytes as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + bytes).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&(RATE as u32).to_le_bytes());
    wav.extend_from_slice(&(RATE as u32 * 2).to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&bytes.to_le_bytes());
    for sample in samples {
        wav.extend_from_slice(&((sample.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
    }
    wav
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hears_a_request_for_quiet() {
        assert!(asks_for_quiet("Okay Pebble, mind your business."));
        assert!(asks_for_quiet("Stop listening!"));
        assert!(!asks_for_quiet("Do you mind if I sit here?"));
    }

    #[test]
    fn keeps_only_words() {
        assert_eq!(words_only(" [BLANK_AUDIO]"), "");
        assert_eq!(words_only("(music) Go to the red tent."), "Go to the red tent.");
    }

    #[test]
    fn resamples_steadily_across_pieces() {
        let tone: Vec<f32> = (0..44_100).map(|i| (std::f32::consts::TAU * 440.0 * i as f32 / 44_100.0).sin()).collect();
        let mut resampler = Resampler::new(44_100, 16_000);
        let out: Vec<f32> = tone.chunks(470).flat_map(|piece| resampler.push(piece)).collect();
        assert!((out.len() as i64 - 16_000).abs() <= 2, "{} samples", out.len());
        let expected = |i: usize| (std::f32::consts::TAU * 440.0 * i as f32 / 16_000.0).sin();
        let worst = (1000..15_000).map(|i| (out[i] - expected(i)).abs()).fold(0.0, f32::max);
        assert!(worst < 0.15, "drifted by {worst}");
    }

    /// cargo test --release -- --ignored hears_a_recording --nocapture (needs macOS's say and whisper-server)
    #[tokio::test]
    #[ignore]
    async fn hears_a_recording() {
        let models = Path::new(env!("CARGO_MANIFEST_DIR")).join("../models");
        let file = std::env::temp_dir().join("ukoo-ears-test.wav");
        let spoken = Command::new("say")
            .args(["-v", "Samantha", "--data-format=LEF32@44100", "-o"])
            .arg(&file)
            .arg("Hello Pebble. What is two plus three?")
            .status()
            .unwrap();
        assert!(spoken.success());
        let bytes = std::fs::read(&file).unwrap();
        let mut at = 12;
        let samples: Vec<f32> = loop {
            let size = u32::from_le_bytes(bytes[at + 4..at + 8].try_into().unwrap()) as usize;
            if &bytes[at..at + 4] == b"data" {
                break bytes[at + 8..at + 8 + size].chunks_exact(4).map(|b| f32::from_le_bytes(b.try_into().unwrap())).collect();
            }
            at += 8 + size + (size & 1);
        };

        let vad = VoiceActivityDetector::create(&detector(&models), 30.0).unwrap();
        let mut resampler = Resampler::new(44_100, RATE as u32);
        let silence = vec![0.0; 44_100];
        let mut segments = Vec::new();
        for piece in samples.chunks(512).chain(silence.chunks(512)) {
            vad.accept_waveform(&resampler.push(piece));
            while !vad.is_empty() {
                if let Some(segment) = vad.front() {
                    segments.push(segment.samples().to_vec());
                }
                vad.pop();
            }
        }
        let http = reqwest::Client::new();
        let _whisper = start_whisper(&http, &models.join("whisper/ggml-large-v3-turbo.bin")).await.unwrap();
        let mut heard = Vec::new();
        for segment in &segments {
            heard.push(transcribe(&http, segment).await.unwrap());
        }
        println!("{} segments: {heard:?}", segments.len());
        assert!(heard.join(" ").to_lowercase().contains("plus"), "heard {heard:?}");
    }

    #[test]
    fn writes_a_wav_header() {
        let wav = wav(&[0.0, 0.5, -1.0]);
        assert_eq!(&wav[..4], b"RIFF");
        assert_eq!(wav.len(), 44 + 6);
        assert_eq!(i16::from_le_bytes([wav[46], wav[47]]), 16383);
    }
}
