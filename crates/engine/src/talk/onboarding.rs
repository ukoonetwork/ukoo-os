//! Fren's first conversation: what to call its owner, a few lines in their voice, whether to keep what's said as
//! sound, and sight. The engine runs it from fixed lines, so it can't go off script; this file only
//! decides what Fren says next and what that changes (ONBOARDING.md).

use ukoo_core::contract::{CALL, NAME};

use crate::talk::chatty;

/// The setting that keeps how far the first conversation got, so a restart carries on from there.
pub const PROGRESS: &str = "onboarding";
/// What the Ukoo app's setup leaves in `PROGRESS` once the person is through its screens: Fren's first start greets
/// them by the name they typed there and goes on with the first conversation.
pub const AFTER_SETUP: &str = "setup";
// Misses in a row before Fren moves on from a name it can't make out.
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
// Said during the voice lines, these move on to the next part.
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

// Lines in the owner's voice the first conversation asks for, to make the print Fren knows it by.
const VOICE_LINES: usize = 3;

/// What the first conversation changes.
#[derive(Debug, PartialEq)]
pub enum Change {
    OwnerName(String),
    KeepSpeech(bool),
    Sight(bool),
    /// A line to learn the owner's voice from, as heard.
    VoiceLine,
    /// The lines are in: the owner's voiceprint is their mean.
    VoiceDone,
}

#[derive(Debug, Clone, PartialEq)]
enum Step {
    AskName {
        misses: u8,
    },
    CheckName {
        name: String,
        misses: u8,
        unclear: bool,
    },
    KeepSpeech {
        unclear: bool,
    },
    /// Lines in the owner's voice, `done` so far, for a print of it.
    Voice {
        done: usize,
    },
    Sight {
        unclear: bool,
    },
    Done,
}

