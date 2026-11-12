//! Pebble's voice: Kokoro through sherpa-onnx, spoken clause by clause while the Mind is still writing.

use std::collections::{HashMap, VecDeque};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, TryLockError, mpsc};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use sherpa_onnx::{
    GenerationConfig, LinearResampler, OfflineTts, OfflineTtsConfig, OfflineTtsKokoroModelConfig, OfflineTtsModelConfig,
};
use tokio::sync::Notify;
use tokio::sync::futures::Notified;

use crate::talk::flourish::Flourish;
use crate::audio::melody::{CALM, Ending};
use crate::mind::skills::Speed;
use crate::audio::sounds;

// af_heart, the voice the Day-0 tests used; `melody` sings it lower and calmer, so it's neither a man nor a woman.
const VOICE: i32 = 3;
// A little under Kokoro's normal pace, which people found fast; the pace skill moves it a step at a time.
const SPEED: f32 = 0.9;
const STEP: f32 = 0.1;
const SLOWEST: f32 = 0.6;
const FASTEST: f32 = 1.2;
// Four, though eight voiced the first clause in 0.31 s instead of 0.43 s in a test: on the first live run with eight
// (5 Nov), started beside Docker, the Mac froze, and eight had slowed both voice and Mind while Pebble spoke before.
pub(crate) const THREADS: i32 = 4;
// Talked over, Pebble first drops to this volume, the way a person hesitates.
const DUCKED: f32 = 0.3;
// How much louder a call is; the curve in `louder` keeps its peaks under full scale.
const LOUD: f32 = 1.8;
// Seconds a change of volume takes, so it never clicks.
const RAMP: f32 = 0.05;
// Samples queued under one hold of the sound's lock, so the speaker never finds it held for long.
const PIECE: usize = 4096;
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
    /// Sound waiting to be played. The speaker only ever tries this lock, so a busy lock costs it a moment of silence,
    /// never a stall of the Mac's audio.
    audio: Mutex<VecDeque<f32>>,
    /// What was queued since the last mark, and where each clause starts; the speaker never touches it.
    marks: Mutex<Marks>,
    /// Samples waiting in `audio`, and samples played since the last mark, read without its lock.
    unplayed: AtomicUsize,
    played: AtomicU64,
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
    tap: OnceLock<mpsc::SyncSender<Vec<f32>>>,
    ducked: AtomicBool,
    /// Fades out and keeps its place, until it carries on or is stopped.
    paused: AtomicBool,
    /// What was said of the reply the last stop cut short, until someone asks.
    cut_off: Mutex<Option<String>>,
    hushed: Notify,
    /// How fast Kokoro speaks, as f32 bits.
    speed: AtomicU32,
    /// What's been handed to the voice thread and isn't queued yet, in order: a clause, or nothing for a tone. A
    /// change of pace makes these again.
    waiting: Mutex<VecDeque<Option<String>>>,
    /// Times the speaker's next piece came later than the last one ended (the Mac was too busy), and times it played
    /// silence because the sound's lock was held.
    late: AtomicU64,
    skipped: AtomicU64,
}

impl Shared {
    fn new() -> Self {
        Self {
            audio: Mutex::new(VecDeque::new()),
            marks: Mutex::new(Marks::default()),
            unplayed: AtomicUsize::new(0),
            played: AtomicU64::new(0),
            making: AtomicUsize::new(0),
            playing: AtomicBool::new(false),
            generation: AtomicU64::new(0),
            muted: AtomicBool::new(false),
            quiet_at: AtomicU64::new(0),
            sound_at: AtomicU64::new(0),
            epoch: Instant::now(),
            tap: OnceLock::new(),
            ducked: AtomicBool::new(false),
            paused: AtomicBool::new(false),
            cut_off: Mutex::new(None),
            hushed: Notify::new(),
            speed: AtomicU32::new(SPEED.to_bits()),
            waiting: Mutex::new(VecDeque::new()),
            late: AtomicU64::new(0),
            skipped: AtomicU64::new(0),
        }
    }
}

