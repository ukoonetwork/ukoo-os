//! Fren's hearing: the microphone, the Silero voice detector, and Parakeet, run inside the engine.

use std::collections::VecDeque;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc as sync_mpsc};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use sherpa_onnx::{SileroVadModelConfig, VadModelConfig, VoiceActivityDetector};
use tokio::sync::{mpsc, oneshot};

use crate::audio::echo::Canceller;
use crate::audio::keywords::{self, Catcher, Event, Example, Keyword, Keywords, Watched};
use crate::audio::microphone::{Input, Microphone};
use crate::audio::mouth::{self, Mouth};
use crate::audio::parakeet::Parakeet;
use crate::audio::room::RoomSound;
use crate::audio::turn::Turn;
use crate::body::rover::Brake;
use crate::talk::{chatty, onboarding};
// The WAV format lives in wav.rs; the code that hears still names it from here.
#[cfg(test)]
pub(crate) use crate::audio::wav::{read_wav, wav};

pub(crate) const RATE: i32 = 16_000;
/// The silence that ends what someone is saying. The README has why 0.3 s.
pub const END_OF_SPEECH: Duration = Duration::from_millis(300);
// Talked over, a piece of speech closes after the silence the pause and carry-on rules were tuned with.
const OVERHEARD_SILENCE: Duration = Duration::from_millis(500);
// A pause this long sends what was said so far to Parakeet, a guess at the turn's words: if it goes on to
// END_OF_SPEECH, they're ready then. Speech after the pause makes the guess stale.
const EARLY: Duration = Duration::from_millis(100);
// What Parakeet hears as unfinished ("Who invented", "Well...") waits this long for the rest before Fren answers.
// At 1.2 s it answered "Well..." and "India, yeah, I..." while people were still thinking. Held text that was said
// over Fren keeps it paused, so this plus the detector and Parakeet stays under STUCK.
const UNFINISHED: Duration = Duration::from_millis(2500);
// Talked over, Fren judges loud speech in 10 ms frames, loud by level and speech by the quick detector, which keeps
// out typing, knocks and what's left of its own echo: it lowers its voice after 0.1 s of it within 0.3 s, and pauses
// after 0.2 s within 0.6 s, keeping its place until it hears what they said. By loudness alone, "wait, wait" and
// "yeah, right" look the same for a whole second; the words tell them apart.
const FRAME: usize = RATE as usize / 100;
const DUCK: (usize, usize) = (10, 30);
const PAUSE: (usize, usize) = (20, 60);
// With nothing loud for CALM and no words on their way to Parakeet, it carries on; after STUCK, whatever happened.
const CALM: u64 = RATE as u64 * 6 / 10;
const STUCK: u64 = RATE as u64 * 4;
// Speech over Fren with less loud time than this is what the canceller left of its own voice: short bursts, up to
// 0.4 s in the echo test, some as loud as a person.
const ENOUGH: Duration = Duration::from_millis(250);
// Loud is this many times the room's quiet level, and never under LEAST_LOUD. With the Mac at 44% volume, a voice from
// its speakers reached 0.04, and Fren's own leftovers stayed under 0.003.
const OVER_QUIET: f32 = 6.0;
const LEAST_LOUD: f32 = 0.01;
// Words said over Fren are sent from this long before they got loud. Where they got loud is forgotten after
// STALE with nothing loud, longer than the silence that closes a piece of speech.
const PREROLL: u64 = RATE as u64 * 3 / 10;
const STALE: u64 = RATE as u64 * 8 / 10;
// At most this much goes ahead of what the detector heard, so a stale start can't send Parakeet a long clip.
const LEAD: u64 = RATE as u64 * 4;
// The last 30 s the detector heard.
const KEPT: usize = RATE as usize * 30;
// Moments to learn from wait here for the chat to take them; past this many, the oldest go.
const MOST_CAUGHT: usize = 32;
// Woken this soon after its name was heard, Fren was woken by its name, not by hand.
const WOKEN_BY_NAME: Duration = Duration::from_secs(2);
// Muted, no sound comes to wake the listening thread, so it looks this often whether the ears are closing.
const CLOSING_CHECK: Duration = Duration::from_millis(100);

pub enum Heard {
    /// `over`: said over Fren, and it gave way. `sound`: what Parakeet heard, at 16 kHz. `unsure`: words in it
    /// Parakeet gave a low chance.
    Words {
        text: String,
        ended: Instant,
        took: Duration,
        lasted: Duration,
        over: bool,
        sound: Vec<f32>,
        unsure: Vec<String>,
    },
    /// In strict mode: someone talked over Fren, and not to it.
    Over,
    Failed(String),
    /// A note for the screen: with UKOO_TRACE set, speech lost before it became words or a turn, which otherwise leaves
    /// no mark; and always, a newly learned keyword detector taking over.
    Trace(String),
    /// Its name, said while it was asleep.
    Called,
    /// The line someone is saying, as heard so far, at each short pause while Fren is awake: the page shows it as they
    /// talk. Empty when a line shown came to nothing.
    Hearing(String),
    /// "Stop", said while it was talking or with a body connected; it has stopped, and `halted` the body if it was moving.
    Stopped {
        halted: bool,
    },
}

/// What the early detector heard of the speech going on, in its samples: where it began, and where the speech the
/// last guess heard ended.
#[derive(Default)]
struct Guess {
    began: Option<i64>,
    heard_to: Option<i64>,
}

impl Guess {
    /// The early detector closed a piece at a pause: returns how far back the guess's sound goes, through the pause and
    /// from PREROLL before the speech began.
    fn paused(&mut self, start: i32, length: usize) -> u64 {
        let began = *self.began.get_or_insert(i64::from(start));
        let end = i64::from(start) + length as i64;
        self.heard_to = Some(end);
        (end - began).max(0) as u64 + PREROLL + samples_in(EARLY)
    }

    /// The detector closed a piece: whether the last guess heard all of its speech. Their pieces end a little apart,
    /// each padded for its own silence (16 ms in tests); speech after the guess puts them at least 0.14 s apart.
    fn ended(&mut self, start: i32, length: usize) -> bool {
        self.began = None;
        let end = i64::from(start) + length as i64;
        self.heard_to.take().is_some_and(|to| (end - to).abs() < samples_in(EARLY) as i64)
    }
}

/// The words Parakeet heard in a guess.
type Guessed = oneshot::Receiver<Result<Transcript>>;

/// The line someone is saying, as the page shows it while they talk: the words held for the rest of it, then the guess at
/// what came since. Shared by the task that guesses and the one that hears whole pieces.
#[derive(Default)]
struct Live {
    held: String,
    shown: bool,
}

impl Live {
    /// A guess at the piece being said: the line to show, none while it has no words.
    fn guessed(&mut self, guess: &str) -> Option<String> {
        let guess = guess.trim();
        if guess.is_empty() {
            return None;
        }
        self.shown = true;
        Some(if self.held.is_empty() { guess.to_string() } else { format!("{} {guess}", self.held) })
    }

    /// Words that sounded unfinished, held for the rest of the line.
    fn hold(&mut self, text: &str) {
        self.held = text.to_string();
    }

    /// A piece came to nothing: what the page shows instead, the words held or nothing, if it showed any of the line.
    fn dropped(&self) -> Option<String> {
        self.shown.then(|| self.held.clone())
    }

    /// The line has ended, on its way as words or dropped with the words held: whether the page showed any of it.
    fn ended(&mut self) -> bool {
        self.held.clear();
        std::mem::take(&mut self.shown)
    }
}

/// Hands a moment to learn from to the chat, the oldest going past MOST_CAUGHT; with UKOO_TRACE set, says so.
fn caught(examples: &Mutex<VecDeque<Example>>, example: Example, heard: &mpsc::UnboundedSender<Heard>) {
    if std::env::var_os("UKOO_TRACE").is_some() {
        let seconds = example.sound.len() as f32 / RATE as f32;
        heard.send(Heard::Trace(format!("trace: caught {:?} {:?}, {seconds:.1} s to learn from", example.how, example.word))).ok();
    }
    let mut examples = examples.lock().unwrap();
    examples.push_back(example);
    let extra = examples.len().saturating_sub(MOST_CAUGHT);
    examples.drain(..extra);
}

fn samples_in(time: Duration) -> u64 {
    (time.as_secs_f64() * f64::from(RATE)) as u64
}

