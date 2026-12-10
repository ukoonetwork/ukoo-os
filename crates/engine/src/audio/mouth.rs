//! Fren's voice: Kokoro (`audio/kokoro.rs`), spoken clause by clause while the Mind is still writing.

use std::collections::{HashMap, VecDeque};
use std::ops::Range;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicI8, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, TryLockError, mpsc};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use sherpa_onnx::LinearResampler;
use tokio::sync::Notify;
use tokio::sync::futures::Notified;
use ukoo_core::flourish::Flourish;
use ukoo_core::skills::Speed;
use ukoo_core::words;

use crate::audio::clauses::{at_dashes, dash_ends, speakable};
use crate::audio::kokoro::{self, Kokoro};
use crate::audio::sounds;
use crate::audio::voices::{Voice, starts_at, voiced};

// Kokoro's pace at each step from normal, -3 to 3; normal, 0.9, is a little under Kokoro's own, which people found
// fast. Measured on three lines, each step changes how long they take by about 10 to 20%, where Kokoro's own
// 0.1 steps above 0.9 changed it by 4 to 7%: a step faster sounded like none.
const PACES: [f32; 7] = [0.6, 0.7, 0.8, 0.9, 1.15, 1.3, 1.4];
pub(crate) const STEPS: i8 = 3;
// Four: more are faster on an idle Mac, but slower once other apps keep its cores busy.
pub(crate) const THREADS: i32 = 4;
// Talked over, Fren first drops to this volume, the way a person hesitates.
const DUCKED: f32 = 0.3;
// How much louder a call is; the curve in `louder` keeps its peaks under full scale.
const LOUD: f32 = 1.8;
// Seconds a change of volume takes, so it never clicks.
const RAMP: f32 = 0.05;
// Samples queued under one hold of the sound's lock, so the speaker never finds it held for long.
const PIECE: usize = 4096;
// Kokoro takes about 0.3 s for a clause however short, the same sound each time, so the short ones Fren says again
// and again ("Hi,", "Okay,") are kept: up to this many words, and this many clauses.
pub(crate) const KEPT_WORDS: usize = 3;
const KEPT_CLAUSES: usize = 100;
// Made while nothing is waiting, so even the day's first "Hi," starts at once.
pub(crate) const OPENERS: &[&str] = &[
    "Hi,",
    "Hi!",
    "Hey,",
    "Okay,",
    "Okay.",
    "Sure,",
    "Sure.",
    "Whoa,",
    "Great,",
    "Alright,",
    "Yes,",
    "No,",
    "Well,",
    "Right,",
    "Oh,",
    "Yeah,",
    "Nice,",
    "Wow,",
    "Got it.",
    "Fair enough.",
    "Sure thing.",
];

/// Where the face page shows what a sound says: which of its replies, and the character (Unicode code point) of that
/// reply its words end at, so the page can light them as they're said.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shown {
    pub reply: u64,
    pub upto: usize,
}

/// A clause for the voice, and where the page shows it, if it does.
type Words = (String, Option<Shown>);

/// A sound of a reply the page shows has started: how far its words go there, and how long its voice lasts.
#[derive(Debug, PartialEq, Eq)]
pub struct Reading {
    pub shown: Shown,
    pub ms: u64,
}

/// What the voice thread turns into sound, in order: words for Kokoro, or a tone that's ready to play.
enum Sound {
    Words(String, Option<Shown>),
    /// Words said louder, to get someone's attention.
    Loud(String, Option<Shown>),
    Tone(Vec<f32>, Option<Shown>),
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
    stopped: AtomicBool,
    /// Muted, nothing at all is played, tones included, until it's unmuted.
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
    /// How fast it speaks, in steps from the normal pace.
    pace: AtomicI8,
    voice: Mutex<Voice>,
    /// Words taught how they're said, and how: it reads Zuri as "zoo-ree".
    said: Mutex<Vec<(String, String)>>,
    /// How loud it plays, 0 to 1, as f32 bits.
    volume: AtomicU32,
    /// What's been handed to the voice thread and isn't queued yet, in order: a clause and where the page shows it, or
    /// nothing for a tone. A change of pace or voice makes these again.
    waiting: Mutex<VecDeque<Option<Words>>>,
    /// Times the speaker's next piece came later than the last one ended (the Mac was too busy), and times it played
    /// silence because the sound's lock was held.
    late: AtomicU64,
    skipped: AtomicU64,
}

