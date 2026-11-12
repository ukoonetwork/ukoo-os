//! Chatty mode: when Pebble keeps a conversation going, what it brings up when the Mind has nothing more, and when the
//! mode ends. The when is plain code, because the Mind can't be left to choose: asked on its own, it said the same line
//! five times running and never once stayed quiet.

use std::ops::Range;
use std::time::Duration;

use jiff::Zoned;
use jiff::civil::Date;

use crate::memory::when;
use crate::mind;
use crate::mind::skills::Switch;
use crate::audio::speakers::Whose;

/// The setting that holds the name Pebble calls its owner by.
pub const OWNER_NAME: &str = "owner_name";
/// After a normal reply, speech that starts this soon is taken as meant for Pebble: as long as it listens when it
/// isn't chatty. At 15 s, someone stopping to think lost the conversation.
const REPLY_WINDOW: Duration = Duration::from_secs(30);
// People start answering a moment before Pebble finishes. Before that, they weren't answering it. The clip Whisper gets
// starts 0.8 s ahead of the words, so 1.5 s here left only 0.7 s.
const EARLY_ANSWER: Duration = Duration::from_secs(3);
// Past this, "312 s after" says no more than "long after".
const WORTH_COUNTING: Duration = Duration::from_secs(120);
/// How long a line waits for an answer before Pebble calls.
pub const ANSWER_WAIT: Duration = Duration::from_secs(10);
/// How long a call waits before Pebble lets it go.
pub const CALL_WAIT: Duration = Duration::from_secs(20);
/// Nothing is brought up twice in this many seconds.
pub const NOT_AGAIN: i64 = 30 * DAY;
/// Spoken as written, for when no fact is worth raising; the answers become new facts.
pub const QUESTIONS: [&str; 6] = [
    "What are you working on today?",
    "Anything you're looking forward to this week?",
    "What's something you'd like me to remember about you?",
    "Who do you spend most of your time with these days?",
    "What do you like doing when you're not working?",
    "What's been the best part of your day so far?",
];

const HOUR: i64 = 60 * 60;
const DAY: i64 = 24 * HOUR;
// The quiet after its line before Pebble keeps the conversation going, at random so it doesn't feel like a clock.
// After a question it leaves the room to answer that a beat does.
const SOONEST: Duration = Duration::from_secs(3);
const SOONEST_AFTER_ASKING: Duration = Duration::from_secs(8);
const LATEST: Duration = Duration::from_secs(20);
// A call at night could wake the house.
const WAKING_HOURS: Range<i8> = 8..21;
const DUE_WITHIN_DAYS: i64 = 3;
// Asked straight after it's said, a fact just sounds like an echo.
const FRESH_FOR: Range<i64> = 6 * HOUR..14 * DAY;
// It can't tell who's in the room, so these stay out of anything it says unprompted. A crude list: it will miss things.
const PRIVATE: &[&str] = &[
    "password", "passwords", "passcode", "pin", "secret", "secrets", "bank", "salary", "money", "debt", "debts", "loan",
    "loans", "rent", "doctor", "hospital", "clinic", "sick", "ill", "illness", "allergic", "allergy", "pregnant",
    "medicine", "medication", "surgery", "cancer", "diabetes", "therapy", "therapist", "divorce", "heartbreak", "breakup",
];
const GOODBYES: &[&str] = &[
    "bye", "goodbye", "good bye", "see you", "see ya", "good night", "goodnight", "that's all", "thats all", "that's it",
    "talk later", "talk to you later", "i'm done", "we're done",
];
// A hello and nothing else: anything more is something of their own to follow.
const HELLO: &[&str] = &[
    "hi", "hey", "hello", "hiya", "yo", "sup", "howdy", "good", "morning", "afternoon", "evening", "night", "day", "today",
    "weekend", "pebble", "you", "your", "there", "are", "was", "awake", "how", "how's", "hows", "it", "going", "doing",
    "what's", "whats", "up", "i'm", "im", "back", "again", "bro",
];
// The Mind missed "You talk too much, stop bringing things up" in every skill test, and in chatty mode it has to work.
const TURN_OFF: &[&str] = &[
    "chatty mode off", "turn off chatty", "turn chatty off", "turn chatty mode off", "stop being chatty", "don't be chatty",
    "stop starting conversations", "stop bringing things up", "you talk too much",
];
// "Keep me company" is for the friend prompt, which answers it warmly and forgets the skill.
const TURN_ON: &[&str] = &[
    "be chatty", "chatty mode on", "turn on chatty", "turn chatty on", "turn chatty mode on", "do some chatty mode", "keep me company",
];
// Words that lose their capital once a name goes in front of them.
const OPENERS: &[&str] = &[
    "Did", "Do", "Does", "Have", "Has", "Hey", "How", "Is", "Are", "Was", "Were", "What", "What's", "When", "Where",
    "Who", "Why", "Any", "Anything", "Can", "Could", "Will", "Would",
];

