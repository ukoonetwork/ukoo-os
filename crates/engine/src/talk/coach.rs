//! The coach: holding people to what they said they'd do, at the time they said. It catches a plan in what's said ("I'll
//! go to the gym at 6", "remind me to call mum at 7"), reads the answer when Fren brings it up, and decides when to
//! try again. All plain code: the Mind only words what the coach decides.

use std::time::Duration;

use jiff::Zoned;

use crate::memory::ahead::{self, Ahead};

const MINUTE: i64 = 60;
const HOUR: i64 = 60 * MINUTE;
const DAY: i64 = 24 * HOUR;
/// A plan this long past its time, or past a retry, isn't brought up late: Fren asks "did you?" next time instead.
pub const LATE: i64 = 2 * HOUR;
// After a line nobody answered: again 15 minutes later, then 45 minutes after that, then it's missed.
const RETRIES: [i64; 2] = [15 * MINUTE, 45 * MINUTE];
/// How long "later" with no time puts a plan off.
pub const LATER: i64 = 20 * MINUTE;
/// A plan set this recently is still on the table: "no, 7" moves it, "forget that" drops it.
pub const ON_THE_TABLE: i64 = 2 * MINUTE;
/// How far back a plan left open, or missed, still gets a "did you?".
pub const CHECK_WITHIN: i64 = 3 * DAY;
/// Quiet after anyone last spoke before Fren brings a plan up, so it never cuts into an exchange.
pub const QUIET_BEFORE: Duration = Duration::from_secs(8);

// Asking to be held to something. With a time, any of these sets a plan; "remind me what we said" is a question about the
// past, so without a time only the ones saying what to do (TO_DO) ask when.
const ASKED: &[&str] = &[
    "remind me",
    "hold me to",
    "make sure i",
    "don't let me forget",
    "dont let me forget",
    "nudge me",
    "check on me",
    "check in on me",
    "check in with me",
    "tell me to",
    "ping me",
    "bug me",
    "ask me if i",
    "ask me whether i",
    "keep me to",
];
const TO_DO: &[&str] = &[
    "remind me to",
    "hold me to",
    "make sure i",
    "don't let me forget to",
    "dont let me forget to",
    "nudge me to",
    "tell me to",
    "ping me to",
    "bug me to",
    "check on me",
];
// Saying what they'll do. First person only: "my sister will come at 6" is hers to keep.
const INTENDS: &[&str] = &[
    "i'll",
    "i will",
    "i'm going to",
    "im going to",
    "i am going to",
    "i'm gonna",
    "im gonna",
    "i am gonna",
    "i gotta",
    "i've got to",
    "ive got to",
    "i have got to",
    "i need to",
    "i have to",
    "i must",
    "i should",
    "i plan to",
    "i'm planning to",
    "i'm meant to",
    "i'm supposed to",
    "i want to",
    "let me",
    "we'll",
    "we will",
    "we're going to",
    "were going to",
    "we're gonna",
    "we need to",
    "we have to",
    "i'm off to",
    "im off to",
    "i'm heading to",
];
// "I'll never…", "I'm going to not…".
const NOT: &[&str] = &["not", "never", "no"];
// "Do I have to be there at 6?" asks; it doesn't promise.
const ASKING: &[&str] =
    &["do", "does", "did", "should", "can", "could", "would", "will", "shall", "am", "is", "are", "what", "when", "how"];
