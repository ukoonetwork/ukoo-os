//! Phone numbers nobody gave: Once, the 4B gave "Tunde's number is 0712 345 678", made up, for a
//! friend someone was about to call. A number like one goes out only if the Mind was given it. While a plan is being made, so
//! does a time of day: the 4B set a coach's whole week "at 10 am", a time nobody had said (holds_up_in_talk, 1 Dec).
//! And a time of day given as the time now is the clock's: told it would remind them "in 10 minutes, at 3:21 am", UFren
//! 0.3 added "It's 3:21 am now." (3 Dec).

use std::ops::Range;

use jiff::Zoned;

use crate::Message;
use crate::contract::clock;
use crate::manners::sentence_end;

/// What's said in place of the rest of a sentence whose start had gone out before its number came.
pub const GUESSING: &str = "… no, I'd be guessing that number. ";
/// What's said when a made-up number was all there was.
pub const NOT_GIVEN: &str = "I don't have that number.";
/// What's said in place of the rest of a sentence whose start had gone out before its made-up time came.
pub const GUESSING_THE_TIME: &str = "… no, I'd be guessing the time. ";
/// What's said when a made-up time was all there was.
pub const WHAT_TIME: &str = "What time works for you?";

/// The phone-like numbers in `text`, as digits only: one word of 7 digits or more ("0712345678", "555-1234"), or
/// groups of 2 to 4 digits in a row, 9 or more in all ("0712 345 678", "+254 712 345 678"). A year, a time or a price
/// isn't one: "1876", "12:16", "10,000".
pub fn phone_numbers(text: &str) -> Vec<String> {
    let (mut found, mut run, mut groups) = (Vec::new(), String::new(), 0);
    let close = |run: &mut String, groups: &mut usize, found: &mut Vec<String>| {
        if *groups >= 2 && run.len() >= 9 {
            found.push(std::mem::take(run));
        }
        run.clear();
        *groups = 0;
    };
    for word in text.split_whitespace() {
        let word = word.trim_matches(|c: char| matches!(c, '.' | ',' | '!' | '?' | ';' | ':' | '"' | '\'' | '…' | '“' | '”'));
        let numeric =
            word.chars().any(|c| c.is_ascii_digit()) && word.chars().all(|c| c.is_ascii_digit() || matches!(c, '-' | '(' | ')' | '+'));
        if !numeric {
            close(&mut run, &mut groups, &mut found);
            continue;
        }
        let digits: String = word.chars().filter(char::is_ascii_digit).collect();
        if digits.len() >= 2 || word.starts_with('+') {
            run.push_str(&digits);
            groups += 1;
            // A long one alone is a number already: "0712345678", "555-1234".
            if digits.len() >= 7 && groups == 1 {
                found.push(std::mem::take(&mut run));
                groups = 0;
            }
        } else {
            close(&mut run, &mut groups, &mut found);
        }
    }
    close(&mut run, &mut groups, &mut found);
    found
}

/// The times of day in `text`, as (hour on a 12-hour clock, minute): "10 am", "10am", "10:30", "3.15 pm". A bare number
/// ("at 10") isn't one, nor are digits written as a word, which can't wait for their sentence (`NoMadeUpNumber`).
pub fn clock_times(text: &str) -> Vec<(u32, u32)> {
    let words: Vec<String> =
        text.split_whitespace().map(|word| word.trim_matches(|c: char| ",.;!?\"'()".contains(c)).to_lowercase()).collect();
    let meridiem = |word: &str| matches!(word, "am" | "pm" | "a.m" | "p.m" | "a.m." | "p.m.");
    let mut found = Vec::new();
    for (at, word) in words.iter().enumerate() {
        let (digits, suffix) = word.split_at(word.find(|c: char| !c.is_ascii_digit() && c != ':' && c != '.').unwrap_or(word.len()));
        let (hour, minute) = match digits.split_once([':', '.']) {
            Some((hour, minute)) if minute.len() == 2 => (hour.parse::<u32>().ok(), minute.parse::<u32>().ok()),
            _ => (digits.parse::<u32>().ok(), Some(0)),
        };
        let (Some(hour), Some(minute)) = (hour, minute) else { continue };
        let marked = meridiem(suffix) || words.get(at + 1).is_some_and(|next| meridiem(next));
        let colon = digits.contains([':', '.']) && digits.len() > 2;
        if (marked || colon) && (1..=24).contains(&hour) && minute < 60 {
            found.push((hour % 12, minute));
        }
    }
    found
}