/// Chatty mode, while it's on: after each quiet spell Pebble keeps the conversation going, and when nobody answers, the
/// mode ends.
pub struct Chatty {
    /// Replaces the random wait and the night, for trying it out.
    every: Option<Duration>,
}

impl Chatty {
    pub fn new(every: Option<Duration>) -> Self {
        Self { every }
    }

    /// How long the quiet after Pebble's line lasts before it keeps the conversation going; `asked` if it was a question.
    pub fn wait(&self, asked: bool, roll: u32) -> Duration {
        if let Some(every) = self.every {
            return every;
        }
        let soonest = if asked { SOONEST_AFTER_ASKING } else { SOONEST };
        let span = (LATEST - soonest).as_millis() as u32 + 1;
        soonest + Duration::from_millis(u64::from(roll % span))
    }

    /// Whether a line nobody answered gets called out, louder and by name, before the mode ends.
    pub fn may_call(&self, now: &Zoned) -> bool {
        self.every.is_some() || WAKING_HOURS.contains(&now.hour())
    }
}

#[derive(Debug, PartialEq)]
pub enum Topic {
    /// The Mind puts it into words.
    Fact { id: i64, text: String },
    /// An index into QUESTIONS.
    Question(usize),
}

impl Topic {
    /// What it's about, as kept.
    pub fn text(&self) -> &str {
        match self {
            Topic::Fact { text, .. } => text,
            Topic::Question(i) => QUESTIONS[*i],
        }
    }
}

/// The setting that holds when one of QUESTIONS was last asked.
pub fn asked_setting(question: usize) -> String {
    format!("question_{question}_asked")
}

/// What to bring up, if anything: a fact due soon, then one learned lately, then a question. `facts` are (id, text,
/// when learned), newest first, without the ones raised lately; `asked` is when each question last went out.
pub fn pick(facts: &[(i64, String, i64)], asked: &[Option<i64>], now: &Zoned, roll: u32) -> Option<Topic> {
    let (at, today) = (now.timestamp().as_second(), now.date());
    let safe: Vec<&(i64, String, i64)> = facts.iter().filter(|(_, text, _)| !private(text)).collect();
    let topic = |fact: &(i64, String, i64)| Topic::Fact { id: fact.0, text: fact.1.clone() };

    let due = safe
        .iter()
        .filter_map(|fact| days_off(&fact.1, today).filter(|days| (0..=DUE_WITHIN_DAYS).contains(days)).map(|days| (days, *fact)))
        .min_by_key(|(days, _)| *days);
    if let Some((_, fact)) = due {
        return Some(topic(fact));
    }
    // A date still to come waits for its day: raised early, the Mind asks as if it had passed.
    let waits = |fact: &(i64, String, i64)| days_off(&fact.1, today).is_some_and(|days| days >= 0);
    let fresh = safe.iter().find(|fact| FRESH_FOR.contains(&(at - fact.2)) && !waits(fact));
    // Past its fortnight a fact is still about them, which beats the same six questions.
    let older = || safe.iter().find(|fact| at - fact.2 >= FRESH_FOR.end && !waits(fact));
    if let Some(fact) = fresh.or_else(older) {
        return Some(topic(fact));
    }
    let free: Vec<usize> = (0..QUESTIONS.len())
        .filter(|&i| asked.get(i).copied().flatten().is_none_or(|last| at - last >= NOT_AGAIN))
        .collect();
    (!free.is_empty()).then(|| Topic::Question(free[roll as usize % free.len()]))
}