const DROP: &[&str] = &[
    "forget it",
    "forget that",
    "forget about it",
    "cancel it",
    "cancel that",
    "never mind",
    "nevermind",
    "don't remind me",
    "dont remind me",
    "stop reminding me",
    "stop nagging",
    "drop it",
    "leave it",
    "no need",
    "don't bother",
    "dont bother",
];
const DID: &[&str] = &[
    "done",
    "did it",
    "i did",
    "already did",
    "already done",
    "already went",
    "i went",
    "finished",
    "just did",
    "just finished",
    "i've done it",
    "ive done it",
    "it's done",
    "all done",
    "got it done",
];
const NOT_DONE: &[&str] = &["not done", "haven't", "havent", "didn't", "didnt", "not yet", "never did"];
const LATER_WORDS: &[&str] = &[
    "later",
    "in a bit",
    "in a minute",
    "in a sec",
    "not now",
    "not yet",
    "after this",
    "after i finish",
    "give me a minute",
    "give me a sec",
    "snooze",
    "remind me again",
    "hold on",
    "one sec",
    "one minute",
];
const NO: &[&str] = &[
    "no",
    "nah",
    "nope",
    "not today",
    "not tonight",
    "not going",
    "i'm not going",
    "im not going",
    "i won't",
    "i will not",
    "i'm not",
    "not doing it",
    "i can't",
    "i cant",
    "can't",
    "cant",
    "skip it",
    "i'll skip",
    "i'm skipping",
    "too tired",
    "i'm too tired",
    "not happening",
    "no way",
];
// "No worries" is a thank-you, not a no.
const NOT_A_NO: &[&str] = &["no worries", "no problem", "no doubt", "no no i did"];
const OKAY: &[&str] = &[
    "ok",
    "okay",
    "alright",
    "all right",
    "sure",
    "yes",
    "yeah",
    "yep",
    "yup",
    "on it",
    "i'm on it",
    "going",
    "i'm going",
    "im going",
    "on my way",
    "leaving now",
    "heading out",
    "will do",
    "got it",
    "thanks",
    "thank you",
    "right",
    "fine",
    "cool",
    "no worries",
    "no problem",
];
// Said right after a plan is set, before a new time, these correct it rather than make a second plan.
const CORRECTING: &[&str] = &["no", "nah", "actually", "wait", "sorry", "make it", "change it", "instead", "rather", "not"];
// Words anywhere in a line that ask for the plan's time to change: "Can you make it 8 pm instead?".
const MOVING: &[&str] = &["make it", "change it", "move it", "instead"];
// Answers as short as this can be a bare "no" or "okay"; past it, they're saying something else.
const SHORT: usize = 8;

/// What was caught in what someone said.
#[derive(Debug, Clone, PartialEq)]
pub enum Caught {
    /// Something to do at a time Fren can pin down.
    Plan { at: Zoned, asked: bool, by: bool },
    /// Asked for with no time Fren can pin down, or as something that comes round again: it asks when.
    NoTime { repeats: bool },
}

/// A plan in what's said: first person ("I'll…", "I need to…") or asked for ("remind me…"), with a time. The first one
/// counts; a plan said in passing with no time, or a habit ("I go every morning at 6"), is nothing.
pub fn catch(said: &str, now: &Zoned) -> Option<Caught> {
    for sentence in said.split_inclusive(['.', '!', '?', ';']) {
        let lower = plain(sentence);
        let has = |phrases: &[&str]| phrases.iter().any(|phrase| lower.contains(&format!(" {phrase} ")));
        let asked = has(ASKED);
        if !asked && (!intends(&lower) || asks(&lower, sentence)) {
            continue;
        }
        match ahead::ahead(sentence, now) {
            Some(Ahead { repeats: true, .. }) if asked => return Some(Caught::NoTime { repeats: true }),
            Some(Ahead { repeats: true, .. }) => continue,
            Some(Ahead { at, by, .. }) => return Some(Caught::Plan { at, asked, by }),
            None if has(TO_DO) => return Some(Caught::NoTime { repeats: false }),
            None => continue,
        }
    }
    None
}

/// What they ask to be reminded of: the words after "remind me", "call tunde" in "will you remind me to call Tunde?".
pub fn reminded_of(said: &str) -> Option<String> {
    let lower = plain(said);
    let (_, rest) = lower.rsplit_once(" remind me ")?;
    let rest = rest.strip_prefix("to ").or_else(|| rest.strip_prefix("about ")).unwrap_or(rest).trim();
    rest.split_whitespace().any(|word| word.len() >= 3).then(|| rest.to_string())
}

