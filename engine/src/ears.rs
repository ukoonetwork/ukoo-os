//! Pebble's hearing: the microphone, the Silero voice detector, and Whisper through whisper-server.

use std::collections::VecDeque;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, mpsc as sync_mpsc};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use reqwest::multipart::{Form, Part};
use serde::Deserialize;
use sherpa_onnx::{SileroVadModelConfig, VadModelConfig, VoiceActivityDetector};
use tokio::sync::{mpsc, oneshot};

use crate::echo::Canceller;
use crate::chatty;
use crate::keywords::{Keyword, Keywords};
use crate::mouth::{self, Mouth};
use crate::rover::Brake;
use crate::turn::Turn;

const WHISPER: &str = "http://127.0.0.1:8178";
// Whisper's window, in 20 ms steps; sent with every request too, since a running whisper-server may have been started
// with another.
const AUDIO_CTX: &str = "1024";
pub(crate) const RATE: i32 = 16_000;
/// The silence that ends what someone is saying.
pub const END_OF_SPEECH: Duration = Duration::from_millis(500);
// A pause this long sends what was said so far to Whisper, a guess at the turn's words: if it goes on to END_OF_SPEECH,
// they're ready then instead of Whisper's 0.36 s later. Speech after the pause makes the guess stale.
const EARLY: Duration = Duration::from_millis(100);
// What Whisper hears as unfinished ("Who invented", "Well...") waits this long for the rest before Pebble answers. At
// 1.2 s it answered "Well..." and "India, yeah, I..." while people were still thinking. Held text that was said over
// Pebble keeps it paused, so this plus the detector and Whisper stays under STUCK.
const UNFINISHED: Duration = Duration::from_millis(2500);
// Talked over, Pebble judges loud speech in 10 ms frames, loud by level and speech by the quick detector, which keeps
// out typing, knocks and what's left of its own echo: it lowers its voice after 0.1 s of it within 0.3 s, and pauses
// after 0.2 s within 0.6 s, keeping its place until it hears what they said. By loudness alone, "wait, wait" and
// "yeah, right" look the same for a whole second; the words tell them apart.
const FRAME: usize = RATE as usize / 100;
const DUCK: (usize, usize) = (10, 30);
const PAUSE: (usize, usize) = (20, 60);
// With nothing loud for CALM and no words on their way to Whisper, it carries on; after STUCK, whatever happened.
const CALM: u64 = RATE as u64 * 6 / 10;
const STUCK: u64 = RATE as u64 * 4;
// Speech over Pebble with less loud time than this is what the canceller left of its own voice: short bursts, up to
// 0.4 s in the echo test, some as loud as a person.
const ENOUGH: Duration = Duration::from_millis(250);
// Loud is this many times the room's quiet level, and never under LEAST_LOUD. With the Mac at 44% volume, a voice from
// its speakers reached 0.04, and Pebble's own leftovers stayed under 0.003.
const OVER_QUIET: f32 = 6.0;
const LEAST_LOUD: f32 = 0.01;
// Words said over Pebble are sent from this long before they got loud. Where they got loud is forgotten after
// STALE with nothing loud, longer than the 0.5 s the detector takes to close a piece of speech.
const PREROLL: u64 = RATE as u64 * 3 / 10;
const STALE: u64 = RATE as u64 * 8 / 10;
// At most this much goes ahead of what the detector heard, so a stale start can't send Whisper a long clip it fills
// with repeats.
const LEAD: u64 = RATE as u64 * 4;
// The last 30 s the detector heard.
const KEPT: usize = RATE as usize * 30;

pub enum Heard {
    /// `over`: said over Pebble, and it gave way. `sound`: what Whisper heard, at 16 kHz.
    Words { text: String, ended: Instant, took: Duration, lasted: Duration, over: bool, sound: Vec<f32> },
    /// In strict mode: someone talked over Pebble, and not to it.
    Over,
    Failed(String),
    /// With UKOO_TRACE set: speech lost before it became words or a turn, which otherwise leaves no mark.
    Trace(String),
    /// Its name, said while it was asleep.
    Called,
    /// "Stop", said while it was talking or with a body connected; it has stopped, and `halted` the body if it was moving.
    Stopped { halted: bool },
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

/// The words Whisper heard in a guess.
type Guessed = oneshot::Receiver<Result<String>>;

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
}