/// How many days off a fact's next date is, if it has one: negative once it has gone.
fn days_off(text: &str, today: Date) -> Option<i64> {
    match when::repeats_on(text) {
        // A weekly thing is due on its day, and days away the rest of the week: never early.
        Some(weekday) if weekday == today.weekday() => Some(0),
        Some(_) => Some(DUE_WITHIN_DAYS + 1),
        None => when::days_away(text, today),
    }
}

pub(crate) fn words(text: &str) -> Vec<String> {
    text.to_lowercase()
        .replace('\u{2019}', "'")
        .split(|c: char| !(c.is_alphanumeric() || c == '\''))
        .filter(|word| !word.is_empty())
        .map(str::to_string)
        .collect()
}

pub(crate) fn private(text: &str) -> bool {
    words(text).iter().any(|word| PRIVATE.contains(&word.as_str()))
}

// Whole requests to say it again, as words. A question about what it meant ("What do you mean?") goes to the Mind.
const REPEATS: &[&str] = &[
    "what", "huh", "sorry", "pardon", "pardon me", "come again", "what was that", "what did you say", "what did you just say",
    "what'd you say", "say that again", "say it again", "repeat", "repeat that", "repeat yourself", "can you repeat that",
    "could you repeat that", "can you say that again", "could you say that again", "i didn't hear you", "i didn't hear that",
    "i didn't catch that", "i didn't get that", "one more time",
];
// Words around such a request that don't change it: "Sorry, Pebble, what?"
const BESIDE_A_REPEAT: &[&str] = &["pebble", "sorry", "please", "um", "uh", "hey", "oh", "ok", "okay", "wait"];

/// Whether the words, all of them, ask Pebble to say again what it just said.
pub fn asks_to_repeat(text: &str) -> bool {
    let all = words(text);
    let core: Vec<&str> = all.iter().map(String::as_str).filter(|word| !BESIDE_A_REPEAT.contains(word)).collect();
    REPEATS.contains(&all.join(" ").as_str()) || (!core.is_empty() && REPEATS.contains(&core.join(" ").as_str()))
}

/// Whether the words call Pebble by name. "A pebble hit the windscreen" doesn't.
pub fn names_pebble(text: &str) -> bool {
    let (words, name) = (words(text), mind::NAME.to_lowercase());
    words.iter().enumerate().any(|(i, word)| {
        *word == name && !(i > 0 && matches!(words[i - 1].as_str(), "a" | "the" | "this" | "that" | "one" | "some"))
    })
}

/// Whether speech that began `began` ago and ended `ended` ago can be a reply to what Pebble finished saying `quiet` ago:
/// it was still going when Pebble finished, it started not long before that, and it started soon enough after. Words
/// said while the Mind was still writing are still waiting here when it's done.
pub fn is_a_reply(began: Duration, ended: Duration, quiet: Duration) -> bool {
    ended <= quiet && began <= quiet + EARLY_ANSWER && quiet.saturating_sub(began) <= REPLY_WINDOW
}

/// A piece of speech heard while Pebble is awake, as the rules for what it answers see it.
pub struct Piece {
    /// How long ago it began and ended.
    pub began: Duration,
    pub ended: Duration,
    /// Said over Pebble, and it gave way.
    pub over: bool,
    /// It names Pebble, or it's the first voice heard after someone called it.
    pub calls_it: bool,
    /// Pebble's own voice, heard back.
    pub own_voice: bool,
    pub whose: Whose,
}

/// Where the conversation stands when a piece is heard.
#[derive(Clone, Copy)]
pub struct Floor {
    /// Everything said counts: awake, not chatty, and not quiet for long.
    pub open: bool,
    /// A line of Pebble's is waiting for an answer.
    pub awaited: bool,
    /// Someone talked over Pebble's last line, and not to it.
    pub talked_over: bool,
    /// How long Pebble has been quiet.
    pub quiet: Duration,
}

/// Whether Pebble takes `piece` as a turn. Its name always counts; a voice it doesn't know never counts otherwise.
pub fn for_pebble(piece: &Piece, floor: &Floor) -> bool {
    let reply = || floor.awaited || piece.over || (!floor.talked_over && is_a_reply(piece.began, piece.ended, floor.quiet));
    (!piece.own_voice && piece.calls_it) || (piece.whose != Whose::Stranger && (floor.open || (!piece.own_voice && reply())))
}