/// Since the last mark: how many samples were queued, and where each clause starts in them, so a stop knows what was
/// actually said.
#[derive(Default)]
struct Marks {
    queued: u64,
    clauses: Vec<(u64, String)>,
}

impl Marks {
    fn add(&mut self, length: usize, clause: Option<String>) {
        if let Some(clause) = clause {
            self.clauses.push((self.queued, clause));
        }
        self.queued += length as u64;
    }

    /// The clauses that had started once `played` samples had.
    fn said(&self, played: u64) -> String {
        self.started(usize::MAX, played)
    }

    /// The last `n` of them.
    fn started(&self, n: usize, played: u64) -> String {
        let started: Vec<&str> = self.clauses.iter().filter(|(at, _)| *at < played).map(|(_, clause)| clause.as_str()).collect();
        started[started.len().saturating_sub(n)..].join(" ")
    }

    /// Takes out the clauses that hadn't started once `played` samples had: where the first began, and them.
    fn unstarted(&mut self, played: u64) -> Option<(u64, Vec<String>)> {
        let first = self.clauses.iter().position(|(at, _)| *at >= played)?;
        let at = self.clauses[first].0;
        self.queued = at;
        Some((at, self.clauses.drain(first..).map(|(_, clause)| clause).collect()))
    }
}

/// Queues a clause's sound behind what's waiting, a piece at a time.
fn queue(shared: &Shared, marks: &mut Marks, samples: &[f32], clause: Option<String>) {
    marks.add(samples.len(), clause);
    for piece in samples.chunks(PIECE) {
        let mut audio = shared.audio.lock().unwrap();
        audio.extend(piece);
        shared.unplayed.fetch_add(piece.len(), Ordering::SeqCst);
    }
}

impl Mouth {
    /// Opens the speakers and loads Kokoro from `models`.
    pub fn new(models: &Path) -> Result<Mouth> {
        let shared = Arc::new(Shared::new());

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
        // Half a minute of speech, so queuing a clause rarely has to grow it while the speaker waits.
        shared.audio.lock().unwrap().reserve(rate as usize * 30);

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
                let samples = kokoro
                    .generate_with_config(&for_kokoro(clause), &settings, None::<fn(&[f32], f32) -> bool>)
                    .map(|audio| to_speaker(&CALM.apply(audio.samples(), kokoro.sample_rate() as u32, Ending::of(clause))))?;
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
                // Under the marks' lock, so a stop can't let stale words through, and so a change of pace finds each
                // clause either queued or waiting, never both or neither.
                let mut marks = making.marks.lock().unwrap();
                if let Some(samples) = samples
                    && current()
                {
                    queue(&making, &mut marks, &if loud { louder(samples) } else { samples }, clause);
                }
                making.waiting.lock().unwrap().pop_front();
                drop(marks);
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
        self.play(sounds::beep(self.rate));
    }

    /// The soft falling tone for "I've stopped listening".
    pub fn soft_tone(&self) {
        self.play(sounds::soft_tone(self.rate));
    }