pub struct Ears {
    /// Asleep, nothing from the microphone reaches the voice detector, so nothing is transcribed or kept.
    pub awake: Arc<AtomicBool>,
    /// While set, words said over Pebble stop it only if they're meant for it, so a TV can't.
    pub strict: Arc<AtomicBool>,
    /// Whether the voice detector is in the middle of someone's speech.
    pub speaking: Arc<AtomicBool>,
    pub microphone: String,
    /// How many times sound from the microphone went missing, when the Mac was too busy to take it in time.
    pub dropped: Arc<AtomicU64>,
    /// Whether the owner's keyword detector is listening for "Pebble" and "stop", asleep or awake.
    pub hears_its_name: bool,
    _whisper: Whisper,
    closing: Arc<AtomicBool>,
    listening: Option<std::thread::JoinHandle<()>>,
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

/// The whisper-server this engine started, stopped when dropped; none if one was already running.
pub(crate) struct Whisper(Option<Child>);

impl Drop for Whisper {
    fn drop(&mut self) {
        if let Some(child) = &mut self.0 {
            child.kill().ok();
            child.wait().ok();
        }
    }
}

impl Ears {
    /// Starts whisper-server if it isn't running, opens the microphone and listens while awake, even while `mouth`
    /// talks: the echo canceller takes its voice out. `expect` is words Whisper should listen out for. What it hears
    /// comes out of the receiver.
    /// `keyword_detector` is the owner's, if there is one (learn/keywords.py writes it). `brake` stops the body it's
    /// connected to, the moment "stop" is heard.
    pub async fn start(
        models: &Path,
        mouth: Arc<Mouth>,
        expect: String,
        keyword_detector: Option<&Path>,
        brake: Option<Brake>,
    ) -> Result<(Ears, mpsc::UnboundedReceiver<Heard>)> {
        let http = reqwest::Client::new();
        let whisper = start_whisper(&http, &models.join("whisper/ggml-large-v3-turbo.bin")).await?;

        // cpal's stream can't move between threads, so one thread opens it and keeps it alive.
        let (chunks_in, chunks) = sync_mpsc::channel::<Vec<f32>>();
        let (opened, rate) = sync_mpsc::channel();
        let dropped = Arc::new(AtomicU64::new(0));
        let missing = dropped.clone();
        std::thread::spawn(move || match open_microphone(chunks_in, missing) {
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
        let mut ears = Ears {
            awake: Arc::new(AtomicBool::new(false)),
            strict: Arc::new(AtomicBool::new(false)),
            speaking: Arc::new(AtomicBool::new(false)),
            microphone,
            dropped,
            hears_its_name: false,
            _whisper: whisper,
            closing: Arc::new(AtomicBool::new(false)),
            listening: None,
        };

        let detector = VoiceActivityDetector::create(&detector(models), 30.0).context("the voice detector didn't load")?;
        let over = VoiceActivityDetector::create(&overheard(models), 30.0).context("the voice detector didn't load")?;
        let early = VoiceActivityDetector::create(&pausing(models), 30.0).context("the voice detector didn't load")?;
        let mut keywords = match keyword_detector.filter(|path| path.exists()).map(|path| Keywords::load(models, path)) {
            Some(Ok(keywords)) => Some(keywords),
            Some(Err(e)) => {
                eprintln!("Pebble won't hear its name or \"stop\": {e:#}");
                None
            }
            None => None,
        };
        ears.hears_its_name = keywords.is_some();
        let turn = match Turn::load(models) {
            Ok(turn) => Some(Arc::new(std::sync::Mutex::new(turn))),
            Err(e) => {
                eprintln!("Without the end-of-turn model, words with no full stop wait {:.1} s for more: {e:#}", UNFINISHED.as_secs_f32());
                None
            }
        };
        let (mut from_mic, mut from_speaker) = (Resampler::new(rate, RATE as u32), Resampler::new(mouth.rate(), RATE as u32));
        let (played, mut canceller) = (mouth.played(), Canceller::new());
        let (segments_in, mut segments) = mpsc::unbounded_channel::<(Vec<f32>, Instant, Option<Duration>, Option<Guessed>)>();
        let (guesses_in, mut guesses) = mpsc::unbounded_channel::<(Vec<f32>, oneshot::Sender<Result<String>>)>();
        let (heard_in, heard) = mpsc::unbounded_channel();
        let called = heard_in.clone();
        let (awake, closing, talker) = (ears.awake.clone(), ears.closing.clone(), mouth.clone());
        let strict = ears.strict.clone();
        let asked = Arc::new(AtomicBool::new(false));
        let asking = asked.clone();
        let (speaking, still_talking) = (ears.speaking.clone(), ears.speaking.clone());
        ears.listening = Some(std::thread::spawn(move || {
            mouth::urgent();
            let (mut overlap, mut recent) = (Overlap { asked: asked.clone(), ..Default::default() }, Recent::default());
            let (mut guess, mut guessing) = (Guess::default(), None);
            for chunk in chunks {
                if closing.load(Ordering::SeqCst) {
                    break;
                }
                // What the speaker played reaches the canceller before the microphone hears it.
                for piece in played.try_iter() {
                    canceller.played(&from_speaker.push(&piece));
                }
                let heard = canceller.heard(&from_mic.push(&chunk));
                // Asleep, this is all that hears: the name wakes Pebble, and nothing is kept.
                let moving = brake.as_ref().is_some_and(Brake::moving);
                // What's left of Pebble's own "stop" isn't someone stopping it talking; a body halts anyway, since that's safe.
                let hushes = talker.busy() && !talker.saying().to_lowercase().contains("stop");
                match keywords.as_mut().map(|keywords| keywords.hear(&heard, moving)) {
                    Some(Ok(Some(Keyword::Pebble))) if !awake.load(Ordering::SeqCst) => {
                        called.send(Heard::Called).ok();
                    }
                    Some(Ok(Some(Keyword::Stop))) if brake.is_some() || hushes => {
                        let halted = brake.as_ref().is_some_and(Brake::stop);
                        if hushes {
                            talker.hush();
                        }
                        called.send(Heard::Stopped { halted }).ok();
                    }
                    Some(Ok(Some(word))) if std::env::var_os("UKOO_TRACE").is_some() => {
                        called.send(Heard::Trace(format!("trace: heard {word:?}, with nothing to do"))).ok();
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
                    continue;
                }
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
                        // Talked over, the detector is slow to trust a voice mixed with what's left of Pebble's echo
                        // (2.3 s in a test), so the words start where the loudness did.
                        let said = match overlap.onset.take() {
                            Some(at) => {
                                overlap.asked.store(true, Ordering::SeqCst);
                                let longest = (segment.samples().len() as u64 + LEAD).min(recent.end);
                                let said = recent.since(at.saturating_sub(PREROLL).max(recent.end - longest));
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

        // Whisper takes one piece at a time, so only the newest guess is worth its time.
        let (guessing_http, guessing_expect) = (http.clone(), expect.clone());
        tokio::spawn(async move {
            while let Some(mut next) = guesses.recv().await {
                while let Ok(newer) = guesses.try_recv() {
                    next = newer;
                }
                let (samples, words) = next;
                if !words.is_closed() {
                    words.send(transcribe(&guessing_http, &samples, &guessing_expect).await).ok();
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
                            let Some(Held { text, over, began, ended, sound }) = held.take() else { continue };
                            if over {
                                mouth.hush();
                            }
                            let over = over && !strict.load(Ordering::SeqCst);
                            heard_in.send(Heard::Words { text, ended, took: Duration::ZERO, lasted: ended - began, over, sound }).ok();
                            continue;
                        }
                    }
                } else {
                    segments.recv().await
                };
                let Some((samples, ended, over, guessed)) = next else { break };
                // Said over Pebble, the words decide: it stops for a turn. For anything else the listening thread
                // carries on, once they're quiet: a scrap like "wait, wait," can come before the rest.
                let not_a_turn = || asking.store(false, Ordering::SeqCst);
                let trace = |what: String| {
                    if tracing {
                        heard_in.send(Heard::Trace(format!("trace: {what}"))).ok();
                    }
                };
                let seconds = samples.len() as f64 / f64::from(RATE);
                if over.is_some_and(|loud| loud < ENOUGH) {
                    not_a_turn();
                    trace(format!("{seconds:.1} s over Pebble, too little of it loud: ignored"));
                    continue;
                }
                let (over, start) = (over.is_some(), Instant::now());
                let guessed = match guessed {
                    Some(guessed) => guessed.await.ok().and_then(Result::ok),
                    None => None,
                };
                let words = match guessed {
                    Some(words) => Ok(words),
                    None => transcribe(&http, &samples, &expect).await,
                };
                match words {
                    Ok(text) if text.is_empty() => {
                        not_a_turn();
                        trace(format!("{seconds:.1} s of sound, no words from Whisper: ignored"));
                    }
                    Ok(text) => {
                        let began = ended.checked_sub(Duration::from_secs_f64(seconds)).unwrap_or(ended);
                        let (text, over, began, sound) = match held.take() {
                            Some(before) => (format!("{} {text}", before.text), before.over || over, before.began, [before.sound, samples].concat()),
                            None => (text, over, began, samples),
                        };
                        let strict = strict.load(Ordering::SeqCst);
                        if over && !takes_the_turn(&text, &mouth.saying(), mouth.busy(), strict) {
                            not_a_turn();
                            trace(format!("over Pebble, not a turn (strict {strict}): \"{text}\""));
                            // What's left of Pebble's own voice isn't someone talking over it.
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
                            if over {
                                mouth.hush();
                            }
                            let lasted = ended - began;
                            heard_in.send(Heard::Words { text, ended, took: start.elapsed(), lasted, over: over && !strict, sound }).ok();
                        } else {
                            trace(format!("unfinished, waiting for the rest: \"{text}\""));
                            held = Some(Held { text, over, began, ended, sound });
                        }
                    }
                    Err(e) => {
                        not_a_turn();
                        heard_in.send(Heard::Failed(format!("{e:#}"))).ok();
                    }
                }
            }
        });
        Ok((ears, heard))
    }
}

pub(crate) fn detector(models: &Path) -> VadModelConfig {
    // Silero's defaults: stricter ones missed "Stop.", and Whisper's made-up "Thank you."s are dropped anyway.
    detecting(models, 0.5, 0.25, END_OF_SPEECH)
}

/// The same detector, closing its pieces at the first short pause: its pieces line up with the detector's, so a guess
/// can tell whether it heard all of a turn.
fn pausing(models: &Path) -> VadModelConfig {
    detecting(models, 0.5, 0.25, EARLY)
}

/// A quicker, looser detector that only says whether someone's talking over Pebble: mixed with what's left of its
/// echo, the strict one took a second or more to trust a voice. Loudness keeps the echo and typing out.
fn overheard(models: &Path) -> VadModelConfig {
    detecting(models, 0.35, 0.1, END_OF_SPEECH)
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

/// Uses the whisper-server already listening, or starts one with a 20 s window and no language probabilities, which
/// took a command from 1.5 s to 0.36 s. Day 0's 10 s window was faster, but heard "red tent" as "red tend" even in a
/// clean recording; this one got ten test commands right.
pub(crate) async fn start_whisper(http: &reqwest::Client, model: &Path) -> Result<Whisper> {
    start_whisper_on(http, model, WHISPER, &[]).await
}

/// The same, listening at `url` (http://127.0.0.1:<port>), with `more` options.
pub(crate) async fn start_whisper_on(http: &reqwest::Client, model: &Path, url: &str, more: &[&str]) -> Result<Whisper> {
    if http.get(url).send().await.is_ok() {
        return Ok(Whisper(None));
    }
    let port = url.rsplit(':').next().context("no port in the address")?;
    let mut child = Command::new("whisper-server")
        .arg("--model")
        .arg(model)
        .args(["--host", "127.0.0.1", "--port", port, "--no-language-probabilities", "--audio-ctx", AUDIO_CTX])
        .args(more)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .context("whisper-server didn't start; is whisper-cpp installed?")?;
    stop_with_engine(child.id());
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        if http.get(url).send().await.is_ok() {
            return Ok(Whisper(Some(child)));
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
        // Killed rather than asked: asked, whisper-server aborts while freeing the GPU on its way out. And the engine
        // leaves without running C++'s exit code, which aborts while the voice detectors still run.
        // SAFETY: kill only sends a signal, to the process this engine started; _exit ends this one.
        unsafe {
            libc::kill(pid as i32, libc::SIGKILL);
            libc::_exit(130);
        }
    });
}

pub(crate) fn open_microphone(chunks: sync_mpsc::Sender<Vec<f32>>, dropped: Arc<AtomicU64>) -> Result<(cpal::Stream, u32, String)> {
    let device = cpal::default_host().default_input_device().context("no microphone found")?;
    let supported = device.default_input_config()?;
    if supported.sample_format() != cpal::SampleFormat::F32 {
        bail!("the microphone gives {} samples; only f32 is handled", supported.sample_format());
    }
    let config = supported.config();
    let channels = config.channels as usize;
    let name = device.description().map(|d| d.name().to_string()).unwrap_or_else(|_| "the microphone".to_string());
    let rate = config.sample_rate;
    let mut last: Option<(cpal::StreamInstant, usize)> = None;
    let stream = device.build_input_stream(
        config,
        move |data: &[f32], info: &cpal::InputCallbackInfo| {
            let (at, frames) = (info.timestamp().capture, data.len() / channels);
            // A piece arriving later than the last one's length means sound in between never reached us.
            if let Some((before, length)) = last
                && at.duration_since(before) > Duration::from_secs_f64(length as f64 / rate as f64) + Duration::from_millis(5)
            {
                dropped.fetch_add(1, Ordering::SeqCst);
            }
            last = Some((at, frames));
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

// What Whisper writes for noise. Said clearly they come back nearly certain (avg_logprob -0.07 for "Thank you."),
// made up from noise much less so (-0.44 for a burst).
const IMAGINED: &[&str] = &["thank you", "thanks", "thank you for watching", "thanks for watching", "bye", "you"];
const SURE: f64 = -0.3;

pub(crate) async fn transcribe(http: &reqwest::Client, samples: &[f32], expect: &str) -> Result<String> {
    transcribe_on(http, WHISPER, samples, expect).await
}

/// The same, from the whisper-server at `url`.
pub(crate) async fn transcribe_on(http: &reqwest::Client, url: &str, samples: &[f32], expect: &str) -> Result<String> {
    #[derive(Deserialize)]
    struct Said {
        text: String,
        segments: Vec<Segment>,
    }
    #[derive(Deserialize)]
    struct Segment {
        start: f64,
        text: String,
        avg_logprob: f64,
    }
    let file = Part::bytes(wav(samples)).file_name("speech.wav").mime_str("audio/wav")?;
    let form = Form::new()
        .part("file", file)
        .text("response_format", "verbose_json")
        .text("temperature", "0")
        .text("language", "en")
        .text("audio_ctx", AUDIO_CTX)
        .text("prompt", expect.to_string());
    let said: Said =
        http.post(format!("{url}/inference")).multipart(form).send().await?.error_for_status()?.json().await?;
    // Whisper sometimes fills its window by repeating what it heard, past the end of the clip.
    let length = samples.len() as f64 / RATE as f64;
    let segments: Vec<&Segment> = said.segments.iter().filter(|segment| segment.start < length).collect();
    let text = match said.segments.is_empty() {
        true => said.text.clone(),
        false => segments.iter().map(|segment| segment.text.as_str()).collect(),
    };
    let words = words_only(&without_repeats(&text));
    let sure = segments.iter().map(|s| s.avg_logprob).sum::<f64>() / segments.len().max(1) as f64;
    let plain: String = words.to_lowercase().chars().filter(|c| c.is_alphanumeric() || *c == ' ').collect();
    if sure < SURE && IMAGINED.contains(&plain.trim()) {
        return Ok(String::new());
    }
    Ok(words)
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

/// Whisper's text without the "[BLANK_AUDIO]", "(music)" and "*BOOM*" it writes for sounds that aren't words.
fn words_only(text: &str) -> String {
    let mut words = String::new();
    let mut depth = 0;
    let mut starred = false;
    for c in text.chars() {
        match c {
            '[' | '(' => depth += 1,
            ']' | ')' => depth = (depth - 1).max(0),
            '*' => starred = !starred,
            _ if starred => {}
            _ if depth == 0 => words.push(c),
            _ => {}
        }
    }
    let words = words.split_whitespace().collect::<Vec<_>>().join(" ");
    if words.chars().any(char::is_alphanumeric) { words } else { String::new() }
}

/// Someone talking while Pebble does: it lowers its voice, then pauses where it is, and their words decide whether it
/// stops for their turn or carries on ("mm-hmm", or what's left of its own echo).
#[derive(Default)]
struct Overlap {
    /// Whether each recent frame over Pebble was loud, newest last.
    recent: VecDeque<bool>,
    /// Where loud speech over Pebble began, in samples heard, until its words go to Whisper.
    onset: Option<u64>,
    /// Words said over Pebble are on their way to Whisper, which decides; shared with the task that asks it.
    asked: Arc<AtomicBool>,
    /// Whether Pebble was lowered or paused at the last frame.
    held: bool,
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

    /// One 10 ms frame of what the microphone heard, Pebble's voice taken out; `at` is where it starts, and `speech`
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
        // Still needed while the detector holds a piece of speech open: Pebble's leftover echo can keep it open.
        if !speech && at.saturating_sub(self.last_loud) > STALE {
            self.onset = None;
        }
        let held = voice.ducked || voice.paused;
        // Pebble finished, was stopped or carried on, so what was loud before doesn't count again.
        if !voice.busy || (self.held && !held) {
            self.recent.clear();
            self.asked.store(false, Ordering::SeqCst);
        }
        self.held = held;
        if !voice.busy {
            return None;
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

/// Root mean square: how loud some samples are.
fn level(samples: &[f32]) -> f32 {
    (samples.iter().map(|s| s * s).sum::<f32>() / samples.len().max(1) as f32).sqrt()
}

/// The words, lower case, without punctuation.
fn words(text: &str) -> Vec<String> {
    text.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|word| !word.is_empty()).map(String::from).collect()
}

/// The text without any sentence said again straight after itself, whole or in part, the way Whisper repeats when it
/// loops.
fn without_repeats(text: &str) -> String {
    let mut kept: Vec<&str> = Vec::new();
    for sentence in text.split_inclusive(['.', '?', '!']) {
        let said = words(sentence);
        if !kept.last().is_some_and(|last| !said.is_empty() && words(last).starts_with(&said)) {
            kept.push(sentence);
        }
    }
    kept.concat()
}

/// Whether words heard over Pebble stop it. In strict mode a TV shouldn't, so they have to be meant for it. Once it
/// has finished there's nothing to stop, and they're judged like anything else it hears.
fn takes_the_turn(text: &str, saying: &str, busy: bool, strict: bool) -> bool {
    if !busy {
        return true;
    }
    if strict && !(chatty::names_pebble(text) || chatty::says_stop(text) || asks_for_quiet(text)) {
        return false;
    }
    wants_the_turn(text, saying)
}

/// Whether words heard over Pebble want the turn: not just listening, and not what's left of Pebble's own voice
/// (`saying`), which the canceller can let through in bursts.
fn wants_the_turn(text: &str, saying: &str) -> bool {
    let (heard, pebble) = (words(text), words(saying));
    let echoed = heard.iter().filter(|word| pebble.contains(word)).count();
    !heard.is_empty() && !just_listening(text) && echoed * 2 < heard.len()
}

/// Whether the words are a run of what Pebble just said (`saying`), word for word: its own voice heard back as it
/// finished. People echo some of its words in a reply, so only all of them in a row count.
pub fn repeats(text: &str, saying: &str) -> bool {
    let (heard, pebble) = (words(text), words(saying));
    heard.len() >= 3 && pebble.windows(heard.len()).any(|run| run == heard)
}

/// Whether the words only show that someone's listening ("mm-hmm", "yeah, right") rather than take a turn.
fn just_listening(text: &str) -> bool {
    const ONLY: &[&str] = &[
        "mm", "mmm", "mhm", "hmm", "mmhmm", "uh", "huh", "ah", "oh", "yeah", "yes", "yep", "right", "okay", "ok", "sure",
        "wow", "cool", "nice", "true", "exactly", "i", "see",
    ];
    let words = words(text);
    !words.is_empty() && words.len() <= 3 && words.iter().all(|word| ONLY.contains(&word.as_str()))
}

/// What Whisper's words say about whether a sentence is finished: it ends one with . ? or !, but "..." or a comma
/// trails off, and so does a last word nobody stops at ("And.", "Öhm."). With no mark at the end they don't say:
/// Whisper sometimes leaves punctuation out of a whole sentence.
fn finished(text: &str) -> Option<bool> {
    const GOING_ON: &[&str] = &["and", "but", "because", "um", "uh", "uhm", "er", "erm", "ehm", "öhm"];
    let text = text.trim_end_matches(['"', '\'', ')', ' ']);
    let last = words(text).pop();
    if text.ends_with("...") || text.ends_with(',') || last.is_some_and(|word| GOING_ON.contains(&word.as_str())) {
        return Some(false);
    }
    text.ends_with(['.', '?', '!']).then_some(true)
}

/// Whether the words ask Pebble to stop listening.
pub fn asks_for_quiet(text: &str) -> bool {
    let plain: String = text.to_lowercase().chars().map(|c| if c.is_alphanumeric() { c } else { ' ' }).collect();
    let plain = plain.split_whitespace().collect::<Vec<_>>().join(" ");
    ["go to sleep", "stop listening"].iter().any(|phrase| plain.contains(phrase))
}

/// A 16-bit mono WAV's samples.
pub(crate) fn read_wav(path: &Path) -> Result<Vec<f32>> {
    let bytes = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    let mut at = 12;
    while at + 8 <= bytes.len() {
        let size = u32::from_le_bytes(bytes[at + 4..at + 8].try_into()?) as usize;
        if &bytes[at..at + 4] == b"data" {
            let data = &bytes[at + 8..(at + 8 + size).min(bytes.len())];
            return Ok(data.chunks_exact(2).map(|b| f32::from(i16::from_le_bytes([b[0], b[1]])) / 32768.0).collect());
        }
        at += 8 + size + (size & 1);
    }
    bail!("{} has no sound in it", path.display())
}

/// 16-bit mono WAV at 16 kHz, the format whisper-server reads.
pub(crate) fn wav(samples: &[f32]) -> Vec<u8> {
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
/// A recording cut into pieces as the ears cut it, through both voice detectors: each piece's whole sound, and the
/// guess Whisper gets at the pause before the piece ends, with how far ahead of the end it goes.
pub(crate) fn pieces_of(models: &Path, recording: &[f32]) -> Vec<(Vec<f32>, Option<(Vec<f32>, Duration)>)> {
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

    use super::*;

    #[test]
    fn with_open_ears_only_words_for_pebble_stop_it() {
        let saying = "The red tent is on your left.";
        assert!(takes_the_turn("Pass me the salt please.", saying, true, false));
        assert!(!takes_the_turn("Pass me the salt please.", saying, true, true));
        assert!(takes_the_turn("Pass me the salt please.", saying, false, true));
        assert!(takes_the_turn("Pebble, what time is it?", saying, true, true));
        assert!(takes_the_turn("Stop!", saying, true, true));
        assert!(takes_the_turn("Go to sleep.", saying, true, true));
        assert!(!takes_the_turn("Mind your business.", saying, true, true));
    }

    #[test]
    fn hears_a_request_for_quiet() {
        assert!(asks_for_quiet("Okay Pebble, go to sleep."));
        assert!(asks_for_quiet("Go to sleep."));
        assert!(asks_for_quiet("GO TO SLEEP!"));
        assert!(asks_for_quiet("Stop listening!"));
        assert!(!asks_for_quiet("Mind your business."));
        assert!(!asks_for_quiet("I couldn't sleep last night."));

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

    /// Pebble reads while macOS's voice talks over it from the same speakers, like someone in the room: the canceller
    /// only knows Pebble's voice, so the other one comes through. "Yeah, right" should let Pebble carry on, and a
    /// real question should pause it and come through whole.
    /// cargo test --release -- --ignored pauses_when_talked_over --nocapture (plays about 25 s out loud)
    #[tokio::test]
    #[ignore]
    async fn pauses_when_talked_over() {
        let models = Path::new(env!("CARGO_MANIFEST_DIR")).join("../models");
        let line = |name: &str, text: &str| {
            let file = std::env::temp_dir().join(format!("ukoo-talked-over-{name}.aiff"));
            assert!(Command::new("say").args(["-v", "Samantha", "-o"]).arg(&file).arg(text).status().unwrap().success());
            file
        };
        let listening = line("listening", "Yeah, right.");
        let question = line("question", "Wait, wait. Can you explain superposition again, more slowly?");
        let mouth = Arc::new(Mouth::new(&models).unwrap());
        let (ears, mut heard) = Ears::start(&models, mouth.clone(), String::new(), None, None).await.unwrap();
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
            assert!(mouth.busy() && !paused, "Pebble paused or stopped with nobody talking over it");
            dips += usize::from(ducked && !was);
            was = ducked;
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        println!("Alone for 8 s: lowered its voice {dips} times");
        play(listening).await;
        tokio::time::sleep(Duration::from_secs(3)).await;
        assert!(mouth.busy() && mouth.held() == (false, false), "Pebble didn't carry on after \"yeah, right\"");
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
        // What the chat does with words said over Pebble.
        mouth.hush();
        playing.await.unwrap();
        println!("After the player started: paused at {paused:?}, words at {words_at:?}: {words:?}");
        println!("It had said {:?}", mouth.cut_off());
        assert!(paused.is_some_and(|t| t < Duration::from_millis(1500)), "paused {paused:?}");
        assert!(words.to_lowercase().contains("superposition"), "heard {words:?}");
    }

    /// One phrase from the speakers, recorded raw, then heard by Whisper three ways: macOS's resampler, ours, and ours
    /// with the echo canceller, to tell what the room does from what the engine does.
    /// cargo test --release -- --ignored hears_through_each_step --nocapture (plays a few seconds out loud)
    #[tokio::test]
    #[ignore]
    async fn hears_through_each_step() {
        let models = Path::new(env!("CARGO_MANIFEST_DIR")).join("../models");
        let http = reqwest::Client::new();
        let _whisper = start_whisper(&http, &models.join("whisper/ggml-large-v3-turbo.bin")).await.unwrap();
        let dir = std::env::temp_dir();
        for phrase in ["Go to the red tent.", "Go to the blue tent."] {
            let clip = dir.join("ukoo-step.aiff");
            assert!(Command::new("say").args(["-v", "Samantha", "-o"]).arg(&clip).arg(phrase).status().unwrap().success());
            let (mic_in, mic) = sync_mpsc::channel();
            let (stream, rate, _) = open_microphone(mic_in, Default::default()).unwrap();
            play(clip).await;
            tokio::time::sleep(Duration::from_millis(500)).await;
            drop(stream);
            let raw: Vec<f32> = mic.try_iter().flatten().collect();

            let mut header = wav(&[]);
            header[24..28].copy_from_slice(&rate.to_le_bytes());
            header[28..32].copy_from_slice(&(rate * 2).to_le_bytes());
            let raw_file = dir.join("ukoo-step-raw.wav");
            let mut bytes = wav(&raw);
            bytes[24..32].copy_from_slice(&header[24..32]);
            std::fs::write(&raw_file, bytes).unwrap();
            let theirs = dir.join("ukoo-step-16k.wav");
            Command::new("afconvert").args(["-f", "WAVE", "-d", "LEI16@16000", "-c", "1"]).arg(&raw_file).arg(&theirs).status().unwrap();
            let theirs: Vec<f32> = std::fs::read(&theirs).unwrap()[44..].chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0).collect();

            let ours = Resampler::new(rate, RATE as u32).push(&raw);
            let mut canceller = Canceller::new();
            canceller.played(&vec![0.0; ours.len()]);
            let cancelled = canceller.heard(&ours);
            for (name, samples) in [("macOS resampler", &theirs), ("ours", &ours), ("ours + canceller", &cancelled)] {
                println!("{phrase:?} {name:>18}: {:?}", transcribe(&http, samples, "").await.unwrap());
            }
        }
    }

    // What the chat tells Whisper to expect when the simulator's rover is connected.
    const PLACES: &str = "Places: red tent, blue tent, fire pit, water tank, charging dock.";

    /// Short commands in macOS's voice through the speakers, as Pebble hears them: run it with the simulator going too.
    /// cargo test --release -- --ignored hears_short_commands --nocapture (plays about 30 s out loud)
    #[tokio::test]
    #[ignore]
    async fn hears_short_commands() {
        let models = Path::new(env!("CARGO_MANIFEST_DIR")).join("../models");
        let mouth = Arc::new(Mouth::new(&models).unwrap());
        let (ears, mut heard) = Ears::start(&models, mouth.clone(), PLACES.to_string(), None, None).await.unwrap();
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
            let got = match tokio::time::timeout(Duration::from_secs(4), heard.recv()).await {
                Ok(Some(Heard::Words { text, .. })) => text,
                Ok(Some(Heard::Failed(e))) => format!("(failed: {e})"),
                _ => "(nothing)".to_string(),
            };
            let exact = words(&got) == words(command);
            right += usize::from(exact);
            println!("{} {command:?} heard as {got:?}", if exact { "ok  " } else { "MISS" });
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        println!("{right} of {} heard exactly", commands.len());
    }

    /// Feeds `frames` 10 ms frames at `level` and plays the mouth's part; returns what Pebble did, by frame.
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
    fn talked_over_it_hesitates_pauses_and_carries_on() {
        let (mut overlap, mut at) = (Overlap::default(), 0);
        let mut voice = Voice { busy: false, ducked: false, paused: false };
        talk(&mut overlap, &mut voice, &mut at, 100, 0.001, false);
        assert!(talk(&mut overlap, &mut voice, &mut at, 30, 0.05, true).is_empty(), "nothing to do while Pebble is quiet");
        voice.busy = true;
        talk(&mut overlap, &mut voice, &mut at, 100, 0.001, false);

        // A leftover burst of Pebble's own voice is too short to matter.
        assert!(talk(&mut overlap, &mut voice, &mut at, 15, 0.05, false).is_empty());
        talk(&mut overlap, &mut voice, &mut at, 100, 0.001, false);

        // Typing is loud but isn't speech, so it changes nothing.
        assert!(talk(&mut overlap, &mut voice, &mut at, 60, 0.05, false).is_empty());
        talk(&mut overlap, &mut voice, &mut at, 100, 0.001, false);

        // Someone talking over it, with gaps between words: it hesitates, then pauses, and with no words on their way
        // to Whisper it carries on once they're quiet.
        let mut acts = Vec::new();
        for word in 0..6 {
            let more = talk(&mut overlap, &mut voice, &mut at, 8, 0.07, true);
            acts.extend(more.into_iter().map(|(i, act)| (word * 10 + i, act)));
            talk(&mut overlap, &mut voice, &mut at, 2, 0.003, true);
        }
        assert_eq!(acts, [(11, "duck"), (23, "pause")]);
        assert!(overlap.onset.is_some());
        assert_eq!(talk(&mut overlap, &mut voice, &mut at, 100, 0.001, false), [(58, "carry on")]);

        // With their words on their way to Whisper, it waits for those instead, unless that takes far too long.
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
    fn drops_what_whisper_repeats() {
        let looped = "Wait, can you explain? Wait, can you explain? wait can you explain?";
        assert_eq!(without_repeats(looped), "Wait, can you explain?");
        assert_eq!(without_repeats(" Yes. No. Yes."), " Yes. No. Yes.");
        assert_eq!(without_repeats("No trailing stop"), "No trailing stop");
        assert_eq!(without_repeats("Can you explain it again, more slowly? Can you explain it again, more"), "Can you explain it again, more slowly?");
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
    }

    #[test]
    fn keeps_only_words() {
        assert_eq!(words_only(" [BLANK_AUDIO]"), "");
        assert_eq!(words_only("(music) Go to the red tent."), "Go to the red tent.");
        assert_eq!(words_only("*BOOM*"), "");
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
        let samples = said("Hello Pebble. What is two plus three?");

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
            heard.push(transcribe(&http, segment, "").await.unwrap());
        }
        println!("{} segments: {heard:?}", segments.len());
        assert!(heard.join(" ").to_lowercase().contains("plus"), "heard {heard:?}");
    }

    /// cargo test --release -- --ignored holds_a_thought --nocapture (needs macOS's say and whisper-server)
    #[tokio::test]
    #[ignore]
    async fn holds_a_thought_that_trails_off() {
        let models = Path::new(env!("CARGO_MANIFEST_DIR")).join("../models");
        let http = reqwest::Client::new();
        let _whisper = start_whisper(&http, &models.join("whisper/ggml-large-v3-turbo.bin")).await.unwrap();
        for (words, whole) in [
            ("What is the capital of Kenya?", true),
            ("Well, um", false),
            ("I want to attach a router to my drone and", false),
            ("My sister is getting married and", false),
            ("And um", false),
        ] {
            let mut resampler = Resampler::new(44_100, RATE as u32);
            let mut samples: Vec<f32> = said(words).chunks(512).flat_map(|piece| resampler.push(piece)).collect();
            samples.extend(vec![0.0; RATE as usize / 2]);
            let text = transcribe(&http, &samples, "").await.unwrap();
            println!("{words:?} heard as {text:?}");
            assert_eq!(finished(&text).unwrap_or(false), whole, "{words:?} heard as {text:?}");
        }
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

    /// UKOO_CLIPS=<folder of 16 kHz WAVs> cargo test --release -- --ignored guesses_the_words --nocapture: runs each
    /// recording through both detectors as the ears do, and compares Whisper on the guess with Whisper on the whole
    /// piece (needs whisper-server)
    #[tokio::test]
    #[ignore]
    async fn guesses_the_words() {
        let models = Path::new(env!("CARGO_MANIFEST_DIR")).join("../models");
        let http = reqwest::Client::new();
        let _whisper = start_whisper(&http, &models.join("whisper/ggml-large-v3-turbo.bin")).await.unwrap();
        let mut files: Vec<PathBuf> = std::fs::read_dir(std::env::var("UKOO_CLIPS").expect("UKOO_CLIPS: a folder of recordings"))
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.extension().is_some_and(|e| e == "wav"))
            .collect();
        files.sort();
        transcribe(&http, &read_wav(&files[0]).unwrap(), "").await.unwrap();
        let ms = |d: Duration| d.as_millis();
        let (mut pieces, mut same, mut hear, mut waits) = (0, 0, Vec::new(), Vec::new());
        for file in &files {
            for (whole, guessed) in pieces_of(&models, &read_wav(file).unwrap()) {
                let started = Instant::now();
                let words = transcribe(&http, &whole, "").await.unwrap();
                let took = started.elapsed();
                hear.push(ms(took));
                pieces += 1;
                let name = file.file_stem().unwrap().to_string_lossy();
                let Some((sound, ahead)) = guessed else {
                    println!("{name}: no guess  {words:?}");
                    continue;
                };
                let started = Instant::now();
                let guessed = transcribe(&http, &sound, "").await.unwrap();
                let wait = started.elapsed().saturating_sub(ahead);
                waits.push(ms(wait));
                same += usize::from(guessed == words);
                println!("{name}: Whisper {} ms, guess sent {} ms early, wait {} ms  {words:?}{}", ms(took), ms(ahead), ms(wait), if guessed == words { String::new() } else { format!(" / guess {guessed:?}") });
            }
        }
        let median = |mut v: Vec<u128>| {
            v.sort_unstable();
            v.get(v.len() / 2).copied().unwrap_or(0)
        };
        println!("{} of {pieces} pieces guessed, {same} with the same words; median Whisper {} ms, median wait with a guess {} ms", waits.len(), median(hear), median(waits));
    }

    /// What macOS's say makes of `words`, at 44.1 kHz.
    fn said(words: &str) -> Vec<f32> {
        let file = std::env::temp_dir().join("ukoo-ears-test.wav");
        let spoken =
            Command::new("say").args(["-v", "Samantha", "--data-format=LEF32@44100", "-o"]).arg(&file).arg(words).status().unwrap();
        assert!(spoken.success());
        let bytes = std::fs::read(&file).unwrap();
        let mut at = 12;
        loop {
            let size = u32::from_le_bytes(bytes[at + 4..at + 8].try_into().unwrap()) as usize;
            if &bytes[at..at + 4] == b"data" {
                break bytes[at + 8..at + 8 + size].chunks_exact(4).map(|b| f32::from_le_bytes(b.try_into().unwrap())).collect();
            }
            at += 8 + size + (size & 1);
        }
    }

    #[test]
    fn writes_a_wav_header() {
        let wav = wav(&[0.0, 0.5, -1.0]);
        assert_eq!(&wav[..4], b"RIFF");
        assert_eq!(wav.len(), 44 + 6);
        assert_eq!(i16::from_le_bytes([wav[46], wav[47]]), 16383);
    }
}
