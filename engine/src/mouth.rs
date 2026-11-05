//! Pebble's voice: Kokoro through sherpa-onnx, spoken clause by clause while the Mind is still writing.

use std::collections::{HashMap, VecDeque};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use sherpa_onnx::{
    GenerationConfig, LinearResampler, OfflineTts, OfflineTtsConfig, OfflineTtsKokoroModelConfig, OfflineTtsModelConfig,
};
use tokio::sync::Notify;
use tokio::sync::futures::Notified;

use crate::skills::Speed;

// af_heart, the voice the Day-0 tests used.
const VOICE: i32 = 3;
// A little under Kokoro's normal pace, which people found fast; the pace skill moves it a step at a time.
const SPEED: f32 = 0.9;
const STEP: f32 = 0.1;
const SLOWEST: f32 = 0.6;
const FASTEST: f32 = 1.2;
// Measured 5 Nov with the Mind writing alongside: eight voiced the first clause in 0.31 s instead of 0.43 s, and slowed
// the Mind by 1.5%. Four had been chosen when both slowed down while Pebble spoke.
pub(crate) const THREADS: i32 = 8;
// Talked over, Pebble first drops to this volume, the way a person hesitates.
const DUCKED: f32 = 0.3;
// How much louder a call is; the curve in `louder` keeps its peaks under full scale.
const LOUD: f32 = 1.8;
// Seconds a change of volume takes, so it never clicks.
const RAMP: f32 = 0.05;
// Kokoro takes about 0.3 s for a clause however short, the same sound each time, so the short ones Pebble says again
// and again ("Hi,", "Okay,") are kept: up to this many words, and this many clauses.
pub(crate) const KEPT_WORDS: usize = 3;
const KEPT_CLAUSES: usize = 100;
// Made while nothing is waiting, so even the day's first "Hi," starts at once.
pub(crate) const OPENERS: &[&str] = &[
    "Hi,", "Hi!", "Hey,", "Okay,", "Okay.", "Sure,", "Sure.", "Whoa,", "Great,", "Alright,", "Yes,", "No,", "Well,", "Right,",
    "Oh,", "Yeah,", "Nice,", "Wow,", "Got it.", "Fair enough.", "Sure thing.",
];

/// What the voice thread turns into sound, in order: words for Kokoro, or a tone that's ready to play.
enum Sound {
    Words(String),
    /// Words said louder, to get someone's attention.
    Loud(String),
    Tone(Vec<f32>),
}

pub struct Mouth {
    words: mpsc::Sender<(u64, Sound)>,
    shared: Arc<Shared>,
    rate: u32,
}

struct Shared {
    queue: Mutex<Queue>,
    /// Clauses handed over but not yet turned into sound.
    making: AtomicUsize,
    playing: AtomicBool,
    /// Clauses from an earlier generation are dropped: a stop or a new reply moves it on.
    generation: AtomicU64,
    /// Set by a stop until the next reply, so the rest of a reply still being written isn't spoken.
    muted: AtomicBool,
    /// When the sound last stopped, in nanoseconds since `epoch`.
    quiet_at: AtomicU64,
    /// When sound last started after a silence, in nanoseconds since `epoch`; 0 for not yet.
    sound_at: AtomicU64,
    epoch: Instant,
    /// Where a copy of everything played goes, once the ears ask for it.
    tap: Mutex<Option<mpsc::Sender<Vec<f32>>>>,
    ducked: AtomicBool,
    /// Fades out and keeps its place, until it carries on or is stopped.
    paused: AtomicBool,
    /// What was said of the reply the last stop cut short, until someone asks.
    cut_off: Mutex<Option<String>>,
    hushed: Notify,
    /// How fast Kokoro speaks, as f32 bits.
    speed: AtomicU32,
    /// What's been handed to the voice thread and isn't in the queue yet, in order: a clause, or nothing for a tone. A
    /// change of pace makes these again.
    waiting: Mutex<VecDeque<Option<String>>>,
}

/// Samples at the speaker's rate waiting to be played and, since the last mark, how many were queued and played and
/// where each clause starts, so a stop knows what was actually said.
#[derive(Default)]
struct Queue {
    samples: VecDeque<f32>,
    queued: u64,
    played: u64,
    clauses: Vec<(u64, String)>,
}

