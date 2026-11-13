//! Fren's first conversation: what to call its owner, whether to keep what's said as sound, its name and "stop" said
//! a few times in their voice, and sight. The engine runs it from fixed lines, so it can't go off script; this file only
//! decides what Fren says next and what that changes (ONBOARDING.md).

use ukoo_core::contract::{CALL, NAME};

use crate::talk::chatty;

/// The setting that keeps how far the first conversation got, so a restart carries on from there.
pub const PROGRESS: &str = "onboarding";
/// How many times each word is tried.
pub const TRIES: usize = 5;
/// A try of its name is recorded for this long once Fren's line ends.
pub const TRY_SECONDS: f32 = 2.5;
/// A try of "stop" is recorded from the start of Fren's counting, long enough to cut it off.
pub const STOP_SECONDS: f32 = 6.0;
const RATE: f32 = 16_000.0;
// Misses in a row before Fren moves on: a name it can't make out, or a try it can't hear.
const MOST_MISSES: u8 = 2;
// Said around a name, not part of it.
const FILLERS: &[&str] = &["um", "uh", "er", "erm", "hmm", "well", "oh", "so", "hi", "hey", "hello", "just"];
// What comes before a name: the name starts after the first of these.
const CUES: &[&[&str]] = &[
    &["my", "name", "is"],
    &["my", "name's"],
    &["name's"],
    &["call", "me"],
    &["i'm"],
    &["im"],
    &["i", "am"],
    &["it's"],
    &["it", "is"],
    &["this", "is"],
];
// Words that end a name: "Sam, thanks", "Sam and you?".
const AFTER_A_NAME: &[&str] = &["and", "but", "thanks", "thank", "please", "by", "the", "a"];
const YES: &[&str] =
    &["yes", "yeah", "yep", "yup", "yea", "sure", "ok", "okay", "correct", "right", "exactly", "absolutely", "definitely", "please"];
const NO: &[&str] = &["no", "nope", "nah", "not", "don't", "dont", "never", "wrong", "incorrect", "skip", "later"];
// Said during the tries, these move on to the next part; anything else said then is the try itself.
const SKIP: &[&str] = &["skip", "later", "enough", "next"];

/// A word Fren's keyword detector learns.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Word {
    Name,
    Stop,
}

/// What the first conversation changes.
#[derive(Debug, PartialEq)]
pub enum Change {
    OwnerName(String),
    KeepSpeech(bool),
    Sight(bool),
    /// The tries are in: learn a first detector from them.
    Learn,
}

/// What Fren says, and the word it records a try of: after the line for its name, over it for "stop".
#[derive(Debug, PartialEq)]
pub struct Line {
    pub text: String,
    pub tries: Option<Word>,
}

#[derive(Debug, Clone, PartialEq)]
enum Step {
    AskName { misses: u8 },
    CheckName { name: String, misses: u8 },
    KeepSpeech { unclear: bool },
    Tries { word: Word, done: usize, misses: u8 },
    Sight { unclear: bool },
    Done,
}

pub struct FirstMeeting {
    step: Step,
    /// Without a microphone (typed), there are no tries.
    hears: bool,
    /// Some try was heard, so there's something to learn from.
    tried: bool,
    sight_later: bool,
    /// Said before the next line, once.
    lead: Option<&'static str>,
}

impl FirstMeeting {
    pub fn new(hears: bool) -> FirstMeeting {
        FirstMeeting { step: Step::AskName { misses: 0 }, hears, tried: false, sight_later: false, lead: None }
    }

    /// Carries on from saved progress; none once it's done.
    pub fn resume(progress: &str, hears: bool) -> Option<FirstMeeting> {
        let step = match progress.split(':').collect::<Vec<_>>().as_slice() {
            ["done"] => return None,
            ["speech"] => Step::KeepSpeech { unclear: false },
            ["sight"] => Step::Sight { unclear: false },
            ["tries", word, done] => {
                let word = if *word == "stop" { Word::Stop } else { Word::Name };
                Step::Tries { word, done: done.parse::<usize>().unwrap_or(0).min(TRIES - 1), misses: 0 }
            }
            _ => Step::AskName { misses: 0 },
        };
        let tried = matches!(step, Step::Tries { word: Word::Stop, .. } | Step::Sight { .. });
        let mut meeting = FirstMeeting { step, hears, tried, sight_later: false, lead: None };
        if !hears && matches!(meeting.step, Step::Tries { .. }) {
            meeting.step = Step::Sight { unclear: false };
        }
        Some(meeting)
    }