/// Words that sounded unfinished, waiting for the rest: when the first of them began, and when the last ended.
struct Held {
    text: String,
    over: bool,
    began: Instant,
    ended: Instant,
    sound: Vec<f32>,
    unsure: Vec<String>,
}

pub struct Ears {
    /// Asleep, nothing from the microphone reaches the voice detector, so nothing is transcribed; only the keyword
    /// catcher holds the last few seconds, in memory.
    pub awake: Arc<AtomicBool>,
    /// Moments the keyword detector was called or nearly called, newest last, to learn its owner's voice from; the chat
    /// decides which to keep (ONBOARDING.md).
    pub examples: Arc<Mutex<VecDeque<Example>>>,
    /// While set, words said over Fren stop it only if they're meant for it, so a TV can't.
    pub strict: Arc<AtomicBool>,
    /// While set, Fren counts for a try of "stop" in the first conversation: words said over it go to Parakeet however
    /// briefly they're loud, since a lone "stop" is loud for less than ENOUGH.
    pub stop_try: Arc<AtomicBool>,
    /// Whether the voice detector is in the middle of someone's speech.
    pub speaking: Arc<AtomicBool>,
    pub microphone: Microphone,
    /// How many times sound from the microphone went missing, when the Mac was too busy to take it in time.
    pub dropped: Arc<AtomicU64>,
    /// Whether the owner's keyword detector is listening for "Fren" and "stop", asleep or awake.
    pub hears_its_name: Arc<AtomicBool>,
    /// The last 10 s heard while awake, for what's playing when someone asks about the music.
    pub room: RoomSound,
    closing: Arc<AtomicBool>,
    listening: Option<std::thread::JoinHandle<()>>,
    /// Asks the listening thread for the next stretch of sound: how many samples, and where to send them.
    tries: Option<sync_mpsc::Sender<(usize, oneshot::Sender<Vec<f32>>)>>,
}

impl Drop for Ears {
    fn drop(&mut self) {
        // The voice detectors are C++: still running when the program exits, they abort it.
        self.closing.store(true, Ordering::SeqCst);
        if let Some(listening) = self.listening.take() {
            listening.join().ok();
        }
    }
}

impl Ears {
    /// The next `seconds` of what the microphone hears, Fren's own voice taken out, asleep or awake: a try of a word
    /// in the first conversation.
    pub fn record(&self, seconds: f32) -> oneshot::Receiver<Vec<f32>> {
        let (done, recorded) = oneshot::channel();
        if let Some(tries) = &self.tries {
            tries.send(((seconds * RATE as f32) as usize, done)).ok();
        }
        recorded
    }

    /// Muted, the microphone closes, so nothing at all is heard, its name and "stop" included; unmuted, it opens again.
    pub fn hear(&self, on: bool) -> Result<()> {
        if on { self.microphone.open() } else { self.microphone.close() }
    }

