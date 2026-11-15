//! Fren's first conversation: what to call its owner, whether to keep what's said as sound, its name and "stop" said
//! a few times in their voice, and sight. The engine runs it from fixed lines, so it can't go off script; this file only
//! decides what Fren says next and what that changes (ONBOARDING.md).

use std::time::Duration;

use ukoo_core::contract::{CALL, NAME};

use crate::talk::chatty;

/// The setting that keeps how far the first conversation got, so a restart carries on from there.
pub const PROGRESS: &str = "onboarding";
/// How many times each word is tried: five of the person's own weren't enough for a first detector (learn/README.md).
pub const TRIES: usize = 10;
/// A try of its name is recorded for this long once Fren's line ends, so a slow start isn't cut off.
pub const TRY_SECONDS: f32 = 4.0;
/// What Fren counts once its line asking for a "stop" ends. With no "stop" in it, a heard "stop" can't be its own echo.
pub const COUNT: &str = "One, two, three, four, five, six, seven, eight, nine, ten.";
/// A count over this long with no stop heard is a miss: long enough for a "stop" at its last word to come back as words.
const COUNT_GRACE: Duration = Duration::from_millis(1500);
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
const YES: &[&str] = &[
    "yes",
    "yeah",
    "yep",
    "yup",
    "yea",
    "sure",
    "ok",
    "okay",
    "alright",
    "fine",
    "correct",
    "right",
    "exactly",
    "absolutely",
    "definitely",
    "please",
];
// A yes with a no word in it ("Alright, no problem." was heard as a no, 14 Nov): checked first, unless "not" follows.
const YES_PHRASES: &[&[&str]] = &[
    &["no", "problem"],
    &["no", "worries"],
    &["not", "a", "problem"],
    &["why", "not"],
    &["of", "course"],
    &["go", "ahead"],
    &["sounds", "good"],
    &["all", "right"],
];
const NO: &[&str] = &["no", "nope", "nah", "not", "don't", "dont", "never", "wrong", "incorrect", "skip", "later"];
// Said during the tries, these move on to the next part; anything else said then is the try itself, or a question.
const SKIP: &[&str] = &["skip", "later", "enough", "next"];
// Asking what a line means, which saying it again wouldn't answer.
const MEANING: &[&[&str]] =
    &[&["what", "do", "you", "mean"], &["what", "does", "that", "mean"], &["don't", "understand"], &["dont", "understand"]];
const QUESTION_WORDS: &[&str] = &["what", "why", "how", "explain"];
// Asking for the first conversation, any time it isn't running. Parakeet heard the owner's "set me up" as "Sets me up." (14 Nov).
const SET_UP: &[&[&str]] = &[
    &["set", "me", "up"],
    &["sets", "me", "up"],
    &["let's", "set", "up"],
    &["lets", "set", "up"],
    &["onboard", "me"],
    &["learn", "my", "voice"],
];
// Leaving it for later at any step. Not "later" alone, which skips a word or says no, nor anything with "stop", a try.
const NOT_NOW: &[&[&str]] = &[&["not", "now"], &["another", "time"], &["some", "other", "time"]];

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

/// What Fren says, and the word it asks a try of once the line ends: recorded for its name, a count to stop for "stop".
#[derive(Debug, PartialEq)]
pub struct Line {
    pub text: String,
    pub tries: Option<Word>,
}

/// What a try asked for does next.
#[derive(Debug, PartialEq)]
pub enum TryStep {
    Wait,
    /// Fren's line ended: record a try of its name.
    Record,
    /// Fren's line ended: count, for the person to stop.
    Count,
    /// The count ended and no stop was heard.
    Missed,
}

/// What a try does now: `asked` is the word Fren's line asked for, until the try starts; `counting` while Fren counts
/// for a stop; `quiet` how long Fren has been silent, zero while it talks.
pub fn try_step(asked: Option<Word>, counting: bool, quiet: Duration) -> TryStep {
    match asked {
        Some(_) if quiet.is_zero() => TryStep::Wait,
        Some(Word::Name) => TryStep::Record,
        Some(Word::Stop) => TryStep::Count,
        None if counting && quiet >= COUNT_GRACE => TryStep::Missed,
        None => TryStep::Wait,
    }
}