/// What the screen says about speech that wasn't for Pebble, heard `quiet` after it last spoke.
pub fn dropped(quiet: Duration, talked_over: bool, stranger: bool) -> String {
    if stranger {
        return "Heard a voice it doesn't know: dropped. Say \"Pebble\" to talk to it.".to_string();
    }
    let when = if talked_over {
        "after someone talked over Pebble".to_string()
    } else if quiet.is_zero() {
        "while Pebble was talking".to_string()
    } else if quiet > WORTH_COUNTING {
        "long after Pebble last spoke".to_string()
    } else {
        format!("{} s after Pebble last spoke", quiet.as_secs())
    };
    format!("Heard someone {when}: dropped. Say \"Pebble\" to talk to it.")
}

/// What the words ask of chatty mode, if anything. The Mind has the skill for all the other ways of saying it, but with
/// a memory of being asked before, it only agreed and left `do` empty.
pub fn asked_for(text: &str) -> Option<Switch> {
    let plain = format!(" {} ", words(text).join(" ")).replace(" chatting mode ", " chatty mode ");
    let says = |phrases: &[&str]| phrases.iter().any(|phrase| plain.contains(&format!(" {phrase} ")));
    if says(TURN_OFF) {
        Some(Switch::Off)
    } else if says(TURN_ON) {
        Some(Switch::On)
    } else {
        None
    }
}

/// Whether the words are about chatting at all, so the Mind's choice to turn the mode on can stand.
pub fn about_chatting(text: &str) -> bool {
    words(text).iter().any(|word| {
        word.starts_with("chat") || word.starts_with("talk") || matches!(word.as_str(), "company" | "conversation" | "conversations")
    })
}

/// Whether the words try to stop Pebble talking. These count from anyone, name or no name.
pub fn says_stop(text: &str) -> bool {
    let words = words(text);
    words.len() <= 4 && words.iter().any(|word| matches!(word.as_str(), "stop" | "wait" | "quiet" | "enough" | "hush" | "shut"))
}

/// Whether the words end a conversation, and with it chatty mode.
pub fn is_goodbye(text: &str) -> bool {
    let plain = format!(" {} ", words(text).join(" "));
    GOODBYES.iter().any(|goodbye| plain.contains(&format!(" {goodbye} ")))
}

/// Whether a reply is asked to end on one specific question, the way the reference speaker keeps a call going: in chatty mode unless
/// Pebble's last two lines both did, since a question every time is an interview; outside it, only after a line of
/// theirs that isn't a question, when Pebble's last one wasn't either.
pub fn asks_back(chatty: bool, asked_in_a_row: usize, said: &str) -> bool {
    !is_goodbye(said) && if chatty { asked_in_a_row < 2 } else { asked_in_a_row == 0 && !said.trim_end().ends_with('?') }
}

/// Whether the words are only a hello, leaving the start of the conversation to Pebble.
pub fn is_hello(text: &str) -> bool {
    let words = words(text);
    words.iter().all(|word| HELLO.contains(&word.as_str())) && words.iter().any(|word| word != "pebble")
}