impl Queue {
    fn add(&mut self, samples: Vec<f32>, clause: Option<String>) {
        if let Some(clause) = clause {
            self.clauses.push((self.queued, clause));
        }
        self.queued += samples.len() as u64;
        self.samples.extend(samples);
    }

    fn next(&mut self) -> Option<f32> {
        let sample = self.samples.pop_front()?;
        self.played += 1;
        Some(sample)
    }

    /// The clauses that had started playing.
    fn said(&self) -> String {
        self.started(usize::MAX)
    }

    /// Takes out the clauses that haven't started playing, sound and all, and returns them.
    fn unstarted(&mut self) -> Vec<String> {
        let Some(first) = self.clauses.iter().position(|(at, _)| *at >= self.played) else {
            return Vec::new();
        };
        let at = self.clauses[first].0;
        self.samples.truncate((at - self.played) as usize);
        self.queued = at;
        self.clauses.drain(first..).map(|(_, clause)| clause).collect()
    }

    /// The last `n` clauses that had started playing.
    fn started(&self, n: usize) -> String {
        let started: Vec<&str> = self.clauses.iter().filter(|(at, _)| *at < self.played).map(|(_, clause)| clause.as_str()).collect();
        started[started.len().saturating_sub(n)..].join(" ")
    }
}

