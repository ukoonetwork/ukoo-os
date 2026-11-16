//! Times still to come, as people say them: "at 6", "half past seven", "in 20 minutes", "tomorrow morning", "on Friday".
//! `when` reads the times that look back.

use jiff::civil::{Date, Weekday};
use jiff::{ToSpan, Zoned};

use crate::memory::when::{WEEKDAYS, day_months};

/// A time still to come, from words such as "at 6", "half past 7", "in 20 minutes", "tomorrow morning" or "on Friday".
#[derive(Debug, Clone, PartialEq)]
pub struct Ahead {
    pub at: Zoned,
    /// "by 5": a time to be done by rather than to start at.
    pub by: bool,
    /// Only a part of the day or a day was said ("tonight", "tomorrow"), so the hour is Fren's pick.
    pub picked: bool,
    /// "every day", "on Mondays": something that comes round again.
    pub repeats: bool,
}

// Words before a number that make it a time of day: "at 6", "by 5", "around 7". Without one, a number is a time only
// with "pm", "o'clock" or a colon. Not "for": "a table for 8".
const BEFORE_A_TIME: &[&str] = &["at", "by", "around", "about", "before", "till", "until", "from"];
// Words after a number that make it a count, not a time: "at 10 million", "about 6 people".
const COUNTED: &[&str] = &[
    "million",
    "thousand",
    "hundred",
    "billion",
    "percent",
    "per",
    "dollars",
    "dollar",
    "shillings",
    "bob",
    "k",
    "km",
    "miles",
    "kilometres",
    "kilometers",
    "kg",
    "kilos",
    "pounds",
    "euros",
    "people",
    "years",
    "year",
    "months",
    "month",
    "weeks",
    "week",
    "days",
    "day",
    "times",
    "degrees",
    "minutes",
    "minute",
    "mins",
    "hours",
    "hour",
    "seconds",
    "points",
    "of",
];
// Sounds a time can be broken up with when it's said: "at uh at twelve twelve sixteen p.m".
const FILLERS: &[&str] = &["uh", "um", "uhm", "er", "erm"];

const HOURS: [&str; 12] = ["one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten", "eleven", "twelve"];
// A bare "at 2" never means 2 in the morning: said at 22:00, it's 2 pm tomorrow. "2 am" still does.
const NIGHT_ENDS: i8 = 6;
const REPEATING: &[&str] = &["every", "each", "daily", "everyday", "weekly", "weekdays", "weekends", "nightly"];
// What makes "morning" a time rather than a greeting or the past: "this morning", "in the morning", "tomorrow morning".
const BEFORE_A_PART: &[&str] = &["this", "the", "tomorrow", "at", "after", "by", "before", "until", "till"];

/// A part of the day: the time Fren picks for it, and the hour it's over by.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Part {
    Morning,
    Lunch,
    AfterLunch,
    Afternoon,
    EndOfDay,
    AfterWork,
    Evening,
    Night,
    AfterDinner,
}

impl Part {
    fn hours(self) -> ((i8, i8), i8) {
        match self {
            Part::Morning => ((9, 0), 12),
            Part::Lunch => ((13, 0), 14),
            Part::AfterLunch => ((14, 0), 16),
            Part::Afternoon => ((15, 0), 17),
            Part::EndOfDay => ((17, 0), 19),
            Part::AfterWork => ((18, 0), 20),
            Part::Evening => ((18, 0), 21),
            Part::Night => ((20, 0), 23),
            Part::AfterDinner => ((20, 30), 23),
        }
    }
}

