//! Fren's name and "stop", caught the moment they're said, without Whisper or the Mind, by a detector learned from
//! many voices (learn/wake), then from its owner's (learn/keywords.py): Whisper tiny.en's encoder with a small head. It
//! hears the last second every 0.1 s, asleep or awake. The catcher keeps the last few seconds in memory, so the times
//! Fren is called, or nearly called, can teach the detector; nothing here is written to disk (ONBOARDING.md says what
//! is).

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use anyhow::{Context, Result};
use ort::session::Session;
use ort::value::Tensor;
use serde::Deserialize;
use ukoo_core::contract;

use crate::audio::onnx::{self, MELS, Picture};
use crate::memory::store::Store;

const RATE: usize = 16_000;
const EVERY: usize = RATE / 10;
const SURE: f32 = 0.9;
// Over this a word may have been said: a spell over it that never gets enough sure checks in a row is a near miss.
const NEAR: f32 = 0.5;
// Checks in a row over SURE before a word counts: real ones lasted 6 to 8, a near miss ("stable" for "Pebble", its name then) 3.
// "Stop" never fired wrongly in tests, and wants to be quick; while the rover moves, one check does, since stopping
// it by mistake is safe.
const CALL_RUN: usize = 4;
const STOP_RUN: usize = 2;
const MOVING_STOP_RUN: usize = 1;
// What the catcher keeps of the latest sound, and how much of it each moment takes. A call is acted on about 0.4 s
// after the word; a near miss ends once the word has left the detector's last second.
const KEEP: usize = RATE * 3;
const CALL: usize = RATE * 3 / 2;
const MISS: usize = RATE * 2;
const STOPPED: usize = RATE;
/// A near miss of its name counts as a call when Fren is woken by hand, or by its name, within this.
pub const CONFIRM: Duration = Duration::from_secs(5);
/// How often the ears look for a newly learned detector.
pub const LOOK_EVERY: Duration = Duration::from_secs(2);
/// A call was Fren's name when a line meant for it follows within this; otherwise it was a false wake.
pub const ANSWERED_WITHIN: Duration = Duration::from_secs(10);
/// New examples of a word that make learning again worth it.
pub const LEARN_AFTER: usize = 5;
// The newest this many examples of each kind are kept.
const MOST_KEPT: usize = 200;
// Below this share of free memory, learning waits: the 24 GB Mac froze when heavy jobs stacked on a running Fren.
const LEAST_FREE: u32 = 25;
// The setting that keeps when learning last ran, in milliseconds: only examples kept since then count as new.
const TRIED_AT: &str = "keywords_tried_at";
// Whether learning is due is looked at no more often than this: it asks macOS how much memory is free.
const LOOK_AGAIN: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Keyword {
    Call,
    Stop,
}

/// What a check of the detector came to.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Event {
    /// Sure of the word on enough checks in a row to act on it.
    Heard(Keyword),
    /// Over NEAR for a while, then under it again without ever being acted on: perhaps said, and missed.
    Missed(Keyword),
}

pub struct Keywords {
    session: Session,
    picture: Picture,
    recent: VecDeque<f32>,
    due: usize,
    runs: Runs,
}

impl Keywords {
    pub fn load(detector: &Path) -> Result<Keywords> {
        let session = onnx::session(detector).context("the keyword detector didn't load")?;
        Ok(Keywords { session, picture: Picture::new(), recent: VecDeque::from(vec![0.0; RATE]), due: EVERY, runs: Runs::default() })
    }

    /// Takes the next piece of 16 kHz sound; returns what a check in it came to: a word heard enough checks in a row
    /// (fewer for "stop" while something is `moving`), or a near miss.
    pub fn hear(&mut self, sound: &[f32], moving: bool) -> Result<Option<Event>> {
        let mut heard = None;
        for &sample in sound {
            self.recent.pop_front();
            self.recent.push_back(sample);
            self.due -= 1;
            if self.due == 0 {
                self.due = EVERY;
                let [_, call, stop] = self.chances()?;
                let stop_run = if moving { MOVING_STOP_RUN } else { STOP_RUN };
                let event = self.runs.check([call, stop], stop_run);
                heard = heard.or(event);
            }
        }
        Ok(heard)
    }

    /// The chance the last second is neither word, Fren's name, or "stop".
    fn chances(&mut self) -> Result<[f32; 3]> {
        let picture = self.picture.of(self.recent.make_contiguous(), RATE);
        let outputs = self.session.run(ort::inputs![Tensor::from_array(([1usize, MELS, RATE / 160], picture))?])?;
        let (_, chance) = outputs[0].try_extract_tensor::<f32>()?;
        Ok([chance[0], chance[1], chance[2]])
    }
}