    /// What to save, so a restart carries on from here.
    pub fn progress(&self) -> String {
        match &self.step {
            Step::AskName { .. } | Step::CheckName { .. } => "name".to_string(),
            Step::KeepSpeech { .. } => "speech".to_string(),
            Step::Tries { word, done, .. } => format!("tries:{}:{done}", if *word == Word::Stop { "stop" } else { "name" }),
            Step::Sight { .. } => "sight".to_string(),
            Step::Done => "done".to_string(),
        }
    }

    pub fn done(&self) -> bool {
        self.step == Step::Done
    }

    /// What Fren says now.
    pub fn line(&self) -> Line {
        let (text, tries) = match &self.step {
            Step::AskName { misses: 0 } => (format!("Hi, I'm {NAME}. What should I call you?"), None),
            Step::AskName { .. } => ("Sorry, what should I call you?".to_string(), None),
            Step::CheckName { name, .. } => (format!("{name}? Did I get that right?"), None),
            Step::KeepSpeech { unclear: false } => {
                ("Can I keep what you say to me as sound, so I learn your voice? It never leaves this computer.".to_string(), None)
            }
            Step::KeepSpeech { unclear: true } => ("Sorry: should I keep what you say as sound? Yes or no.".to_string(), None),
            Step::Tries { word: Word::Name, done, misses } => (name_try(*done, *misses), Some(Word::Name)),
            Step::Tries { word: Word::Stop, done, misses } => (stop_try(*done, *misses), Some(Word::Stop)),
            Step::Sight { unclear: false } => {
                ("Want me to be able to look through the camera when you ask? You can change this any time.".to_string(), None)
            }
            Step::Sight { unclear: true } => ("Sorry: should I be able to use the camera? Yes or no.".to_string(), None),
            Step::Done => (self.goodbye(), None),
        };
        let text = match self.lead {
            Some(lead) => format!("{lead} {text}"),
            None => text,
        };
        Line { text, tries }
    }

    fn goodbye(&self) -> String {
        let camera = if self.sight_later { " The camera works from the next time you start me." } else { "" };
        match self.tried {
            true => format!("Thanks. I'll learn your voice in the background; until then, press Talk or Enter to wake me.{camera}"),
            false => format!("Thanks, that's everything.{camera}"),
        }
    }

    /// The person said something: what it changes, or none when it's nothing to the first conversation (a try said
    /// as a line, or anything after it's done). After any change, Fren says `line()`.
    pub fn heard(&mut self, said: &str) -> Option<Vec<Change>> {
        self.lead = None;
        let mut changes = Vec::new();
        self.step = match std::mem::replace(&mut self.step, Step::Done) {
            Step::AskName { misses } => match name_in(said) {
                Some(name) => Step::CheckName { name, misses },
                None => self.missed_name(misses),
            },
            Step::CheckName { name, misses } => match (confirms(said), name_in(said)) {
                (Some(true), _) => {
                    changes.push(Change::OwnerName(name));
                    Step::KeepSpeech { unclear: false }
                }
                (_, Some(other)) if other.to_lowercase() != name.to_lowercase() => Step::CheckName { name: other, misses: misses + 1 },
                // The name said back to it is a yes.
                (None, Some(_)) => {
                    changes.push(Change::OwnerName(name));
                    Step::KeepSpeech { unclear: false }
                }
                _ => self.missed_name(misses),
            },
            Step::KeepSpeech { unclear } => match confirms(said) {
                Some(on) => {
                    changes.push(Change::KeepSpeech(on));
                    self.after_speech()
                }
                None if !unclear => Step::KeepSpeech { unclear: true },
                // Unclear twice is a no: nothing is kept without a yes.
                None => {
                    changes.push(Change::KeepSpeech(false));
                    self.after_speech()
                }
            },
            Step::Tries { word, done, misses } => {
                if !chatty::words(said).iter().any(|word| SKIP.contains(&word.as_str())) {
                    self.step = Step::Tries { word, done, misses };
                    return None;
                }
                self.lead = Some("Okay, skipping that.");
                self.next_word(word, &mut changes)
            }
            Step::Sight { unclear } => match confirms(said) {
                Some(on) => {
                    self.sight_later = on;
                    changes.push(Change::Sight(on));
                    Step::Done
                }
                None if !unclear => Step::Sight { unclear: true },
                None => {
                    changes.push(Change::Sight(false));
                    Step::Done
                }
            },
            Step::Done => return None,
        };
        Some(changes)
    }