/// A clock time as said: the hour (1 to 12, or 0 to 23 when exact) and minute, and whether am or pm was said.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Clock {
    hour: i8,
    minute: i8,
    half: Half,
    /// Said so it can only be a time: "6:30", "6 pm", "6 o'clock", "noon". A bare "6" needs "at" before it.
    plain: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Half {
    Am,
    Pm,
    /// "18:00", "06:30", "noon", "midnight".
    Exact,
    Unsaid,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Day {
    Today,
    On(Date),
}

/// The first time still to come in `text`, said `now`. Clock times and spans ("in 20 minutes") are exact; a part of the
/// day or a day alone gets a time picked for it. A time already gone gives nothing.
pub fn ahead(text: &str, now: &Zoned) -> Option<Ahead> {
    let tokens = time_tokens(text);
    let word = |i: usize| tokens.get(i).map_or("", String::as_str);
    let plural_day = |w: &str| WEEKDAYS.iter().any(|(day, _)| w.strip_suffix('s') == Some(day));
    let repeats = tokens.iter().any(|w| REPEATING.contains(&w.as_str()) || plural_day(w));
    let (mut clock, mut span, mut by) = (None, None, false);
    for i in 0..tokens.len() {
        span = span.or_else(|| span_at(&tokens, i));
        if clock.is_none()
            && let Some((found, len)) = clock_at(&tokens, i)
        {
            let before = i.checked_sub(1).map_or("", word);
            if (found.plain || BEFORE_A_TIME.contains(&before)) && !COUNTED.contains(&word(i + len)) {
                clock = Some(found);
                by = matches!(before, "by" | "before");
            }
        }
    }
    let day = day_said(&tokens, now);
    let part = part_said(&tokens);
    by |= tokens.windows(3).any(|w| w[0] == "by" && w[1] == "the" && w[2] == "end")
        || tokens
            .windows(2)
            .any(|w| w[0] == "by" && (matches!(w[1].as_str(), "tonight" | "tomorrow" | "lunch" | "lunchtime") || weekday(&w[1]).is_some()));
    let minute_now = now.with().second(0).subsec_nanosecond(0).build().ok()?;
    let (at, picked) = if let Some(minutes) = span {
        (minute_now.checked_add(minutes.minutes()).ok()?, false)
    } else if let Some(clock) = clock {
        (clock_on(clock, day, part, now)?, false)
    } else if let Some(part) = part {
        (part_on(part, day.unwrap_or(Day::Today), &minute_now)?, true)
    } else {
        let Day::On(date) = day? else { return None };
        (on_day(date, (10, 0), now)?, true)
    };
    (at > *now).then_some(Ahead { at, by, picked, repeats })
}

/// Lower-case words and numbers, with "6pm" as "6" "pm", "6.30" as "6:30", and "o'clock" as "oclock".
fn time_tokens(text: &str) -> Vec<String> {
    let text = text
        .to_lowercase()
        .replace('\u{2019}', "'")
        .replace("a.m.", "am")
        .replace("p.m.", "pm")
        .replace("a. m.", "am")
        .replace("p. m.", "pm")
        .replace("o'clock", "oclock");
    let mut tokens = Vec::new();
    for raw in text.split(|c: char| !(c.is_alphanumeric() || matches!(c, ':' | '.' | '\''))) {
        let raw = raw.trim_matches(|c: char| matches!(c, ':' | '.' | '\''));
        let number = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit() || matches!(c, ':' | '.'));
        let digits = raw.trim_end_matches(|c: char| c.is_ascii_alphabetic());
        let rest = &raw[digits.len()..];
        if raw.is_empty() {
            continue;
        } else if number(digits) && matches!(rest, "am" | "pm") {
            tokens.extend([digits.replace('.', ":"), rest.to_string()]);
        } else if number(raw) {
            tokens.push(raw.replace('.', ":"));
        } else {
            tokens.push(raw.to_string());
        }
    }
    // A word said twice in a row is a stumble, "twelve twelve sixteen" is 12:16; "ten ten" for 10:10 is lost with it.
    tokens.retain(|token| !FILLERS.contains(&token.as_str()));
    tokens.dedup();
    tokens
}

/// A whole number in digits or words ("6", "six", "forty five"), and how many words it took.
fn number_at(tokens: &[String], i: usize) -> Option<(i64, usize)> {
    let word = tokens.get(i)?.as_str();
    if let Ok(n) = word.parse::<i64>() {
        return (0..10_000).contains(&n).then_some((n, 1));
    }
    let small = |w: &str| HOURS.iter().position(|h| *h == w).map(|n| n as i64 + 1);
    let tens = match word {
        "twenty" => 20,
        "thirty" => 30,
        "forty" => 40,
        "fifty" => 50,
        "sixty" => 60,
        "ninety" => 90,
        "thirteen" => return Some((13, 1)),
        "fourteen" => return Some((14, 1)),
        "fifteen" => return Some((15, 1)),
        "sixteen" => return Some((16, 1)),
        "seventeen" => return Some((17, 1)),
        "eighteen" => return Some((18, 1)),
        "nineteen" => return Some((19, 1)),
        _ => return small(word).map(|n| (n, 1)),
    };
    match tokens.get(i + 1).and_then(|w| small(w)).filter(|n| *n < 10) {
        Some(ones) => Some((tens + ones, 2)),
        None => Some((tens, 1)),
    }
}