// Words between "it's" and a time that still give it as the time now: "It's now 3:21", "It's just gone 3 pm".
const NOW_WORDS: &[&str] = &["now", "currently", "already", "just", "about", "around", "almost", "nearly", "exactly"];
// Words after a time that make it another place's or day's: "It's 3 pm in Lagos", "It's 9 am tomorrow".
const NOT_HERE_NOW: &[&str] = &["in", "there", "over", "where", "tomorrow", "tonight", "on", "then"];
// Minutes a time given as now may be off: the reply is written a little after its turn began.
const NOW_WITHIN: u32 = 2;

/// A time of day as a reply says it: its minute of the day, and whether it said which half of the day (am, pm or past
/// 12), or is on a 12-hour clock.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Said {
    minute: u32,
    whole_day: bool,
}

impl Said {
    /// How many minutes it is from `now`'s minute of the day, either way round the clock it reads on.
    fn off_from(self, now: u32) -> u32 {
        let (said, now, day) = if self.whole_day { (self.minute, now, 1440) } else { (self.minute % 720, now % 720, 720) };
        let apart = said.abs_diff(now);
        apart.min(day - apart)
    }
}

/// The time of day a sentence gives as the time now, and where it is in `sentence`: "It's 3:21 am now.", "It's now
/// 3:21.", "The time is 3:21 pm.". Not a time somewhere else or on another day: "It's 3 pm in Lagos.", "It's 9 am
/// tomorrow.".
pub fn said_as_now(sentence: &str) -> Option<(Range<usize>, Said)> {
    let tokens: Vec<(usize, &str)> =
        sentence.split_whitespace().map(|token| (token.as_ptr() as usize - sentence.as_ptr() as usize, token)).collect();
    let words: Vec<String> = tokens
        .iter()
        .map(|(_, token)| token.trim_matches(|c: char| ",.;:!?\"'()“”‘’".contains(c)).to_lowercase().replace('\u{2019}', "'"))
        .collect();
    let word = |at: usize| words.get(at).map_or("", String::as_str);
    (0..words.len()).find_map(|at| {
        let mut next = match (word(at), word(at + 1)) {
            ("it's" | "time's", _) => at + 1,
            ("it" | "time", "is") => at + 2,
            _ => return None,
        };
        if NOW_WORDS.contains(&word(next)) {
            next += 1;
        }
        let (said, used) = time_at(&words, next)?;
        let after = if word(next + used) == "now" { next + used + 1 } else { next + used };
        if NOT_HERE_NOW.contains(&word(after)) {
            return None;
        }
        let (first, last) = (tokens[next], tokens[next + used - 1]);
        let start = first.0 + first.1.len() - first.1.trim_start_matches(|c: char| !c.is_ascii_digit()).len();
        let end = last.0 + last.1.trim_end_matches(|c: char| ",.;:!?\"')”’".contains(c)).len();
        Some((start..end, said))
    })
}

/// The time of day at `words[at]`, and how many words it takes: "3:21", "3 pm", "3pm", "15:21".
fn time_at(words: &[String], at: usize) -> Option<(Said, usize)> {
    let word = words.get(at)?;
    let meridiem = |word: &str| match word {
        "am" | "a.m" | "a.m." => Some(false),
        "pm" | "p.m" | "p.m." => Some(true),
        _ => None,
    };
    let (digits, suffix) = word.split_at(word.find(|c: char| !c.is_ascii_digit() && c != ':' && c != '.').unwrap_or(word.len()));
    let (hour, minute) = match digits.split_once([':', '.']) {
        Some((hour, minute)) if minute.len() == 2 => (hour.parse::<u32>().ok()?, minute.parse::<u32>().ok()?),
        None => (digits.parse::<u32>().ok()?, 0),
        _ => return None,
    };
    let (pm, used) = match (meridiem(suffix), words.get(at + 1).and_then(|next| meridiem(next))) {
        (Some(pm), _) => (Some(pm), 1),
        (None, Some(pm)) if suffix.is_empty() => (Some(pm), 2),
        _ => (None, 1),
    };
    let colon = digits.contains([':', '.']);
    if !(pm.is_some() || colon) || hour > 23 || minute > 59 || (pm.is_some() && !(1..=12).contains(&hour)) {
        return None;
    }
    let said = match pm {
        Some(pm) => Said { minute: (hour % 12 + if pm { 12 } else { 0 }) * 60 + minute, whole_day: true },
        None => Said { minute: hour * 60 + minute, whole_day: hour == 0 || hour > 12 },
    };
    Some((said, used))
}

