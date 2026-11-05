//! Chatty mode: when Pebble speaks first and what it brings up. All of this is plain code, because the Mind can't be
//! left to choose: asked on its own, it said the same line five times running and never once stayed quiet.

use std::ops::Range;
use std::time::Duration;

use jiff::Zoned;
use jiff::civil::Date;

use crate::memory::when;
use crate::mind;
use crate::skills::Switch;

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

const MINUTE: i64 = 60;
const HOUR: i64 = 60 * MINUTE;
const DAY: i64 = 24 * HOUR;
// A line comes this long after anything was last said, at random so it doesn't feel like a clock.
const SOONEST: i64 = 20 * MINUTE;
const LATEST: i64 = 30 * MINUTE;
// The wait after one line nobody answered, then two, then three or more.
const UNANSWERED_WAITS: [i64; 3] = [30 * MINUTE, HOUR, 2 * HOUR];
// After a goodbye.
const HUSHED: i64 = HOUR;
const MOST_A_DAY: u32 = 12;
const WAKING_HOURS: Range<i8> = 8..21;
// Calling an empty room helps nobody.
const CALL_IF_HEARD_WITHIN: i64 = 2 * HOUR;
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
const TURN_OFF: &[&str] = &[
    "chatty mode off", "turn off chatty", "turn chatty off", "turn chatty mode off", "stop being chatty", "don't be chatty",
    "stop starting conversations",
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

/// When chatty mode is on: when Pebble may next speak first. Times are Unix seconds.
pub struct Chatty {
    next_at: i64,
    /// Lines in a row nobody answered.
    unanswered: usize,
    heard_at: i64,
    /// Lines so far, and the day they were on.
    said: Option<(Date, u32)>,
    /// Replaces every wait and the waking hours, for trying it out.
    every: Option<i64>,
}

impl Chatty {
    pub fn new(now: i64, roll: u32, every: Option<i64>) -> Self {
        let mut chatty = Self { next_at: 0, unanswered: 0, heard_at: now, said: None, every };
        chatty.next_at = now + chatty.wait(roll);
        chatty
    }

    fn wait(&self, roll: u32) -> i64 {
        match (self.every, self.unanswered) {
            (Some(every), _) => every,
            (None, 0) => SOONEST + i64::from(roll) % (LATEST - SOONEST + 1),
            (None, n) => UNANSWERED_WAITS[(n - 1).min(UNANSWERED_WAITS.len() - 1)],
        }
    }

    /// A voice, for Pebble or not. People are busy, so the next line moves back.
    pub fn heard(&mut self, now: i64, roll: u32) {
        self.heard_at = now;
        self.next_at = self.next_at.max(now + self.wait(roll));
    }

    /// Someone talked with Pebble.
    pub fn answered(&mut self, now: i64, roll: u32) {
        self.heard_at = now;
        self.unanswered = 0;
        self.next_at = now + self.wait(roll);
    }

    /// A line and any call went unanswered.
    pub fn no_answer(&mut self, now: i64, roll: u32) {
        self.unanswered += 1;
        self.next_at = now + self.wait(roll);
    }

    /// Nothing was worth saying, so it looks again later.
    pub fn nothing_to_say(&mut self, now: i64, roll: u32) {
        self.next_at = now + self.wait(roll);
    }

    /// After a goodbye it stays awake and starts nothing for a while.
    pub fn hush(&mut self, now: i64) {
        self.next_at = self.next_at.max(now + HUSHED);
    }

    pub fn may_speak(&self, now: &Zoned) -> bool {
        let said = self.said.filter(|(day, _)| *day == now.date()).map_or(0, |(_, lines)| lines);
        now.timestamp().as_second() >= self.next_at && self.waking(now) && said < MOST_A_DAY
    }

    pub fn may_call(&self, now: &Zoned) -> bool {
        self.waking(now) && now.timestamp().as_second() - self.heard_at <= CALL_IF_HEARD_WITHIN
    }

    fn waking(&self, now: &Zoned) -> bool {
        self.every.is_some() || WAKING_HOURS.contains(&now.hour())
    }

    /// It has just started a line.
    pub fn spoke(&mut self, now: &Zoned) {
        let lines = self.said.filter(|(day, _)| *day == now.date()).map_or(0, |(_, lines)| lines);
        self.said = Some((now.date(), lines + 1));
    }

    pub fn quiet_minutes(&self, now: i64) -> i64 {
        (now - self.heard_at) / MINUTE
    }
}

#[derive(Debug, PartialEq)]
pub enum Topic {
    /// The Mind puts it into words.
    Fact { id: i64, text: String },
    /// An index into QUESTIONS.
    Question(usize),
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
    let fresh = safe.iter().find(|fact| FRESH_FOR.contains(&(at - fact.2)) && days_off(&fact.1, today).is_none_or(|days| days < 0));
    if let Some(fact) = fresh {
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

fn words(text: &str) -> Vec<String> {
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

/// What the screen says about speech that wasn't for Pebble, heard `quiet` after it last spoke.
pub fn dropped(quiet: Duration, talked_over: bool) -> String {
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

/// Whether the words end a conversation. The Mind's sleep skill fires on these too, and they shouldn't end the mode.
pub fn is_goodbye(text: &str) -> bool {
    let plain = format!(" {} ", words(text).join(" "));
    GOODBYES.iter().any(|goodbye| plain.contains(&format!(" {goodbye} ")))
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

    fn lines_in_a_day(answer: bool) -> Vec<i64> {
        let start = at(2, 8, 0);
        let mut chatty = Chatty::new(secs(&start), 0, None);
        let mut lines = Vec::new();
        for minute in 0..24 * 60 {
            let now = &start + jiff::SignedDuration::from_mins(minute);
            if chatty.may_speak(&now) {
                chatty.spoke(&now);
                lines.push(minute);
                if answer {
                    chatty.answered(secs(&now), 0);
                } else {
                    chatty.no_answer(secs(&now), 0);
                }
            }
        }
        lines
    }

    #[test]
    fn a_silent_room_gets_fewer_lines() {
        // 20 minutes in, then 30 minutes, 1 hour, and every 2 hours from there, until the evening.
        assert_eq!(lines_in_a_day(false), [20, 50, 110, 230, 350, 470, 590, 710]);
    }

    #[test]
    fn answers_keep_it_talking_but_the_day_has_a_cap() {
        let lines = lines_in_a_day(true);
        assert_eq!(lines.len(), MOST_A_DAY as usize);
        assert!(lines.windows(2).all(|pair| pair[1] - pair[0] == 20));
    }

    #[test]
    fn nights_are_quiet_but_morning_comes_back() {
        let chatty = Chatty::new(secs(&at(2, 20, 0)), 0, None);
        assert!(!chatty.may_speak(&at(2, 21, 0)));
        assert!(!chatty.may_speak(&at(3, 7, 59)));
        assert!(chatty.may_speak(&at(3, 8, 0)));
    }

    #[test]
    fn voices_put_it_off() {
        let now = secs(&at(2, 10, 0));
        let mut chatty = Chatty::new(now, 0, None);
        chatty.heard(now + 15 * MINUTE, 0);
        assert!(!chatty.may_speak(&at(2, 10, 20)));
        assert!(chatty.may_speak(&at(2, 10, 35)));
    }

    #[test]
    fn a_voice_that_isnt_an_answer_keeps_the_longer_wait() {
        let now = secs(&at(2, 10, 0));
        let mut chatty = Chatty::new(now, 0, None);
        chatty.no_answer(now, 0);
        chatty.no_answer(now, 0);
        chatty.heard(now + MINUTE, 0);
        assert!(!chatty.may_speak(&at(2, 10, 45)));
        assert!(chatty.may_speak(&at(2, 11, 1)));
    }

    #[test]
    fn a_goodbye_hushes_it_for_an_hour() {
        let now = secs(&at(2, 10, 0));
        let mut chatty = Chatty::new(now, 0, None);
        chatty.hush(now);
        assert!(!chatty.may_speak(&at(2, 10, 59)));
        assert!(chatty.may_speak(&at(2, 11, 0)));
    }

    #[test]
    fn it_only_calls_a_room_with_someone_in_it() {
        let now = secs(&at(2, 10, 0));
        let chatty = Chatty::new(now, 0, None);
        assert!(chatty.may_call(&at(2, 12, 0)));
        assert!(!chatty.may_call(&at(2, 12, 1)));
        let night = Chatty::new(secs(&at(2, 21, 30)), 0, None);
        assert!(!night.may_call(&at(2, 21, 31)));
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
    fn fresh_means_neither_just_said_nor_stale() {
        let now = at(2, 10, 0);
        let just_said = [fact(1, "Grace is learning Python.", secs(&now) - HOUR)];
        let stale = [fact(1, "Grace is learning Python.", secs(&now) - 15 * DAY)];
        let lately = [fact(1, "Grace is learning Python.", secs(&now) - 2 * DAY)];
        assert!(matches!(pick(&just_said, &[], &now, 0), Some(Topic::Question(_))));
        assert!(matches!(pick(&stale, &[], &now, 0), Some(Topic::Question(_))));
        assert!(matches!(pick(&lately, &[], &now, 0), Some(Topic::Fact { .. })));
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
        assert!(dropped(secs(33), false).contains("33 s after Pebble last spoke"));
        assert!(dropped(secs(0), false).contains("while Pebble was talking"));
        assert!(dropped(secs(900), false).contains("long after"));
        assert!(dropped(secs(5), true).contains("talked over"));
        assert!(dropped(secs(33), false).ends_with("Say \"Pebble\" to talk to it."));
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