/// A span from now, in minutes: "in 20 minutes", "in an hour", "in half an hour", "in an hour and a half", "five more
/// minutes", "give me ten minutes", "in a few minutes".
fn span_at(tokens: &[String], i: usize) -> Option<i64> {
    let word = |j: usize| tokens.get(j).map_or("", String::as_str);
    let mut j = match word(i) {
        "in" | "another" => i + 1,
        "give" if word(i + 1) == "me" => i + 2,
        _ => i,
    };
    let started = j != i;
    if word(j) == "a" && matches!(word(j + 1), "couple" | "few") {
        j += 1;
    }
    let few = word(j) == "few";
    let (mut amount, len): (f64, usize) = match word(j) {
        "a" | "an" => (1.0, 1),
        "half" if matches!(word(j + 1), "an" | "a") => (0.5, 2),
        "couple" => (2.0, 1 + usize::from(word(j + 1) == "of")),
        "few" => (3.0, 1),
        _ => number_at(tokens, j).map(|(n, len)| (n as f64, len))?,
    };
    j += len;
    let more = word(j) == "more";
    j += usize::from(more);
    if !started && !more {
        return None;
    }
    let and_a_half = |k: usize| word(k) == "and" && word(k + 1) == "a" && word(k + 2) == "half";
    if and_a_half(j) {
        (amount, j) = (amount + 0.5, j + 3);
    }
    let unit = match word(j) {
        "minute" | "minutes" | "min" | "mins" => 1.0,
        "hour" | "hours" | "hr" | "hrs" => 60.0,
        _ => return None,
    };
    if and_a_half(j + 1) {
        amount += 0.5;
    }
    let minutes = if few && unit == 1.0 { 5.0 } else { amount * unit };
    (1.0..=24.0 * 60.0).contains(&minutes).then_some(minutes.round() as i64)
}

/// A clock time starting at word `i`, and how many words it took: "6", "6:30", "six thirty", "six oh five", "half past
/// six", "quarter to nine", "twenty five past 7", "noon", each with "am", "pm" or "o'clock" after it if said.
fn clock_at(tokens: &[String], i: usize) -> Option<(Clock, usize)> {
    let word = |j: usize| tokens.get(j).map_or("", String::as_str);
    let exact = |hour, minute| Some((Clock { hour, minute, half: Half::Exact, plain: true }, 1));
    match word(i) {
        "noon" | "midday" => return exact(12, 0),
        "midnight" => return exact(0, 0),
        _ => {}
    }
    let before = match word(i) {
        "half" => Some((30, 1)),
        "quarter" => Some((15, 1)),
        _ => number_at(tokens, i).filter(|(n, _)| matches!(n, 5 | 10 | 20 | 25)),
    };
    if let Some((minutes, used)) = before
        && matches!(word(i + used), "past" | "to")
        && let Some((hour, 1)) = number_at(tokens, i + used + 1).filter(|(n, _)| (1..=12).contains(n))
    {
        let (hour, minutes) = (hour as i8, minutes as i8);
        let (hour, minute) = if word(i + used) == "past" { (hour, minutes) } else { ((hour + 10) % 12 + 1, 60 - minutes) };
        let (half, extra) = half_after(word(i + used + 2));
        return Some((Clock { hour, minute, half, plain: extra > 0 }, used + 2 + extra));
    }
    if let Some((h, m)) = word(i).split_once(':') {
        let (hour, minute): (i8, i8) = (h.parse().ok()?, m.parse().ok()?);
        if !(0..24).contains(&hour) || !(0..60).contains(&minute) || m.len() != 2 {
            return None;
        }
        let (half, extra) = half_after(word(i + 1));
        let half = if half == Half::Unsaid && (hour > 12 || h.starts_with('0')) { Half::Exact } else { half };
        return Some((Clock { hour, minute, half, plain: true }, 1 + extra));
    }
    let (n, len) = number_at(tokens, i)?;
    let digits = word(i).parse::<i64>().is_ok();
    let (hour, mut minute, mut used) = match n {
        1..=12 if len == 1 => (n as i8, 0, 1),
        // "at 18". Not "at 630": "sell it at 500" is a price.
        13..=23 if digits => return Some((Clock { hour: n as i8, minute: 0, half: Half::Exact, plain: false }, 1)),
        _ => return None,
    };
    if matches!(word(i + 1), "oh" | "o")
        && let Some((m, l)) = number_at(tokens, i + 2).filter(|(m, _)| (1..10).contains(m))
    {
        (minute, used) = (m as i8, 2 + l);
    } else if let Some((m, l)) = number_at(tokens, i + 1).filter(|(m, _)| (10..60).contains(m)) {
        (minute, used) = (m as i8, 1 + l);
    }
    let (half, extra) = half_after(word(i + used));
    Some((Clock { hour, minute, half, plain: extra > 0 }, used + extra))
}