    /// A laugh or a sigh, in its turn with the words; not after a stop.
    pub fn flourish(&self, flourish: Flourish) {
        if !self.shared.muted.load(Ordering::SeqCst) {
            self.play(match flourish {
                Flourish::Laugh => sounds::laugh(self.rate),
                Flourish::Sigh => sounds::sigh(self.rate),
            });
        }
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
            let mut marks = self.shared.marks.lock().unwrap();
            // What's still waiting is dropped by the voice thread when it comes to it, and made again below.
            self.shared.generation.fetch_add(1, Ordering::SeqCst);
            let waiting = self.shared.waiting.lock().unwrap();
            let mut audio = self.shared.audio.lock().unwrap();
            let played = self.shared.played.load(Ordering::SeqCst);
            let mut again = match marks.unstarted(played) {
                Some((at, unstarted)) => {
                    audio.truncate((at - played) as usize);
                    self.shared.unplayed.store(audio.len(), Ordering::SeqCst);
                    unstarted
                }
                None => Vec::new(),
            };
            drop(audio);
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
            || self.shared.unplayed.load(Ordering::SeqCst) > 0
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
        self.shared.marks.lock().unwrap().started(2, self.shared.played.load(Ordering::SeqCst))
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
        let mut marks = self.shared.marks.lock().unwrap();
        let mut audio = self.shared.audio.lock().unwrap();
        let said = marks.said(self.shared.played.load(Ordering::SeqCst));
        *marks = Marks::default();
        audio.clear();
        self.shared.unplayed.store(0, Ordering::SeqCst);
        self.shared.played.store(0, Ordering::SeqCst);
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

    /// Everything the speaker plays from now on, silence included, at `rate()`: the echo the ears take out. Taken once.
    pub fn played(&self) -> mpsc::Receiver<Vec<f32>> {
        // Bounded, so nothing piles up if the ears stop taking it; they take it every 10 ms.
        let (tap, played) = mpsc::sync_channel(128);
        self.shared.tap.set(tap).expect("the speaker's copy goes to one taker, the ears");
        played
    }

    /// Gaps a listener might have heard: times the speaker's next piece came late, and times it played silence because
    /// the sound's lock was held.
    pub fn gaps(&self) -> (u64, u64) {
        (self.shared.late.load(Ordering::Relaxed), self.shared.skipped.load(Ordering::Relaxed))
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
    let rate = config.sample_rate;
    let (mut gain, step) = (1.0_f32, 1.0 / (RAMP * rate as f32));
    let mut last: Option<(cpal::StreamInstant, usize)> = None;
    let stream = device.build_output_stream(
        config,
        move |data: &mut [f32], info: &cpal::OutputCallbackInfo| {
            let (at, frames) = (info.timestamp().playback, data.len() / channels);
            // A piece due later than the last one's length after it means silence in between.
            if let Some((before, length)) = last
                && at.duration_since(before) > Duration::from_secs_f64(length as f64 / rate as f64) + Duration::from_millis(5)
            {
                shared.late.fetch_add(1, Ordering::Relaxed);
            }
            last = Some((at, frames));
            let tap = shared.tap.get();
            let mut played = tap.map(|_| Vec::with_capacity(frames));
            let target = match (shared.ducked.load(Ordering::SeqCst), shared.paused.load(Ordering::SeqCst)) {
                (_, true) => 0.0,
                (true, false) => DUCKED,
                (false, false) => 1.0,
            };
            let mut audio = match shared.audio.try_lock() {
                Ok(audio) => Some(audio),
                Err(TryLockError::Poisoned(poisoned)) => Some(poisoned.into_inner()),
                Err(TryLockError::WouldBlock) => {
                    shared.skipped.fetch_add(1, Ordering::Relaxed);
                    None
                }
            };
            let had_sound = audio.as_ref().map(|audio| !audio.is_empty());
            let mut taken = 0;
            for frame in data.chunks_mut(channels) {
                gain += (target - gain).clamp(-step, step);
                // Paused, it fades out and then keeps its place.
                let next = if gain > 0.0 { audio.as_mut().and_then(|audio| audio.pop_front()) } else { None };
                taken += usize::from(next.is_some());
                let sample = next.unwrap_or(0.0) * gain;
                frame.fill(sample);
                if let Some(played) = played.as_mut() {
                    played.push(sample);
                }
            }
            if taken > 0 {
                shared.unplayed.fetch_sub(taken, Ordering::SeqCst);
                shared.played.fetch_add(taken as u64, Ordering::SeqCst);
            }
            drop(audio);
            if let (Some(tap), Some(played)) = (tap, played) {
                tap.try_send(played).ok();
            }
            // A piece played as silence for a held lock says nothing about whether there's sound.
            let Some(had_sound) = had_sound else { return };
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

/// Louder, with the peaks rounded off under full scale.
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

/// The words without the marks Markdown adds, which Kokoro would otherwise read out.
fn speakable(clause: &str) -> String {
    let words: String = clause
        .chars()
        .map(|c| if matches!(c, '*' | '#' | '`' | '_' | '|' | '>' | '[' | ']') { ' ' } else { c })
        .collect();
    let words = words.trim_start().trim_start_matches(['-', '•']).trim();
    words.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Kokoro reads English through espeak-ng, which says "Ukoo" as YOO-koo; "Oo-koh" is the nearest it gets to oo-KOH.
fn for_kokoro(clause: &str) -> String {
    clause.replace("Ukoo", "Oo-koh")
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
        let mut marks = Marks::default();
        marks.add(3, Some("First.".to_string()));
        marks.add(2, None);
        marks.add(3, Some("Second.".to_string()));
        marks.add(3, Some("Third.".to_string()));
        assert_eq!(marks.said(0), "");
        assert_eq!(marks.said(6), "First. Second.");
        assert_eq!(marks.started(1, 6), "Second.");
        assert_eq!(marks.unstarted(6), Some((8, vec!["Third.".to_string()])), "what's left of the second keeps playing");
        assert_eq!((marks.queued, marks.said(6).as_str()), (8, "First. Second."));
        assert_eq!(marks.unstarted(8), None);
    }

    #[test]
    fn queues_a_long_clause_a_piece_at_a_time() {
        let shared = Shared::new();
        let mut marks = Marks::default();
        queue(&shared, &mut marks, &vec![0.1; PIECE * 2 + 5], Some("A long one.".to_string()));
        assert_eq!(shared.audio.lock().unwrap().len(), PIECE * 2 + 5);
        assert_eq!(shared.unplayed.load(Ordering::SeqCst), PIECE * 2 + 5, "busy() sees it without the lock");
        assert_eq!((marks.queued, marks.clauses[0].0), ((PIECE * 2 + 5) as u64, 0));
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

    #[test]
    fn says_ukoo_as_oo_koh() {
        assert_eq!(for_kokoro("I run on Ukoo OS. Ukoo's robots."), "I run on Oo-koh OS. Oo-koh's robots.");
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
                    std::fs::write(out.join(folder).join(format!("v{voice:02}-{i:02}.wav")), crate::audio::ears::wav(&samples)).unwrap();
                }
            }
            println!("{folder}: {:.1} minutes of speech, {:.0} s in", seconds / 60.0, started.elapsed().as_secs_f64());
        }
    }

    /// UKOO_MADE=<dir> cargo test --release -- --ignored says_a_sample --nocapture: a few lines in Pebble's voice, clause
    /// by clause as it speaks them, as pebble.wav (16 kHz), to hear a change to the voice without starting Pebble
    #[test]
    #[ignore]
    fn says_a_sample() {
        let models = Path::new(env!("CARGO_MANIFEST_DIR")).join("../models/tts");
        let out = std::env::var("UKOO_MADE").map_or_else(|_| Path::new(env!("CARGO_MANIFEST_DIR")).join("../learn/made"), PathBuf::from);
        let kokoro = kokoro(&models.join("kokoro-multi-lang-v1_0"), "model.onnx", THREADS).unwrap();
        let resampler = LinearResampler::create(kokoro.sample_rate(), 16_000).unwrap();
        let settings = GenerationConfig { sid: VOICE, speed: SPEED, ..Default::default() };
        let mut said = Vec::new();
        for clause in ["Hi,", "I'm Pebble.", "I run on Ukoo OS.", "Skipping the gym is how it starts,", "so go for ten minutes, then decide.", "Did you sleep well?"] {
            let audio = kokoro.generate_with_config(&for_kokoro(clause), &settings, None::<fn(&[f32], f32) -> bool>).unwrap();
            said.extend(resampler.resample(&CALM.apply(audio.samples(), kokoro.sample_rate() as u32, Ending::of(clause)), true));
            resampler.reset();
        }
        std::fs::create_dir_all(&out).unwrap();
        std::fs::write(out.join("pebble.wav"), crate::audio::ears::wav(&said)).unwrap();
        println!("{:.1} s of speech in {}", said.len() as f64 / 16_000.0, out.join("pebble.wav").display());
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
                    let made = start.elapsed();
                    CALM.apply(audio.samples(), audio.sample_rate() as u32, Ending::of(clause));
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