/// Lower case, curly apostrophes made straight, with a space each side so phrases match whole words.
fn plain(text: &str) -> String {
    let words: Vec<String> = text
        .to_lowercase()
        .replace('\u{2019}', "'")
        .split(|c: char| !(c.is_alphanumeric() || c == '\''))
        .filter(|w| !w.is_empty())
        .map(|w| w.trim_matches('\'').to_string())
        .collect();
    format!(" {} ", words.join(" "))
}

/// Whether a sentence says what they'll do, and doesn't say they won't.
fn intends(lower: &str) -> bool {
    INTENDS.iter().any(|phrase| {
        let phrase = format!(" {phrase} ");
        lower.match_indices(&phrase).any(|(at, _)| {
            let next = lower[at + phrase.len()..].split(' ').next().unwrap_or("");
            !NOT.contains(&next)
        })
    })
}

/// Whether a sentence is a question about what they have to do, rather than a plan.
fn asks(lower: &str, sentence: &str) -> bool {
    let first = lower.split_whitespace().next().unwrap_or("");
    matches!(first, "do" | "does" | "did") || (sentence.trim_end().ends_with('?') && ASKING.contains(&first))
}

/// What someone said back when Fren brought a plan up.
#[derive(Debug, Clone, PartialEq)]
pub enum Answer {
    /// Did it, or is on it.
    Done,
    /// Put off to this time.
    Later(Zoned),
    /// Won't, this time.
    No,
    /// Doesn't want it brought up at all.
    Drop,
    /// Something else: the plan stays as it is.
    Other,
}

/// Reads an answer to a plan Fren brought up. Dropping it and having done it win over the rest ("no, I already did");
/// a new time puts it off; a short "no" or "okay" counts only as the whole answer, near enough.
pub fn answer(said: &str, now: &Zoned) -> Answer {
    let lower = plain(said);
    let has = |phrases: &[&str]| phrases.iter().any(|phrase| lower.contains(&format!(" {phrase} ")));
    let starts = |phrases: &[&str]| phrases.iter().any(|phrase| lower.starts_with(&format!(" {phrase} ")));
    let short = lower.split_whitespace().count() <= SHORT;
    if has(DROP) {
        Answer::Drop
    } else if has(DID) && !has(NOT_DONE) {
        Answer::Done
    } else if let Some(later) = ahead::ahead(said, now) {
        Answer::Later(later.at)
    } else if has(LATER_WORDS) {
        later(now).map_or(Answer::Other, Answer::Later)
    } else if short && starts(NO) && !starts(NOT_A_NO) {
        Answer::No
    } else if short && starts(OKAY) {
        Answer::Done
    } else {
        Answer::Other
    }
}

/// "Later" with no time: LATER from now.
fn later(now: &Zoned) -> Option<Zoned> {
    now.checked_add(jiff::SignedDuration::from_secs(LATER)).ok()
}

/// What's said just after a plan was set and said back, while it's on the table.
#[derive(Debug, Clone, PartialEq)]
pub enum Correction {
    /// "No, 7": the same plan at a new time.
    Move(Zoned),
    /// "Forget that", "no, don't".
    Drop,
}

/// Whether words said just after a plan was set change it: a new time with no new plan in it ("7 actually", "no, make it
/// 8"), or dropping it. A new plan with its own time ("and I'll call mum at 9") is a second plan, not a correction.
pub fn correction(said: &str, now: &Zoned) -> Option<Correction> {
    let lower = plain(said);
    let dont = lower.trim() == "don't" || lower.trim() == "dont" || lower.starts_with(" no don't ") || lower.starts_with(" no dont ");
    if DROP.iter().any(|phrase| lower.contains(&format!(" {phrase} "))) || dont {
        return Some(Correction::Drop);
    }
    // A bare "7" is a time here: it answers the time just said back.
    let rest = without_correcting(&lower);
    let at = ahead::ahead(said, now).or_else(|| ahead::ahead(&format!("at {rest}"), now))?.at;
    let correcting = rest.len() < lower.trim().len();
    // A new "remind me…" is a plan of its own: on 13 Nov "Remind me in one minute to stretch" moved the oven's plan.
    let new_plan = intends(&lower) || ASKED.iter().any(|phrase| lower.contains(&format!(" {phrase} ")));
    // Asking for something else isn't moving it: "Give me three ideas for dinner tonight" moved a reminder set a minute
    // before to 8 pm (3 Dec).
    let asks_else = ukoo_core::manners::asks(said) && !MOVING.iter().any(|phrase| lower.contains(&format!(" {phrase} ")));
    (correcting || (!new_plan && !asks_else)).then_some(Correction::Move(at))
}