    /// A try was recorded, with something said in it or not. After it, Fren says `line()`.
    pub fn tried(&mut self, said_something: bool) -> Vec<Change> {
        self.lead = None;
        let Step::Tries { word, done, misses } = self.step.clone() else {
            return Vec::new();
        };
        let mut changes = Vec::new();
        if said_something {
            self.tried = true;
            self.step = if done + 1 < TRIES { Step::Tries { word, done: done + 1, misses: 0 } } else { self.next_word(word, &mut changes) };
        } else if misses + 1 < MOST_MISSES {
            self.step = Step::Tries { word, done, misses: misses + 1 };
        } else {
            self.lead = Some("I'll learn that one as we go.");
            self.step = self.next_word(word, &mut changes);
        }
        changes
    }

    fn missed_name(&mut self, misses: u8) -> Step {
        if misses + 1 < MOST_MISSES {
            return Step::AskName { misses: misses + 1 };
        }
        self.lead = Some("I'll pick it up as we talk.");
        Step::KeepSpeech { unclear: false }
    }

    fn after_speech(&self) -> Step {
        if self.hears { Step::Tries { word: Word::Name, done: 0, misses: 0 } } else { Step::Sight { unclear: false } }
    }

    fn next_word(&self, word: Word, changes: &mut Vec<Change>) -> Step {
        match word {
            Word::Name => Step::Tries { word: Word::Stop, done: 0, misses: 0 },
            Word::Stop => {
                if self.tried {
                    changes.push(Change::Learn);
                }
                Step::Sight { unclear: false }
            }
        }
    }
}

fn name_try(done: usize, misses: u8) -> String {
    if misses > 0 {
        return format!("I didn't catch that. Say \"{CALL}\" again.");
    }
    match done {
        0 => format!("You can wake me by saying \"{CALL}\". Say it now."),
        1 => "Again, a little quieter.".to_string(),
        2 => "Once more, from a bit further away.".to_string(),
        3 => "And once more, as if you were calling me from another room.".to_string(),
        _ => "Last one.".to_string(),
    }
}

fn stop_try(done: usize, misses: u8) -> String {
    const COUNT: &str = "One, two, three, four, five, six, seven, eight, nine, ten.";
    match (done, misses) {
        (_, 1..) => format!("I didn't catch a stop. Again: {COUNT}"),
        (0, _) => format!("If I go on too long, say \"stop\". Try it now: I'll count until you do. {COUNT}"),
        (done, _) if done + 1 == TRIES => format!("Last one: {COUNT}"),
        _ => format!("Again: {COUNT}"),
    }
}

/// Whether a try has a word in it: something clearly louder than the quiet around it.
pub fn heard_a_word(sound: &[f32]) -> bool {
    let mut levels: Vec<f32> =
        sound.chunks(320).map(|frame| (frame.iter().map(|x| x * x).sum::<f32>() / frame.len() as f32).sqrt()).collect();
    if levels.is_empty() {
        return false;
    }
    levels.sort_by(f32::total_cmp);
    let (quiet, loudest) = (levels[levels.len() / 10], levels[levels.len() - 1]);
    loudest >= 0.01 && loudest >= quiet * 6.0
}

/// The stretch of a "stop" try around where it was heard to end, `at` into the recording: from 1.2 s before to 0.4 s
/// after, so the rest of Fren's counting stays out.
pub fn around(sound: &[f32], at: std::time::Duration) -> Vec<f32> {
    let end = (((at.as_secs_f32() + 0.4) * RATE) as usize).min(sound.len());
    let start = end.saturating_sub((1.6 * RATE) as usize);
    sound[start..end].to_vec()
}