impl Shared {
    fn new(voice: Voice) -> Self {
        Self {
            audio: Mutex::new(VecDeque::new()),
            marks: Mutex::new(Marks::default()),
            unplayed: AtomicUsize::new(0),
            played: AtomicU64::new(0),
            making: AtomicUsize::new(0),
            playing: AtomicBool::new(false),
            generation: AtomicU64::new(0),
            stopped: AtomicBool::new(false),
            muted: AtomicBool::new(false),
            quiet_at: AtomicU64::new(0),
            sound_at: AtomicU64::new(0),
            epoch: Instant::now(),
            tap: OnceLock::new(),
            ducked: AtomicBool::new(false),
            paused: AtomicBool::new(false),
            cut_off: Mutex::new(None),
            hushed: Notify::new(),
            pace: AtomicI8::new(0),
            voice: Mutex::new(voice),
            said: Mutex::new(Vec::new()),
            volume: AtomicU32::new(1.0_f32.to_bits()),
            waiting: Mutex::new(VecDeque::new()),
            late: AtomicU64::new(0),
            skipped: AtomicU64::new(0),
        }
    }
}

/// Since the last mark: how many samples were queued, and where each clause starts in them, so a stop knows what was
/// actually said; and where the voice of each sound the page shows starts, so the page lights its words in time.
#[derive(Default)]
struct Marks {
    queued: u64,
    clauses: Vec<(u64, String, Option<Shown>)>,
    lit: Vec<Lit>,
    /// How many of `lit` have been read out to the page.
    told: usize,
}

/// A sound the page shows: where it starts, where its voice starts and how long that lasts, in samples.
struct Lit {
    from: u64,
    at: u64,
    length: u64,
    shown: Shown,
}

impl Marks {
    /// Queues a sound of `length` samples: a clause's, or a tone's when there's none. `voice` is where in it the voice is.
    fn add(&mut self, length: usize, clause: Option<String>, shown: Option<Shown>, voice: Range<usize>) {
        if let Some(shown) = shown {
            let at = self.queued + voice.start as u64;
            self.lit.push(Lit { from: self.queued, at, length: voice.len() as u64, shown });
        }
        if let Some(clause) = clause {
            self.clauses.push((self.queued, clause, shown));
        }
        self.queued += length as u64;
    }

    /// The newest sound the page shows whose voice had started once `played` samples had, and that the page hasn't been
    /// told of: the ones before it are said already.
    fn reading(&mut self, played: u64) -> Option<&Lit> {
        let started = self.lit.iter().rposition(|lit| lit.at <= played).filter(|&last| last >= self.told)?;
        self.told = started + 1;
        self.lit.get(started)
    }

    /// The clauses that had started once `played` samples had.
    fn said(&self, played: u64) -> String {
        self.started(usize::MAX, played)
    }

    /// The last `n` of them.
    fn started(&self, n: usize, played: u64) -> String {
        let started: Vec<&str> = self.clauses.iter().filter(|(at, ..)| *at < played).map(|(_, clause, _)| clause.as_str()).collect();
        started[started.len().saturating_sub(n)..].join(" ")
    }

    /// Takes out the clauses that hadn't started once `played` samples had: where the first began, and them.
    fn unstarted(&mut self, played: u64) -> Option<(u64, Vec<Words>)> {
        let first = self.clauses.iter().position(|(at, ..)| *at >= played)?;
        let at = self.clauses[first].0;
        self.queued = at;
        self.lit.retain(|lit| lit.from < at);
        self.told = self.told.min(self.lit.len());
        Some((at, self.clauses.drain(first..).map(|(_, clause, shown)| (clause, shown)).collect()))
    }
}

/// Queues a sound behind what's waiting, a piece at a time: a clause's, or a tone's when there's none.
/// How long the speaker sat silent while a clause was made: what was left to play ran out before it was ready. Only a
/// clause that followed sound counts; the first one's wait is the reply's own.
fn ran_dry(left: usize, rate: u32, took: Duration) -> Option<Duration> {
    let playing = Duration::from_secs_f64(left as f64 / f64::from(rate));
    (left > 0 && took > playing + Duration::from_millis(100)).then(|| took - playing)
}