pub struct FirstMeeting {
    step: Step,
    /// Without a microphone (typed), there are no voice lines.
    hears: bool,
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
        FirstMeeting { step: Step::AskName { misses: 0 }, hears, sight_later: false, lead: None, paused: false }
    }

    /// Straight after the app's setup: a hello by the name typed there, then on past asking it; from the name question
    /// when none was typed.
    pub fn after_setup(name: Option<&str>, hears: bool) -> FirstMeeting {
        let Some(name) = name.map(str::trim).filter(|name| !name.is_empty()) else { return FirstMeeting::new(hears) };
        let step = if hears { Step::Voice { done: 0 } } else { Step::KeepSpeech { unclear: false } };
        let lead = format!("Hi {name}! I'm {NAME}, an AI, not a person, and I'm made for grown-ups.");
        FirstMeeting { step, hears, sight_later: false, lead: Some(lead), paused: false }
    }

    /// Carries on from saved progress; none once it's done.
    pub fn resume(progress: &str, hears: bool) -> Option<FirstMeeting> {
        let step = match progress.split(':').collect::<Vec<_>>().as_slice() {
            ["done"] => return None,
            ["speech"] => Step::KeepSpeech { unclear: false },
            ["voice"] if hears => Step::Voice { done: 0 },
            ["voice"] => Step::KeepSpeech { unclear: false },
            // The tries of its name and "stop" an older Ukoo asked for came just before sight.
            ["sight"] | ["tries", ..] => Step::Sight { unclear: false },
            _ => Step::AskName { misses: 0 },
        };
        Some(FirstMeeting { step, hears, sight_later: false, lead: None, paused: false })
    }

    /// What to save, so a restart carries on from here.
    pub fn progress(&self) -> String {
        match &self.step {
            Step::AskName { .. } | Step::CheckName { .. } => "name".to_string(),
            Step::KeepSpeech { .. } => "speech".to_string(),
            Step::Voice { .. } => "voice".to_string(),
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
    pub fn line(&self) -> String {
        if self.paused {
            return "Okay, another time. Say \"set me up\" when you want to carry on.".to_string();
        }
        let text = match &self.step {
            // After what it's for, the question alone: introducing itself again would read oddly.
            Step::AskName { .. } if self.lead.is_some() => "What should I call you?".to_string(),
            Step::AskName { misses: 0 } => {
                format!("Hi, I'm {NAME}, an AI, not a person, and I'm made for grown-ups. What should I call you?")
            }
            Step::AskName { .. } => "Sorry, what should I call you?".to_string(),
            Step::CheckName { name, unclear: false, .. } => format!("{name}? Did I get that right?"),
            Step::CheckName { name, unclear: true, .. } => format!("Sorry: is it {name}? Yes or no."),
            Step::KeepSpeech { unclear: false } => {
                "Can I keep the sound of what's said to me, yours and anyone's, for a month, so I learn your voice? It never leaves this computer.".to_string()
            }
            Step::KeepSpeech { unclear: true } => "Sorry: should I keep what you say as sound? Yes or no.".to_string(),
            Step::Voice { done: 0 } => {
                "So I know your voice from anyone else's, tell me a bit about your day. A sentence or two is plenty.".to_string()
            }
            Step::Voice { done: 1 } => "Thanks. And another, about anything at all.".to_string(),
            Step::Voice { .. } => "One more.".to_string(),
            Step::Sight { unclear: false } => {
                "Want me to be able to look through the camera when you ask? You can change this any time.".to_string()
            }
            Step::Sight { unclear: true } => "Sorry: should I be able to use the camera? Yes or no.".to_string(),
            Step::Done => self.goodbye(),
        };
        match &self.lead {
            Some(lead) => format!("{lead} {text}"),
            None => text,
        }
    }

    /// What the step is for, in a line, for someone who asks.
    fn explanation(&self) -> String {
        match &self.step {
            Step::AskName { .. } | Step::CheckName { .. } => "I'd like to know what to call you, like Sam or Wanjiku.".to_string(),
            Step::Voice { .. } => "I keep a print of how your voice sounds, not the recording, so what I remember about you \
                                  answers only you."
                .to_string(),
            Step::KeepSpeech { .. } => "If you say yes, I keep recordings of what you say to me on this computer, so I get better at \
                                       hearing your voice. They never leave it, and you can delete them any time."
                .to_string(),
            Step::Sight { .. } => {
                "If you say yes, when you ask what I can see, I take one photo and describe it; the photo isn't kept.".to_string()
            }
            Step::Done => String::new(),
        }
    }

    /// What the words ask of the line, if they don't answer it: an answer comes first, so "Why not?" is a yes.
    fn asked_of_line(&self, said: &str) -> Option<Asked> {
        let answers = match &self.step {
            Step::AskName { .. } => false,
            Step::CheckName { .. } | Step::KeepSpeech { .. } | Step::Sight { .. } => confirms(said).is_some(),
            Step::Voice { .. } => asked(said).is_none(),
            Step::Done => true,
        };
        if answers { None } else { asked(said) }
    }

    fn goodbye(&self) -> String {
        let camera = if self.sight_later { " The camera works from the next time you start me." } else { "" };
        // Said once, at the start: what leaves the computer, and where to change it.
        const LOOKUPS: &str = " When you ask, I look things up on the web: only the words I search for leave this \
                               computer. Settings can let me look things up without asking.";
        let wake = if self.hears { format!(" Say \"{CALL}\" to wake me, and \"stop\" to cut me off.") } else { String::new() };
        format!("Thanks, that's everything.{wake}{camera}{LOOKUPS}")
    }

    /// The person said something: what it changes, or none once it's done. After any change, Fren says `line()`; a
    /// question changes nothing, so the line comes again, after what it's for.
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
                    if self.hears { Step::Voice { done: 0 } } else { Step::KeepSpeech { unclear: false } }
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
                    Step::Sight { unclear: false }
                }
                None if !unclear => Step::KeepSpeech { unclear: true },
                // Unclear twice is a no: nothing is kept without a yes.
                None => {
                    changes.push(Change::KeepSpeech(false));
                    Step::Sight { unclear: false }
                }
            },
            Step::Voice { .. } if skips(said) => {
                self.lead = Some("Okay, skipping that.".to_string());
                Step::KeepSpeech { unclear: false }
            }
            Step::Voice { done } => {
                changes.push(Change::VoiceLine);
                if done + 1 < VOICE_LINES {
                    Step::Voice { done: done + 1 }
                } else {
                    changes.push(Change::VoiceDone);
                    self.lead = Some("Got it: I'll know your voice now.".to_string());
                    Step::KeepSpeech { unclear: false }
                }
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

    fn missed_name(&mut self, misses: u8) -> Step {
        if misses + 1 < MOST_MISSES {
            return Step::AskName { misses: misses + 1 };
        }
        self.lead = Some("I'll pick it up as we talk.".to_string());
        Step::KeepSpeech { unclear: false }
    }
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

/// Whether words said during the voice lines move on: "skip", "later".
fn skips(said: &str) -> bool {
    chatty::words(said).iter().any(|word| SKIP.contains(&word.as_str()))
}

/// Whether words ask for the first conversation: "set me up", "learn my voice".
pub fn asks_for_setup(said: &str) -> bool {
    says_any(&chatty::words(said), SET_UP)
}

/// What Fren says once, at a new memory's first wake: the first conversation waits to be asked for.
pub fn offer() -> String {
    "I can learn your name and your voice. Say \"set me up\" whenever you like.".to_string()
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
        meeting.line()
    }

    #[test]
    fn a_whole_first_conversation() {
        let mut meeting = FirstMeeting::new(true);
        assert_eq!(line(&meeting), "Hi, I'm Fren, an AI, not a person, and I'm made for grown-ups. What should I call you?");
        assert_eq!(meeting.heard("My name is Channel."), Some(vec![]));
        assert_eq!(line(&meeting), "Channel? Did I get that right?");
        assert_eq!(meeting.heard("No, it's Amara."), Some(vec![]), "a correction is said back again");
        assert_eq!(meeting.heard("Yes."), Some(vec![Change::OwnerName("Amara".to_string())]));
        assert!(line(&meeting).starts_with("So I know your voice from anyone else's"));
        assert_eq!(meeting.heard("I fixed the fence this morning."), Some(vec![Change::VoiceLine]));
        assert_eq!(line(&meeting), "Thanks. And another, about anything at all.");
        assert_eq!(meeting.heard("Then I made lunch for everyone."), Some(vec![Change::VoiceLine]));
        assert_eq!(meeting.heard("It rained all afternoon."), Some(vec![Change::VoiceLine, Change::VoiceDone]));
        assert!(line(&meeting).starts_with("Got it: I'll know your voice now. Can I keep the sound of what's said to me"));
        assert_eq!(meeting.heard("Sure."), Some(vec![Change::KeepSpeech(true)]));
        assert!(line(&meeting).starts_with("Want me to be able to look"));
        assert_eq!(meeting.heard("No thanks."), Some(vec![Change::Sight(false)]));
        assert!(meeting.done());
        assert!(line(&meeting).contains(&format!("Say \"{CALL}\" to wake me, and \"stop\" to cut me off.")), "{}", line(&meeting));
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
        assert!(line(&meeting).starts_with("Want me"), "{}", line(&meeting));
        assert_eq!(meeting.heard("Yes."), Some(vec![Change::Sight(true)]));
        assert!(line(&meeting).contains("to cut me off. The camera works from the next time you start me. When you ask, I look things up"));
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
        assert_eq!(line(&meeting), "Hi, I'm Fren, an AI, not a person, and I'm made for grown-ups. What should I call you?", "said again");
        assert_eq!(meeting.heard("Why?"), Some(vec![]), "not taken as a name");
        assert_eq!(line(&meeting), "I'd like to know what to call you, like Sam or Wanjiku. What should I call you?");
        meeting.heard("Sam");
        meeting.heard("Yes.");
        assert_eq!(meeting.heard("Why?"), Some(vec![]), "a question about the voice lines isn't one");
        assert!(line(&meeting).starts_with("I keep a print of how your voice sounds, not the recording"));
        assert_eq!(meeting.heard("Skip it."), Some(vec![]), "skipping keeps no print");
        assert_eq!(meeting.heard("What do you mean?"), Some(vec![]));
        assert!(line(&meeting).starts_with("If you say yes, I keep recordings") && line(&meeting).ends_with("never leaves this computer."));
        assert_eq!(meeting.heard("Why not?"), Some(vec![Change::KeepSpeech(true)]), "a yes, not a question, and not unclear before it");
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
        assert!(offer().contains("set me up"));
        let mut meeting = FirstMeeting::resume("sight", true).unwrap();
        assert_eq!(meeting.heard("Not now."), Some(vec![]));
        assert!(meeting.paused() && !meeting.done());
        assert!(line(&meeting).contains("set me up"), "{}", line(&meeting));
        assert_eq!(meeting.progress(), "sight", "kept, to carry on from");
        let mut meeting = FirstMeeting::new(true);
        assert_eq!(meeting.heard("Maybe another time."), Some(vec![]));
        assert!(meeting.paused());
    }

    #[test]
    fn typed_it_skips_the_voice_lines() {
        let mut meeting = FirstMeeting::new(false);
        meeting.heard("Sam");
        meeting.heard("Yes");
        meeting.heard("No");
        assert!(line(&meeting).starts_with("Want me to be able to look"));
        meeting.heard("No");
        assert!(!line(&meeting).contains("to wake me"), "typed, it says nothing about its name");
    }

    #[test]
    fn carries_on_after_a_restart() {
        for progress in ["name", "speech", "voice", "sight"] {
            assert_eq!(FirstMeeting::resume(progress, true).unwrap().progress(), progress);
        }
        assert!(FirstMeeting::resume("done", true).is_none());
        assert_eq!(FirstMeeting::resume("tries:stop:3", true).unwrap().progress(), "sight", "an older Ukoo's tries come before sight");
        assert_eq!(FirstMeeting::resume("nonsense", true).unwrap().progress(), "name");
    }

    #[test]
    fn after_setup_it_greets_by_the_typed_name_and_never_asks_it() {
        let steps = FirstMeeting::after_setup(Some(" Amara "), true);
        assert!(steps.line().starts_with("Hi Amara! I'm Fren, an AI, not a person"), "{}", steps.line());
        assert!(steps.line().contains("tell me a bit about your day"), "{}", steps.line());
        assert_eq!(steps.progress(), "voice");
        let typed = FirstMeeting::after_setup(Some("Amara"), false);
        assert!(typed.line().contains("keep the sound"), "without a microphone, on to keeping speech: {}", typed.line());
        for unnamed in [None, Some("  ")] {
            let steps = FirstMeeting::after_setup(unnamed, true);
            assert_eq!(steps.progress(), "name", "no name typed: it asks");
            assert!(steps.line().ends_with("What should I call you?"));
        }
    }
}