/// Each word's run of sure checks, and whether it has been over NEAR since it last fell under it, and acted on since.
#[derive(Default)]
struct Runs {
    sure: [usize; 2],
    near: [bool; 2],
    acted: [bool; 2],
}

impl Runs {
    /// One check's chances of Fren's name and "stop". A word is heard once a spell, as soon as its run of sure checks is
    /// long enough, "stop" first; a spell over NEAR that ends without that is a near miss.
    fn check(&mut self, chances: [f32; 2], stop_run: usize) -> Option<Event> {
        let lengths = [CALL_RUN, stop_run];
        let (mut heard, mut missed) = ([false; 2], [false; 2]);
        for word in 0..2 {
            let chance = chances[word];
            self.sure[word] = if chance >= SURE { self.sure[word] + 1 } else { 0 };
            // At least, not exactly: "stop" needs a shorter run once the rover moves, and a run already past it still counts.
            if self.sure[word] >= lengths[word] && !self.acted[word] {
                (heard[word], self.acted[word]) = (true, true);
            }
            if chance >= NEAR {
                self.near[word] = true;
            } else if self.near[word] {
                missed[word] = !self.acted[word];
                (self.near[word], self.acted[word]) = (false, false);
            }
        }
        match (heard, missed) {
            ([_, true], _) => Some(Event::Heard(Keyword::Stop)),
            ([true, _], _) => Some(Event::Heard(Keyword::Call)),
            (_, [_, true]) => Some(Event::Missed(Keyword::Stop)),
            (_, [true, _]) => Some(Event::Missed(Keyword::Call)),
            _ => None,
        }
    }
}

/// How a moment came to be worth learning from.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum How {
    /// The detector woke Fren: its name, unless nothing meant for Fren follows, which makes it a false wake.
    Called,
    /// The detector nearly caught its name, and Fren was woken by hand or by its name straight after.
    Missed,
    /// The detector stopped Fren talking.
    Stopped,
}

/// A moment to learn from: the word it most likely holds, and the sound up to it, at 16 kHz.
#[derive(Debug)]
pub struct Example {
    pub word: Keyword,
    pub how: How,
    pub sound: Vec<f32>,
}

/// The last few seconds of sound, and a near miss of Fren's name waiting to see whether the person calls it another way.
#[derive(Default)]
pub struct Catcher {
    recent: VecDeque<f32>,
    missed: Option<(Instant, Vec<f32>)>,
}

impl Catcher {
    pub fn hear(&mut self, sound: &[f32]) {
        self.recent.extend(sound);
        let extra = self.recent.len().saturating_sub(KEEP);
        self.recent.drain(..extra);
    }

    fn last(&self, samples: usize) -> Vec<f32> {
        self.recent.iter().skip(self.recent.len().saturating_sub(samples)).copied().collect()
    }

    /// What a detector event gives to learn from: a call while asleep, with a near miss just before it (the name said
    /// again), and a stop while Fren talked. A near miss of the name waits for the next call or for `woken`.
    pub fn event(&mut self, event: Event, asleep: bool, talking: bool, now: Instant) -> Vec<Example> {
        let mut found = Vec::new();
        match event {
            Event::Heard(Keyword::Call) if asleep => {
                found.extend(self.confirmed(now));
                found.push(Example { word: Keyword::Call, how: How::Called, sound: self.last(CALL) });
            }
            Event::Heard(Keyword::Stop) if talking => {
                found.push(Example { word: Keyword::Stop, how: How::Stopped, sound: self.last(STOPPED) })
            }
            Event::Missed(Keyword::Call) if asleep => {
                let sound = self.last(MISS);
                self.missed = Some((now, sound));
            }
            _ => {}
        }
        found
    }

    /// Fren was woken another way (Enter, Talk): a near miss of its name just before was the person calling it.
    pub fn woken(&mut self, now: Instant) -> Option<Example> {
        self.confirmed(now)
    }

    fn confirmed(&mut self, now: Instant) -> Option<Example> {
        let (at, sound) = self.missed.take()?;
        (now.duration_since(at) <= CONFIRM).then_some(Example { word: Keyword::Call, how: How::Missed, sound })
    }
}

/// Notices a newly learned detector: learn/keywords.py swaps the file in whole, which changes its time.
pub struct Watched {
    path: PathBuf,
    modified: Option<SystemTime>,
    looked: Instant,
}