/// The name in an answer to "What should I call you?": what follows "my name is", "call me", "I'm" and the like, or the
/// whole answer when it's a word or two. A second word counts only when it's capitalised, as a surname is.
pub fn name_in(said: &str) -> Option<String> {
    let tokens: Vec<&str> = said.split_whitespace().collect();
    let clean = |token: &str| token.trim_matches(|c: char| !c.is_alphanumeric() && c != '\'' && c != '-').to_string();
    let plain: Vec<String> = tokens.iter().map(|token| clean(token).to_lowercase().replace('\u{2019}', "'")).collect();
    let found = |cue: &[&str]| {
        (0..plain.len()).find(|&at| plain.len() - at >= cue.len() && cue.iter().enumerate().all(|(i, word)| plain[at + i] == *word))
    };
    let start = match CUES.iter().filter_map(|cue| found(cue).map(|at| at + cue.len())).min() {
        Some(start) => start,
        None if plain.iter().filter(|word| !FILLERS.contains(&word.as_str())).count() > 2 => return None,
        None => 0,
    };
    let robot = NAME.to_lowercase();
    let mut name: Vec<String> = Vec::new();
    for (token, word) in tokens.iter().copied().zip(&plain).skip(start) {
        if word.is_empty() || ((FILLERS.contains(&word.as_str()) || *word == robot) && name.is_empty()) {
            continue;
        }
        let other = YES.contains(&word.as_str()) || NO.contains(&word.as_str()) || AFTER_A_NAME.contains(&word.as_str()) || *word == robot;
        if other || (!name.is_empty() && !clean(token).starts_with(char::is_uppercase)) {
            break;
        }
        let cleaned = clean(token);
        let mut letters = cleaned.chars();
        name.push(letters.next().map(|first| first.to_uppercase().chain(letters).collect::<String>()).unwrap_or_default());
        if name.len() == 2 || token.ends_with([',', '.', '!', '?']) {
            break;
        }
    }
    (!name.is_empty()).then(|| name.join(" "))
}