    /// Loads Parakeet, opens the microphone unless `muted` and listens while awake, even while `mouth` talks: the echo
    /// canceller takes its voice out. What it hears comes out of the receiver.
    /// `keyword_detector` is where the owner's is, or will be once learning makes one (learn/keywords.py writes it);
    /// until then the one for any voice listens, from `models`. `brake` stops the body it's connected to, the moment
    /// "stop" is heard.
    pub async fn start(
        models: &Path,
        mouth: Arc<Mouth>,
        keyword_detector: Option<&Path>,
        brake: Option<Brake>,
        muted: bool,
    ) -> Result<(Ears, mpsc::UnboundedReceiver<Heard>)> {
        let parakeet = Arc::new(Mutex::new(Parakeet::load(models)?));
        let dropped = Arc::new(AtomicU64::new(0));
        let (microphone, input) = Microphone::start(muted, dropped.clone())?;
        let mut ears = Ears {
            awake: Arc::new(AtomicBool::new(false)),
            examples: Arc::new(Mutex::new(VecDeque::new())),
            strict: Arc::new(AtomicBool::new(false)),
            stop_try: Arc::new(AtomicBool::new(false)),
            speaking: Arc::new(AtomicBool::new(false)),
            microphone,
            dropped,
            hears_its_name: Arc::new(AtomicBool::new(false)),
            room: RoomSound::default(),
            closing: Arc::new(AtomicBool::new(false)),
            tries: None,
            listening: None,
        };

        let detector = VoiceActivityDetector::create(&detector(models), 30.0).context("the voice detector didn't load")?;
        let over = VoiceActivityDetector::create(&overheard(models), 30.0).context("the voice detector didn't load")?;
        let early = VoiceActivityDetector::create(&pausing(models), 30.0).context("the voice detector didn't load")?;
        let in_use = keyword_detector.and_then(|owners| keywords::detector_in_use(owners, models));
        let mut keywords = match in_use.map(|path| Keywords::load(&path)) {
            Some(Ok(keywords)) => Some(keywords),
            Some(Err(e)) => {
                eprintln!("Fren won't hear its name or \"stop\": {e:#}");
                None
            }
            None => None,
        };
        ears.hears_its_name.store(keywords.is_some(), Ordering::SeqCst);
        // A detector learned later, or learned again, takes over without a restart.
        let mut watched = keyword_detector.map(|path| Watched::new(path, Instant::now()));
        let (reloaded_in, reloaded) = sync_mpsc::channel::<Result<Keywords>>();
        let (examples, hears_its_name) = (ears.examples.clone(), ears.hears_its_name.clone());
        let (tries_in, tries) = sync_mpsc::channel::<(usize, oneshot::Sender<Vec<f32>>)>();
        ears.tries = Some(tries_in);
        let turn = match Turn::load(models) {
            Ok(turn) => Some(Arc::new(std::sync::Mutex::new(turn))),
            Err(e) => {
                eprintln!("Without the end-of-turn model, words with no full stop wait {:.1} s for more: {e:#}", UNFINISHED.as_secs_f32());
                None
            }
        };
        let (mut from_mic, mut from_speaker) = (None, Resampler::new(mouth.rate(), RATE as u32));
        let (played, mut canceller) = (mouth.played(), Canceller::new());
        let (segments_in, mut segments) = mpsc::unbounded_channel::<(Vec<f32>, Instant, Option<Duration>, Option<Guessed>)>();
        let (guesses_in, mut guesses) = mpsc::unbounded_channel::<(Vec<f32>, oneshot::Sender<Result<Transcript>>)>();
        let (heard_in, heard) = mpsc::unbounded_channel();
        let (called, live) = (heard_in.clone(), Arc::new(Mutex::new(Live::default())));
        let (showing, live_words) = (heard_in.clone(), live.clone());
        let (awake, closing, talker) = (ears.awake.clone(), ears.closing.clone(), mouth.clone());
        let (strict, stop_try) = (ears.strict.clone(), ears.stop_try.clone());
        let asked = Arc::new(AtomicBool::new(false));
        let asking = asked.clone();
        let (speaking, still_talking) = (ears.speaking.clone(), ears.speaking.clone());
        let room = ears.room.clone();
        ears.listening = Some(std::thread::spawn(move || {
            mouth::urgent();
            let (mut overlap, mut recent) = (Overlap { asked: asked.clone(), ..Default::default() }, Recent::default());
            let (mut guess, mut guessing) = (Guess::default(), None);
            let (mut catcher, mut was_asleep, mut called_at) = (Catcher::default(), true, None::<Instant>);
            let mut trying: Option<(usize, Vec<f32>, oneshot::Sender<Vec<f32>>)> = None;
            loop {
                let input = match input.recv_timeout(CLOSING_CHECK) {
                    Err(sync_mpsc::RecvTimeoutError::Timeout) if !closing.load(Ordering::SeqCst) => continue,
                    Err(_) => break,
                    Ok(_) if closing.load(Ordering::SeqCst) => break,
                    Ok(input) => input,
                };
                let chunk = match input {
                    Input::Sound(chunk) => chunk,
                    // Opened again after a mute: what the speaker played meanwhile is no echo of anything heard now.
                    Input::Opened(rate) => {
                        (from_mic, canceller) = (Some(Resampler::new(rate, RATE as u32)), Canceller::new());
                        played.try_iter().for_each(drop);
                        continue;
                    }
                };
                let Some(from_mic) = from_mic.as_mut() else { continue };
                // What the speaker played reaches the canceller before the microphone hears it.
                for piece in played.try_iter() {
                    canceller.played(&from_speaker.push(&piece));
                }
                let heard = canceller.heard(&from_mic.push(&chunk));
                let now = Instant::now();
                if let Some(watched) = watched.as_mut()
                    && watched.changed(now)
                {
                    let (path, done) = (watched.path().to_path_buf(), reloaded_in.clone());
                    std::thread::spawn(move || done.send(Keywords::load(&path)).ok());
                }
                match reloaded.try_recv() {
                    Ok(Ok(fresh)) => {
                        keywords = Some(fresh);
                        hears_its_name.store(true, Ordering::SeqCst);
                        called.send(Heard::Trace("A newly learned keyword detector is listening.".to_string())).ok();
                    }
                    Ok(Err(e)) => {
                        let note = format!("A newly learned keyword detector didn't load, so the one before keeps listening: {e:#}");
                        called.send(Heard::Trace(note)).ok();
                    }
                    Err(_) => {}
                }
                // Asleep, this is all that hears: the name wakes Fren, and only the catcher holds the last seconds.
                catcher.hear(&heard);
                if let Ok((wanted, done)) = tries.try_recv() {
                    trying = Some((wanted, Vec::with_capacity(wanted), done));
                }
                if let Some((wanted, mut sound, done)) = trying.take() {
                    sound.extend_from_slice(&heard);
                    if sound.len() >= wanted {
                        sound.truncate(wanted);
                        done.send(sound).ok();
                    } else {
                        trying = Some((wanted, sound, done));
                    }
                }
                let asleep = !awake.load(Ordering::SeqCst);
                // Woken by hand rather than by its name: a near miss of its name just before was someone calling it.
                if was_asleep && !asleep && called_at.is_none_or(|at| now.duration_since(at) > WOKEN_BY_NAME) {
                    catcher.woken(now).into_iter().for_each(|example| caught(&examples, example, &called));
                }
                was_asleep = asleep;
                let moving = brake.as_ref().is_some_and(Brake::moving);
                // What's left of Fren's own "stop" isn't someone stopping it talking; a body halts anyway, since that's safe.
                let hushes = talker.busy() && !talker.saying().to_lowercase().contains("stop");
                match keywords.as_mut().map(|keywords| keywords.hear(&heard, moving)) {
                    Some(Ok(Some(event))) => {
                        catcher.event(event, asleep, hushes, now).into_iter().for_each(|example| caught(&examples, example, &called));
                        let tracing = std::env::var_os("UKOO_TRACE").is_some();
                        match event {
                            Event::Heard(Keyword::Call) if asleep => {
                                called_at = Some(now);
                                called.send(Heard::Called).ok();
                            }
                            Event::Heard(Keyword::Stop) if brake.is_some() || hushes => {
                                let halted = brake.as_ref().is_some_and(|brake| brake.stop(Instant::now()));
                                if hushes {
                                    talker.hush();
                                }
                                called.send(Heard::Stopped { halted }).ok();
                            }
                            Event::Heard(word) if tracing => {
                                called.send(Heard::Trace(format!("trace: heard {word:?}, with nothing to do"))).ok();
                            }
                            Event::Missed(word) if tracing => {
                                called.send(Heard::Trace(format!("trace: nearly heard {word:?}"))).ok();
                            }
                            _ => {}
                        }
                    }
                    Some(Err(e)) => {
                        called.send(Heard::Failed(format!("the keyword detector stopped: {e:#}"))).ok();
                        keywords = None;
                    }
                    _ => {}
                }
                if !awake.load(Ordering::SeqCst) {
                    detector.clear();
                    over.clear();
                    early.clear();
                    (guess, guessing) = (Guess::default(), None);
                    overlap = Overlap { asked: asked.clone(), ..Default::default() };
                    speaking.store(false, Ordering::SeqCst);
                    room.forget();
                    continue;
                }
                room.push(&heard);
                detector.accept_waveform(&heard);
                speaking.store(detector.detected(), Ordering::SeqCst);
                over.accept_waveform(&heard);
                while !over.is_empty() {
                    over.pop();
                }
                early.accept_waveform(&heard);
                for frame in heard.chunks(FRAME) {
                    let (ducked, paused) = talker.held();
                    let voice = Voice { busy: talker.busy(), ducked, paused };
                    match overlap.frame(level(frame), voice, over.detected(), recent.end) {
                        Some(Act::Duck) => talker.duck(),
                        Some(Act::Pause) => talker.pause(),
                        Some(Act::CarryOn) => talker.carry_on(),
                        None => {}
                    }
                    recent.push(frame);
                }
                while !early.is_empty() {
                    // Talked over, the words start where the loudness did, so a guess wouldn't fit them.
                    if let Some(piece) = early.front()
                        && detector.detected()
                        && overlap.onset.is_none()
                        && !talker.busy()
                    {
                        let back = guess.paused(piece.start(), piece.samples().len());
                        let (sent, words) = oneshot::channel();
                        guesses_in.send((recent.since(recent.end.saturating_sub(back)), sent)).ok();
                        guessing = Some(words);
                    }
                    early.pop();
                }
                while !detector.is_empty() {
                    if let Some(segment) = detector.front() {
                        let heard_all = guess.ended(segment.start(), segment.samples().len());
                        let guessed = guessing.take().filter(|_| heard_all && overlap.onset.is_none());
                        // Talked over, the detector is slow to trust a voice mixed with what's left of Fren's echo
                        // (2.3 s in a test), so the words start where the loudness did.
                        let said = match overlap.onset.take() {
                            Some(at) => {
                                overlap.asked.store(true, Ordering::SeqCst);
                                let longest = (segment.samples().len() as u64 + LEAD).min(recent.end);
                                // Begun before Fren's reply was, they went on after a pause: their words start
                                // where the detector heard them.
                                let began =
                                    recent.end.saturating_sub(segment.samples().len() as u64 + END_OF_SPEECH.as_millis() as u64 * 16);
                                let said = recent.since(at.min(began).saturating_sub(PREROLL).max(recent.end - longest));
                                let loud = said.chunks(FRAME).filter(|frame| level(frame) >= overlap.loud()).count();
                                (said, Some(Duration::from_millis(10 * loud as u64)))
                            }
                            // The detector's piece starts late and ends early, losing the "t" of "tent", so it goes
                            // from a little before through the quiet after.
                            None => {
                                let longest = segment.samples().len() as u64 + PREROLL + END_OF_SPEECH.as_millis() as u64 * 16;
                                (recent.since(recent.end.saturating_sub(longest)), None)
                            }
                        };
                        segments_in.send((said.0, Instant::now(), said.1, guessed)).ok();
                    }
                    detector.pop();
                }
            }
        }));

        // Parakeet takes one piece at a time, so only the newest guess is worth its time. Each goes on the page as they
        // talk, unless the piece has ended without it or a newer guess has taken its place.
        let guessing = parakeet.clone();
        tokio::spawn(async move {
            while let Some(mut next) = guesses.recv().await {
                while let Ok(newer) = guesses.try_recv() {
                    next = newer;
                }
                let (samples, words) = next;
                if !words.is_closed() {
                    let guessed = listen(&guessing, samples).await;
                    if let Ok(guess) = &guessed
                        && !words.is_closed()
                        && let Some(line) = live_words.lock().unwrap().guessed(&guess.text)
                    {
                        showing.send(Heard::Hearing(line)).ok();
                    }
                    words.send(guessed).ok();
                }
            }
        });

        // A pause mid-sentence ends a segment, so an unfinished one is held for the rest: answering "Who
        // invented" and then "aeroplane" cut people off. The rest arrives only once they stop again, so while they're
        // talking the wait goes on.
        tokio::spawn(async move {
            let tracing = std::env::var_os("UKOO_TRACE").is_some();
            let mut held: Option<Held> = None;
            loop {
                let next = if held.is_some() {
                    match tokio::time::timeout(UNFINISHED, segments.recv()).await {
                        Ok(next) => next,
                        Err(_) if still_talking.load(Ordering::SeqCst) => continue,
                        Err(_) => {
                            let Some(Held { text, over, began, ended, sound, unsure }) = held.take() else { continue };
                            live.lock().unwrap().ended();
                            if over {
                                mouth.hush();
                            }
                            let over = over && !strict.load(Ordering::SeqCst);
                            heard_in
                                .send(Heard::Words { text, ended, took: Duration::ZERO, lasted: ended - began, over, sound, unsure })
                                .ok();
                            continue;
                        }
                    }
                } else {
                    segments.recv().await
                };
                let Some((samples, ended, over, guessed)) = next else { break };
                // Said over Fren, the words decide: it stops for a turn. For anything else the listening thread
                // carries on, once they're quiet: a scrap like "wait, wait," can come before the rest.
                let not_a_turn = || asking.store(false, Ordering::SeqCst);
                // A piece that came to nothing leaves the page showing the words held, or nothing.
                let unshown = || {
                    if let Some(line) = live.lock().unwrap().dropped() {
                        heard_in.send(Heard::Hearing(line)).ok();
                    }
                };
                let trace = |what: String| {
                    if tracing {
                        heard_in.send(Heard::Trace(format!("trace: {what}"))).ok();
                    }
                };
                let seconds = samples.len() as f64 / f64::from(RATE);
                if echo_only(over, stop_try.load(Ordering::SeqCst)) {
                    not_a_turn();
                    unshown();
                    trace(format!("{seconds:.1} s over Fren, too little of it loud: ignored"));
                    continue;
                }
                let (over, start) = (over.is_some(), Instant::now());
                let guessed = match guessed {
                    Some(guessed) => guessed.await.ok().and_then(Result::ok),
                    None => None,
                };
                let words = match guessed {
                    Some(words) => Ok(words),
                    None => listen(&parakeet, samples.clone()).await,
                };
                match words {
                    Ok(heard) if heard.text.is_empty() => {
                        not_a_turn();
                        unshown();
                        trace(format!("{seconds:.1} s of sound, no words from Parakeet: ignored"));
                    }
                    Ok(Transcript { text, unsure }) => {
                        let began = ended.checked_sub(Duration::from_secs_f64(seconds)).unwrap_or(ended);
                        let (text, over, began, sound, unsure) = match held.take() {
                            Some(before) => (
                                format!("{} {text}", before.text),
                                before.over || over,
                                before.began,
                                [before.sound, samples].concat(),
                                [before.unsure, unsure].concat(),
                            ),
                            None => (text, over, began, samples, unsure),
                        };
                        let strict = strict.load(Ordering::SeqCst);
                        if over && !takes_the_turn(&text, &mouth.saying(), mouth.busy(), strict, stop_try.load(Ordering::SeqCst)) {
                            not_a_turn();
                            if live.lock().unwrap().ended() {
                                heard_in.send(Heard::Hearing(String::new())).ok();
                            }
                            trace(format!("over Fren, not a turn (strict {strict}): \"{text}\""));
                            // What's left of Fren's own voice isn't someone talking over it.
                            if strict && wants_the_turn(&text, &mouth.saying()) {
                                heard_in.send(Heard::Over).ok();
                            }
                        } else if match finished(&text) {
                            Some(done) => done,
                            // No mark at the end: how the voice ends decides, which takes about 70 ms.
                            None => match turn.clone() {
                                Some(turn) => {
                                    let heard = sound.clone();
                                    match tokio::task::spawn_blocking(move || turn.lock().unwrap().finished(&heard)).await {
                                        Ok(Ok(chance)) => {
                                            trace(format!("no mark at the end of \"{text}\": the voice says {chance:.2} finished"));
                                            chance >= 0.5
                                        }
                                        _ => false,
                                    }
                                }
                                None => false,
                            },
                        } {
                            // They want the turn: it stops now, even while the Mind is still writing.
                            live.lock().unwrap().ended();
                            if over {
                                mouth.hush();
                            }
                            let lasted = ended - began;
                            heard_in
                                .send(Heard::Words { text, ended, took: start.elapsed(), lasted, over: over && !strict, sound, unsure })
                                .ok();
                        } else {
                            trace(format!("unfinished, waiting for the rest: \"{text}\""));
                            live.lock().unwrap().hold(&text);
                            held = Some(Held { text, over, began, ended, sound, unsure });
                        }
                    }
                    Err(e) => {
                        not_a_turn();
                        unshown();
                        heard_in.send(Heard::Failed(format!("{e:#}"))).ok();
                    }
                }
            }
        });
        Ok((ears, heard))
    }
}