impl Watched {
    pub fn new(path: &Path, now: Instant) -> Watched {
        Watched { path: path.to_path_buf(), modified: modified(path), looked: now }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Whether the file has appeared or been replaced since the last look, looking at most every LOOK_EVERY.
    pub fn changed(&mut self, now: Instant) -> bool {
        if now.duration_since(self.looked) < LOOK_EVERY {
            return false;
        }
        self.looked = now;
        let modified = modified(&self.path);
        let changed = modified.is_some() && modified != self.modified;
        self.modified = modified;
        changed
    }
}

fn modified(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|meta| meta.modified()).ok()
}

/// Calls waiting to see whether a line meant for Fren follows: one that does was its name, one that doesn't a false
/// wake.
#[derive(Default)]
pub struct Awaiting {
    calls: Vec<(Instant, Example)>,
}

impl Awaiting {
    pub fn add(&mut self, example: Example, now: Instant) {
        self.calls.push((now, example));
    }

    /// A line meant for Fren came: the calls just before it were its name.
    pub fn answered(&mut self, now: Instant) -> Vec<Example> {
        let (fresh, stale): (Vec<_>, Vec<_>) = self.calls.drain(..).partition(|(at, _)| now.duration_since(*at) <= ANSWERED_WITHIN);
        self.calls = stale;
        fresh.into_iter().map(|(_, example)| example).collect()
    }

    /// The calls nothing answered in time: false wakes.
    pub fn expired(&mut self, now: Instant) -> Vec<Example> {
        let (stale, fresh): (Vec<_>, Vec<_>) = self.calls.drain(..).partition(|(at, _)| now.duration_since(*at) > ANSWERED_WITHIN);
        self.calls = fresh;
        stale.into_iter().map(|(_, example)| example).collect()
    }
}

/// Where the examples of a word are kept, or of neither (false wakes).
pub fn folder_of(keywords: &Path, word: Option<Keyword>) -> PathBuf {
    keywords.join("heard").join(match word {
        Some(Keyword::Call) => "call",
        Some(Keyword::Stop) => "stop",
        None => "neither",
    })
}

/// Keeps a moment's sound as an example of `word` (none for neither), named by when it was kept and how it came;
/// the newest MOST_KEPT of each kind stay.
pub fn keep_example(keywords: &Path, word: Option<Keyword>, how: &str, sound: &[f32], at_ms: u128) -> Result<PathBuf> {
    let folder = folder_of(keywords, word);
    std::fs::create_dir_all(&folder)?;
    let path = folder.join(format!("{at_ms}-{how}.wav"));
    std::fs::write(&path, crate::audio::wav::wav(sound))?;
    keep_newest(&folder, MOST_KEPT)?;
    Ok(path)
}

fn keep_newest(folder: &Path, most: usize) -> Result<()> {
    let mut kept = examples_in(folder);
    kept.sort_by_key(|(at, _)| *at);
    let extra = kept.len().saturating_sub(most);
    for (_, path) in kept.into_iter().take(extra) {
        std::fs::remove_file(path)?;
    }
    Ok(())
}

/// The examples in a folder, with when each was kept, in milliseconds, from its name.
fn examples_in(folder: &Path) -> Vec<(u128, PathBuf)> {
    std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|e| e == "wav"))
        .filter_map(|path| Some((path.file_stem()?.to_str()?.split('-').next()?.parse().ok()?, path)))
        .collect()
}

/// How many examples of Fren's name and of "stop" were kept after `since_ms`.
pub fn new_examples(keywords: &Path, since_ms: u128) -> [usize; 2] {
    [Keyword::Call, Keyword::Stop].map(|word| examples_in(&folder_of(keywords, Some(word))).iter().filter(|(at, _)| *at > since_ms).count())
}

/// The detector a new user starts with, learned from many voices (learn/wake), in the models folder.
pub const ANY_VOICE: &str = "keywords/any-voice.onnx";

/// The detector to listen with: the person's own (`owners`) once learning has made one, else the one for any voice;
/// none without either.
pub fn detector_in_use(owners: &Path, models: &Path) -> Option<PathBuf> {
    [owners.to_path_buf(), models.join(ANY_VOICE)].into_iter().find(|path| path.exists())
}

/// Whether the detector for any voice is the one listening, which learning leaves alone: learning on from it, with no
/// real-world audio among what it learned from, made it wake far more often (learn/README.md).
pub fn any_voice_in_use(keywords: &Path, models: &Path) -> bool {
    detector_in_use(&keywords.join("detector.onnx"), models).is_some_and(|path| path == models.join(ANY_VOICE))
}