/// Whether an answer says yes or no: no when any word says no, so a no is never missed ("Please don't"); none when no
/// word says either ("maybe").
pub fn confirms(said: &str) -> Option<bool> {
    let words = chatty::words(said);
    let says = |list: &[&str]| words.iter().any(|word| list.contains(&word.as_str()));
    if says(NO) { Some(false) } else { says(YES).then_some(true) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_name_in_an_answer() {
        let cases = [
            ("My name is Amara.", Some("Amara")),
            ("Amara", Some("Amara")),
            ("amara", Some("Amara")),
            ("Call me Sam, thanks.", Some("Sam")),
            ("I'm Wanjiku Kamau.", Some("Wanjiku Kamau")),
            ("Um, it's Otieno", Some("Otieno")),
            ("Hi Fren, I'm Sam and you?", Some("Sam")),
            ("My friends call me Baraka.", Some("Baraka")),
            ("No, it's Amara.", Some("Amara")),
            ("No", None),
            ("Yes.", None),
            ("Hi Fren.", None),
            ("I don't really want to say", None),
        ];
        for (said, name) in cases {
            assert_eq!(name_in(said).as_deref(), name, "{said:?}");
        }
    }

    #[test]
    fn hears_yes_and_no() {
        let cases = [
            ("Yes.", Some(true)),
            ("Yeah, sure.", Some(true)),
            ("That's right.", Some(true)),
            ("I think so, yes.", Some(true)),
            ("No.", Some(false)),
            ("Not really.", Some(false)),
            ("That's not right.", Some(false)),
            ("Nope, it's Amara.", Some(false)),
            ("Please don't.", Some(false)),
            ("Maybe.", None),
            ("What do you mean?", None),
        ];
        for (said, sure) in cases {
            assert_eq!(confirms(said), sure, "{said:?}");
        }
    }

    fn line(meeting: &FirstMeeting) -> String {
        meeting.line().text
    }

    #[test]
    fn a_whole_first_conversation() {
        let mut meeting = FirstMeeting::new(true);
        assert_eq!(line(&meeting), "Hi, I'm Fren. What should I call you?");
        assert_eq!(meeting.heard("My name is Channel."), Some(vec![]));
        assert_eq!(line(&meeting), "Channel? Did I get that right?");
        assert_eq!(meeting.heard("No, it's Amara."), Some(vec![]), "a correction is said back again");
        assert_eq!(meeting.heard("Yes."), Some(vec![Change::OwnerName("Amara".to_string())]));
        assert!(line(&meeting).starts_with("Can I keep what you say"));
        assert_eq!(meeting.heard("Sure."), Some(vec![Change::KeepSpeech(true)]));
        assert_eq!(meeting.line().tries, Some(Word::Name));
        assert_eq!(meeting.heard("Fren."), None, "a try heard as a line is the try");
        for _ in 0..TRIES {
            assert!(meeting.tried(true).is_empty());
        }
        assert_eq!(meeting.line().tries, Some(Word::Stop));
        assert!(meeting.tried(false).is_empty());
        assert!(line(&meeting).starts_with("I didn't catch a stop."));
        for _ in 0..TRIES - 1 {
            assert!(meeting.tried(true).is_empty());
        }
        assert_eq!(meeting.tried(true), [Change::Learn], "the tries are in");
        assert!(line(&meeting).starts_with("Want me to be able to look"));
        assert_eq!(meeting.heard("No thanks."), Some(vec![Change::Sight(false)]));
        assert!(meeting.done());
        assert!(line(&meeting).contains("learn your voice"));
        assert_eq!(meeting.heard("Hello?"), None, "done");
    }

    #[test]
    fn moves_on_when_it_cant_make_something_out() {
        let mut meeting = FirstMeeting::new(true);
        meeting.heard("I don't really want to say");
        assert_eq!(line(&meeting), "Sorry, what should I call you?");
        meeting.heard("Why do you ask about all this");
        assert!(line(&meeting).starts_with("I'll pick it up as we talk. Can I keep"), "{}", line(&meeting));
        meeting.heard("Hmm.");
        assert!(line(&meeting).starts_with("Sorry: should I keep"));
        assert_eq!(meeting.heard("Hmm."), Some(vec![Change::KeepSpeech(false)]), "unclear twice is a no");
        assert!(meeting.tried(false).is_empty());
        assert!(meeting.tried(false).is_empty(), "missed twice");
        assert!(line(&meeting).starts_with("I'll learn that one as we go. If I go on too long"), "{}", line(&meeting));
        assert_eq!(meeting.heard("Skip."), Some(vec![]), "nothing was heard, so nothing to learn");
        assert!(line(&meeting).starts_with("Okay, skipping that. Want me"), "{}", line(&meeting));
        assert_eq!(meeting.heard("Yes."), Some(vec![Change::Sight(true)]));
        assert_eq!(line(&meeting), "Thanks, that's everything. The camera works from the next time you start me.");
    }

    #[test]
    fn typed_it_skips_the_tries() {
        let mut meeting = FirstMeeting::new(false);
        meeting.heard("Sam");
        meeting.heard("Yes");
        meeting.heard("No");
        assert!(line(&meeting).starts_with("Want me to be able to look"));
        assert_eq!(FirstMeeting::resume("tries:name:2", false).map(|meeting| meeting.progress()), Some("sight".to_string()));
    }

    #[test]
    fn hears_whether_a_try_has_a_word() {
        let quiet = vec![0.001; 40_000];
        assert!(!heard_a_word(&quiet));
        assert!(!heard_a_word(&[]));
        let mut said = quiet.clone();
        for (i, sample) in said[16_000..21_000].iter_mut().enumerate() {
            *sample = 0.2 * (i as f32 * 0.06).sin();
        }
        assert!(heard_a_word(&said));
        assert_eq!(around(&said, std::time::Duration::from_secs(2)).len(), 25_600, "1.2 s before to 0.4 s after");
        assert_eq!(around(&said, std::time::Duration::from_secs(1)).len(), 22_400, "cut at the start of the recording");
        assert_eq!(around(&said, std::time::Duration::from_secs(9)).len(), 25_600, "and at its end");
    }

    #[test]
    fn carries_on_after_a_restart() {
        for progress in ["name", "speech", "tries:name:0", "tries:stop:3", "sight"] {
            assert_eq!(FirstMeeting::resume(progress, true).unwrap().progress(), progress);
        }
        assert!(FirstMeeting::resume("done", true).is_none());
        assert_eq!(FirstMeeting::resume("tries:stop:9", true).unwrap().progress(), format!("tries:stop:{}", TRIES - 1));
        assert_eq!(FirstMeeting::resume("nonsense", true).unwrap().progress(), "name");
        let mut meeting = FirstMeeting::resume("tries:stop:4", true).unwrap();
        assert_eq!(meeting.tried(true), [Change::Learn], "the name's tries came before the restart");
    }
}