/// The numbers the Mind was given, in the system prompt, their words and the notes; never in Fren's own lines.
#[derive(Debug, Clone, Default)]
pub struct Given(Vec<String>, Vec<(u32, u32)>);

impl Given {
    pub fn from(messages: &[Message]) -> Self {
        let theirs = || messages.iter().filter(|m| m.role != "assistant");
        Self(theirs().flat_map(|m| phone_numbers(&m.content)).collect(), theirs().flat_map(|m| clock_times(&m.content)).collect())
    }

    /// The same number, or the same past a country code: "+254 712 345 678" for "0712 345 678".
    fn has(&self, number: &str) -> bool {
        let tail = |digits: &str| digits[digits.len().saturating_sub(9)..].to_string();
        self.0.iter().any(|given| given == number || tail(given) == tail(number))
    }
}

/// Whether `line` has a phone number the Mind wasn't given.
pub fn makes_up(line: &str, given: &Given) -> bool {
    phone_numbers(line).iter().any(|number| !given.has(number))
}

/// Whether `line` has a time of day the Mind wasn't given.
pub fn makes_up_a_time(line: &str, given: &Given) -> bool {
    clock_times(line).iter().any(|time| !given.1.contains(time))
}

/// Leaves out a made-up phone number as a reply streams: a sentence goes out as it's written until a digit comes, then
/// waits until it's whole. One that makes a number up goes no further, and if its start had gone out, it ends with
/// GUESSING.
pub struct NoMadeUpNumber {
    given: Given,
    /// Whether a time of day is held to what was given too: only while a plan is being made.
    times: bool,
    sentence: String,
    /// How much of `sentence` has gone out.
    sent: usize,
    /// The time now, as a minute of the day and as it's said, when a time given as now is held to it.
    now: Option<(u32, String)>,
    pub changed: bool,
    /// Whether what was left out was a time, so what's said instead asks for one.
    pub was_a_time: bool,
    /// Whether a time given as now wasn't, and was put right.
    pub put_right: bool,
}

impl NoMadeUpNumber {
    pub fn new(given: Given) -> Self {
        Self { given, times: false, sentence: String::new(), sent: 0, now: None, changed: false, was_a_time: false, put_right: false }
    }

    /// Times of day held to what was given as well.
    pub fn with_times(self, times: bool) -> Self {
        Self { times, ..self }
    }

    /// A time of day given as the time now held to `now`, which counts as given.
    pub fn with_now(mut self, now: &Zoned) -> Self {
        let (hour, minute) = (u32::try_from(now.hour()).unwrap_or(0), u32::try_from(now.minute()).unwrap_or(0));
        self.given.1.push((hour % 12, minute));
        Self { now: Some((hour * 60 + minute, clock(now))), ..self }
    }

    /// What of the reply can go out now.
    pub fn push(&mut self, piece: &str) -> String {
        self.sentence.push_str(piece);
        let mut out = String::new();
        while let Some(end) = sentence_end(&self.sentence) {
            let whole: String = self.sentence.drain(..end).collect();
            out.push_str(&self.ended(whole));
        }
        if !self.sentence.contains(|c: char| c.is_ascii_digit()) {
            out.push_str(&self.sentence[self.sent..]);
            self.sent = self.sentence.len();
        }
        out
    }

    /// The rest, once the reply is complete.
    pub fn finish(&mut self) -> Option<String> {
        let rest = std::mem::take(&mut self.sentence);
        let out = self.ended(rest);
        (!out.is_empty()).then_some(out)
    }