/// "am" or "pm" after a time, taking that word; "o'clock" is taken too, though it says neither.
fn half_after(word: &str) -> (Half, usize) {
    match word {
        "am" => (Half::Am, 1),
        "pm" => (Half::Pm, 1),
        "oclock" => (Half::Unsaid, 1),
        _ => (Half::Unsaid, 0),
    }
}

fn weekday(word: &str) -> Option<Weekday> {
    WEEKDAYS.iter().find(|(name, _)| *name == word).map(|(_, day)| *day)
}

/// The day said: "today", "tonight", "tomorrow", "the day after tomorrow", a weekday (the coming one, or today), or a date.
fn day_said(tokens: &[String], now: &Zoned) -> Option<Day> {
    let today = now.date();
    let has = |phrase: &[&str]| tokens.windows(phrase.len()).any(|w| w.iter().zip(phrase).all(|(a, b)| a == b));
    if has(&["day", "after", "tomorrow"]) {
        return today.checked_add(2.days()).ok().map(Day::On);
    }
    if tokens.iter().any(|w| matches!(w.as_str(), "tomorrow" | "tomorrow's")) {
        return today.tomorrow().ok().map(Day::On);
    }
    if tokens.iter().any(|w| matches!(w.as_str(), "today" | "tonight" | "tonight's")) {
        return Some(Day::Today);
    }
    if let Some(day) = tokens.iter().find_map(|w| weekday(w)) {
        let gap = i64::from((day.to_monday_zero_offset() - today.weekday().to_monday_zero_offset()).rem_euclid(7));
        return today.checked_add(gap.days()).ok().map(Day::On);
    }
    let (day, month, _) = day_months(&tokens.join(" ")).into_iter().next()?;
    let date = Date::new(today.year(), month, day).ok()?;
    Some(Day::On(if date < today { date.checked_add(1.year()).ok()? } else { date }))
}

/// The part of the day said: "this morning", "in the afternoon", "tonight", "after lunch", "Friday night", "by the end of
/// the day". Not a greeting or the past: "good morning", "last night", "all morning".
fn part_said(tokens: &[String]) -> Option<Part> {
    let word = |i: usize| tokens.get(i).map_or("", String::as_str);
    (0..tokens.len()).find_map(|i| {
        let before = i.checked_sub(1).map_or("", word);
        let marked = BEFORE_A_PART.contains(&before) || weekday(before).is_some();
        let after = before == "after";
        Some(match word(i) {
            "tonight" | "tonight's" => Part::Night,
            "morning" if marked => Part::Morning,
            "afternoon" if marked => Part::Afternoon,
            "evening" if marked => Part::Evening,
            "night" if marked => Part::Night,
            "lunch" | "lunchtime" if after => Part::AfterLunch,
            "lunch" | "lunchtime" if marked => Part::Lunch,
            "dinner" | "supper" if after => Part::AfterDinner,
            "work" if after => Part::AfterWork,
            "end" if word(i + 1) == "of" && (word(i + 2) == "day" || word(i + 3) == "day") => Part::EndOfDay,
            "eod" => Part::EndOfDay,
            _ => return None,
        })
    })
}