fn queue(shared: &Shared, marks: &mut Marks, samples: &[f32], clause: Option<String>, shown: Option<Shown>) {
    marks.add(samples.len(), clause, shown, voiced(samples));
    for piece in samples.chunks(PIECE) {
        let mut audio = shared.audio.lock().unwrap();
        audio.extend(piece);
        shared.unplayed.fetch_add(piece.len(), Ordering::SeqCst);
    }
}

impl Mouth {
    /// Opens the speakers and loads Kokoro from `models`, to speak in `voice`.
    pub fn new(models: &Path, voice: Voice) -> Result<Mouth> {
        let shared = Arc::new(Shared::new(voice));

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

        let models = models.to_path_buf();
        let (words, clauses) = mpsc::channel::<(u64, Sound)>();
        let (loaded, ready) = mpsc::channel();
        let making = shared.clone();
        std::thread::spawn(move || {
            // Kokoro loads here, so the threads ONNX Runtime starts for it share this thread's priority.
            urgent();
            let mut kokoro = match Kokoro::load(&models, "model.onnx", THREADS as usize) {
                Ok(kokoro) => kokoro,
                Err(e) => {
                    loaded.send(Err(e.context(format!("Kokoro didn't load from {}", models.display())))).ok();
                    return;
                }
            };
            // The first sentence is slow while ONNX Runtime sets itself up, so it's spent on nobody.
            kokoro.speak("Hi.", voice.speaker(), 1.0).ok();
            let resampler = (kokoro::RATE != rate).then(|| LinearResampler::create(kokoro::RATE as i32, rate as i32)).flatten();
            let to_speaker = |samples: &[f32]| match &resampler {
                Some(resampler) => {
                    let samples = resampler.resample(samples, true);
                    resampler.reset();
                    samples
                }
                None => samples.to_vec(),
            };
            loaded.send(Ok(())).ok();
            let mut kept: HashMap<(String, i8, Voice), Vec<f32>> = HashMap::new();
            let mut make = |clause: &str, pace: i8| {
                let voice = *making.voice.lock().unwrap();
                // Kept by the words as said, so one taught how it's said since isn't played the old way.
                let said = words::said_as(clause, &making.said.lock().unwrap());
                if let Some(samples) = kept.get(&(said.clone(), pace, voice)) {
                    return Some(samples.clone());
                }
                let samples = kokoro
                    .speak(&said, voice.speaker(), speed_at(pace))
                    .ok()
                    .map(|samples| to_speaker(&voice.says(&samples, kokoro::RATE, clause)))?;
                if clause.split_whitespace().count() <= KEPT_WORDS && kept.len() < KEPT_CLAUSES {
                    kept.insert((said, pace, voice), samples.clone());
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
                                make(opener, making.pace.load(Ordering::SeqCst));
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
                    Sound::Loud(clause, shown) => (true, Sound::Words(clause, shown)),
                    sound => (false, sound),
                };
                let (samples, clause, shown) = match sound {
                    _ if !current() => (None, None, None),
                    Sound::Loud(..) => unreachable!("taken out above"),
                    Sound::Tone(samples, shown) => (Some(samples), None, shown),
                    Sound::Words(clause, shown) => {
                        let (started, left) = (Instant::now(), making.unplayed.load(Ordering::SeqCst));
                        let made = make(&clause, making.pace.load(Ordering::SeqCst));
                        if let Some(gap) = ran_dry(left, rate, started.elapsed()) {
                            // To the log, for support: never the words, only how long the speaker waited.
                            eprintln!(
                                "voice ran dry: the speaker waited {} ms for a {}-word clause",
                                gap.as_millis(),
                                clause.split_whitespace().count()
                            );
                        }
                        (made, Some(clause), shown)
                    }
                };
                // Under the marks' lock, so a stop can't let stale words through, and so a change of pace or voice finds each
                // clause either queued or waiting, never both or neither.
                let mut marks = making.marks.lock().unwrap();
                if let Some(mut samples) = samples
                    && current()
                {
                    // With nothing left to play, the silence a clause starts with would only delay it.
                    if clause.is_some() && making.unplayed.load(Ordering::SeqCst) == 0 {
                        let from = starts_at(&samples, rate);
                        samples.drain(..from);
                    }
                    queue(&making, &mut marks, &if loud { louder(samples) } else { samples }, clause, shown);
                }
                making.waiting.lock().unwrap().pop_front();
                drop(marks);
                making.making.fetch_sub(1, Ordering::SeqCst);
            }
        });
        ready.recv().context("the voice thread stopped")??;
        Ok(Mouth { words, shared, rate })
    }