/// The line again, called out to its owner by name when Pebble knows it.
pub fn call_out(name: Option<&str>, line: &str) -> String {
    let Some(name) = name.filter(|name| !name.trim().is_empty()) else {
        return line.to_string();
    };
    let first = line.split([' ', ',']).next().unwrap_or("");
    if !OPENERS.contains(&first) {
        return format!("{name}, {line}");
    }
    let mut chars = line.chars();
    let lower: String = chars.next().into_iter().flat_map(char::to_lowercase).chain(chars).collect();
    format!("{name}, {lower}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::civil::date;
    use jiff::tz::TimeZone;

    // A Monday.
    fn at(day: i8, hour: i8, minute: i8) -> Zoned {
        date(2026, 11, day).at(hour, minute, 0, 0).to_zoned(TimeZone::UTC).unwrap()
    }

    fn secs(zoned: &Zoned) -> i64 {
        zoned.timestamp().as_second()
    }

    fn fact(id: i64, text: &str, learned: i64) -> (i64, String, i64) {
        (id, text.to_string(), learned)
    }

    #[test]
    fn keeps_going_after_3_to_20_s_of_quiet() {
        let chatty = Chatty::new(None);
        let rolls = || (0..2000u32).map(|roll| roll * 7919);
        assert!(rolls().all(|roll| (SOONEST..=LATEST).contains(&chatty.wait(false, roll))));
        assert_eq!(chatty.wait(false, 0), SOONEST);
        assert_eq!(chatty.wait(false, 17_000), LATEST);
        assert!(rolls().all(|roll| (SOONEST_AFTER_ASKING..=LATEST).contains(&chatty.wait(true, roll))));
        assert_eq!(Chatty::new(Some(Duration::from_secs(5))).wait(true, 123), Duration::from_secs(5));
    }

    #[test]
    fn calls_out_only_by_day() {
        let chatty = Chatty::new(None);
        assert!(chatty.may_call(&at(2, 8, 0)));
        assert!(chatty.may_call(&at(2, 20, 59)));
        assert!(!chatty.may_call(&at(2, 21, 0)));
        assert!(!chatty.may_call(&at(3, 7, 59)));
        assert!(Chatty::new(Some(Duration::from_secs(5))).may_call(&at(2, 23, 0)));
    }

    #[test]
    fn asks_back_in_chatty_mode_and_now_and_then_outside_it() {
        assert!(asks_back(true, 0, "I'm building a drone."));
        assert!(asks_back(true, 1, "What do you think of drones?"));
        assert!(!asks_back(true, 2, "I'm building a drone."));
        assert!(!asks_back(true, 0, "Okay, bye!"));
        assert!(asks_back(false, 0, "I'm building a drone."));
        assert!(!asks_back(false, 1, "I'm building a drone."));
        assert!(!asks_back(false, 0, "What do you think of drones?"));
    }

    #[test]
    fn dates_coming_up_go_first() {
        let now = at(2, 10, 0);
        let long_ago = secs(&now) - 20 * DAY;
        let facts = [
            fact(1, "Grace is learning Python.", secs(&now) - DAY),
            fact(2, "Peter's birthday is on 4 November.", long_ago),
            fact(3, "The demo is on 3 November.", long_ago),
        ];
        assert_eq!(pick(&facts, &[], &now, 0), Some(Topic::Fact { id: 3, text: facts[2].1.clone() }));
    }

    #[test]
    fn a_date_far_off_waits_for_its_day() {
        let now = at(2, 10, 0);
        let learned = secs(&now) - DAY;
        // The Mind asked "Did you order the desk unit parts by 20 November?" on 2 November.
        let facts = [fact(1, "The desk unit parts must be ordered by 20 November.", learned)];
        assert!(matches!(pick(&facts, &[], &now, 0), Some(Topic::Question(_))));
        let then = at(18, 10, 0);
        assert!(matches!(pick(&facts, &[], &then, 0), Some(Topic::Fact { .. })));
    }

    #[test]
    fn a_fact_just_said_waits_and_fresh_ones_go_before_older() {
        let now = at(2, 10, 0);
        let just_said = [fact(1, "Grace is learning Python.", secs(&now) - HOUR)];
        assert!(matches!(pick(&just_said, &[], &now, 0), Some(Topic::Question(_))));
        let lately = fact(2, "Baraka is back from Mombasa.", secs(&now) - 2 * DAY);
        let stale = fact(1, "Grace is learning Python.", secs(&now) - 15 * DAY);
        assert_eq!(pick(&[stale.clone()], &[], &now, 0), Some(Topic::Fact { id: 1, text: stale.1.clone() }));
        assert_eq!(pick(&[stale, lately.clone()], &[], &now, 0), Some(Topic::Fact { id: 2, text: lately.1 }));
    }

    #[test]
    fn a_weekly_thing_waits_for_its_weekday() {
        let learned = secs(&at(2, 10, 0)) - DAY;
        // On 2 November the Mind reminded someone of this on a Monday.
        let facts = [fact(1, "Someone asked to be reminded every Friday to charge the drone batteries.", learned)];
        assert!(matches!(pick(&facts, &[], &at(2, 10, 0), 0), Some(Topic::Question(_))));
        assert!(matches!(pick(&facts, &[], &at(6, 10, 0), 0), Some(Topic::Fact { .. })));
    }

    #[test]
    fn private_facts_stay_unsaid() {
        let now = at(2, 10, 0);
        let learned = secs(&now) - DAY;
        for text in ["The Wi-Fi password is on the fridge.", "Kamau is allergic to peanuts.", "Rent is due on 3 November."] {
            assert!(matches!(pick(&[fact(1, text, learned)], &[], &now, 0), Some(Topic::Question(_))), "{text}");
        }
    }

    #[test]
    fn questions_rest_then_it_stays_quiet() {
        let now = at(2, 10, 0);
        let just = Some(secs(&now) - DAY);
        let mut asked = vec![just; QUESTIONS.len()];
        assert_eq!(pick(&[], &asked, &now, 0), None);
        asked[2] = Some(secs(&now) - NOT_AGAIN);
        assert_eq!(pick(&[], &asked, &now, 5), Some(Topic::Question(2)));
    }

    #[test]
    fn hears_its_name_and_goodbyes() {
        assert!(names_pebble("Pebble, what time is it?"));
        assert!(names_pebble("What's the weather like, pebble?"));
        assert!(!names_pebble("A pebble hit the windscreen on the highway."));
        assert!(!names_pebble("We need more pebbles for the garden."));
        assert!(!names_pebble("The people next door are loud tonight."));

        assert!(says_stop("Stop!"));
        assert!(says_stop("Hold on, wait."));
        assert!(!says_stop("Wait until you see what the stop signs on the highway say."));

        assert!(is_goodbye("Okay, bye Pebble."));
        assert!(is_goodbye("Thanks, that's all for now."));
        assert!(is_goodbye("Talk to you later."));
        assert!(!is_goodbye("Be quiet, I'm on a call."));
        assert!(!is_goodbye("Go away."));
    }

    #[test]
    fn a_hello_is_nothing_of_their_own() {
        for hello in ["Hi Pebble.", "Hey, good morning!", "Pebble, you there?", "How are you?", "What's up, bro?", "I'm back.", "Good evening Pebble, how's it going?"] {
            assert!(is_hello(hello), "{hello}");
        }
        for theirs in ["What's the capital of Ethiopia?", "Hi Pebble, what did we talk about yesterday?", "I just got back from the gym.", "Pebble.", "Hey, show me a map of Nairobi.", ""] {
            assert!(!is_hello(theirs), "{theirs}");
        }
    }

    #[test]
    fn a_reply_comes_after_what_it_answers() {
        let secs = Duration::from_secs_f32;
        assert!(is_a_reply(secs(2.0), secs(0.4), secs(5.0)), "3 s after Pebble finished");
        assert!(is_a_reply(secs(3.0), secs(0.4), secs(2.0)), "starting just before it finished");
        assert!(is_a_reply(secs(4.5), secs(0.4), secs(2.0)), "a quick answer: the clip starts 0.8 s early");
        assert!(!is_a_reply(secs(6.0), secs(0.4), secs(2.0)), "well before it finished: the room, not an answer");
        assert!(!is_a_reply(secs(2.0), secs(0.4), secs(0.0)), "during the reply it's still speaking");
        assert!(!is_a_reply(secs(4.0), secs(3.0), secs(2.0)), "over before it finished");
        assert!(is_a_reply(secs(2.0), secs(0.4), secs(25.0)), "23 s after: someone stopped to think");
        assert!(!is_a_reply(secs(2.0), secs(0.4), secs(33.0)), "31 s after it finished");
    }

    #[test]
    fn says_why_it_dropped_something() {
        let secs = Duration::from_secs;
        assert!(dropped(secs(33), false, false).contains("33 s after Pebble last spoke"));
        assert!(dropped(secs(0), false, false).contains("while Pebble was talking"));
        assert!(dropped(secs(900), false, false).contains("long after"));
        assert!(dropped(secs(5), true, false).contains("talked over"));
        assert!(dropped(secs(5), false, true).contains("a voice it doesn't know"));
        assert!(dropped(secs(33), false, false).ends_with("Say \"Pebble\" to talk to it."));
    }

    #[test]
    fn knows_when_it_is_asked_to_say_it_again() {
        for asked in ["What?", "What did you say?", "Sorry, what?", "Sorry?", "Pebble, can you repeat that please?", "Come again?", "Say that again.", "I didn't catch that.", "Huh?", "What was that, Pebble?"] {
            assert!(asks_to_repeat(asked), "{asked}");
        }
        for not in ["What do you mean?", "What? No way.", "What should I eat?", "Pebble.", "Sorry I'm late.", "Say something.", "Repeat after me: I am a robot."] {
            assert!(!asks_to_repeat(not), "{not}");
        }
    }

    #[test]
    fn takes_turns_from_voices_it_knows() {
        let secs = Duration::from_secs_f32;
        let piece = |whose| Piece { began: secs(3.0), ended: secs(0.5), over: false, calls_it: false, own_voice: false, whose };
        let open = Floor { open: true, awaited: false, talked_over: false, quiet: secs(5.0) };
        assert!(for_pebble(&piece(Whose::Known), &open));
        assert!(for_pebble(&piece(Whose::Unsure), &open), "too short to tell: as before the voice check");
        assert!(!for_pebble(&piece(Whose::Stranger), &open), "a voice it doesn't know, mid-conversation");
        // 9 Nov: a YouTube video began 17 s after Pebble's line and went on for 22 s.
        let video = Piece { began: secs(22.0), ..piece(Whose::Stranger) };
        assert!(!for_pebble(&video, &Floor { quiet: secs(39.0), ..open }));
        assert!(for_pebble(&Piece { calls_it: true, ..piece(Whose::Stranger) }, &open), "its name always counts");
        let room = Floor { open: false, ..open };
        assert!(!for_pebble(&Piece { calls_it: true, own_voice: true, ..piece(Whose::Unsure) }, &room), "its own voice saying its name");
        assert!(for_pebble(&piece(Whose::Known), &room), "a reply 2 s after its line");
        assert!(!for_pebble(&piece(Whose::Stranger), &room));
        assert!(!for_pebble(&piece(Whose::Known), &Floor { quiet: secs(40.0), ..room }), "long after its line it needs its name");
        assert!(for_pebble(&piece(Whose::Known), &Floor { awaited: true, ..room }));
        assert!(!for_pebble(&piece(Whose::Stranger), &Floor { awaited: true, ..room }), "a TV can't answer a line of Pebble's");
    }

    #[test]
    fn hears_being_asked_to_be_chatty() {
        assert_eq!(asked_for("Be chatty today."), Some(Switch::On));
        assert_eq!(asked_for("Pebble, turn on chatty mode."), Some(Switch::On));
        assert_eq!(asked_for("Don't be chatty."), Some(Switch::Off));
        assert_eq!(asked_for("Turn chatty mode off."), Some(Switch::Off));
        assert_eq!(asked_for("What's chatty mode?"), None);
        assert_eq!(asked_for("We're fine, can you do some chatting mode?"), Some(Switch::On));
        assert_eq!(asked_for("Talk to me more, keep me company."), Some(Switch::On));
        assert_eq!(asked_for("Turn off chatting mode."), Some(Switch::Off));
        assert_eq!(asked_for("You talk too much, stop bringing things up."), Some(Switch::Off));
        assert_eq!(asked_for("Honestly, you talk too much."), Some(Switch::Off));
        assert_eq!(asked_for("What's chatting mode?"), None);
    }

    #[test]
    fn knows_when_words_are_about_chatting() {
        for words in ["Can you be chatting?", "Talk to me more, keep me company.", "Let's have a conversation."] {
            assert!(about_chatting(words), "{words}");
        }
        for words in ["hi", "What's good?", "I'm tired."] {
            assert!(!about_chatting(words), "{words}");
        }
    }

    #[test]
    fn calls_people_by_name() {
        assert_eq!(call_out(Some("Sam"), "Did the lighting work out?"), "Sam, did the lighting work out?");
        assert_eq!(call_out(Some("Sam"), "Hey, did you hear Achieng won?"), "Sam, hey, did you hear Achieng won?");
        assert_eq!(call_out(Some("Sam"), "Peter's cake is sorted, right?"), "Sam, Peter's cake is sorted, right?");
        assert_eq!(call_out(None, "Did the lighting work out?"), "Did the lighting work out?");
        assert_eq!(call_out(Some(" "), "Did the lighting work out?"), "Did the lighting work out?");
    }
}