/// `date` at `hour:minute`; on a weekday said on the day itself, a time already gone means a week on.
fn on_day(date: Date, (hour, minute): (i8, i8), now: &Zoned) -> Option<Zoned> {
    let at = |date: Date| date.at(hour, minute, 0, 0).to_zoned(now.time_zone().clone()).ok();
    let first = at(date)?;
    if first <= *now && date == now.date() { at(date.checked_add(7.days()).ok()?) } else { Some(first) }
}

/// When a clock time falls: on the day said, or else the next time the clock shows it.
fn clock_on(clock: Clock, day: Option<Day>, part: Option<Part>, now: &Zoned) -> Option<Zoned> {
    let hour = match (clock.half, part) {
        (Half::Exact, _) => Some(clock.hour),
        (Half::Am, _) => Some(clock.hour % 12),
        (Half::Pm, _) => Some(clock.hour % 12 + 12),
        // "8 tonight", "6 in the morning".
        (Half::Unsaid, Some(Part::Morning)) => Some(clock.hour % 12),
        (Half::Unsaid, Some(_)) => Some(clock.hour % 12 + 12),
        (Half::Unsaid, None) => None,
    };
    let at = |date: Date, hour: i8| date.at(hour, clock.minute, 0, 0).to_zoned(now.time_zone().clone()).ok();
    match (day, hour) {
        (Some(Day::On(date)), Some(hour)) => on_day(date, (hour, clock.minute), now),
        // Another day with no am or pm: 7 to 11 is the morning, 12 noon, 1 to 6 the afternoon or evening.
        (Some(Day::On(date)), None) => on_day(date, (if clock.hour <= 6 { clock.hour + 12 } else { clock.hour }, clock.minute), now),
        // "Today at 3" said at 4 is gone, and gives nothing; "at 6 am" said at 7 is tomorrow's.
        (Some(Day::Today), Some(hour)) => at(now.date(), hour),
        (None, Some(hour)) => at(now.date(), hour).filter(|time| time > now).or_else(|| at(now.date().tomorrow().ok()?, hour)),
        // The next time the clock shows it, morning or evening, but never in the small hours; "today" keeps it today.
        (day, None) => {
            let dates = if day == Some(Day::Today) { vec![now.date()] } else { vec![now.date(), now.date().tomorrow().ok()?] };
            let hours = [clock.hour % 12, clock.hour % 12 + 12];
            dates
                .into_iter()
                .flat_map(|date| hours.iter().filter(|hour| **hour >= NIGHT_ENDS).filter_map(move |hour| at(date, *hour)))
                .filter(|time| time > now)
                .min()
        }
    }
}