/// The command that learns the detector again behind the gate, from the person's examples and kept speech; none when
/// this computer hasn't the training tools or Kokoro's examples (learn/README.md).
pub fn learning(keywords: &Path, speech: &Path) -> Option<tokio::process::Command> {
    let learn = crate::learn_folder();
    let python = crate::setup::venv_python(&learn.join(".venv"));
    if !python.exists() || !learn.join("made/call").is_dir() {
        return None;
    }
    let mut command = tokio::process::Command::new(python);
    command.arg("-I").arg(learn.join("keywords.py")).args(["--tune", "2", "--gate"]);
    command.arg("--out").arg(keywords.join("detector.onnx")).arg("--examples").arg(keywords.join("heard"));
    command.arg("--recordings").arg(keywords).arg("--kept").arg(speech);
    if ["call", "stop", "other"].iter().any(|name| !keywords.join(format!("{name}.wav")).exists()) {
        command.arg("--no-recordings");
    }
    command.stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).kill_on_drop(true);
    Some(command)
}

/// The start of a plain copy's name in the temp folder; the process's id follows.
const COPY: &str = "ukoo-learn-";

/// Deletes the plain copies of speech in `folder`.
fn sweep(folder: &Path) {
    for leftover in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        if leftover.file_name().to_string_lossy().starts_with(COPY) {
            std::fs::remove_dir_all(leftover.path()).ok();
        }
    }
}

/// What a run of learning came to: the JSON line keywords.py ends with.
#[derive(Debug, PartialEq, Deserialize)]
pub struct Learned {
    pub written: bool,
    #[serde(default)]
    pub caught: usize,
    #[serde(default)]
    pub of: usize,
    #[serde(default)]
    pub wrong: usize,
    #[serde(default)]
    pub minutes: f32,
    #[serde(default)]
    pub previous: Option<Before>,
}

/// How the detector in use did on the same test.
#[derive(Debug, PartialEq, Deserialize)]
pub struct Before {
    pub caught: usize,
    pub wrong: usize,
}

pub fn learned(output: &str) -> Option<Learned> {
    output.lines().rev().find(|line| line.trim_start().starts_with('{')).and_then(|line| serde_json::from_str(line).ok())
}

impl Learned {
    /// For the screen.
    pub fn note(&self) -> String {
        let tested = format!("caught {} of {} kept for testing, {} wrong in {:.1} min", self.caught, self.of, self.wrong, self.minutes);
        match (self.written, &self.previous) {
            (true, Some(before)) => format!(
                "Learned your voice ({tested}; the detector before, {} and {}): the new one is listening.",
                before.caught, before.wrong
            ),
            (true, None) => format!("Learned a first detector from your voice ({tested}): say \"{}\" to wake me.", contract::CALL),
            (false, Some(before)) => format!(
                "Learned your voice, and kept the detector in use: the new one did no better ({tested}; the one in use, {} and {}).",
                before.caught, before.wrong
            ),
            (false, None) => format!("No detector good enough yet ({tested}), so waking stays by hand."),
        }
    }
}

/// The keyword detector learning from use: calls waiting for a line meant for Fren, examples kept with keeping speech
/// on, and learning again behind the gate (ONBOARDING.md).
pub struct Learner {
    keywords: PathBuf,
    awaiting: Awaiting,
    /// Learn once there's room, without waiting for new examples: the first conversation's tries are in.
    pub soon: bool,
    looked: Option<Instant>,
    running: Option<tokio::task::JoinHandle<std::io::Result<std::process::Output>>>,
    /// A plain copy of sealed speech for the run going on, deleted after it.
    copy: Option<PathBuf>,
    /// Said once that learning waits for memory.
    said_waiting: bool,
}

impl Drop for Learner {
    fn drop(&mut self) {
        if let Some(copy) = self.copy.take() {
            std::fs::remove_dir_all(copy).ok();
        }
    }
}

impl Learner {
    /// Learning for the detector in `keywords`, the folder beside the memory. Plain copies of speech an earlier run left
    /// in the temp folder, cut short by a crash or Ctrl-C, are deleted first.
    pub fn new(keywords: PathBuf) -> Learner {
        sweep(&std::env::temp_dir());
        Learner { keywords, awaiting: Awaiting::default(), soon: false, looked: None, running: None, copy: None, said_waiting: false }
    }

    /// Takes what the ears caught: a call waits for a line meant for Fren, the rest are kept now, and a call nothing
    /// answered in time is kept as a false wake. With `keep` off (keeping speech), nothing is. Returns how many were kept.
    pub fn take(&mut self, caught: Vec<Example>, keep: bool, now: Instant) -> Result<usize> {
        let mut kept = 0;
        for example in caught {
            match example.how {
                How::Called => self.awaiting.add(example, now),
                how => kept += self.keep(Some(example.word), &format!("{how:?}").to_lowercase(), &example.sound, keep)?,
            }
        }
        for false_wake in self.awaiting.expired(now) {
            kept += self.keep(None, "false-wake", &false_wake.sound, keep)?;
        }
        Ok(kept)
    }