    /// From now on says each word as taught: `words` holds each, and how it's said.
    pub fn say_as(&self, words: Vec<(String, String)>) {
        *self.shared.said.lock().unwrap() = words;
    }

    /// Speaks a clause once the ones before it are done.
    pub fn say(&self, clause: &str) {
        self.speak(clause, false, None);
    }

    /// Speaks a clause the face page shows, as `shown` says where, so the page lights its words as they're said; `loud`
    /// to get someone's attention.
    pub fn say_shown(&self, clause: &str, shown: Shown, loud: bool) {
        self.speak(clause, loud, Some(shown));
    }

    /// A clause's words, with a pause and a bip where a dash parts them; like a laugh, a change of pace leaves them out.
    fn speak(&self, clause: &str, loud: bool, shown: Option<Shown>) {
        if self.shared.stopped.load(Ordering::SeqCst) {
            return;
        }
        let ends = shown.map(|shown| dash_ends(clause, shown.upto)).unwrap_or_default();
        let clause = speakable(clause);
        for (n, words) in at_dashes(&clause).into_iter().enumerate() {
            if n > 0 {
                self.play(sounds::dash(self.rate));
            }
            let (words, shown) =
                (words.to_string(), shown.map(|shown| Shown { upto: ends.get(n).copied().unwrap_or(shown.upto), ..shown }));
            self.send(if loud { Sound::Loud(words, shown) } else { Sound::Words(words, shown) });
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

    /// The alarm before a reminder's line.
    pub fn alarm(&self) {
        self.play(sounds::alarm(self.rate));
    }

    /// A laugh or a sigh, in its turn with the words; not after a stop. `shown` is where the page shows it.
    pub fn flourish(&self, flourish: Flourish, shown: Option<Shown>) {
        if !self.shared.stopped.load(Ordering::SeqCst) {
            let sound = match flourish {
                Flourish::Laugh => sounds::laugh(self.rate),
                Flourish::Sigh => sounds::sigh(self.rate),
            };
            self.send(Sound::Tone(sound, shown));
        }
    }

    /// Tones wait their turn like words, so the soft tone after "Okay, I'll leave you to it" comes after it.
    fn play(&self, samples: Vec<f32>) {
        self.send(Sound::Tone(samples, None));
    }

    fn send(&self, sound: Sound) {
        if self.shared.muted.load(Ordering::SeqCst) {
            return;
        }
        // Under the lock, so the waiting list keeps the channel's order.
        let mut waiting = self.shared.waiting.lock().unwrap();
        waiting.push_back(match &sound {
            Sound::Words(clause, shown) | Sound::Loud(clause, shown) => Some((clause.clone(), *shown)),
            Sound::Tone(..) => None,
        });
        self.shared.making.fetch_add(1, Ordering::SeqCst);
        self.words.send((self.shared.generation.load(Ordering::SeqCst), sound)).ok();
    }

    /// Speaks a step slower, a step faster or at the normal pace from now on, as `pace_to` does. Returns the new pace.
    pub fn change_pace(&self, change: Speed) -> i8 {
        let now = self.pace();
        self.pace_to(match change {
            Speed::Slower => now - 1,
            Speed::Faster => now + 1,
            Speed::Normal => 0,
        })
    }

    /// Speaks `pace` steps from the normal pace from now on, and makes again at the new pace whatever of the reply
    /// hasn't started playing. Returns the pace, kept in range.
    pub fn pace_to(&self, pace: i8) -> i8 {
        self.shared.pace.store(pace.clamp(-STEPS, STEPS), Ordering::SeqCst);
        self.make_again();
        self.pace()
    }

    /// Speaks in `voice` from now on, and makes again in it whatever of the reply hasn't started playing.
    pub fn voice_to(&self, voice: Voice) {
        let was = std::mem::replace(&mut *self.shared.voice.lock().unwrap(), voice);
        if was != voice {
            self.make_again();
        }
    }

    pub fn voice(&self) -> Voice {
        *self.shared.voice.lock().unwrap()
    }

    /// Hands the voice thread again what of the reply hasn't started playing, so it's made at the pace and in the voice
    /// set now.
    fn make_again(&self) {
        let again: Vec<Words> = {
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
        for (clause, shown) in again {
            self.send(Sound::Words(clause, shown));
        }
    }

    /// How fast it speaks, in steps from the normal pace.
    pub fn pace(&self) -> i8 {
        self.shared.pace.load(Ordering::SeqCst)
    }

    /// Plays at `volume` of its full sound from now on, 0 to 1, ramped so it never clicks.
    pub fn set_volume(&self, volume: f32) {
        self.shared.volume.store(volume.clamp(0.0, 1.0).to_bits(), Ordering::SeqCst);
    }

    pub fn volume(&self) -> f32 {
        f32::from_bits(self.shared.volume.load(Ordering::SeqCst))
    }

    /// How long what's queued takes to play, and how many clauses are still being made: a reading hands over its next
    /// piece as this runs low.
    pub fn queued(&self) -> (Duration, usize) {
        let unplayed = self.shared.unplayed.load(Ordering::SeqCst) as u64;
        (Duration::from_millis(unplayed * 1000 / u64::from(self.rate)), self.shared.making.load(Ordering::SeqCst))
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
        if !self.busy() || self.shared.stopped.swap(true, Ordering::SeqCst) {
            return;
        }
        let said = self.cut();
        *self.shared.cut_off.lock().unwrap() = Some(said);
        self.shared.hushed.notify_waiters();
    }

    /// What Fren had said of the reply the last stop cut short, once.
    pub fn cut_off(&self) -> Option<String> {
        self.shared.cut_off.lock().unwrap().take()
    }

    /// Stopped since the reply began: what it's given now isn't said.
    pub fn stopped(&self) -> bool {
        self.shared.stopped.load(Ordering::SeqCst)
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

    /// What Fren is saying now: the last two clauses that started playing.
    pub fn saying(&self) -> String {
        self.shared.marks.lock().unwrap().started(2, self.shared.played.load(Ordering::SeqCst))
    }

    /// A sound of a reply the page shows whose voice has started since this was last asked, once.
    pub fn reading(&self) -> Option<Reading> {
        let mut marks = self.shared.marks.lock().unwrap();
        let lit = marks.reading(self.shared.played.load(Ordering::SeqCst))?;
        Some(Reading { shown: lit.shown, ms: lit.length * 1000 / u64::from(self.rate) })
    }

    /// Starts a new reply: whatever is left of the last one is dropped, so replies never queue up behind each other.
    pub fn mark(&self) {
        self.cut();
        self.shared.cut_off.lock().unwrap().take();
        self.shared.stopped.store(false, Ordering::SeqCst);
        self.shared.sound_at.store(0, Ordering::SeqCst);
    }

    /// Muted, it says and plays nothing until unmuted, and what's queued stops now.
    pub fn mute(&self, on: bool) {
        self.shared.muted.store(on, Ordering::SeqCst);
        if on {
            self.cut();
        }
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

    /// How long it has been quiet since Fren last spoke; zero while it's speaking.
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
            let (ducked, paused) = (shared.ducked.load(Ordering::SeqCst), shared.paused.load(Ordering::SeqCst));
            let volume = f32::from_bits(shared.volume.load(Ordering::SeqCst));
            let target = match (ducked, paused) {
                (_, true) => 0.0,
                (true, false) => DUCKED * volume,
                (false, false) => volume,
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
                // Paused, it fades out and then keeps its place; at no volume it goes on unheard, so it still finishes.
                let next = if gain > 0.0 || !paused { audio.as_mut().and_then(|audio| audio.pop_front()) } else { None };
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

/// Kokoro's speed for a pace, in steps from normal.
pub(crate) fn speed_at(pace: i8) -> f32 {
    PACES[(pace.clamp(-STEPS, STEPS) + STEPS) as usize]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stop_keeps_the_clauses_that_had_started() {
        let mut marks = Marks::default();
        marks.add(3, Some("First.".to_string()), None, 0..3);
        marks.add(2, None, None, 0..2);
        marks.add(3, Some("Second.".to_string()), None, 0..3);
        marks.add(3, Some("Third.".to_string()), None, 0..3);
        assert_eq!(marks.said(0), "");
        assert_eq!(marks.said(6), "First. Second.");
        assert_eq!(marks.started(1, 6), "Second.");
        assert_eq!(marks.unstarted(6), Some((8, vec![("Third.".to_string(), None)])), "what's left of the second keeps playing");
        assert_eq!((marks.queued, marks.said(6).as_str()), (8, "First. Second."));
        assert_eq!(marks.unstarted(8), None);
    }

    #[test]
    fn the_page_hears_of_each_shown_sound_as_its_voice_starts() {
        let shown = |upto| Some(Shown { reply: 1, upto });
        let mut marks = Marks::default();
        marks.add(1_000, Some("Hot and dry,".to_string()), shown(12), 200..900);
        marks.add(500, None, None, 0..500);
        marks.add(2_000, Some("about thirty-one degrees.".to_string()), shown(38), 100..1_900);
        marks.add(800, Some("Bye.".to_string()), shown(43), 0..800);
        let told = |marks: &mut Marks, played| marks.reading(played).map(|lit| (lit.shown.upto, lit.length));
        assert_eq!(told(&mut marks, 150), None, "Kokoro's silence before the voice");
        assert_eq!(told(&mut marks, 200), Some((12, 700)));
        assert_eq!(told(&mut marks, 1_400), None, "told once; the bip between isn't shown");
        assert_eq!(told(&mut marks, 1_600), Some((38, 1_800)));
        assert_eq!(told(&mut marks, 4_000), Some((43, 800)), "only the newest of what started since");
        assert_eq!(told(&mut marks, 4_300), None);
    }

    #[test]
    fn sounds_made_again_are_told_again() {
        let shown = |upto| Some(Shown { reply: 1, upto });
        let mut marks = Marks::default();
        marks.add(1_000, Some("First,".to_string()), shown(6), 0..1_000);
        marks.add(1_000, Some("then second.".to_string()), shown(19), 0..1_000);
        assert_eq!(marks.reading(500).map(|lit| lit.shown.upto), Some(6));
        assert_eq!(marks.unstarted(500), Some((1_000, vec![("then second.".to_string(), shown(19))])), "made again at a new pace");
        marks.add(1_200, Some("then second.".to_string()), shown(19), 0..1_200);
        assert_eq!(marks.reading(1_000).map(|lit| (lit.shown.upto, lit.length)), Some((19, 1_200)));
    }

    #[test]
    fn each_step_of_pace_is_faster_than_the_last() {
        assert_eq!(speed_at(0), 0.9, "normal");
        for pace in -STEPS..STEPS {
            assert!(speed_at(pace + 1) > speed_at(pace), "{pace}");
        }
        assert_eq!((speed_at(-9), speed_at(9)), (PACES[0], PACES[6]), "kept in range");
    }

    #[test]
    fn the_voice_runs_dry_only_when_a_clause_takes_longer_than_what_was_left() {
        assert_eq!(ran_dry(24_000, 24_000, Duration::from_millis(1_500)), Some(Duration::from_millis(500)));
        assert_eq!(ran_dry(24_000, 24_000, Duration::from_millis(900)), None);
        assert_eq!(ran_dry(0, 24_000, Duration::from_secs(3)), None, "the first clause waits on the reply, not the voice");
    }

    #[test]
    fn queues_a_long_clause_a_piece_at_a_time() {
        let shared = Shared::new(Voice::default());
        let mut marks = Marks::default();
        queue(&shared, &mut marks, &vec![0.1; PIECE * 2 + 5], Some("A long one.".to_string()), None);
        assert_eq!(shared.audio.lock().unwrap().len(), PIECE * 2 + 5);
        assert_eq!(shared.unplayed.load(Ordering::SeqCst), PIECE * 2 + 5, "busy() sees it without the lock");
        assert_eq!((marks.queued, marks.clauses[0].0), ((PIECE * 2 + 5) as u64, 0));
    }
}