pub(crate) fn detector(models: &Path) -> VadModelConfig {
    // Silero's defaults: stricter ones missed "Stop.".
    detecting(models, 0.5, 0.25, END_OF_SPEECH)
}

/// The same detector, closing its pieces at the first short pause: its pieces line up with the detector's, so a guess
/// can tell whether it heard all of a turn.
fn pausing(models: &Path) -> VadModelConfig {
    detecting(models, 0.5, 0.25, EARLY)
}

/// A quicker, looser detector that only says whether someone's talking over Fren: mixed with what's left of its
/// echo, the strict one took a second or more to trust a voice. Loudness keeps the echo and typing out.
fn overheard(models: &Path) -> VadModelConfig {
    detecting(models, 0.35, 0.1, OVERHEARD_SILENCE)
}

fn detecting(models: &Path, threshold: f32, min_speech: f32, silence: Duration) -> VadModelConfig {
    VadModelConfig {
        silero_vad: SileroVadModelConfig {
            model: Some(models.join("vad/silero_vad.onnx").to_string_lossy().into_owned()),
            threshold,
            min_silence_duration: silence.as_secs_f32(),
            min_speech_duration: min_speech,
            window_size: 512,
            max_speech_duration: 20.0,
        },
        sample_rate: RATE,
        num_threads: 1,
        ..Default::default()
    }
}

/// What Parakeet heard, and the words in it it gave a low chance.
#[derive(Default)]
pub(crate) struct Transcript {
    pub(crate) text: String,
    pub(crate) unsure: Vec<String>,
}

/// Parakeet, on a thread of its own so the ears' tasks go on while it works: about 0.1 s for a sentence.
async fn listen(parakeet: &Arc<Mutex<Parakeet>>, samples: Vec<f32>) -> Result<Transcript> {
    let parakeet = parakeet.clone();
    tokio::task::spawn_blocking(move || parakeet.lock().unwrap().hear(&samples)).await?
}

/// The words given a low chance, from the pieces of words they were heard in: a piece starting with a space starts a
/// word, and a word is as sure as its least sure piece with a letter in it.
pub(crate) fn unsure_words<'a>(pieces: impl IntoIterator<Item = (&'a str, f64)>, below: f64) -> Vec<String> {
    let mut words: Vec<(String, f64)> = Vec::new();
    for (piece, chance) in pieces {
        let chance = if piece.chars().any(char::is_alphanumeric) { chance } else { 1.0 };
        match words.last_mut() {
            Some((word, least)) if !piece.starts_with(' ') => {
                word.push_str(piece);
                *least = least.min(chance);
            }
            _ => words.push((piece.trim_start().to_string(), chance)),
        }
    }
    words
        .into_iter()
        .filter(|(_, least)| *least < below)
        .map(|(word, _)| word.trim_matches(|c: char| !c.is_alphanumeric()).to_string())
        .filter(|word| !word.is_empty())
        .collect()
}

/// From the microphone's rate down to 16 kHz, keeping its place between the small pieces the microphone sends.
pub(crate) struct Resampler {
    step: f64,
    /// Where the next output sample falls, in input samples from the start of the next piece; -1 is `last`.
    at: f64,
    last: f32,
    smooth: f32,
    smoothing: f32,
}

impl Resampler {
    pub(crate) fn new(from: u32, to: u32) -> Self {
        // A gentle low-pass a little under the new Nyquist rate, so hiss above it doesn't fold down into speech.
        let cutoff = 0.45 * to as f32;
        let smoothing = 1.0 - (-std::f32::consts::TAU * cutoff / from as f32).exp();
        Self { step: from as f64 / to as f64, at: 0.0, last: 0.0, smooth: 0.0, smoothing }
    }