impl Mouth {
    /// Opens the speakers and loads Kokoro from `models`.
    pub fn new(models: &Path) -> Result<Mouth> {
        let shared = Arc::new(Shared {
            queue: Mutex::new(Queue::default()),
            making: AtomicUsize::new(0),
            playing: AtomicBool::new(false),
            generation: AtomicU64::new(0),
            muted: AtomicBool::new(false),
            quiet_at: AtomicU64::new(0),
            sound_at: AtomicU64::new(0),
            epoch: Instant::now(),
            tap: Mutex::new(None),
            ducked: AtomicBool::new(false),
            paused: AtomicBool::new(false),
            cut_off: Mutex::new(None),
            hushed: Notify::new(),
            speed: AtomicU32::new(SPEED.to_bits()),
            waiting: Mutex::new(VecDeque::new()),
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
        let (words, clauses) = mpsc::channel::<(u64, Sound)>();
        let (loaded, ready) = mpsc::channel();
        let making = shared.clone();
        std::thread::spawn(move || {
            // Kokoro loads here, so the threads ONNX Runtime starts for it share this thread's priority.
            urgent();
            let Some(kokoro) = kokoro(&dir, "model.onnx", THREADS) else {
                loaded.send(Err(anyhow!("Kokoro didn't load from {}", dir.display()))).ok();
                return;
            };
            // The first sentence is slow while ONNX Runtime sets itself up, so it's spent on nobody.
            kokoro.generate_with_config("Hi.", &GenerationConfig { sid: VOICE, ..Default::default() }, None::<fn(&[f32], f32) -> bool>);
            let resampler = (kokoro.sample_rate() as u32 != rate)
                .then(|| LinearResampler::create(kokoro.sample_rate(), rate as i32))
                .flatten();
            let to_speaker = |samples: &[f32]| match &resampler {
                Some(resampler) => {
                    let samples = resampler.resample(samples, true);
                    resampler.reset();
                    samples
                }
                None => samples.to_vec(),
            };
            loaded.send(Ok(())).ok();
            let mut kept: HashMap<(String, u32), Vec<f32>> = HashMap::new();
            let mut make = |clause: &str, speed: u32| {
                if let Some(samples) = kept.get(&(clause.to_string(), speed)) {
                    return Some(samples.clone());
                }
                let settings = GenerationConfig { sid: VOICE, speed: f32::from_bits(speed), ..Default::default() };
                let samples = kokoro.generate_with_config(clause, &settings, None::<fn(&[f32], f32) -> bool>).map(|audio| to_speaker(audio.samples()))?;
                if clause.split_whitespace().count() <= KEPT_WORDS && kept.len() < KEPT_CLAUSES {
                    kept.insert((clause.to_string(), speed), samples.clone());
                }
                Some(samples)
            };
            let mut openers = OPENERS.iter();
            loop {
                let next = match openers.len() {
                    0 => clauses.recv().ok(),
                    _ => match clauses.recv_timeout(Duration::from_millis(20)) {
                        Ok(next) => Some(next),
                        Err(mpsc::RecvTimeoutError::Timeout) => {
                            if let Some(opener) = openers.next() {
                                make(opener, making.speed.load(Ordering::SeqCst));
                            }
                            continue;
                        }
                        Err(mpsc::RecvTimeoutError::Disconnected) => None,
                    },
                };
                let Some((generation, sound)) = next else {
                    break;
                };
                let current = || making.generation.load(Ordering::SeqCst) == generation;
                let (loud, sound) = match sound {
                    Sound::Loud(clause) => (true, Sound::Words(clause)),
                    sound => (false, sound),
                };
                let (samples, clause) = match sound {
                    _ if !current() => (None, None),
                    Sound::Loud(_) => unreachable!("taken out above"),
                    Sound::Tone(samples) => (Some(samples), None),
                    Sound::Words(clause) => (make(&clause, making.speed.load(Ordering::SeqCst)), Some(clause)),
                };
                // Under the queue's lock, so a stop can't let stale words through, and so a change of pace finds each
                // clause either queued or waiting, never both or neither.
                let mut queue = making.queue.lock().unwrap();
                if let Some(samples) = samples
                    && current()
                {
                    queue.add(if loud { louder(samples) } else { samples }, clause);
                }
                making.waiting.lock().unwrap().pop_front();
                drop(queue);
                making.making.fetch_sub(1, Ordering::SeqCst);
            }
        });
        ready.recv().context("the voice thread stopped")??;
        Ok(Mouth { words, shared, rate })
    }

    /// Speaks a clause once the ones before it are done.
    pub fn say(&self, clause: &str) {
        let clause = speakable(clause);
        if !clause.is_empty() && !self.shared.muted.load(Ordering::SeqCst) {
            self.send(Sound::Words(clause));
        }
    }

    /// Speaks a clause louder, to get someone's attention.
    pub fn say_loud(&self, clause: &str) {
        let clause = speakable(clause);
        if !clause.is_empty() && !self.shared.muted.load(Ordering::SeqCst) {
            self.send(Sound::Loud(clause));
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

    /// Tones wait their turn like words, so the soft tone after "Okay, I'll leave you to it" comes after it.
    fn play(&self, samples: Vec<f32>) {
        self.send(Sound::Tone(samples));
    }

    fn send(&self, sound: Sound) {
        // Under the lock, so the waiting list keeps the channel's order.
        let mut waiting = self.shared.waiting.lock().unwrap();
        waiting.push_back(match &sound {
            Sound::Words(clause) | Sound::Loud(clause) => Some(clause.clone()),
            Sound::Tone(_) => None,
        });
        self.shared.making.fetch_add(1, Ordering::SeqCst);
        self.words.send((self.shared.generation.load(Ordering::SeqCst), sound)).ok();
    }

    /// Speaks slower, faster or at the normal pace from now on, and makes again at the new pace whatever of the reply
    /// hasn't started playing. Returns the new speed.
    pub fn pace(&self, change: Speed) -> f32 {
        let now = f32::from_bits(self.shared.speed.load(Ordering::SeqCst));
        let speed = match change {
            Speed::Slower => now - STEP,
            Speed::Faster => now + STEP,
            Speed::Normal => SPEED,
        };
        self.set_speed(speed);
        let again: Vec<String> = {
            let mut queue = self.shared.queue.lock().unwrap();
            // What's still waiting is dropped by the voice thread when it comes to it, and made again below.
            self.shared.generation.fetch_add(1, Ordering::SeqCst);
            let waiting = self.shared.waiting.lock().unwrap();
            let mut again = queue.unstarted();
            again.extend(waiting.iter().flatten().cloned());
            again
        };
        for clause in again {
            self.send(Sound::Words(clause));
        }
        self.speed()
    }

    pub fn set_speed(&self, speed: f32) {
        // Rounded to the step, so going down and back up lands on the same speeds.
        let speed = ((speed / STEP).round() * STEP).clamp(SLOWEST, FASTEST);
        self.shared.speed.store(speed.to_bits(), Ordering::SeqCst);
    }

    pub fn speed(&self) -> f32 {
        f32::from_bits(self.shared.speed.load(Ordering::SeqCst))
    }

    /// Whether anything is being said or is about to be.
    pub fn busy(&self) -> bool {
        self.shared.making.load(Ordering::SeqCst) > 0
            || self.shared.playing.load(Ordering::SeqCst)
            || !self.shared.queue.lock().unwrap().samples.is_empty()
    }

    /// Stops talking now and drops the rest of the reply; `cut_off` then has what was said of it. With nothing to stop,
    /// or already stopped, it does nothing, so a late or second stop can't touch a reply.
    pub fn hush(&self) {
        if !self.busy() || self.shared.muted.swap(true, Ordering::SeqCst) {
            return;
        }
        let said = self.cut();
        *self.shared.cut_off.lock().unwrap() = Some(said);
        self.shared.hushed.notify_waiters();
    }

    /// What Pebble had said of the reply the last stop cut short, once.
    pub fn cut_off(&self) -> Option<String> {
        self.shared.cut_off.lock().unwrap().take()
    }

    /// Resolves at the next stop.
    pub fn hushed(&self) -> Notified<'_> {
        self.shared.hushed.notified()
    }

    /// Lowers the voice while someone may be talking over it.
    pub fn duck(&self) {
        self.shared.ducked.store(true, Ordering::SeqCst);
    }

    /// Goes quiet and keeps its place while someone talks over it.
    pub fn pause(&self) {
        self.shared.paused.store(true, Ordering::SeqCst);
    }

    /// Back to full voice from where it was, when what was said over it didn't want the turn.
    pub fn carry_on(&self) {
        self.shared.paused.store(false, Ordering::SeqCst);
        self.shared.ducked.store(false, Ordering::SeqCst);
    }

    /// Whether it's lowered its voice, and whether it's paused.
    pub fn held(&self) -> (bool, bool) {
        (self.shared.ducked.load(Ordering::SeqCst), self.shared.paused.load(Ordering::SeqCst))
    }

    /// What Pebble is saying now: the last two clauses that started playing.
    pub fn saying(&self) -> String {
        self.shared.queue.lock().unwrap().started(2)
    }


    /// Starts a new reply: whatever is left of the last one is dropped, so replies never queue up behind each other.
    pub fn mark(&self) {
        self.cut();
        self.shared.cut_off.lock().unwrap().take();
        self.shared.muted.store(false, Ordering::SeqCst);
        self.shared.sound_at.store(0, Ordering::SeqCst);
    }

    /// Drops what's queued, and returns what of it had started playing since the last mark.
    fn cut(&self) -> String {
        self.shared.generation.fetch_add(1, Ordering::SeqCst);
        self.carry_on();
        let mut queue = self.shared.queue.lock().unwrap();
        let said = queue.said();
        *queue = Queue::default();
        said
    }

    /// How long it has been quiet since Pebble last spoke; zero while it's speaking.
    pub fn quiet_for(&self) -> Duration {
        if self.busy() {
            return Duration::ZERO;
        }
        let at = self.shared.quiet_at.load(Ordering::SeqCst);
        self.shared.epoch.elapsed().saturating_sub(Duration::from_nanos(at))
    }

    /// Everything the speaker plays from now on, silence included, at `rate()`: the echo the ears take out.
    pub fn played(&self) -> mpsc::Receiver<Vec<f32>> {
        let (tap, played) = mpsc::channel();
        *self.shared.tap.lock().unwrap() = Some(tap);
        played
    }

    pub fn rate(&self) -> u32 {
        self.rate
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
    let (mut gain, step) = (1.0_f32, 1.0 / (RAMP * config.sample_rate as f32));
    let stream = device.build_output_stream(
        config,
        move |data: &mut [f32], _: &cpal::OutputCallbackInfo| {
            let tap = shared.tap.lock().unwrap().clone();
            let mut played = tap.as_ref().map(|_| Vec::with_capacity(data.len() / channels));
            let target = match (shared.ducked.load(Ordering::SeqCst), shared.paused.load(Ordering::SeqCst)) {
                (_, true) => 0.0,
                (true, false) => DUCKED,
                (false, false) => 1.0,
            };
            let mut queue = shared.queue.lock().unwrap();
            let had_sound = !queue.samples.is_empty();
            for frame in data.chunks_mut(channels) {
                gain += (target - gain).clamp(-step, step);
                // Paused, it fades out and then keeps its place.
                let sample = if gain > 0.0 { queue.next().unwrap_or(0.0) * gain } else { 0.0 };
                frame.fill(sample);
                if let Some(played) = played.as_mut() {
                    played.push(sample);
                }
            }
            drop(queue);
            if let (Some(tap), Some(played)) = (tap, played) {
                tap.send(played).ok();
            }
            let was_playing = shared.playing.swap(had_sound, Ordering::SeqCst);
            let now = shared.epoch.elapsed().as_nanos().max(1) as u64;
            if had_sound && !was_playing && shared.sound_at.load(Ordering::SeqCst) == 0 {
                shared.sound_at.store(now, Ordering::SeqCst);
            }
            if was_playing && !had_sound {
                shared.quiet_at.store(now, Ordering::SeqCst);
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

/// Asks macOS to run this thread, and the threads it starts, ahead of background work such as the simulator's.
pub fn urgent() {
    #[cfg(target_os = "macos")]
    unsafe {
        libc::pthread_set_qos_class_self_np(libc::qos_class_t::QOS_CLASS_USER_INTERACTIVE, 0);
    }
}

/// Sine notes one after another, each faded in and out so it doesn't click.
fn louder(samples: Vec<f32>) -> Vec<f32> {
    samples.into_iter().map(|sample| (sample * LOUD).tanh()).collect()
}

/// Kokoro from `dir`, on `threads` CPU threads.
pub(crate) fn kokoro(dir: &Path, model: &str, threads: i32) -> Option<OfflineTts> {
    let path = |name: &str| Some(dir.join(name).to_string_lossy().into_owned());
    OfflineTts::create(&OfflineTtsConfig {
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
            ..Default::default()
        },
        ..Default::default()
    })
}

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
    /// Whether the first clause has gone. Until it has, a clause can end sooner, so the first sound comes sooner.
    started: bool,
}

impl Clauses {
    /// Adds a piece of the reply and returns the clauses it finished.
    pub fn push(&mut self, piece: &str) -> Vec<String> {
        self.text.push_str(piece);
        let mut done = Vec::new();
        while let Some(end) = clause_end(&self.text, !self.started) {
            let clause: String = self.text.drain(..end).collect();
            if !clause.trim().is_empty() {
                done.push(clause.trim().to_string());
                self.started = true;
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
/// break, or after a comma once there are a few words to say. A lone "1." or "Dr." waits for more, but the first
/// clause can be one word ("Whoa!", "Amara,"), so the first sound comes sooner.
// Words the first clause can end before, the way a person pauses: "I can't see my surroundings | because…".
const JOINS: &[&str] = &[
    "and", "but", "because", "so", "which", "when", "while", "if", "since", "though", "although", "or", "who", "who's", "whose",
    "with", "for", "about",
];

fn clause_end(text: &str, first: bool) -> Option<usize> {
    let mut previous = None;
    for (i, c) in text.char_indices() {
        if c == '\n' && !text[..i].trim().is_empty() {
            return Some(i + 1);
        }
        if c.is_whitespace() {
            let words = text[..i].split_whitespace().count();
            match previous {
                Some('!' | '?') if words >= if first { 1 } else { 2 } => return Some(i),
                Some('.' | ';' | ':') if words >= 2 => return Some(i),
                Some(',') if words >= if first { 1 } else { 6 } => return Some(i),
                _ => {}
            }
            let rest = text[i..].trim_start();
            if first
                && words >= 4
                && let Some(next) = rest.split_whitespace().next()
                && rest.len() > next.len()
                && JOINS.contains(&next.trim_end_matches(|c: char| !c.is_alphanumeric()).to_lowercase().as_str())
            {
                return Some(i);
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
    fn a_stop_keeps_the_clauses_that_had_started() {
        let mut queue = Queue::default();
        queue.add(vec![0.1; 3], Some("First.".to_string()));
        queue.add(vec![0.1; 2], None);
        queue.add(vec![0.1; 3], Some("Second.".to_string()));
        queue.add(vec![0.1; 3], Some("Third.".to_string()));
        assert_eq!(queue.said(), "");
        for _ in 0..6 {
            queue.next();
        }
        assert_eq!(queue.said(), "First. Second.");
        assert_eq!(queue.started(1), "Second.");
        assert_eq!(queue.unstarted(), ["Third."]);
        assert_eq!((queue.samples.len(), queue.queued), (2, 8), "what's left of the second clause keeps playing");
        assert_eq!(queue.said(), "First. Second.");
    }

    #[test]
    fn speaks_each_clause_as_soon_as_it_ends() {
        let mut clauses = Clauses::default();
        assert_eq!(clauses.push("Hi! I'm Peb"), ["Hi!"]);
        assert_eq!(clauses.push("ble. First, boil the water"), ["I'm Pebble."]);
        assert!(clauses.push(" for 3.5 minutes").is_empty());
        assert_eq!(clauses.push(", then add the tea leaves and stir.\n1. Wash"), [
            "First, boil the water for 3.5 minutes,",
            "then add the tea leaves and stir.",
        ]);
        assert_eq!(clauses.push(" the egusi. "), ["1. Wash the egusi."]);
        assert_eq!(clauses.finish(), None);
    }

    #[test]
    fn starts_talking_before_a_long_sentence_is_done() {
        let mut clauses = Clauses::default();
        assert!(clauses.push("I can't see my surroundings bec").is_empty(), "\"bec\" might not be \"because\"");
        assert_eq!(clauses.push("ause I don't have a camera. And so"), [
            "I can't see my surroundings",
            "because I don't have a camera.",
        ]);
        let mut clauses = Clauses::default();
        assert_eq!(clauses.push("I will go to the red tent and wait. "), ["I will go to the red tent", "and wait."]);
        let mut clauses = Clauses::default();
        assert_eq!(clauses.push("Sure, I can do that. "), ["Sure,", "I can do that."]);
        let mut clauses = Clauses::default();
        assert_eq!(clauses.push("1. Boil the water. "), ["1. Boil the water."], "a list's number isn't a sentence");
        let mut clauses = Clauses::default();
        assert_eq!(clauses.push("That's the sign of someone who's doing something hard. "), [
            "That's the sign of someone",
            "who's doing something hard.",
        ]);
    }

    #[test]
    fn leaves_out_the_markdown() {
        assert_eq!(speakable("**Ingredients:**"), "Ingredients:");
        assert_eq!(speakable("- 1 cup of `egusi`"), "1 cup of egusi");
    }
}

#[cfg(test)]
mod speed {
    use std::path::PathBuf;

    use super::*;

    const PEBBLE: &[&str] = &["Pebble.", "Pebble?", "Pebble!", "Hey Pebble.", "Hi Pebble.", "Okay Pebble.", "Hello Pebble."];
    const STOP: &[&str] = &["Stop.", "Stop!", "Stop?", "Please stop.", "Okay, stop.", "Stop, stop.", "No, stop."];
    // Words that sound close, so the detector learns where the line is.
    const NEAR: &[&str] = &[
        "People.", "Table.", "Bubble.", "Pedal.", "Baby.", "Pepper.", "Purple.", "Pickle.", "Paddle.", "Possible.", "Top.",
        "Shop.", "Step.", "Spot.", "Stuff.", "Stomp.", "Stock.", "Stoop.", "Hop.", "Sock.", "Drop.", "Store.",
    ];
    const OTHER: &[&str] = &[
        "What's the weather like today?", "Can you tell me a joke?", "I'm going to make some tea.", "Turn the lights on, please.",
        "How was your day?", "I need to call my mum later.", "What time is it?", "Let's go to the kitchen.", "That sounds great.",
        "I don't think so.", "Remind me to buy milk tomorrow.", "Where did I leave my keys?", "Play some music for me.",
        "The meeting starts at nine.", "I'm so tired today.", "What did we talk about yesterday?", "Read me the news.",
        "Okay, sounds good.", "Yeah, I know.", "No, that's not right.", "Can you hear me?", "Wait a second.", "Hold on.",
        "Go to the red tent.", "Turn left at the door.", "Drive to the charging dock.", "How far is the garden?", "Thank you.",
        "Good morning.", "Good night.", "I'll be back in a minute.", "Let me think about it.", "What do you think?",
        "That was a long day at work.", "My sister is coming over tonight.", "We should cook rice and beans.", "Is it going to rain?",
        "I just got a message from the bank.", "Tell me something interesting.", "How do I fix this?", "Open the window.",
        "I love this song.", "Where are we going?", "Let's talk about something else.", "Can you speak a bit slower?",
        "That's a good idea.", "I'm not sure about that.", "Maybe later.", "What's the capital of Kenya?", "Who invented the radio?",
        "The football match is on tonight.", "I have a lot of emails to answer.", "We're out of bread.", "Did you sleep well?",
        "The children are playing outside.", "I'm learning to code.", "Show me the map.", "How much does it cost?",
        "It's really hot in here.", "Let's watch a film.", "My phone battery is low.", "I'm hungry.", "Call me later.",
        "Set a timer for ten minutes.", "What's on my calendar?", "I forgot my password.", "The coffee is ready.",
        "Can you help me with my homework?", "That's funny.", "I can't find it anywhere.", "Let's go for a walk.",
        "The train was late again.", "We need a new plan.", "Who's at the door?", "Put it on the table.", "I'll do it tomorrow.",
        "This is a great project.", "Tell me more about it.", "How are you feeling?", "Everything is fine.", "Be quiet for a moment.",
        "Lower the volume.", "What are you doing?", "Give me a second.", "That's enough for today.", "Let's start again.",
        "Go back to the start.", "Move a little closer.", "Look over there.", "I said hello.", "Bring me the book.",
    ];

    /// UKOO_MADE=<dir> cargo test --release -- --ignored makes_keyword_examples --nocapture: "Pebble", "stop", near
    /// misses and everyday sentences in each of Kokoro's voices, at varied pace, as 16 kHz WAVs for learn/keywords.py
    #[test]
    #[ignore]
    fn makes_keyword_examples() {
        let models = Path::new(env!("CARGO_MANIFEST_DIR")).join("../models/tts");
        let out = std::env::var("UKOO_MADE").map_or_else(|_| Path::new(env!("CARGO_MANIFEST_DIR")).join("../learn/made"), PathBuf::from);
        let kokoro = kokoro(&models.join("kokoro-multi-lang-v1_0"), "model.onnx", 8).unwrap();
        let resampler = LinearResampler::create(kokoro.sample_rate(), 16_000).unwrap();
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let started = Instant::now();
        for (folder, phrases, each) in [("pebble", PEBBLE, PEBBLE.len()), ("stop", STOP, STOP.len()), ("near", NEAR, 8), ("other", OTHER, 24)] {
            std::fs::create_dir_all(out.join(folder)).unwrap();
            let mut seconds = 0.0;
            for voice in 0..kokoro.num_speakers() {
                for i in 0..each {
                    let text = if each == phrases.len() { phrases[i] } else { phrases[next() as usize % phrases.len()] };
                    let speed = 0.8 + (next() % 41) as f32 / 100.0;
                    let settings = GenerationConfig { sid: voice, speed, ..Default::default() };
                    let audio = kokoro.generate_with_config(text, &settings, None::<fn(&[f32], f32) -> bool>).unwrap();
                    let samples = resampler.resample(audio.samples(), true);
                    resampler.reset();
                    seconds += samples.len() as f64 / 16_000.0;
                    std::fs::write(out.join(folder).join(format!("v{voice:02}-{i:02}.wav")), crate::ears::wav(&samples)).unwrap();
                }
            }
            println!("{folder}: {:.1} minutes of speech, {:.0} s in", seconds / 60.0, started.elapsed().as_secs_f64());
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
                let settings = GenerationConfig { sid: VOICE, ..Default::default() };
                let mut took = Vec::new();
                for clause in ["Hi.", "Hi, I'm Pebble!", "I can drive to known places and turn on the spot.", "Hi, I'm Pebble!"] {
                    let start = Instant::now();
                    let audio = kokoro.generate_with_config(clause, &settings, None::<fn(&[f32], f32) -> bool>).unwrap();
                    took.push(format!("{:.2}s for {:.1}s", start.elapsed().as_secs_f64(), audio.samples().len() as f64 / audio.sample_rate() as f64));
                }
                println!("{model} {threads} threads: {}", took.join(" | "));
            }
        }
    }
}