/// Whether words heard during the count are the try of "stop": the word itself, in a few words besides what the ears
/// let through of the count ("Okay, stop.", "Stop, five, six."). Not "wait" or "enough", which stop Fren in a talk but
/// aren't the word it learns.
pub fn is_a_stop(said: &str) -> bool {
    let counted = chatty::words(COUNT);
    let words: Vec<String> = chatty::words(said).into_iter().filter(|word| !counted.contains(word)).collect();
    words.len() <= 4 && words.iter().any(|word| word == "stop")
}

#[derive(Debug, Clone, PartialEq)]
enum Step {
    AskName { misses: u8 },
    CheckName { name: String, misses: u8, unclear: bool },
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
    lead: Option<String>,
    /// Left for later ("not now"): it ends where it is, and "set me up" carries on from there.
    paused: bool,
}

/// What words ask of Fren's line instead of answering it.
#[derive(Debug, PartialEq)]
enum Asked {
    /// "What?": the line again.
    Again,
    /// "Why?", "What do you mean?": what the line is for, then the line.
    Why,
}

impl FirstMeeting {
    pub fn new(hears: bool) -> FirstMeeting {
        FirstMeeting { step: Step::AskName { misses: 0 }, hears, tried: false, sight_later: false, lead: None, paused: false }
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
        let mut meeting = FirstMeeting { step, hears, tried, sight_later: false, lead: None, paused: false };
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

    pub fn paused(&self) -> bool {
        self.paused
    }

    /// What Fren says now.
    pub fn line(&self) -> Line {
        if self.paused {
            return Line { text: "Okay, another time. Say \"set me up\" when you want to carry on.".to_string(), tries: None };
        }
        let (text, tries) = match &self.step {
            // After what it's for, the question alone: introducing itself again would read oddly.
            Step::AskName { .. } if self.lead.is_some() => ("What should I call you?".to_string(), None),
            Step::AskName { misses: 0 } => (format!("Hi, I'm {NAME}. What should I call you?"), None),
            Step::AskName { .. } => ("Sorry, what should I call you?".to_string(), None),
            Step::CheckName { name, unclear: false, .. } => (format!("{name}? Did I get that right?"), None),
            Step::CheckName { name, unclear: true, .. } => (format!("Sorry: is it {name}? Yes or no."), None),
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
        let text = match &self.lead {
            Some(lead) => format!("{lead} {text}"),
            None => text,
        };
        Line { text, tries }
    }

    /// What the step is for, in a line, for someone who asks.
    fn explanation(&self) -> String {
        match &self.step {
            Step::AskName { .. } | Step::CheckName { .. } => "I'd like to know what to call you, like Sam or Wanjiku.".to_string(),
            Step::KeepSpeech { .. } => "If you say yes, I keep recordings of what you say to me on this computer, so I get better at \
                                       hearing your voice. They never leave it, and you can delete them any time."
                .to_string(),
            Step::Tries { word: Word::Name, .. } => format!(
                "I'm learning how you say \"{CALL}\", so I wake up when you call me. When I've finished talking, say it once, like \
                 you're calling me."
            ),
            Step::Tries { word: Word::Stop, .. } => {
                "If I go on too long, saying \"stop\" cuts me off. I'll count, and you say \"stop\" while I'm counting.".to_string()
            }
            Step::Sight { .. } => {
                "If you say yes, when you ask what I can see, I take one photo and describe it; the photo isn't kept.".to_string()
            }
            Step::Done => String::new(),
        }
    }

    /// What the words ask of the line, if they don't answer it: an answer or a try comes first, so "Why not?" is a yes
    /// and "Hey Fren?" a try.
    fn asked_of_line(&self, said: &str) -> Option<Asked> {
        let answers = match &self.step {
            Step::AskName { .. } => false,
            Step::CheckName { .. } | Step::KeepSpeech { .. } | Step::Sight { .. } => confirms(said).is_some(),
            Step::Tries { word: Word::Name, .. } => chatty::calls_it(said) || skips(said),
            Step::Tries { word: Word::Stop, .. } => is_a_stop(said) || skips(said),
            Step::Done => true,
        };
        if answers { None } else { asked(said) }
    }

    fn goodbye(&self) -> String {
        let camera = if self.sight_later { " The camera works from the next time you start me." } else { "" };
        match self.tried {
            true => format!("Thanks. I'll learn your voice in the background; until then, press Talk or Enter to wake me.{camera}"),
            false => format!("Thanks, that's everything.{camera}"),
        }
    }

    /// The person said something: what it changes, or none when it's nothing to the first conversation (a try said
    /// as a line, or anything after it's done). After any change, Fren says `line()`; a question changes nothing, so
    /// the line comes again, after what it's for, and a try waiting on it starts over.
    pub fn heard(&mut self, said: &str) -> Option<Vec<Change>> {
        self.lead = None;
        if self.step != Step::Done && says_any(&chatty::words(said), NOT_NOW) {
            self.paused = true;
            return Some(Vec::new());
        }
        if let Some(asked) = self.asked_of_line(said) {
            if asked == Asked::Why {
                self.lead = Some(self.explanation());
            }
            return Some(Vec::new());
        }
        let mut changes = Vec::new();
        self.step = match std::mem::replace(&mut self.step, Step::Done) {
            Step::AskName { misses } => match name_in(said) {
                Some(name) => Step::CheckName { name, misses, unclear: false },
                None => self.missed_name(misses),
            },
            Step::CheckName { name, misses, unclear } => match (confirms(said), name_in(said)) {
                (Some(true), _) => {
                    changes.push(Change::OwnerName(name));
                    Step::KeepSpeech { unclear: false }
                }
                (_, Some(other)) if other.to_lowercase() != name.to_lowercase() => {
                    Step::CheckName { name: other, misses: misses + 1, unclear: false }
                }
                // The name said back can be a correction heard the same way: Parakeet heard "It's Amara" as "It's channel." (14 Nov).
                (None, Some(_)) if !unclear => Step::CheckName { name, misses, unclear: true },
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
                if !skips(said) {
                    self.step = Step::Tries { word, done, misses };
                    return None;
                }
                self.lead = Some("Okay, skipping that.".to_string());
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
            self.lead = Some("I'll learn that one as we go.".to_string());
            self.step = self.next_word(word, &mut changes);
        }
        changes
    }

    fn missed_name(&mut self, misses: u8) -> Step {
        if misses + 1 < MOST_MISSES {
            return Step::AskName { misses: misses + 1 };
        }
        self.lead = Some("I'll pick it up as we talk.".to_string());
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
    const AGAIN: [&str; TRIES - 2] = [
        "Again, a little quieter.",
        "Once more, from a bit further away.",
        "And once more, as if you were calling me from another room.",
        "Now quickly, like you're in a hurry.",
        "Louder this time.",
        "Now softly, like it's late at night.",
        "Once more, facing away from me.",
        "Now slowly.",
    ];
    match (done, misses) {
        (_, 1..) => format!("I didn't catch that. Say \"{CALL}\" again."),
        (0, _) => format!("You can wake me by saying \"{CALL}\". Say it now."),
        (done, _) if done + 1 >= TRIES => "Last one.".to_string(),
        (done, _) => AGAIN[done - 1].to_string(),
    }
}

/// The line before a count: the count itself comes once it ends (`COUNT`).
fn stop_try(done: usize, misses: u8) -> String {
    const AGAIN: [&str; TRIES - 2] = [
        "Again.",
        "Now stop me early.",
        "This time, let me count a bit longer.",
        "Louder this time.",
        "Now quietly.",
        "Once more, from a bit further away.",
        "Again.",
        "Once more.",
    ];
    match (done, misses) {
        (_, 1..) => "I didn't catch a stop. Let's go again.".to_string(),
        (0, _) => "If I go on too long, say \"stop\". Let's try it: I'll count, and you stop me.".to_string(),
        (done, _) if done + 1 >= TRIES => "Last one.".to_string(),
        (done, _) => AGAIN[done - 1].to_string(),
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
    loudest >= LOUD_ENOUGH && loudest >= quiet * 6.0
}

// A voice at all: the owner's first tries peaked at 0.014, just over the old 0.01, and a soft one missed it twice (14 Nov).
const LOUD_ENOUGH: f32 = 0.003;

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

/// Whether an answer says yes or no: yes for a phrase like "no problem"; then no when any word says no, so a no is never
/// missed ("Please don't"); none when no word says either ("maybe").
pub fn confirms(said: &str) -> Option<bool> {
    let words = chatty::words(said);
    let says = |list: &[&str]| words.iter().any(|word| list.contains(&word.as_str()));
    let phrase = YES_PHRASES.iter().any(|phrase| ends_of(&words, phrase).any(|end| words.get(end).is_none_or(|next| next != "not")));
    if phrase {
        Some(true)
    } else if says(NO) {
        Some(false)
    } else {
        says(YES).then_some(true)
    }
}

/// Whether the words ask Fren to say its line again ("What?", "Sorry?") or what it means ("Why?", "What do you
/// mean?", "I don't understand", any other question): none for anything else.
fn asked(said: &str) -> Option<Asked> {
    let words = chatty::words(said);
    if says_any(&words, MEANING) {
        return Some(Asked::Why);
    }
    if chatty::asks_to_repeat(said) {
        return Some(Asked::Again);
    }
    let question = said.trim_end().ends_with('?') || words.first().is_some_and(|first| QUESTION_WORDS.contains(&first.as_str()));
    question.then_some(Asked::Why)
}

/// Whether words said during the tries move on: "skip", "later".
fn skips(said: &str) -> bool {
    chatty::words(said).iter().any(|word| SKIP.contains(&word.as_str()))
}

/// Whether words ask for the first conversation: "set me up", "learn my voice".
pub fn asks_for_setup(said: &str) -> bool {
    says_any(&chatty::words(said), SET_UP)
}

/// What Fren says once, at a new memory's first wake: the first conversation waits to be asked for.
pub fn offer() -> String {
    format!("I can learn your name and how you say \"{CALL}\", so I wake when you call. Say \"set me up\" whenever you like.")
}

/// Whether any of the phrases is in the words.
fn says_any(words: &[String], phrases: &[&[&str]]) -> bool {
    phrases.iter().any(|phrase| ends_of(words, phrase).next().is_some())
}

/// Where each run of `phrase` in the words ends.
fn ends_of<'a>(words: &'a [String], phrase: &'a [&str]) -> impl Iterator<Item = usize> + 'a {
    words
        .windows(phrase.len())
        .enumerate()
        .filter(move |(_, run)| run.iter().map(String::as_str).eq(phrase.iter().copied()))
        .map(move |(at, _)| at + phrase.len())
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
            ("Alright, no problem.", Some(true)),
            ("No problem.", Some(true)),
            ("Not a problem.", Some(true)),
            ("Sure, why not.", Some(true)),
            ("Of course.", Some(true)),
            ("Of course not.", Some(false)),
            ("Go ahead.", Some(true)),
            ("Sounds good.", Some(true)),
            ("Fine.", Some(true)),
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
    fn a_name_said_back_needs_a_yes() {
        let mut meeting = FirstMeeting::new(true);
        meeting.heard("You can call me channel.");
        assert_eq!(line(&meeting), "Channel? Did I get that right?");
        assert_eq!(meeting.heard("It's channel."), Some(vec![]), "maybe a correction heard the same way");
        assert_eq!(line(&meeting), "Sorry: is it Channel? Yes or no.");
        assert_eq!(meeting.heard("Yes."), Some(vec![Change::OwnerName("Channel".to_string())]));
        let mut meeting = FirstMeeting::new(true);
        meeting.heard("You can call me channel.");
        meeting.heard("It's channel.");
        assert_eq!(meeting.heard("It's channel."), Some(vec![]), "unclear twice sets nothing");
        assert_eq!(line(&meeting), "Sorry, what should I call you?");
    }

    #[test]
    fn moves_on_when_it_cant_make_something_out() {
        let mut meeting = FirstMeeting::new(true);
        meeting.heard("I don't really want to say");
        assert_eq!(line(&meeting), "Sorry, what should I call you?");
        meeting.heard("I'd rather keep that to myself");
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
    fn tells_a_question_from_an_answer() {
        let cases = [
            ("What?", Some(Asked::Again)),
            ("Sorry?", Some(Asked::Again)),
            ("Say that again.", Some(Asked::Again)),
            ("Why?", Some(Asked::Why)),
            ("What do you mean?", Some(Asked::Why)),
            ("I don't understand.", Some(Asked::Why)),
            ("How does that work?", Some(Asked::Why)),
            ("Sam", None),
            ("Yes.", None),
            ("I'd rather keep that to myself", None),
        ];
        for (said, asked_for) in cases {
            assert_eq!(asked(said), asked_for, "{said:?}");
        }
    }

    #[test]
    fn explains_a_line_when_asked() {
        let mut meeting = FirstMeeting::new(true);
        assert_eq!(meeting.heard("What?"), Some(vec![]));
        assert_eq!(line(&meeting), "Hi, I'm Fren. What should I call you?", "said again");
        assert_eq!(meeting.heard("Why?"), Some(vec![]), "not taken as a name");
        assert_eq!(line(&meeting), "I'd like to know what to call you, like Sam or Wanjiku. What should I call you?");
        meeting.heard("Sam");
        meeting.heard("Yes.");
        assert_eq!(meeting.heard("What do you mean?"), Some(vec![]));
        assert!(line(&meeting).starts_with("If you say yes, I keep recordings") && line(&meeting).ends_with("never leaves this computer."));
        assert_eq!(meeting.heard("Why not?"), Some(vec![Change::KeepSpeech(true)]), "a yes, not a question, and not unclear before it");
        assert_eq!(meeting.heard("Hey friend?"), None, "a try, even said like a question");
        assert_eq!(meeting.heard("How does this work?"), Some(vec![]));
        assert!(line(&meeting).starts_with("I'm learning how you say") && line(&meeting).ends_with("Say it now."), "{}", line(&meeting));
        assert_eq!(meeting.line().tries, Some(Word::Name), "the try starts over");
        assert_eq!(meeting.progress(), "tries:name:0", "the question wasn't counted");
        for _ in 0..TRIES {
            meeting.tried(true);
        }
        assert_eq!(meeting.heard("Stop?"), None, "a stop, even said like a question");
        assert_eq!(meeting.heard("Wait, what do I do?"), Some(vec![]));
        assert!(line(&meeting).contains("while I'm counting"), "{}", line(&meeting));
        assert_eq!(meeting.line().tries, Some(Word::Stop));
        for _ in 0..TRIES {
            meeting.tried(true);
        }
        assert_eq!(meeting.heard("What does that mean?"), Some(vec![]));
        assert!(line(&meeting).starts_with("If you say yes, when you ask what I can see"));
        assert_eq!(meeting.heard("Sure."), Some(vec![Change::Sight(true)]));
    }

    #[test]
    fn waits_to_be_asked_and_leaves_it_for_later() {
        for said in ["Set me up.", "Sets me up.", "Okay, let's set up.", "Yeah. Onboard me.", "Can you learn my voice?"] {
            assert!(asks_for_setup(said), "{said:?}");
        }
        for said in ["Set an alarm for six.", "I set up my printer.", "I'm on board with that."] {
            assert!(!asks_for_setup(said), "{said:?}");
        }
        assert!(offer().contains("set me up") && offer().contains(CALL));
        let mut meeting = FirstMeeting::resume("tries:stop:3", true).unwrap();
        assert_eq!(meeting.heard("Not now."), Some(vec![]));
        assert!(meeting.paused() && !meeting.done());
        assert!(line(&meeting).contains("set me up"), "{}", line(&meeting));
        assert_eq!(meeting.line().tries, None, "no try waits on it");
        assert_eq!(meeting.progress(), "tries:stop:3", "kept, to carry on from");
        let mut meeting = FirstMeeting::new(true);
        assert_eq!(meeting.heard("Maybe another time."), Some(vec![]));
        assert!(meeting.paused());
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
        let mut soft = vec![0.0003; 40_000];
        for (i, sample) in soft[16_000..21_000].iter_mut().enumerate() {
            *sample = 0.008 * (i as f32 * 0.06).sin();
        }
        assert!(heard_a_word(&soft), "a soft try, as one line asks for");
    }

    #[test]
    fn a_try_starts_once_the_line_ends() {
        let (talking, just_quiet) = (Duration::ZERO, Duration::from_millis(100));
        assert_eq!(try_step(Some(Word::Name), false, talking), TryStep::Wait);
        assert_eq!(try_step(Some(Word::Name), false, just_quiet), TryStep::Record);
        assert_eq!(try_step(Some(Word::Stop), false, talking), TryStep::Wait);
        assert_eq!(try_step(Some(Word::Stop), false, just_quiet), TryStep::Count);
        assert_eq!(try_step(None, true, talking), TryStep::Wait, "still counting");
        assert_eq!(try_step(None, true, just_quiet), TryStep::Wait, "a stop just said may still be on its way");
        assert_eq!(try_step(None, true, Duration::from_secs(2)), TryStep::Missed);
        assert_eq!(try_step(None, false, Duration::from_secs(2)), TryStep::Wait, "nothing asked");
        assert!(!chatty::words(COUNT).iter().any(|word| word == "stop"), "a heard stop would look like Fren's own echo");
    }

    #[test]
    fn hears_the_stop_it_asked_for() {
        for said in ["Stop.", "Stop!", "Okay, stop.", "Stop, stop.", "Stop five.", "Stop. Four, five, six, seven, eight."] {
            assert!(is_a_stop(said), "{said:?}");
        }
        for said in ["Wait.", "Enough.", "Top.", "Top, five.", "Don't you want me to tell you when to stop?"] {
            assert!(!is_a_stop(said), "{said:?}");
        }
    }

    #[test]
    fn every_try_has_its_line() {
        let mut meeting = FirstMeeting::resume("tries:name:0", true).unwrap();
        let mut lines = Vec::new();
        for _ in 0..TRIES * 2 {
            lines.push(line(&meeting));
            meeting.tried(true);
        }
        assert!(lines[0].contains(CALL) && lines[TRIES - 1] == "Last one.");
        assert!(lines[TRIES].starts_with("If I go on too long") && lines[TRIES * 2 - 1] == "Last one.");
        assert!(line(&meeting).starts_with("Want me to be able to look"), "then sight");
    }

    #[test]
    fn carries_on_after_a_restart() {
        for progress in ["name", "speech", "tries:name:0", "tries:stop:3", "sight"] {
            assert_eq!(FirstMeeting::resume(progress, true).unwrap().progress(), progress);
        }
        assert!(FirstMeeting::resume("done", true).is_none());
        assert_eq!(FirstMeeting::resume("tries:stop:15", true).unwrap().progress(), format!("tries:stop:{}", TRIES - 1));
        assert_eq!(FirstMeeting::resume("nonsense", true).unwrap().progress(), "name");
        let mut meeting = FirstMeeting::resume(&format!("tries:stop:{}", TRIES - 1), true).unwrap();
        assert_eq!(meeting.tried(true), [Change::Learn], "the name's tries came before the restart");
    }
}