    pub(crate) fn push(&mut self, piece: &[f32]) -> Vec<f32> {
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

/// Someone talking while Fren does: it lowers its voice, then pauses where it is, and their words decide whether it
/// stops for their turn or carries on ("mm-hmm", or what's left of its own echo).
#[derive(Default)]
struct Overlap {
    /// Whether each recent frame over Fren was loud, newest last.
    recent: VecDeque<bool>,
    /// Where loud speech over Fren began, in samples heard, until its words go to Parakeet.
    onset: Option<u64>,
    /// Words said over Fren are on their way to Parakeet, which decides; shared with the task that asks it.
    asked: Arc<AtomicBool>,
    /// Whether Fren was lowered or paused at the last frame.
    held: bool,
    /// Whether Fren was busy at the last frame.
    was_busy: bool,
    last_loud: u64,
    /// The room's quiet level.
    quiet: f32,
}

/// What the mouth is doing.
#[derive(Clone, Copy)]
struct Voice {
    busy: bool,
    ducked: bool,
    paused: bool,
}

enum Act {
    Duck,
    Pause,
    CarryOn,
}

/// What the detector heard lately; `end` counts every sample it ever heard.
#[derive(Default)]
struct Recent {
    samples: VecDeque<f32>,
    end: u64,
}

impl Recent {
    fn push(&mut self, samples: &[f32]) {
        self.samples.extend(samples);
        self.end += samples.len() as u64;
        let extra = self.samples.len().saturating_sub(KEPT);
        self.samples.drain(..extra);
    }

    fn since(&self, at: u64) -> Vec<f32> {
        let skip = (self.samples.len() as u64).saturating_sub(self.end.saturating_sub(at)) as usize;
        self.samples.iter().skip(skip).copied().collect()
    }
}

impl Overlap {
    fn loud(&self) -> f32 {
        (self.quiet * OVER_QUIET).max(LEAST_LOUD)
    }

    /// One 10 ms frame of what the microphone heard, Fren's voice taken out; `at` is where it starts, and `speech`
    /// whether the detector is in the middle of a piece of speech.
    fn frame(&mut self, level: f32, voice: Voice, speech: bool, at: u64) -> Option<Act> {
        let loud = level >= self.loud();
        if loud {
            self.last_loud = at;
        } else {
            // Quick to fall and slow to rise, so someone talking doesn't become the quiet.
            let rate = if level < self.quiet { 0.05 } else { 0.0005 };
            self.quiet = if self.quiet == 0.0 { level } else { self.quiet + (level - self.quiet) * rate };
        }
        // Still needed while the detector holds a piece of speech open: Fren's leftover echo can keep it open.
        if !speech && at.saturating_sub(self.last_loud) > STALE {
            self.onset = None;
        }
        let held = voice.ducked || voice.paused;
        // Fren finished, was stopped or carried on, so what was loud before doesn't count again.
        if !voice.busy || (self.held && !held) {
            self.recent.clear();
            self.asked.store(false, Ordering::SeqCst);
        }
        self.held = held;
        let starting = voice.busy && !self.was_busy;
        self.was_busy = voice.busy;
        if !voice.busy {
            return None;
        }
        // A reply starting while someone talks waits for their words before it makes a sound: at a 0.3 s silence,
        // people often go on after a short pause, before Fren is ready to answer.
        if starting && speech {
            self.onset.get_or_insert(at);
            return Some(Act::Pause);
        }
        self.recent.push_back(loud);
        if self.recent.len() > PAUSE.1 {
            self.recent.pop_front();
        }
        if loud && self.onset.is_none() {
            self.onset = Some(at);
        }
        let loud_in = |frames: usize| self.recent.iter().rev().take(frames).filter(|&&loud| loud).count();
        let quiet_for = at.saturating_sub(self.last_loud);
        if !voice.paused && speech && loud_in(PAUSE.1) >= PAUSE.0 {
            Some(Act::Pause)
        } else if !held && speech && loud_in(DUCK.1) >= DUCK.0 {
            Some(Act::Duck)
        } else if held && !speech && ((!self.asked.load(Ordering::SeqCst) && quiet_for > CALM) || quiet_for > STUCK) {
            Some(Act::CarryOn)
        } else {
            None
        }
    }
}

/// Whether speech said over Fren, `loud` for how long, is only what the canceller left of its own voice: too briefly
/// loud is, unless Fren is counting for a try of "stop", when the words decide.
fn echo_only(loud: Option<Duration>, stop_try: bool) -> bool {
    !stop_try && loud.is_some_and(|loud| loud < ENOUGH)
}

/// Root mean square: how loud some samples are.
fn level(samples: &[f32]) -> f32 {
    (samples.iter().map(|s| s * s).sum::<f32>() / samples.len().max(1) as f32).sqrt()
}

/// The words, lower case, without punctuation.
fn words(text: &str) -> Vec<String> {
    text.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|word| !word.is_empty()).map(String::from).collect()
}

/// Whether words heard over Fren stop it. In strict mode a TV shouldn't, so they have to be meant for it. Once it
/// has finished there's nothing to stop, and they're judged like anything else it hears. While it counts for a try of
/// "stop" (`stop_try`), a stop does even with the count's leftovers in the words ("Stop, five."): the count never says
/// it, so it can't be Fren's own voice.
fn takes_the_turn(text: &str, saying: &str, busy: bool, strict: bool, stop_try: bool) -> bool {
    if !busy || (stop_try && onboarding::is_a_stop(text)) {
        return true;
    }
    if strict && !(chatty::calls_it(text) || chatty::says_stop(text) || asks_for_quiet(text)) {
        return false;
    }
    wants_the_turn(text, saying)
}

/// Whether words heard over Fren want the turn: not just listening, and not what's left of Fren's own voice
/// (`saying`), which the canceller can let through in bursts.
fn wants_the_turn(text: &str, saying: &str) -> bool {
    let (heard, said) = (words(text), words(saying));
    let echoed = heard.iter().filter(|word| said.contains(word)).count();
    !heard.is_empty() && !just_listening(text) && echoed * 2 < heard.len()
}

/// Whether the words are a run of what Fren just said (`saying`), word for word: its own voice heard back as it
/// finished. People echo some of its words in a reply, so only all of them in a row count.
pub fn repeats(text: &str, saying: &str) -> bool {
    let (heard, said) = (words(text), words(saying));
    heard.len() >= 3 && said.windows(heard.len()).any(|run| run == heard)
}

/// Whether the words only show that someone's listening ("mm-hmm", "yeah, right") rather than take a turn.
fn just_listening(text: &str) -> bool {
    const ONLY: &[&str] = &[
        "mm", "mmm", "mhm", "hmm", "mmhmm", "uh", "huh", "ah", "oh", "yeah", "yes", "yep", "right", "okay", "ok", "sure", "wow", "cool",
        "nice", "true", "exactly", "i", "see",
    ];
    let words = words(text);
    !words.is_empty() && words.len() <= 3 && words.iter().all(|word| ONLY.contains(&word.as_str()))
}

/// What Parakeet's words say about whether a sentence is finished: it ends one with . ? or !, but "..." or a comma
/// trails off, and so does a last word nobody stops at ("And.", "Öhm."). With no mark at the end they don't say: a
/// whole sentence can come without punctuation.
pub(crate) fn finished(text: &str) -> Option<bool> {
    const GOING_ON: &[&str] = &["and", "but", "because"];
    // A statement doesn't end on these, full stop or not: live, "Let's talk about" was answered as a whole turn. A
    // question can ("What's it about?"), and so can a phrasal verb ("hold on"), so those words aren't here.
    const NOT_AN_END: &[&str] = &[
        "the", "a", "an", "my", "your", "our", "their", "or", "if", "about", "of", "for", "with", "from", "into", "onto", "like", "than",
        "through", "without", "between", "to", "toward", "towards", "at",
    ];
    let text = text.trim_end_matches(['"', '\'', ')', ' ']);
    let last = words(text).pop();
    let left_open = !text.ends_with('?') && last.as_ref().is_some_and(|word| NOT_AN_END.contains(&word.as_str()));
    let going_on = |word: &String| GOING_ON.contains(&word.as_str()) || ukoo_core::text::HESITATIONS.contains(&word.as_str());
    if text.ends_with("...") || text.ends_with(',') || left_open || last.as_ref().is_some_and(going_on) {
        return Some(false);
    }
    text.ends_with(['.', '?', '!']).then_some(true)
}

/// What puts Fren to sleep at once, without the Mind: being told to, or told that what's said isn't for it. The Mind
/// chose sleep for none of 24 such lines on 13 Nov (contract v2.15).
const QUIET: [&str; 10] = [
    "go to sleep",
    "stop listening",
    "not talking to you",
    "wasn't talking to you",
    "that wasn't for you",
    "not you fren",
    // "Not you, Fren", as Parakeet writes it.
    "not you friend",
    "i'm talking to someone else",
    "stay out of this",
    "don't butt in",
];

/// Whether the words ask Fren to stop listening. Whole words only, so "not talking to your sister" doesn't count.
pub fn asks_for_quiet(text: &str) -> bool {
    let spaced = |text: &str| format!(" {} ", words(text).join(" "));
    let said = spaced(text);
    QUIET.iter().any(|phrase| said.contains(&spaced(phrase)))
}

/// Where the detector heard speech in `recording`, as ranges of samples, closing a piece at a pause of `silence`.
#[cfg(test)]
pub(crate) fn speech_in(models: &Path, recording: &[f32], silence: Duration) -> Vec<(usize, usize)> {
    let detector = VoiceActivityDetector::create(&detecting(models, 0.5, 0.25, silence), 30.0).unwrap();
    let mut sound = recording.to_vec();
    sound.extend(vec![0.0; RATE as usize]);
    let mut found = Vec::new();
    for chunk in sound.chunks(FRAME) {
        detector.accept_waveform(chunk);
        while !detector.is_empty() {
            if let Some(segment) = detector.front() {
                let start = segment.start().max(0) as usize;
                found.push((start, start + segment.samples().len()));
            }
            detector.pop();
        }
    }
    found
}

/// A piece's whole sound, and the guess Parakeet gets at the pause before the piece ends, with how far ahead it goes.
#[cfg(test)]
pub(crate) type Piece = (Vec<f32>, Option<(Vec<f32>, Duration)>);

#[cfg(test)]
/// A recording cut into pieces as the ears cut it, through both voice detectors.
pub(crate) fn pieces_of(models: &Path, recording: &[f32]) -> Vec<Piece> {
    let mut sound = recording.to_vec();
    sound.extend(vec![0.0; RATE as usize]);
    let detector = VoiceActivityDetector::create(&detector(models), 30.0).unwrap();
    let early = VoiceActivityDetector::create(&pausing(models), 30.0).unwrap();
    let (mut recent, mut guess, mut guessing, mut closed) = (Recent::default(), Guess::default(), None, Vec::new());
    for chunk in sound.chunks(FRAME) {
        detector.accept_waveform(chunk);
        early.accept_waveform(chunk);
        recent.push(chunk);
        while !early.is_empty() {
            if let Some(piece) = early.front()
                && detector.detected()
            {
                let back = guess.paused(piece.start(), piece.samples().len());
                guessing = Some((recent.since(recent.end.saturating_sub(back)), recent.end));
            }
            early.pop();
        }
        while !detector.is_empty() {
            if let Some(segment) = detector.front() {
                let heard_all = guess.ended(segment.start(), segment.samples().len());
                let longest = segment.samples().len() as u64 + PREROLL + END_OF_SPEECH.as_millis() as u64 * 16;
                let ahead = |sent: u64| Duration::from_secs_f64((recent.end - sent) as f64 / f64::from(RATE));
                let guessed = guessing.take().filter(|_| heard_all).map(|(sound, sent)| (sound, ahead(sent)));
                closed.push((recent.since(recent.end.saturating_sub(longest)), guessed));
            }
            detector.pop();
        }
    }
    closed
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::process::Command;

    use super::*;

    /// Lower case words without punctuation, as the hearing bench scores them: "Zuri.io" as it's said, Ukoonetwork as two
    /// words, and a contraction the same as its long form.
    fn plain(text: &str) -> String {
        let chars: Vec<char> = text.to_lowercase().chars().collect();
        let mut out = String::new();
        for (i, &c) in chars.iter().enumerate() {
            let between = |k: usize| chars.get(k).is_some_and(|c| c.is_alphanumeric());
            if c == '.' && i > 0 && between(i - 1) && between(i + 1) {
                out.push_str(" dot ");
            } else if c.is_alphanumeric() || c == '\'' || c == '\u{2019}' {
                out.push(if c == '\u{2019}' { '\'' } else { c });
            } else {
                out.push(' ');
            }
        }
        const SAME: &[(&str, &str)] = &[
            ("i'm", "i am"),
            ("she's", "she is"),
            ("it's", "it is"),
            ("what's", "what is"),
            ("that's", "that is"),
            ("i'll", "i will"),
            ("you're", "you are"),
            ("don't", "do not"),
            ("usa", "united states of america"),
        ];
        out.replace("ukoonetwork", "ukoo network")
            .split_whitespace()
            .map(|word| SAME.iter().find(|(short, _)| *short == word).map_or(word, |(_, long)| *long))
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[test]
    fn finds_the_words_whisper_was_unsure_of() {
        assert_eq!(unsure_words([(" Hi", 0.59), (",", 0.50), (" Pe", 0.39), ("bo", 0.60), (".", 0.78)], 0.5), ["Pebo"]);
        assert_eq!(
            unsure_words([(" Bicca", 0.6), ("-", 0.5), ("chi", 0.42), ("-", 0.9), ("tsuki", 0.7), (".", 0.9)], 0.5),
            ["Bicca-chi-tsuki"]
        );
        assert!(unsure_words([(" Stop", 0.77), ("!", 0.2)], 0.5).is_empty(), "punctuation doesn't count");
        assert!(unsure_words([], 0.5).is_empty());
        assert_eq!(unsure_words([(" Hi", 0.95), (" Pe", 0.66), ("bo", 0.8)], 0.7), ["Pebo"], "a surer recogniser, a higher cut-off");
    }

    #[test]
    fn with_open_ears_only_words_for_it_stop_it() {
        let saying = "The red tent is on your left.";
        assert!(takes_the_turn("Pass me the salt please.", saying, true, false, false));
        assert!(!takes_the_turn("Pass me the salt please.", saying, true, true, false));
        assert!(takes_the_turn("Pass me the salt please.", saying, false, true, false));
        assert!(takes_the_turn("Fren, what time is it?", saying, true, true, false));
        assert!(takes_the_turn("Stop!", saying, true, true, false));
        assert!(takes_the_turn("Go to sleep.", saying, true, true, false));
        assert!(!takes_the_turn("Mind your business.", saying, true, true, false));
    }

    #[test]
    fn hears_a_request_for_quiet() {
        assert!(asks_for_quiet("Okay Fren, go to sleep."));
        assert!(asks_for_quiet("Go to sleep."));
        assert!(asks_for_quiet("GO TO SLEEP!"));
        assert!(asks_for_quiet("Stop listening!"));
        assert!(!asks_for_quiet("Mind your business."));
        assert!(!asks_for_quiet("I couldn't sleep last night."));
        assert!(asks_for_quiet("I'm not talking to you."));
        assert!(asks_for_quiet("I wasn't talking to you."));
        assert!(asks_for_quiet("Sorry, that wasn't for you."));
        assert!(asks_for_quiet("Not you, Fren."));
        assert!(asks_for_quiet("Not you, friend."));
        assert!(asks_for_quiet("Ignore that, I'm talking to someone else."));
        assert!(asks_for_quiet("Stay out of this one, it's between me and my brother."));
        assert!(asks_for_quiet("Fren, don't butt in, we're talking."));
        assert!(!asks_for_quiet("I'm not talking to my sister anymore."));
        assert!(!asks_for_quiet("Are you not talking to your sister?"));
        assert!(!asks_for_quiet("Don't ignore me, I'm talking to you."));
        assert!(!asks_for_quiet("It's not you, it's me."));

        let saying = "Yes, it's Monday today! How are you feeling on this Monday?";
        assert!(repeats("How are you feeling?", saying));
        assert!(repeats("on this Monday", saying));
        assert!(!repeats("Feeling good on this Monday.", saying));
        assert!(!repeats("Yes.", saying));
        assert!(!repeats("Monday today", saying));
    }

    async fn play(file: PathBuf) {
        tokio::task::spawn_blocking(move || Command::new("afplay").arg(file).status().unwrap()).await.unwrap();
    }

    /// Fren reads while macOS's voice talks over it from the same speakers, like someone in the room: the canceller
    /// only knows Fren's voice, so the other one comes through. "Yeah, right" should let Fren carry on, and a
    /// real question should pause it and come through whole.
    /// cargo test --release -- --ignored pauses_when_talked_over --nocapture (plays about 25 s out loud)
    #[tokio::test]
    #[ignore]
    async fn pauses_when_talked_over() {
        let models = crate::models_folder();
        let line = |name: &str, text: &str| {
            let file = std::env::temp_dir().join(format!("ukoo-talked-over-{name}.aiff"));
            assert!(Command::new("say").args(["-v", "Samantha", "-o"]).arg(&file).arg(text).status().unwrap().success());
            file
        };
        let listening = line("listening", "Yeah, right.");
        let question = line("question", "Wait, wait. Can you explain superposition again, more slowly?");
        let mouth = Arc::new(Mouth::new(&models, crate::audio::voices::Voice::default()).unwrap());
        let (ears, mut heard) = Ears::start(&models, mouth.clone(), None, None, false).await.unwrap();
        ears.awake.store(true, Ordering::SeqCst);
        mouth.mark();
        for sentence in [
            "Quantum computers use qubits instead of ordinary bits.",
            "An ordinary bit is either a zero or a one, but a qubit can be in a mix of both until you measure it.",
            "That mix is called superposition.",
            "Qubits can also be entangled, so measuring one tells you something about the other.",
            "Together, these let a quantum computer explore many possibilities at once for certain problems.",
            "For most everyday tasks, an ordinary computer is still the better tool.",
            "The hard part is keeping qubits stable, because heat and noise knock them out of superposition.",
        ] {
            mouth.say(sentence);
        }

        // Alone, it may lower its voice for a sound in the room, but never pauses or stops.
        let (alone, mut dips) = (Instant::now(), 0);
        let mut was = false;
        while alone.elapsed() < Duration::from_secs(8) {
            let (ducked, paused) = mouth.held();
            assert!(mouth.busy() && !paused, "Fren paused or stopped with nobody talking over it");
            dips += usize::from(ducked && !was);
            was = ducked;
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        println!("Alone for 8 s: lowered its voice {dips} times");
        play(listening).await;
        tokio::time::sleep(Duration::from_secs(3)).await;
        assert!(mouth.busy() && mouth.held() == (false, false), "Fren didn't carry on after \"yeah, right\"");
        assert!(heard.try_recv().is_err(), "\"Yeah, right\" went through as a turn");

        let started = Instant::now();
        let playing = tokio::spawn(play(question));
        let mut paused = None;
        while paused.is_none() && started.elapsed() < Duration::from_secs(4) {
            if mouth.held().1 {
                paused = Some(started.elapsed());
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        let words = match tokio::time::timeout(Duration::from_secs(10), heard.recv()).await {
            Ok(Some(Heard::Words { text, .. })) => text,
            other => panic!("expected words, got {}", if other.is_err() { "nothing" } else { "something else" }),
        };
        let words_at = started.elapsed();
        // What the chat does with words said over Fren.
        mouth.hush();
        playing.await.unwrap();
        println!("After the player started: paused at {paused:?}, words at {words_at:?}: {words:?}");
        println!("It had said {:?}", mouth.cut_off());
        assert!(paused.is_some_and(|t| t < Duration::from_millis(1500)), "paused {paused:?}");
        assert!(words.to_lowercase().contains("superposition"), "heard {words:?}");
    }

    /// Short commands in macOS's voice through the speakers, as Fren hears them: run it with the simulator going too.
    /// cargo test --release -- --ignored hears_short_commands --nocapture (plays about 30 s out loud)
    #[tokio::test]
    #[ignore]
    async fn hears_short_commands() {
        let models = crate::models_folder();
        let mouth = Arc::new(Mouth::new(&models, crate::audio::voices::Voice::default()).unwrap());
        let (ears, mut heard) = Ears::start(&models, mouth.clone(), None, None, false).await.unwrap();
        ears.awake.store(true, Ordering::SeqCst);
        let commands = [
            "Turn around.",
            "Go to the red tent.",
            "Go to the blue tent.",
            "Stop.",
            "Go to sleep.",
            "Drive forward a little.",
            "What can you see?",
            "Turn left.",
            "Go to the water tank.",
        ];
        let mut right = 0;
        for command in commands {
            let file = std::env::temp_dir().join("ukoo-command.aiff");
            assert!(Command::new("say").args(["-v", "Samantha", "-o"]).arg(&file).arg(command).status().unwrap().success());
            play(file).await;
            let (got, unsure) = match tokio::time::timeout(Duration::from_secs(4), heard.recv()).await {
                Ok(Some(Heard::Words { text, unsure, .. })) => (text, unsure),
                Ok(Some(Heard::Failed(e))) => (format!("(failed: {e})"), Vec::new()),
                _ => ("(nothing)".to_string(), Vec::new()),
            };
            let exact = words(&got) == words(command);
            right += usize::from(exact);
            // An unsure word gets the Mind a note, and the note is what made it ask "Did you mean the red tent?".
            let unsure = if unsure.is_empty() { String::new() } else { format!(", unsure of {}", unsure.join(", ")) };
            println!("{} {command:?} heard as {got:?}{unsure}", if exact { "ok  " } else { "MISS" });
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        println!("{right} of {} heard exactly", commands.len());
    }

    /// cargo test --release -- --ignored hears_place_names --nocapture: rover commands to the camp's places in Kokoro's
    /// English voices, clean and under noise 5 dB below the voice: how often Parakeet hears the place name, and what it
    /// heard when it didn't.
    #[test]
    #[ignore]
    fn hears_place_names() {
        use sherpa_onnx::{GenerationConfig, LinearResampler};
        let models = crate::models_folder();
        let places = ["red tent", "blue tent", "fire pit", "water tank"];
        let commands = [
            "Go to the {}.",
            "Drive to the {}.",
            "Take me to the {}, please.",
            "Can you go to the {}?",
            "Head over to the {} and wait there.",
        ];
        let kokoro = crate::audio::mouth::kokoro(&models.join("tts/kokoro-multi-lang-v1_0"), "model.onnx", 8).unwrap();
        let resampler = LinearResampler::create(kokoro.sample_rate(), RATE).unwrap();
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        let mut noise = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % 2001) as f32 / 1000.0 - 1.0
        };
        let parakeet = Parakeet::load(&models).unwrap();
        let (mut clean_right, mut noisy_right, mut n) = (0, 0, 0);
        // Kokoro's first 28 voices speak English: American and British, women and men.
        for voice in (0..28).step_by(2) {
            for (p, place) in places.iter().enumerate() {
                let text = commands[(voice as usize / 2 + p) % commands.len()].replace("{}", place);
                let audio = kokoro
                    .generate_with_config(
                        &text,
                        &GenerationConfig { sid: voice, speed: 1.0, ..Default::default() },
                        None::<fn(&[f32], f32) -> bool>,
                    )
                    .unwrap();
                let clean = resampler.resample(audio.samples(), true);
                resampler.reset();
                let rms = (clean.iter().map(|x| x * x).sum::<f32>() / clean.len() as f32).sqrt();
                let loud = rms / 10f32.powf(5.0 / 20.0) * 3f32.sqrt();
                let noisy: Vec<f32> = clean.iter().map(|x| x + loud * noise()).collect();
                for (sound, right) in [(&clean, &mut clean_right), (&noisy, &mut noisy_right)] {
                    let heard = parakeet.hear(sound).unwrap().text;
                    if format!(" {} ", plain(&heard)).contains(&format!(" {place} ")) {
                        *right += 1;
                    } else {
                        println!("{text:?} heard {heard:?}");
                    }
                }
                n += 1;
            }
        }
        println!("place names heard {clean_right}/{n} clean, {noisy_right}/{n} under noise");
    }

    /// Feeds `frames` 10 ms frames at `level` and plays the mouth's part; returns what Fren did, by frame.
    fn talk(overlap: &mut Overlap, voice: &mut Voice, at: &mut u64, frames: usize, level: f32, speech: bool) -> Vec<(usize, &'static str)> {
        let mut acts = Vec::new();
        for i in 0..frames {
            if let Some(act) = overlap.frame(level, *voice, speech, *at) {
                let act = match act {
                    Act::Duck => {
                        voice.ducked = true;
                        "duck"
                    }
                    Act::Pause => {
                        voice.paused = true;
                        "pause"
                    }
                    Act::CarryOn => {
                        (voice.ducked, voice.paused) = (false, false);
                        "carry on"
                    }
                };
                acts.push((i, act));
            }
            *at += FRAME as u64;
        }
        acts
    }

    #[test]
    fn a_reply_waits_for_someone_already_talking() {
        let (mut overlap, mut at) = (Overlap::default(), 0);
        let mut voice = Voice { busy: false, ducked: false, paused: false };
        talk(&mut overlap, &mut voice, &mut at, 100, 0.001, false);
        // They went on after a short pause, and the reply is ready while they're still talking.
        talk(&mut overlap, &mut voice, &mut at, 20, 0.05, true);
        voice.busy = true;
        assert_eq!(talk(&mut overlap, &mut voice, &mut at, 1, 0.05, true), [(0, "pause")], "before it makes a sound");
        assert!(overlap.onset.is_some(), "their words decide, as when talked over");
        let (mut overlap, mut at) = (Overlap::default(), 0);
        let mut voice = Voice { busy: false, ducked: false, paused: false };
        talk(&mut overlap, &mut voice, &mut at, 100, 0.001, false);
        voice.busy = true;
        assert!(talk(&mut overlap, &mut voice, &mut at, 50, 0.001, false).is_empty(), "a reply starting in quiet just plays");
    }

    #[test]
    fn talked_over_it_hesitates_pauses_and_carries_on() {
        let (mut overlap, mut at) = (Overlap::default(), 0);
        let mut voice = Voice { busy: false, ducked: false, paused: false };
        talk(&mut overlap, &mut voice, &mut at, 100, 0.001, false);
        assert!(talk(&mut overlap, &mut voice, &mut at, 30, 0.05, true).is_empty(), "nothing to do while Fren is quiet");
        voice.busy = true;
        talk(&mut overlap, &mut voice, &mut at, 100, 0.001, false);

        // A leftover burst of Fren's own voice is too short to matter.
        assert!(talk(&mut overlap, &mut voice, &mut at, 15, 0.05, false).is_empty());
        talk(&mut overlap, &mut voice, &mut at, 100, 0.001, false);

        // Typing is loud but isn't speech, so it changes nothing.
        assert!(talk(&mut overlap, &mut voice, &mut at, 60, 0.05, false).is_empty());
        talk(&mut overlap, &mut voice, &mut at, 100, 0.001, false);

        // Someone talking over it, with gaps between words: it hesitates, then pauses, and with no words on their way
        // to Parakeet it carries on once they're quiet.
        let mut acts = Vec::new();
        for word in 0..6 {
            let more = talk(&mut overlap, &mut voice, &mut at, 8, 0.07, true);
            acts.extend(more.into_iter().map(|(i, act)| (word * 10 + i, act)));
            talk(&mut overlap, &mut voice, &mut at, 2, 0.003, true);
        }
        assert_eq!(acts, [(11, "duck"), (23, "pause")]);
        assert!(overlap.onset.is_some());
        assert_eq!(talk(&mut overlap, &mut voice, &mut at, 100, 0.001, false), [(58, "carry on")]);

        // With their words on their way to Parakeet, it waits for those instead, unless that takes far too long.
        assert_eq!(talk(&mut overlap, &mut voice, &mut at, 60, 0.07, true), [(9, "duck"), (19, "pause")]);
        overlap.asked.store(true, Ordering::SeqCst);
        assert!(talk(&mut overlap, &mut voice, &mut at, 100, 0.001, false).is_empty());
        assert_eq!(talk(&mut overlap, &mut voice, &mut at, 400, 0.001, false), [(300, "carry on")]);
    }

    #[test]
    fn keeps_what_was_heard_lately() {
        let mut recent = Recent::default();
        recent.push(&[1.0, 2.0, 3.0]);
        recent.push(&[4.0, 5.0]);
        assert_eq!(recent.end, 5);
        assert_eq!(recent.since(3), [4.0, 5.0]);
        assert_eq!(recent.since(0), [1.0, 2.0, 3.0, 4.0, 5.0]);
    }

    #[test]
    fn a_lone_stop_counts_while_fren_counts_for_one() {
        let stop = Some(Duration::from_millis(120));
        assert!(echo_only(stop, false), "talking, Fren takes a stop this brief for its own voice");
        assert!(!echo_only(stop, true), "counting for a try of \"stop\", the words decide");
        assert!(!echo_only(Some(ENOUGH), false));
        assert!(!echo_only(None, false), "not said over Fren");
        assert!(!echo_only(None, true));
        let counting = "four, five, six";
        assert!(!takes_the_turn("Stop, five.", counting, true, false, false), "half of it is Fren's own words");
        assert!(takes_the_turn("Stop, five.", counting, true, false, true), "the count never says stop");
        assert!(!takes_the_turn("Five, six.", counting, true, false, true), "the count alone is still Fren's own voice");
    }

    #[test]
    fn knows_who_wants_the_turn() {
        let saying = "That mix is called superposition. Qubits can also be entangled.";
        assert!(wants_the_turn("Wait, wait, can you explain superposition again?", saying));
        assert!(!wants_the_turn("Yeah, right.", saying));
        assert!(!wants_the_turn("Called superposition.", saying), "its own voice, leaking through");
        assert!(!wants_the_turn("", saying));
    }

    #[test]
    fn hears_who_is_only_listening() {
        for said in ["Mm-hmm.", "Uh-huh.", "Yeah, right.", "I see.", "Okay."] {
            assert!(just_listening(said), "{said}");
        }
        for said in ["Wait.", "Yeah, but what about cats?", "Stop!", ""] {
            assert!(!just_listening(said), "{said}");
        }
    }

    #[test]
    fn waits_for_the_end_of_a_sentence() {
        assert_eq!(finished("Who invented the aeroplane?"), Some(true));
        assert_eq!(finished("Who invented"), None, "the voice decides");
        assert_eq!(finished("Do you..."), Some(false));
        assert_eq!(finished("So if I want to attach a router,"), Some(false));
        assert_eq!(finished("Yeah, and."), Some(false));
        assert_eq!(finished("Öhm."), Some(false));
        assert_eq!(finished("I think so."), Some(true));
        assert_eq!(finished("Uh-huh."), Some(true));
        assert_eq!(finished("Let's talk about"), Some(false), "live, this was answered");
        assert_eq!(finished("Let's talk about."), Some(false));
        assert_eq!(finished("I went to the"), Some(false));
        assert_eq!(finished("What are you talking about?"), Some(true));
        assert_eq!(finished("Wait, wait, hold on."), Some(true));
        assert_eq!(finished("Aerodynamics"), None);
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

    #[test]
    fn the_page_shows_the_line_as_heard_so_far() {
        let mut live = Live::default();
        assert_eq!(live.guessed(" "), None, "no words yet");
        assert_eq!(live.dropped(), None, "nothing shown, nothing to clear");
        assert_eq!(live.guessed("What's the weather in"), Some("What's the weather in".into()));
        live.hold("What's the weather in");
        assert_eq!(live.guessed("Lamu"), Some("What's the weather in Lamu".into()), "the next piece after the words held");
        assert_eq!(live.dropped(), Some("What's the weather in".into()), "a cough after it: back to the words held");
        assert!(live.ended(), "on its way as words: `said` takes its place");
        assert_eq!(live.guessed("Hi"), Some("Hi".into()), "a new line starts afresh");
        assert!(live.ended());
        assert!(!live.ended(), "shown once");
    }

    #[test]
    fn a_guess_counts_only_if_it_heard_all_the_speech() {
        let mut guess = Guess::default();
        assert_eq!(guess.paused(1000, 8000), 8000 + PREROLL + samples_in(EARLY));
        assert!(guess.ended(1000, 8000), "nothing was said after the pause");
        guess.paused(1000, 4000);
        assert_eq!(guess.paused(6000, 3000), 8000 + PREROLL + samples_in(EARLY), "a later pause goes back to where the speech began");
        assert!(guess.ended(1000, 8000));
        guess.paused(20_000, 3000);
        assert!(guess.ended(20_000, 2744), "the detector's piece ends a little sooner");
        guess.paused(20_000, 3000);
        assert!(!guess.ended(20_000, 5400), "they said more after the guess");
        assert!(!guess.ended(30_000, 2000), "no guess since the last piece");
    }

    #[test]
    fn writes_a_wav_header() {
        let wav = wav(&[0.0, 0.5, -1.0]);
        assert_eq!(&wav[..4], b"RIFF");
        assert_eq!(wav.len(), 44 + 6);
        assert_eq!(i16::from_le_bytes([wav[46], wav[47]]), 16383);
    }
}