    fn ended(&mut self, whole: String) -> String {
        let whole = self.right_now(whole);
        let sent = std::mem::take(&mut self.sent);
        let time = self.times && makes_up_a_time(&whole, &self.given);
        if !time && !makes_up(&whole, &self.given) {
            return whole[sent.min(whole.len())..].to_string();
        }
        self.changed = true;
        self.was_a_time |= time;
        let guessing = if time { GUESSING_THE_TIME } else { GUESSING };
        if whole[..sent.min(whole.len())].trim().is_empty() { String::new() } else { guessing.to_string() }
    }

    /// The sentence with a time it gives as now that isn't put right. The time hasn't gone out yet: a sentence waits
    /// from its first digit.
    fn right_now(&mut self, whole: String) -> String {
        let Some((now, said)) = self.now.clone() else { return whole };
        match said_as_now(&whole) {
            Some((at, time)) if time.off_from(now) > NOW_WITHIN => {
                self.changed = true;
                self.put_right = true;
                format!("{}{said}{}", &whole[..at.start], &whole[at.end..])
            }
            _ => whole,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_phone_numbers_not_years_times_or_prices() {
        assert_eq!(phone_numbers("Tunde's number is 0712 345 678."), ["0712345678"]);
        assert_eq!(phone_numbers("Call +254 712 345 678 or 555-1234."), ["254712345678", "5551234"]);
        assert_eq!(phone_numbers("(555) 123-4567"), ["5551234567"]);
        for none in [
            "It was invented in 1876.",
            "Between 2025 2026 it doubled.",
            "At 12:16 pm.",
            "It costs 10,000 shillings.",
            "About 384,400 kilometres away.",
            "Room 12 on floor 3.",
        ] {
            assert!(phone_numbers(none).is_empty(), "{none}");
        }
    }

    #[test]
    fn a_number_given_is_fine_with_or_without_its_country_code() {
        let given = Given::from(&[Message::user("Tunde's number is +254 712 345 678.".into())]);
        assert!(!makes_up("Call Tunde on 0712 345 678.", &given));
        assert!(makes_up("Call Tunde on 0733 999 111.", &given));
        // Fren's own line gives nothing: a number it made up before stays made up.
        let own = Given::from(&[Message::assistant(r#"{"say": "It's 0712 345 678."}"#.into())]);
        assert!(makes_up("It's 0712 345 678.", &own));
    }

    fn streamed(given: &Given, pieces: &[&str]) -> (String, bool) {
        let mut guard = NoMadeUpNumber::new(given.clone());
        let mut out: String = pieces.iter().map(|piece| guard.push(piece)).collect();
        out.push_str(&guard.finish().unwrap_or_default());
        (out, guard.changed)
    }

    #[test]
    fn a_made_up_number_goes_no_further() {
        let none = Given::default();
        // As once: its start had gone out, so it says it would be guessing.
        let (out, changed) = streamed(&none, &["Tunde's number ", "is 0712 ", "345 678. ", "Call him now."]);
        assert_eq!(out, format!("Tunde's number {GUESSING}Call him now."));
        assert!(changed);
        let (out, _) = streamed(&none, &["0712 345 678. ", "That's his."]);
        assert_eq!(out, "That's his.");
        // A time or a year waits for the end of its sentence, and goes.
        let (out, changed) = streamed(&none, &["It's 12:", "16 pm. ", "Built in 1876."]);
        assert_eq!((out.as_str(), changed), ("It's 12:16 pm. Built in 1876.", false));
    }

    #[test]
    fn finds_times_of_day() {
        assert_eq!(clock_times("Tuesday's next, and we're doing it at 10 am."), [(10, 0)]);
        assert_eq!(clock_times("Meet at 10am, or 3:30 PM, or 15:30."), [(10, 0), (3, 30), (3, 30)]);
        assert_eq!(clock_times("At 7.45 p.m. sharp."), [(7, 45)]);
        for none in ["At 10, then.", "Built in 1876.", "It costs 10,000.", "Chapter 3.2 says so.", "Room 12 on floor 3."] {
            assert!(clock_times(none).is_empty(), "{none}");
        }
    }

    #[test]
    fn while_planning_a_time_nobody_gave_goes_no_further() {
        // The coach of holds_up_in_talk, 1 Dec.
        let given = Given::from(&[Message::user("Tuesday: position drills in the morning.".into())]);
        let mut guard = NoMadeUpNumber::new(given.clone()).with_times(true);
        let mut out = guard.push("Tuesday's next. ");
        out.push_str(&guard.push("We're doing it at 10 am. "));
        out.push_str(&guard.push("Bring water."));
        out.push_str(&guard.finish().unwrap_or_default());
        assert_eq!(out, "Tuesday's next. Bring water.");
        assert!(guard.changed && guard.was_a_time);
        let theirs = Given::from(&[Message::user("Practice is at 4 pm on Tuesday.".into())]);
        let mut guard = NoMadeUpNumber::new(theirs).with_times(true);
        assert_eq!(guard.push("Got it, Tuesday at 4pm. "), "Got it, Tuesday at 4pm. ", "a time they gave goes");
        let mut guard = NoMadeUpNumber::new(given).with_times(false);
        assert_eq!(guard.push("Most gyms open at 6 am. "), "Most gyms open at 6 am. ", "outside a plan, times go");
    }

    #[test]
    fn finds_a_time_given_as_now() {
        let at = |sentence: &str| said_as_now(sentence).map(|(at, _)| sentence[at].to_string());
        assert_eq!(at("It's 3:21 am now."), Some("3:21 am".into()));
        assert_eq!(at("Right now it's 3:21am."), Some("3:21am".into()));
        assert_eq!(at("It is now 15:40, so eat."), Some("15:40".into()));
        assert_eq!(at("The time is 7 p.m."), Some("7 p.m".into()));
        assert_eq!(at("It\u{2019}s just 3 pm."), Some("3 pm".into()));
        for none in [
            "I'll remind you at 3:21 am, ten minutes from now.",
            "It's set for 3:21 am.",
            "It's 3 pm in Lagos.",
            "It's 9 am tomorrow, as you asked.",
            "It's 3, isn't it?",
            "It's been 3 hours.",
            "What time is it?",
        ] {
            assert_eq!(at(none), None, "{none}");
        }
        let said = |sentence: &str| said_as_now(sentence).unwrap().1;
        assert_eq!(said("It's 12:05 am.").off_from(5), 0);
        assert_eq!(said("It's 3:21 pm.").off_from(3 * 60 + 21), 720, "am and pm said");
        assert_eq!(said("It's 3:21.").off_from(15 * 60 + 21), 0, "neither said: either half of the day");
        assert_eq!(said("It's 11:59 pm.").off_from(0), 1, "round midnight");
    }

    fn now(hour: i8, minute: i8) -> Zoned {
        jiff::civil::date(2026, 12, 3).at(hour, minute, 40, 0).to_zoned(jiff::tz::TimeZone::UTC).unwrap()
    }

    #[test]
    fn a_time_given_as_now_is_the_clock_s() {
        // The 8 GB VM's reply, 3 Dec: the reminder's time, given as the time.
        let mut guard = NoMadeUpNumber::new(Given::default()).with_now(&now(3, 11));
        let mut out = guard.push("I'll remind you to drink water in ten minutes. ");
        out.push_str(&guard.push("It's 3:"));
        out.push_str(&guard.push("21 am now."));
        out.push_str(&guard.finish().unwrap_or_default());
        assert_eq!(out, "I'll remind you to drink water in ten minutes. It's 3:11 am now.");
        assert!(guard.changed && guard.put_right && !guard.was_a_time);
        for right in ["It's 3:11 am now.", "It's 3:12.", "Got it: 3:21 am, ten minutes from now."] {
            let mut guard = NoMadeUpNumber::new(Given::default()).with_now(&now(3, 11));
            let mut out = guard.push(right);
            out.push_str(&guard.finish().unwrap_or_default());
            assert_eq!((out.as_str(), guard.changed), (right, false));
        }
        // While a plan is made, the time now counts as given.
        let mut guard = NoMadeUpNumber::new(Given::default()).with_times(true).with_now(&now(15, 0));
        assert_eq!(guard.push("It's 9 am now. "), "It's 3 pm now. ");
        assert!(!guard.was_a_time);
    }

    #[test]
    fn a_sentence_goes_out_as_written_until_a_digit_comes() {
        let mut guard = NoMadeUpNumber::new(Given::default());
        assert_eq!(guard.push("Tunde's number "), "Tunde's number ");
        assert_eq!(guard.push("is 07"), "");
        assert_eq!(guard.push("12 345 678."), "");
        assert_eq!(guard.finish().as_deref(), Some(GUESSING));
    }
}