/// When a part of the day falls on `day`: the time picked for it, or half an hour from now if that's gone but the part
/// isn't over.
fn part_on(part: Part, day: Day, now: &Zoned) -> Option<Zoned> {
    let (picked, over) = part.hours();
    match day {
        Day::On(date) if date != now.date() => on_day(date, picked, now),
        _ => {
            let at = now.date().at(picked.0, picked.1, 0, 0).to_zoned(now.time_zone().clone()).ok()?;
            if at > *now { Some(at) } else { (now.hour() < over).then(|| now.checked_add(30.minutes()).ok()).flatten() }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::civil::date;
    use jiff::tz::TimeZone;

    // 13 November 2026 is a Friday.
    fn at(day: i8, hour: i8, minute: i8) -> Zoned {
        date(2026, 11, day).at(hour, minute, 0, 0).to_zoned(TimeZone::UTC).unwrap()
    }

    /// The day, hour and minute `text`, said `now`, points to.
    fn when(text: &str, now: &Zoned) -> Option<(i8, i8, i8)> {
        ahead(text, now).map(|a| (a.at.day(), a.at.hour(), a.at.minute()))
    }

    #[test]
    fn a_bare_hour_is_the_next_time_the_clock_shows_it() {
        assert_eq!(when("I'll go to the gym at 6", &at(13, 14, 0)), Some((13, 18, 0)));
        assert_eq!(when("Call me at 9", &at(13, 10, 0)), Some((13, 21, 0)));
        assert_eq!(when("I'm going to the gym at 6", &at(13, 20, 0)), Some((14, 6, 0)), "said at night, it's the morning");
        assert_eq!(when("at 2", &at(13, 22, 0)), Some((14, 14, 0)), "never the small hours unless said");
        assert_eq!(when("at 6", &at(13, 5, 0)), Some((13, 6, 0)));
        assert_eq!(when("at 12", &at(13, 23, 30)), Some((14, 12, 0)));
    }

    #[test]
    fn am_pm_and_exact_times() {
        let two = at(13, 14, 0);
        assert_eq!(when("at 6 am", &two), Some((14, 6, 0)));
        assert_eq!(when("at 6pm", &two), Some((13, 18, 0)));
        assert_eq!(when("at 6 p.m.", &two), Some((13, 18, 0)));
        assert_eq!(when("at 2 a.m.", &two), Some((14, 2, 0)));
        assert_eq!(when("at 18:30", &two), Some((13, 18, 30)));
        assert_eq!(when("at 6:30", &two), Some((13, 18, 30)));
        assert_eq!(when("I'll catch the 06:30 train", &two), Some((14, 6, 30)));
        assert_eq!(when("at 6.45", &two), Some((13, 18, 45)));
        assert_eq!(when("by noon", &at(13, 9, 0)), Some((13, 12, 0)));
        assert_eq!(when("at midnight", &two), Some((14, 0, 0)));
        assert_eq!(when("at 6 o'clock", &two), Some((13, 18, 0)));
        assert_eq!(when("at 18", &two), Some((13, 18, 0)));
    }

    #[test]
    fn times_in_words() {
        let two = at(13, 14, 0);
        assert_eq!(when("at six thirty", &two), Some((13, 18, 30)));
        assert_eq!(when("at seven forty five", &two), Some((13, 19, 45)));
        assert_eq!(when("at six oh five", &two), Some((13, 18, 5)));
        assert_eq!(when("at half past six", &two), Some((13, 18, 30)));
        assert_eq!(when("at quarter to nine", &two), Some((13, 20, 45)));
        assert_eq!(when("around twenty five past seven", &two), Some((13, 19, 25)));
        assert_eq!(when("at quarter to one", &at(13, 11, 0)), Some((13, 12, 45)));
        assert_eq!(when("at seven eleven", &two), Some((13, 19, 11)));
    }

    /// Once, said at 12:14, both were read as noon and set for the next day.
    #[test]
    fn minutes_after_a_dash_or_a_stumble() {
        let now = at(13, 12, 14);
        assert_eq!(when("at uh at twelve twelve sixteen p.m", &now), Some((13, 12, 16)));
        assert_eq!(when("Remind me to call her at 12-16.", &now), Some((13, 12, 16)));
        assert_eq!(when("at twelve sixteen", &now), Some((13, 12, 16)));
    }

    #[test]
    fn spans_from_now() {
        let now = date(2026, 11, 13).at(14, 7, 30, 0).to_zoned(TimeZone::UTC).unwrap();
        assert_eq!(when("remind me in 20 minutes", &now), Some((13, 14, 27)));
        assert_eq!(when("in twenty minutes", &now), Some((13, 14, 27)));
        assert_eq!(when("in an hour", &now), Some((13, 15, 7)));
        assert_eq!(when("in half an hour", &now), Some((13, 14, 37)));
        assert_eq!(when("in an hour and a half", &now), Some((13, 15, 37)));
        assert_eq!(when("in 2 and a half hours", &now), Some((13, 16, 37)));
        assert_eq!(when("in a couple of hours", &now), Some((13, 16, 7)));
        assert_eq!(when("in a few minutes", &now), Some((13, 14, 12)));
        assert_eq!(when("five more minutes", &now), Some((13, 14, 12)));
        assert_eq!(when("give me ten minutes", &now), Some((13, 14, 17)));
        assert_eq!(when("in a bit", &now), None);
        assert_eq!(when("in 2026", &now), None);
        assert_eq!(when("I'll be there in 20 to 30 minutes", &now), None);
    }

    #[test]
    fn days_and_parts_of_the_day() {
        let two = at(13, 14, 0);
        assert_eq!(when("tomorrow at 8", &two), Some((14, 8, 0)));
        assert_eq!(when("tomorrow at 3", &two), Some((14, 15, 0)), "another day: 1 to 6 is the afternoon");
        assert_eq!(when("at 8 tonight", &two), Some((13, 20, 0)));
        assert_eq!(when("at 6 in the morning", &two), Some((14, 6, 0)));
        assert_eq!(when("tonight", &two), Some((13, 20, 0)));
        assert_eq!(when("this evening", &two), Some((13, 18, 0)));
        assert_eq!(when("tomorrow morning", &two), Some((14, 9, 0)));
        assert_eq!(when("after lunch", &at(13, 11, 0)), Some((13, 14, 0)));
        assert_eq!(when("after dinner", &two), Some((13, 20, 30)));
        assert_eq!(when("by the end of the day", &two), Some((13, 17, 0)));
        assert_eq!(when("tomorrow", &two), Some((14, 10, 0)));
        assert_eq!(when("on Monday", &two), Some((16, 10, 0)));
        assert_eq!(when("Monday at 3", &two), Some((16, 15, 0)));
        assert_eq!(when("on Friday", &two), Some((20, 10, 0)), "said on a Friday afternoon, the next one");
        assert_eq!(when("Friday at 5", &two), Some((13, 17, 0)), "later today");
        assert_eq!(when("the day after tomorrow at 9", &two), Some((15, 9, 0)));
        assert_eq!(when("on 20 November at 9 am", &two), Some((20, 9, 0)));
    }

    #[test]
    fn a_part_of_the_day_under_way_is_soon() {
        assert_eq!(when("tonight", &at(13, 21, 10)), Some((13, 21, 40)));
        assert_eq!(when("this morning", &at(13, 13, 0)), None, "the morning is over");
        assert_eq!(when("today", &at(13, 9, 0)), None, "too vague to pick a time");
        assert_eq!(when("today at 3", &at(13, 16, 0)), None, "already gone");
    }

    #[test]
    fn greetings_and_the_past_are_not_parts_of_the_day() {
        let two = at(13, 14, 0);
        assert_eq!(when("Good morning! I'll call her at 3", &two), Some((13, 15, 0)));
        assert_eq!(when("Last night was fun, I'll go back tomorrow at 9", &two), Some((14, 9, 0)));
        assert_eq!(when("I worked all morning", &two), None);
    }

    #[test]
    fn counts_and_prices_are_not_times() {
        let two = at(13, 14, 0);
        for said in [
            "We have done 10 million dollars in volume",
            "I'll sell it at 500",
            "About 6 people came",
            "I have 6 things to do",
            "Book a table for 8",
            "There's loads of work I need to do at Surrey",
        ] {
            assert_eq!(when(said, &two), None, "{said}");
        }
    }

    #[test]
    fn deadlines_picked_times_and_repeats() {
        let two = at(13, 14, 0);
        let by_five = ahead("I'll finish the deck by 5", &two).unwrap();
        assert!(by_five.by && !by_five.picked && by_five.at.hour() == 17);
        assert!(ahead("by tomorrow", &two).unwrap().by);
        assert!(!ahead("at 5", &two).unwrap().by);
        assert!(!ahead("By the way, I'll call at 5", &two).unwrap().by);
        assert!(ahead("tonight", &two).unwrap().picked);
        assert!(ahead("remind me every morning at 7", &two).unwrap().repeats);
        assert!(ahead("on Mondays at 9", &two).unwrap().repeats);
        assert!(!ahead("on Monday at 9", &two).unwrap().repeats);
    }

    #[test]
    fn local_time_holds_across_a_clock_change() {
        let london = TimeZone::get("Europe/London").unwrap();
        let saturday = date(2026, 10, 24).at(20, 0, 0, 0).to_zoned(london).unwrap();
        let sunday = ahead("tomorrow at 9", &saturday).unwrap().at;
        assert_eq!((sunday.day(), sunday.hour()), (25, 9));
        assert_eq!(sunday.timestamp().as_second() - saturday.timestamp().as_second(), 14 * 3600, "the clocks went back an hour");
    }
}
