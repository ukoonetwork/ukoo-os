//! What the ONNX models the engine runs share: ONNX Runtime itself, the copy sherpa-onnx ships, started once (ort allows
//! one per program), and Whisper's picture of sound, which the end-of-turn model and the keyword detector both hear.

use std::path::Path;
use std::sync::Mutex;

use anyhow::{Context, Result, anyhow};
use ort::environment::Environment;
use ort::session::Session;

const WINDOW: usize = 400;
const HOP: usize = 160;
const BINS: usize = WINDOW / 2 + 1;
pub const MELS: usize = 80;

// The copy macOS loaded beside sherpa-onnx when ukoo started, wherever the program's rpath found it.
#[cfg(target_os = "macos")]
const RUNTIME: &str = "@rpath/libonnxruntime.dylib";
// On Linux the same: the loader knows a library it has loaded by this name.
#[cfg(target_os = "linux")]
const RUNTIME: &str = "libonnxruntime.so";
// On Windows the one beside the program, which Windows looks in first.
#[cfg(windows)]
const RUNTIME: &str = "onnxruntime.dll";

/// The model at `path`, on one thread of the ONNX Runtime sherpa-onnx ships.
pub fn session(path: &Path) -> Result<Session> {
    session_on(path, 1)
}

/// The model at `path`, on `threads` threads: for work done while nobody's talking, such as reading a scan.
pub fn session_on(path: &Path, threads: usize) -> Result<Session> {
    static STARTED: Mutex<Option<Environment>> = Mutex::new(None);
    let mut started = STARTED.lock().unwrap();
    if started.is_none() {
        let environment =
            ort::init_from(RUNTIME).map_err(|e| anyhow!("ONNX Runtime didn't load from {RUNTIME}: {e}"))?.with_name("ukoo").build()?;
        *started = Some(environment);
    }
    let environment = started.as_ref().context("ONNX Runtime didn't start")?;
    Session::builder(environment)?
        .with_intra_threads(threads)
        .map_err(|e| anyhow!("{e}"))?
        .commit_from_file(path)
        .with_context(|| format!("no model at {}", path.display()))
}

/// Whisper's picture of sound, as its feature extractor makes it.
pub struct Picture {
    filters: Vec<[f32; BINS]>,
    cos: Vec<f32>,
    sin: Vec<f32>,
}

impl Picture {
    pub fn new() -> Picture {
        let (cos, sin) = (0..BINS * WINDOW)
            .map(|i| {
                let angle = std::f32::consts::TAU * (i / WINDOW * (i % WINDOW)) as f32 / WINDOW as f32;
                (angle.cos(), angle.sin())
            })
            .unzip();
        Picture { filters: mel_filters(), cos, sin }
    }

    /// The last `samples` of 16 kHz `sound`: normalized over what was said, then silence; 80 mel bands of power every
    /// 10 ms, in log10, floored 8 below the loudest, scaled by 4. MELS rows of samples / 160.
    pub fn of(&self, sound: &[f32], samples: usize) -> Vec<f32> {
        let frames = samples / HOP;
        let sound = &sound[sound.len().saturating_sub(samples)..];
        let mean = sound.iter().sum::<f32>() / sound.len().max(1) as f32;
        let spread = (sound.iter().map(|x| (x - mean).powi(2)).sum::<f32>() / sound.len().max(1) as f32 + 1e-7).sqrt();
        let mut wave: Vec<f32> = sound.iter().map(|x| (x - mean) / spread).collect();
        wave.resize(samples, 0.0);
        // Centred frames: the edges are mirrored, as numpy's reflect padding does.
        let at = |i: isize| -> f32 {
            let n = samples as isize;
            let i = if i < 0 {
                -i
            } else if i >= n {
                2 * (n - 1) - i
            } else {
                i
            };
            wave[i as usize]
        };
        let hann: Vec<f32> = (0..WINDOW).map(|n| 0.5 - 0.5 * (std::f32::consts::TAU * n as f32 / WINDOW as f32).cos()).collect();
        let mut picture = vec![0.0f32; MELS * frames];
        let mut frame = [0.0f32; WINDOW];
        let mut power = [0.0f32; BINS];
        for t in 0..frames {
            let start = (t * HOP) as isize - (WINDOW / 2) as isize;
            for (n, sample) in frame.iter_mut().enumerate() {
                *sample = at(start + n as isize) * hann[n];
            }
            for (k, bin) in power.iter_mut().enumerate() {
                let (cos, sin) = (&self.cos[k * WINDOW..(k + 1) * WINDOW], &self.sin[k * WINDOW..(k + 1) * WINDOW]);
                let (re, im) = frame.iter().zip(cos.iter().zip(sin)).fold((0.0, 0.0), |(re, im), (x, (c, s))| (re + x * c, im - x * s));
                *bin = re * re + im * im;
            }
            for (m, filter) in self.filters.iter().enumerate() {
                let energy: f32 = filter.iter().zip(&power).map(|(f, p)| f * p).sum();
                picture[m * frames + t] = energy.max(1e-10).log10();
            }
        }
        let loudest = picture.iter().copied().fold(f32::MIN, f32::max);
        picture.iter_mut().for_each(|x| *x = (x.max(loudest - 8.0) + 4.0) / 4.0);
        picture
    }
}

/// The 80 triangular mel filters Whisper uses, on the Slaney scale and normalized to equal area, from 0 to 8 kHz.
fn mel_filters() -> Vec<[f32; BINS]> {
    let (log_step, start) = (27.0 / 6.4f64.ln(), 1000.0);
    let to_mel = |hz: f64| if hz < start { 3.0 * hz / 200.0 } else { 15.0 + (hz / start).ln() * log_step };
    let to_hz = |mel: f64| if mel < 15.0 { 200.0 * mel / 3.0 } else { start * ((mel - 15.0) / log_step).exp() };
    let top = to_mel(8000.0);
    let edges: Vec<f64> = (0..MELS + 2).map(|i| to_hz(top * i as f64 / (MELS + 1) as f64)).collect();
    (0..MELS)
        .map(|m| {
            let mut filter = [0.0f32; BINS];
            for (k, weight) in filter.iter_mut().enumerate() {
                let hz = 8000.0 * k as f64 / (BINS - 1) as f64;
                let rising = (hz - edges[m]) / (edges[m + 1] - edges[m]);
                let falling = (edges[m + 2] - hz) / (edges[m + 2] - edges[m + 1]);
                *weight = (rising.min(falling).max(0.0) * 2.0 / (edges[m + 2] - edges[m])) as f32;
            }
            filter
        })
        .collect()
}