/// What's left after the words that start a correction: "no, make it 8" is "8".
fn without_correcting(lower: &str) -> String {
    let mut words: Vec<&str> = lower.split_whitespace().collect();
    loop {
        let two = words.iter().take(2).copied().collect::<Vec<_>>().join(" ");
        if words.len() >= 2 && CORRECTING.contains(&two.as_str()) {
            words.drain(..2);
        } else if words.first().is_some_and(|word| CORRECTING.contains(word) || matches!(*word, "um" | "uh" | "oh" | "ok" | "okay" | "to"))
        {
            words.remove(0);
        } else {
            return words.join(" ");
        }
    }
}

/// A plan just set from what was said, or a reminder asked for with no time yet: what's said next may move it, drop it,
/// or give it its time.
#[derive(Debug, Clone, PartialEq)]
pub struct Table {
    /// None while it waits for a time.
    pub plan: Option<i64>,
    pub said: String,
    pub since: i64,
}

impl Table {
    pub fn still_on(&self, now: i64) -> bool {
        now - self.since <= ON_THE_TABLE
    }
}

/// What to do with a plan whose next time has come.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Due {
    /// Bring it up now.
    Raise,
    /// Its time went by while Fren was off or couldn't speak: too late to bring up, so it's missed.
    Missed,
    Waiting,
}

/// Whether a plan is due: `next_at` is when it's next to be brought up, `due_at` its own time, `nudges` how often it has
/// been brought up already.
pub fn due(next_at: i64, due_at: i64, nudges: u32, now: i64) -> Due {
    let missed_since = if nudges == 0 { due_at } else { next_at };
    if next_at > now {
        Due::Waiting
    } else if now - missed_since > LATE {
        Due::Missed
    } else {
        Due::Raise
    }
}

/// When to bring a plan up again after nobody answered the `nudges`th time; none once it's been tried three times.
pub fn try_again(nudges: u32, now: i64) -> Option<i64> {
    usize::try_from(nudges).ok()?.checked_sub(1).and_then(|i| RETRIES.get(i)).map(|wait| now + wait)
}

/// The room as it is when a plan's time comes.
#[derive(Debug, Clone, Copy, Default)]
pub struct Room {
    /// Since Fren or anyone last spoke.
    pub quiet: Duration,
    pub talking: bool,
    /// A line of Fren's own waits for an answer.
    pub waiting: bool,
    /// The first conversation is still going.
    pub meeting: bool,
}

/// Whether Fren may bring a plan up now: never over anyone, and never into an exchange still going. A beat about to
/// come gives way to it: in chatty mode one is nearly always on its way.
pub fn may_raise(room: &Room) -> bool {
    !room.talking && !room.waiting && !room.meeting && room.quiet >= QUIET_BEFORE
}

#[cfg(test)]
mod tests {
    use super::*;

    use jiff::civil::date;
    use jiff::tz::TimeZone;

    // 13 November 2026, a Friday.
    fn at(day: i8, hour: i8, minute: i8) -> Zoned {
        date(2026, 11, day).at(hour, minute, 0, 0).to_zoned(TimeZone::UTC).unwrap()
    }

    fn plan_at(said: &str, now: &Zoned) -> Option<(i8, i8, bool)> {
        match catch(said, now)? {
            Caught::Plan { at, asked, .. } => Some((at.hour(), at.minute(), asked)),
            Caught::NoTime { .. } => None,
        }
    }