    /// A line meant for Fren came: the calls just before it were its name.
    pub fn answered(&mut self, keep: bool, now: Instant) -> Result<usize> {
        let mut kept = 0;
        for call in self.awaiting.answered(now) {
            kept += self.keep(Some(call.word), "called", &call.sound, keep)?;
        }
        Ok(kept)
    }

    fn keep(&self, word: Option<Keyword>, how: &str, sound: &[f32], keep: bool) -> Result<usize> {
        if keep {
            keep_example(&self.keywords, word, how, sound, now_ms())?;
        }
        Ok(usize::from(keep))
    }

    /// One of the first conversation's tries, kept whatever the setting: the person said it for this.
    pub fn tried(&self, word: Keyword, sound: &[f32]) -> Result<PathBuf> {
        keep_example(&self.keywords, Some(word), "tried", sound, now_ms())
    }

    /// Starts learning again when it's due (soon, or LEARN_AFTER new examples of a word while Fren is `quiet`) and
    /// there's room; returns what to say about it.
    pub fn start(&mut self, store: &Store, speech: &Path, quiet: bool, now: Instant) -> Result<Option<String>> {
        if self.running.is_some() || self.looked.is_some_and(|looked| now.duration_since(looked) < LOOK_AGAIN) {
            return Ok(None);
        }
        let since = store.setting(TRIED_AT)?.and_then(|at| at.parse().ok()).unwrap_or(0);
        let due = self.soon || (quiet && new_examples(&self.keywords, since).iter().any(|&new| new >= LEARN_AFTER));
        if !due {
            return Ok(None);
        }
        self.looked = Some(now);
        if any_voice_in_use(&self.keywords, &crate::models_folder()) {
            let after_tries = std::mem::take(&mut self.soon);
            return Ok(after_tries.then(|| {
                "Kept your tries for later: the detector for any voice keeps listening, since learning on from it made it worse."
                    .to_string()
            }));
        }
        if !room_to_learn() {
            let first = !std::mem::replace(&mut self.said_waiting, true);
            return Ok(first.then(|| "Learning your voice waits until a quarter of memory is free (`memory_pressure`).".to_string()));
        }
        // The training tools can't open sealed speech: they get a plain copy for this run, deleted after it.
        let sealed = store.files().is_some_and(|files| files.sealed());
        let kept = if sealed { std::env::temp_dir().join(format!("{COPY}{}", std::process::id())) } else { speech.to_path_buf() };
        // The tools first, so no copy is made for nothing.
        let Some(mut command) = learning(&self.keywords, &kept) else {
            self.soon = false;
            return Ok(Some(
                "Can't learn your voice on this computer: the training tools aren't here; `ukoo setup` installs them.".to_string(),
            ));
        };
        if sealed {
            std::fs::remove_dir_all(&kept).ok();
            // Noted before it's written, so a copy cut short is deleted too.
            self.copy = Some(kept.clone());
            crate::memory::speech::copy(store, &kept)?;
        }
        store.set_setting(TRIED_AT, &now_ms().to_string())?;
        self.soon = false;
        self.running = Some(tokio::spawn(async move { command.output().await }));
        Ok(Some(format!("Learning your voice for \"{}\" and \"stop\" in the background, about a minute.", contract::CALL)))
    }

    /// The run of learning going on, once it's finished: what it came to, for the screen. Never, with none going on.
    pub async fn finished(&mut self) -> String {
        let Some(running) = self.running.as_mut() else {
            return std::future::pending().await;
        };
        let done = running.await;
        self.running = None;
        if let Some(copy) = self.copy.take() {
            std::fs::remove_dir_all(copy).ok();
        }
        match done {
            Ok(Ok(output)) => match learned(&String::from_utf8_lossy(&output.stdout)) {
                Some(learned) => learned.note(),
                None => {
                    let errors = String::from_utf8_lossy(&output.stderr);
                    format!(
                        "Learning didn't finish: {}",
                        errors.lines().rev().find(|line| !line.trim().is_empty()).unwrap_or("no reason given")
                    )
                }
            },
            Ok(Err(e)) => format!("Learning didn't start: {e}"),
            Err(e) => format!("Learning stopped: {e}"),
        }
    }
}

fn now_ms() -> u128 {
    SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |since| since.as_millis())
}