    #[test]
    fn catches_what_they_ask_for_and_what_they_say_theyll_do() {
        let two = at(13, 14, 0);
        assert_eq!(plan_at("Remind me to call my mum at 7.", &two), Some((19, 0, true)));
        assert_eq!(plan_at("Fren, hold me to the gym at 6", &two), Some((18, 0, true)));
        assert_eq!(plan_at("Make sure I leave by 8 tonight.", &two), Some((20, 0, true)));
        assert_eq!(plan_at("Remind me in 20 minutes to check the oven", &two), Some((14, 20, true)));
        assert_eq!(plan_at("I'm going to the gym at 6.", &two), Some((18, 0, false)));
        assert_eq!(plan_at("I'll start the deck in 10 minutes", &two), Some((14, 10, false)));
        assert_eq!(plan_at("I need to send the invoice tomorrow morning", &two), Some((9, 0, false)));
        assert_eq!(plan_at("Honestly, I'm tired. But I'll call Wanjiru at half past five.", &two), Some((17, 30, false)));
        assert_eq!(plan_at("We're going to finish it by 5", &two), Some((17, 0, false)));
    }

    #[test]
    fn leaves_what_isnt_a_plan() {
        let two = at(13, 14, 0);
        for said in [
            "I went to the gym at 6.",
            "My sister will come at 6.",
            "I'll never go back there at 6.",
            "I'm not going to the party at 8.",
            "Do I have to be there at 6?",
            "What should I do at 7?",
            "I need to lock in and get the work done.",
            "I'll do it later.",
            "There's loads of work I need to do at Surrey.",
            "I go to the gym every morning at 6.",
            "We have done 10 million dollars in volume.",
            "I'll sell it at 500.",
            "The meeting was at 6. I'm tired.",
        ] {
            assert_eq!(catch(said, &two), None, "{said}");
        }
    }

    #[test]
    fn a_reminder_with_no_time_or_one_that_repeats_asks_when() {
        let two = at(13, 14, 0);
        assert_eq!(catch("Remind me to call the bank.", &two), Some(Caught::NoTime { repeats: false }));
        assert_eq!(catch("Remind me every morning at 7 to take my pills.", &two), Some(Caught::NoTime { repeats: true }));
        assert_eq!(catch("Can you remind me to stretch later?", &two), Some(Caught::NoTime { repeats: false }));
        assert_eq!(catch("Remind me what we talked about yesterday.", &two), None, "a question about the past");
        assert_eq!(plan_at("Remind me about the meeting at 3.", &two), Some((15, 0, true)));
    }

    #[test]
    fn what_a_reminder_is_for() {
        assert_eq!(reminded_of("Will you remember to to to remind me to call Tunde?").as_deref(), Some("call tunde"));
        assert_eq!(reminded_of("What time am I supposed to remind me to call Tunde?").as_deref(), Some("call tunde"));
        assert_eq!(reminded_of("Can you remind me about the meeting?").as_deref(), Some("the meeting"));
        assert_eq!(reminded_of("Remind me to do it."), None, "too little to know which");
        assert_eq!(reminded_of("Do I have any pending reminders?"), None);
    }

    #[test]
    fn a_deadline_is_kept_as_one() {
        let caught = catch("I'll finish the deck by 5.", &at(13, 14, 0));
        assert!(matches!(caught, Some(Caught::Plan { by: true, asked: false, .. })), "{caught:?}");
    }

    #[test]
    fn reads_the_answer_to_a_plan_brought_up() {
        let six = at(13, 18, 0);
        assert_eq!(answer("Done!", &six), Answer::Done);
        assert_eq!(answer("No, I already did it.", &six), Answer::Done);
        assert_eq!(answer("Yeah, on my way.", &six), Answer::Done);
        assert_eq!(answer("Okay okay, going.", &six), Answer::Done);
        assert_eq!(answer("In 20 minutes.", &six), Answer::Later(at(13, 18, 20)));
        assert_eq!(answer("Give me ten minutes", &six), Answer::Later(at(13, 18, 10)));
        assert_eq!(answer("Not yet, after this episode.", &six), Answer::Later(at(13, 18, 20)));
        assert_eq!(answer("Maybe tomorrow.", &six), Answer::Later(at(14, 10, 0)));
        assert_eq!(answer("Nah.", &six), Answer::No);
        assert_eq!(answer("Not today, I'm too tired.", &six), Answer::No);
        assert_eq!(answer("Forget it.", &six), Answer::Drop);
        assert_eq!(answer("Stop reminding me about the gym.", &six), Answer::Drop);
        assert_eq!(answer("No worries.", &six), Answer::Done);
        assert_eq!(answer("I haven't done it.", &six), Answer::Other);
        assert_eq!(answer("Ugh. What's the weather like out there right now, is it raining?", &six), Answer::Other);
    }

    #[test]
    fn a_plan_just_set_can_be_moved_or_dropped() {
        let two = at(13, 14, 0);
        assert_eq!(correction("No, 7.", &two), Some(Correction::Move(at(13, 19, 0))));
        assert_eq!(correction("Make it half past seven.", &two), Some(Correction::Move(at(13, 19, 30))));
        assert_eq!(correction("At 8 actually.", &two), Some(Correction::Move(at(13, 20, 0))));
        assert_eq!(correction("Forget that.", &two), Some(Correction::Drop));
        assert_eq!(correction("No, don't.", &two), Some(Correction::Drop));
        assert_eq!(correction("And I'll call mum at 9.", &two), None, "a second plan");
        assert_eq!(correction("Remind me in one minute to stretch.", &two), None, "a new reminder");
        assert_eq!(correction("Thanks!", &two), None);
        assert_eq!(correction("Give me three ideas for dinner tonight.", &two), None, "an ask for something else");
    }

    #[test]
    fn a_table_clears_after_two_minutes() {
        let table = Table { plan: Some(1), said: "gym at 6".into(), since: 1_000 };
        assert!(table.still_on(1_000 + ON_THE_TABLE));
        assert!(!table.still_on(1_001 + ON_THE_TABLE));
    }

    #[test]
    fn a_plan_comes_up_on_time_and_late_ones_are_missed() {
        let due_at = 10_000;
        assert_eq!(due(due_at, due_at, 0, due_at - 1), Due::Waiting);
        assert_eq!(due(due_at, due_at, 0, due_at), Due::Raise);
        assert_eq!(due(due_at, due_at, 0, due_at + LATE), Due::Raise, "Fren was off for a while");
        assert_eq!(due(due_at, due_at, 0, due_at + LATE + 1), Due::Missed);
        assert_eq!(due(due_at + LATE * 2, due_at, 1, due_at + LATE * 2), Due::Raise, "a retry on time");
        assert_eq!(due(due_at + 900, due_at, 1, due_at + 900 + LATE + 1), Due::Missed, "a retry hours late");
    }

    #[test]
    fn tries_three_times_then_lets_it_go() {
        let now = 50_000;
        assert_eq!(try_again(1, now), Some(now + 15 * MINUTE));
        assert_eq!(try_again(2, now), Some(now + 45 * MINUTE));
        assert_eq!(try_again(3, now), None);
        assert_eq!(try_again(0, now), None);
    }

    #[test]
    fn raises_a_plan_only_into_a_quiet_room() {
        let quiet = Room { quiet: QUIET_BEFORE, ..Room::default() };
        assert!(may_raise(&quiet));
        assert!(!may_raise(&Room { quiet: QUIET_BEFORE - Duration::from_secs(1), ..quiet }));
        assert!(!may_raise(&Room { talking: true, ..quiet }));
        assert!(!may_raise(&Room { waiting: true, ..quiet }));
        assert!(!may_raise(&Room { meeting: true, ..quiet }));
    }
}