/// Whether there's room to learn without stacking a heavy job on Fren: LEAST_FREE or more of memory free, by macOS's
/// own count; elsewhere, yes.
pub fn room_to_learn() -> bool {
    #[cfg(windows)]
    return crate::windows::memory().map_or(true, |(_, free)| free >= LEAST_FREE);
    #[cfg(not(windows))]
    match std::process::Command::new("memory_pressure").output() {
        Ok(report) => free_share(&String::from_utf8_lossy(&report.stdout)).is_none_or(|free| free >= LEAST_FREE),
        Err(_) => true,
    }
}

#[cfg_attr(windows, allow(dead_code))]
fn free_share(report: &str) -> Option<u32> {
    report.lines().find_map(|line| line.split_once("free percentage:")?.1.trim().trim_end_matches('%').parse().ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::audio::ears::read_wav;

    fn checks(runs: &mut Runs, chances: &[[f32; 2]], stop_run: usize) -> Vec<Option<Event>> {
        chances.iter().map(|&chance| runs.check(chance, stop_run)).collect()
    }

    #[test]
    fn a_word_counts_once_its_run_is_long_enough() {
        let call = |chances: &[f32]| chances.iter().map(|&c| [c, 0.0]).collect::<Vec<_>>();
        let heard = checks(&mut Runs::default(), &call(&[0.95, 0.97, 0.99, 0.98, 0.99, 0.93]), STOP_RUN);
        assert_eq!(heard, [None, None, None, Some(Event::Heard(Keyword::Call)), None, None], "once, at the fourth");
        let heard = checks(&mut Runs::default(), &call(&[0.95, 0.97, 0.6, 0.99, 0.99]), STOP_RUN);
        assert!(heard.iter().all(Option::is_none), "a dip starts the run again: {heard:?}");
        let mut runs = Runs::default();
        assert_eq!(runs.check([0.0, 0.95], STOP_RUN), None);
        assert_eq!(runs.check([0.0, 0.96], STOP_RUN), Some(Event::Heard(Keyword::Stop)));
        let mut runs = Runs::default();
        assert_eq!(runs.check([0.0, 0.95], MOVING_STOP_RUN), Some(Event::Heard(Keyword::Stop)), "at once while moving");
        assert_eq!(runs.check([0.0, 0.96], MOVING_STOP_RUN), None, "and once");
        let both = checks(&mut Runs::default(), &[[0.97, 0.0], [0.97, 0.0], [0.97, 0.0], [0.97, 0.97]], 1);
        assert_eq!(both[3], Some(Event::Heard(Keyword::Stop)), "both at once: stop first");
    }

    #[test]
    fn plain_copies_left_behind_are_swept() {
        let folder = std::env::temp_dir().join(format!("ukoo-sweep-{}", std::process::id()));
        std::fs::create_dir_all(folder.join(format!("{COPY}123/c1"))).unwrap();
        std::fs::write(folder.join(format!("{COPY}123/c1/t2.wav")), b"RIFF").unwrap();
        std::fs::create_dir_all(folder.join("other")).unwrap();
        sweep(&folder);
        let left: Vec<_> = std::fs::read_dir(&folder).unwrap().map(|entry| entry.unwrap().file_name()).collect();
        assert_eq!(left, ["other"]);
        std::fs::remove_dir_all(folder).ok();
    }

    #[test]
    fn a_stop_counts_when_the_rover_starts_moving_mid_word() {
        let mut runs = Runs::default();
        assert_eq!(runs.check([0.0, 0.95], STOP_RUN), None, "one sure check, one short");
        assert_eq!(runs.check([0.0, 0.96], MOVING_STOP_RUN), Some(Event::Heard(Keyword::Stop)), "moving now: two is past enough");
        assert_eq!(runs.check([0.0, 0.97], MOVING_STOP_RUN), None, "and once");
    }

    #[test]
    fn a_spell_near_the_word_that_never_counts_is_a_near_miss() {
        let call = |chances: &[f32]| chances.iter().map(|&c| [c, 0.0]).collect::<Vec<_>>();
        let heard = checks(&mut Runs::default(), &call(&[0.3, 0.7, 0.95, 0.92, 0.6, 0.2, 0.1]), STOP_RUN);
        assert_eq!(heard[5], Some(Event::Missed(Keyword::Call)), "missed once it falls under NEAR: {heard:?}");
        assert_eq!(heard.iter().flatten().count(), 1);
        let heard = checks(&mut Runs::default(), &call(&[0.95, 0.97, 0.99, 0.98, 0.7, 0.2]), STOP_RUN);
        assert_eq!(heard.iter().flatten().collect::<Vec<_>>(), [&Event::Heard(Keyword::Call)], "heard is no miss");
        let heard = checks(&mut Runs::default(), &call(&[0.3, 0.45, 0.2]), STOP_RUN);
        assert!(heard.iter().all(Option::is_none), "never near: {heard:?}");
        let mut runs = Runs::default();
        assert_eq!(checks(&mut runs, &[[0.0, 0.8], [0.0, 0.1]], STOP_RUN)[1], Some(Event::Missed(Keyword::Stop)));
    }

    #[test]
    fn catches_calls_stops_and_near_misses_confirmed_in_time() {
        let start = Instant::now();
        let mut catcher = Catcher::default();
        catcher.hear(&vec![0.5; RATE * 4]);
        assert_eq!(catcher.recent.len(), KEEP, "only the last few seconds");

        let called = catcher.event(Event::Heard(Keyword::Call), true, false, start);
        assert_eq!(called.iter().map(|e| (e.word, e.how, e.sound.len())).collect::<Vec<_>>(), [(Keyword::Call, How::Called, CALL)]);
        assert!(catcher.event(Event::Heard(Keyword::Call), false, false, start).is_empty(), "awake, its name isn't a call");
        let stopped = catcher.event(Event::Heard(Keyword::Stop), false, true, start);
        assert_eq!(stopped.iter().map(|e| (e.word, e.how)).collect::<Vec<_>>(), [(Keyword::Stop, How::Stopped)]);
        assert!(catcher.event(Event::Heard(Keyword::Stop), false, false, start).is_empty(), "nothing to stop");

        assert!(catcher.event(Event::Missed(Keyword::Call), true, false, start).is_empty(), "a near miss waits");
        let woken = catcher.woken(start + Duration::from_secs(3)).unwrap();
        assert_eq!((woken.how, woken.sound.len()), (How::Missed, MISS));
        assert!(catcher.woken(start + Duration::from_secs(4)).is_none(), "once");

        catcher.event(Event::Missed(Keyword::Call), true, false, start);
        let again = catcher.event(Event::Heard(Keyword::Call), true, false, start + Duration::from_secs(2));
        assert_eq!(again.iter().map(|e| e.how).collect::<Vec<_>>(), [How::Missed, How::Called], "said again");

        catcher.event(Event::Missed(Keyword::Call), true, false, start);
        assert!(catcher.woken(start + CONFIRM + Duration::from_secs(1)).is_none(), "too long after");
        catcher.event(Event::Missed(Keyword::Call), false, false, start);
        assert!(catcher.woken(start).is_none(), "awake, a near miss isn't a call");
    }

    #[test]
    fn notices_a_new_detector() {
        let dir = std::env::temp_dir().join(format!("ukoo-watched-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("detector.onnx");
        let start = Instant::now();
        let mut watched = Watched::new(&path, start);
        assert!(!watched.changed(start + LOOK_EVERY), "nothing there");
        std::fs::write(&path, b"one").unwrap();
        assert!(!watched.changed(start + LOOK_EVERY), "not looked again yet");
        assert!(watched.changed(start + LOOK_EVERY * 2), "it appeared");
        assert!(!watched.changed(start + LOOK_EVERY * 3), "unchanged");
        let file = std::fs::File::options().write(true).open(&path).unwrap();
        file.set_modified(SystemTime::now() + Duration::from_secs(60)).unwrap();
        assert!(watched.changed(start + LOOK_EVERY * 4), "replaced");
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn listens_with_the_persons_detector_once_there_is_one() {
        let dir = std::env::temp_dir().join(format!("ukoo-in-use-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        let (keywords, models) = (dir.join("memory/keywords"), dir.join("models"));
        let owners = keywords.join("detector.onnx");
        assert_eq!(detector_in_use(&owners, &models), None, "neither");
        assert!(!any_voice_in_use(&keywords, &models), "with neither, learning makes a first one");
        std::fs::create_dir_all(models.join("keywords")).unwrap();
        std::fs::write(models.join(ANY_VOICE), b"any").unwrap();
        assert_eq!(detector_in_use(&owners, &models), Some(models.join(ANY_VOICE)), "the one for any voice, at first");
        assert!(any_voice_in_use(&keywords, &models), "which learning leaves alone");
        std::fs::create_dir_all(&keywords).unwrap();
        std::fs::write(&owners, b"theirs").unwrap();
        assert_eq!(detector_in_use(&owners, &models), Some(owners.clone()), "the person's own, once there is one");
        assert!(!any_voice_in_use(&keywords, &models), "which learning goes on with");
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn keeps_the_newest_examples_of_each_kind() {
        let dir = std::env::temp_dir().join(format!("ukoo-examples-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        for at in 1..=3 {
            keep_example(&dir, Some(Keyword::Call), "called", &[0.1; 160], at).unwrap();
        }
        keep_example(&dir, None, "called", &[0.1; 160], 4).unwrap();
        assert_eq!(new_examples(&dir, 1), [2, 0]);
        keep_newest(&folder_of(&dir, Some(Keyword::Call)), 2).unwrap();
        let mut left: Vec<u128> = examples_in(&folder_of(&dir, Some(Keyword::Call))).into_iter().map(|(at, _)| at).collect();
        left.sort();
        assert_eq!(left, [2, 3], "the oldest went");
        assert!(folder_of(&dir, None).join("4-called.wav").exists(), "false wakes kept apart");
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn a_call_was_its_name_only_when_a_line_follows() {
        let start = Instant::now();
        let call = || Example { word: Keyword::Call, how: How::Called, sound: Vec::new() };
        let mut awaiting = Awaiting::default();
        awaiting.add(call(), start);
        assert!(awaiting.expired(start + Duration::from_secs(3)).is_empty());
        assert_eq!(awaiting.answered(start + Duration::from_secs(4)).len(), 1);
        assert!(awaiting.expired(start + Duration::from_secs(60)).is_empty(), "answered, it's gone");
        awaiting.add(call(), start);
        let late = start + ANSWERED_WITHIN + Duration::from_secs(1);
        assert!(awaiting.answered(late).is_empty(), "too late to be its name");
        assert_eq!(awaiting.expired(late).len(), 1, "a false wake");
    }

    #[test]
    fn reads_what_learning_came_to() {
        let first =
            learned("call: 17 said\n{\"written\": true, \"caught\": 2, \"of\": 2, \"wrong\": 1, \"minutes\": 1.1, \"previous\": null}\n")
                .unwrap();
        assert!(first.written && first.previous.is_none());
        assert!(first.note().starts_with("Learned a first detector"), "{}", first.note());
        let tie = learned(r#"{"written": false, "caught": 0, "of": 0, "wrong": 1, "minutes": 5.9, "previous": {"caught": 0, "wrong": 1}}"#)
            .unwrap();
        assert!(tie.note().starts_with("Learned your voice, and kept the detector in use"), "{}", tie.note());
        assert!(learned("Traceback (most recent call last):").is_none());
        assert_eq!(free_share("Pages free: 1\nSystem-wide memory free percentage: 26%\n"), Some(26));
        assert_eq!(free_share("nothing to say"), None);
    }

    /// UKOO_CLIPS=<16 kHz WAVs> cargo test --release -- --ignored hears_keywords --nocapture: what the owner's detector
    /// (~/.ukoo/memory/keywords/detector.onnx, or UKOO_DETECTOR) catches and nearly catches in each recording, fed 10 ms
    /// at a time
    #[test]
    #[ignore]
    fn hears_keywords() {
        let models = crate::models_folder();
        let detector = std::env::var("UKOO_DETECTOR").map_or_else(|_| crate::memory_folder().join("keywords/detector.onnx"), PathBuf::from);
        let mut files: Vec<PathBuf> = std::fs::read_dir(std::env::var("UKOO_CLIPS").expect("UKOO_CLIPS: recordings"))
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.extension().is_some_and(|e| e == "wav"))
            .collect();
        files.sort();
        // As in Fren: the end-of-turn model shares the one ONNX Runtime.
        let mut turn = crate::audio::turn::Turn::load(&models).unwrap();
        let mut took = Vec::new();
        for file in &files {
            let mut keywords = Keywords::load(&detector).unwrap();
            let mut sound = read_wav(file).unwrap();
            sound.extend(vec![0.0; RATE / 2]);
            let mut heard = Vec::new();
            for (i, piece) in sound.chunks(160).enumerate() {
                let started = std::time::Instant::now();
                if let Some(event) = keywords.hear(piece, false).unwrap() {
                    heard.push(format!("{event:?} at {:.2} s", (i + 1) as f32 / 100.0));
                }
                if (i + 1) % 10 == 0 {
                    took.push(started.elapsed().as_secs_f64() * 1000.0);
                }
            }
            let done = turn.finished(&sound).unwrap();
            println!(
                "{}: {} (finished {done:.2})",
                file.file_stem().unwrap().to_string_lossy(),
                if heard.is_empty() { "-".to_string() } else { heard.join(", ") }
            );
        }
        took.sort_by(f64::total_cmp);
        println!("a check takes {:.1} ms (median)", took[took.len() / 2]);
    }
}
