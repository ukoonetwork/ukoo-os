use std::ops::Range;

use jiff::ToSpan;
use jiff::civil::{Date, Weekday};

/// The time a question points to.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Asked {
    /// From `first` to `last`, both included, in local days.
    Days { first: Date, last: Date },
    /// The conversation before this one.
    LastTime,
}

const LAST_TIME: &[&str] =
    &["last time", "last conversation", "last chat", "we last talked", "we last spoke", "last we talked", "last we spoke"];
const TODAY: &[&str] = &["today", "this morning", "this afternoon", "this evening", "tonight"];
const LOOKING_BACK: &[&str] = &[
    "did",
    "was",
    "were",
    "had",
    "said",
    "told",
    "talked",
    "spoke",
    "asked",
    "mentioned",
    "discussed",
    "decided",
    "agreed",
    "promised",
    "planned",
    "happened",
    "went",
    "earlier",
    "remember",
    "remind",
    "recall",
    "forgot",
];
pub(crate) const WEEKDAYS: [(&str, Weekday); 7] = [
    ("monday", Weekday::Monday),
    ("tuesday", Weekday::Tuesday),
    ("wednesday", Weekday::Wednesday),
    ("thursday", Weekday::Thursday),
    ("friday", Weekday::Friday),
    ("saturday", Weekday::Saturday),
    ("sunday", Weekday::Sunday),
];
const MONTHS: [&str; 12] =
    ["january", "february", "march", "april", "may", "june", "july", "august", "september", "october", "november", "december"];

/// Finds time words such as "yesterday", "on Monday", "last week" or "on 12 October" and the days they mean.
/// Words that point ahead ("next Monday", a date still to come) are not memories, so they give nothing.
/// Words that can also mean now or later ("today", "this week", "on Friday", a date) count only when the
/// sentence looks back, so "How are you today?" and "Is she coming on Friday?" give nothing.
pub fn asked(text: &str, today: Date) -> Option<Asked> {
    let text = text.to_lowercase().replace('\u{2019}', "'");
    let words: Vec<&str> = text.split(|c: char| !(c.is_alphanumeric() || c == '\'')).filter(|w| !w.is_empty()).collect();
    let has = |phrase: &str| {
        let phrase: Vec<&str> = phrase.split(' ').collect();
        words.windows(phrase.len()).any(|w| w == phrase.as_slice())
    };
    let looks_back = words.iter().any(|w| LOOKING_BACK.contains(w));
    let day = |ago: i64| today.checked_sub(ago.days()).ok().map(|d| Asked::Days { first: d, last: d });
    let days = |from_ago: i64, to_ago: i64| {
        Some(Asked::Days { first: today.checked_sub(from_ago.days()).ok()?, last: today.checked_sub(to_ago.days()).ok()? })
    };

    if LAST_TIME.iter().any(|p| has(p)) {
        return Some(Asked::LastTime);
    }
    if has("day before yesterday") {
        return day(2);
    }
    if has("yesterday") || has("last night") {
        return day(1);
    }
    if looks_back && TODAY.iter().any(|p| has(p)) {
        return day(0);
    }
    if let Some(found) = ago(&words, today) {
        return Some(found);
    }

    let monday = today.checked_sub(i64::from(today.weekday().to_monday_zero_offset()).days()).ok()?;
    if has("last week") {
        return Some(Asked::Days { first: monday.checked_sub(7.days()).ok()?, last: monday.checked_sub(1.days()).ok()? });
    }
    if looks_back && has("this week") {
        return Some(Asked::Days { first: monday, last: today });
    }
    if has("last month") {
        let last = today.first_of_month().checked_sub(1.days()).ok()?;
        return Some(Asked::Days { first: last.first_of_month(), last });
    }
    if looks_back && has("this month") {
        return Some(Asked::Days { first: today.first_of_month(), last: today });
    }

    for (i, word) in words.iter().enumerate() {
        let Some(&(_, weekday)) = WEEKDAYS.iter().find(|(name, _)| name == word) else {
            continue;
        };
        let before = i.checked_sub(1).map(|j| words[j]);
        if matches!(before, Some("next" | "coming")) {
            return None;
        }
        if !looks_back && before != Some("last") {
            continue;
        }
        let mut back = i64::from(today.weekday().to_monday_zero_offset() - weekday.to_monday_zero_offset());
        // Someone meaning today says "today", so a bare "Monday" said on a Monday is the one before.
        if back < 0 || (back == 0 && before != Some("this")) {
            back += 7;
        }
        return days(back, back);
    }

    if looks_back && let Some(date) = named_date(&words, today) {
        return (date <= today).then_some(Asked::Days { first: date, last: date });
    }
    None
}

/// Writes the date after day words whose day is certain, as in "tomorrow (Thursday 29 October)" or
/// "last Sunday (Sunday 25 October)". A bare "on Friday" could fall either side of `said_on`, so it stays as said.
pub fn date_day_words(text: &str, said_on: Date) -> String {
    let lower = text.to_ascii_lowercase();
    let words = word_spans(&lower);
    let word = |i: usize| words.get(i).map(|span| &lower[span.clone()]);
    let weekday = |i: usize| word(i).and_then(|w| WEEKDAYS.iter().find(|(name, _)| *name == w)).map(|&(_, d)| d);

    let (mut dated, mut i) = (Vec::new(), 0);
    while i < words.len() {
        let found = match word(i) {
            Some("day") if word(i + 1) == Some("after") && word(i + 2) == Some("tomorrow") => Some((3, 2)),
            Some("day") if word(i + 1) == Some("before") && word(i + 2) == Some("yesterday") => Some((3, -2)),
            Some("tomorrow") => Some((1, 1)),
            Some("yesterday") => Some((1, -1)),
            Some("last") if word(i + 1) == Some("night") => Some((2, -1)),
            Some("last") => weekday(i + 1).map(|d| (2, -days_between(d, said_on.weekday()))),
            Some("coming") => weekday(i + 1).map(|d| (2, days_between(said_on.weekday(), d))),
            _ => None,
        };
        let Some((len, offset)) = found else {
            i += 1;
            continue;
        };
        if let Ok(day) = said_on.checked_add(offset.days()) {
            dated.push((words[i + len - 1].end, day));
        }
        i += len;
    }

    let (mut out, mut from) = (String::with_capacity(text.len()), 0);
    for (at, day) in dated {
        out.push_str(&text[from..at]);
        out.push_str(&format!(" ({})", day.strftime("%A %-d %B")));
        from = at;
    }
    out.push_str(&text[from..]);
    out
}

/// When a rule told for today ends, in Unix seconds: the next 04:00, so a night out counts as the day it began on.
pub fn day_ends(now: &jiff::Zoned) -> i64 {
    let four = |day: Date| day.at(4, 0, 0, 0).to_zoned(now.time_zone().clone()).ok();
    let today = four(now.date()).filter(|four| four > now);
    today
        .or_else(|| now.date().tomorrow().ok().and_then(four))
        .map_or(now.timestamp().as_second() + 24 * 60 * 60, |end| end.timestamp().as_second())
}

/// Each "29 October", "29th of Oct" or "October 29" in `text`: the day, the month and where it is.
pub fn day_months(text: &str) -> Vec<(i8, i8, Range<usize>)> {
    let lower = text.to_ascii_lowercase();
    let spans = word_spans(&lower);
    let word = |i: usize| spans.get(i).map_or("", |span| &lower[span.clone()]);
    let (mut found, mut i) = (Vec::new(), 0);
    while i < spans.len() {
        let of = usize::from(word(i + 1) == "of");
        let hit = if let (Some(day), Some(month)) = (day_number(word(i)), month(word(i + 1 + of))) {
            Some((day, month, 1 + of))
        } else if let (Some(month), Some(day)) = (month(word(i)), day_number(word(i + 1))) {
            Some((day, month, 1))
        } else {
            None
        };
        let Some((day, month, last)) = hit else {
            i += 1;
            continue;
        };
        found.push((day, month, spans[i].start..spans[i + last].end));
        i += last + 1;
    }
    found
}

/// Each day said on its own, as an ordinal with no month beside it: "No, it's the 21st.".
pub fn lone_days(text: &str) -> Vec<i8> {
    let lower = text.to_ascii_lowercase();
    let dates: Vec<Range<usize>> = day_months(&lower).into_iter().map(|(.., span)| span).collect();
    word_spans(&lower)
        .into_iter()
        .filter(|span| !dates.iter().any(|date| date.contains(&span.start)))
        .map(|span| &lower[span])
        .filter(|word| word.ends_with(|c: char| c.is_ascii_alphabetic()))
        .filter_map(day_number)
        .collect()
}

/// How many days from `today` the first date in `text` is, in whichever year is nearer: negative once it has gone.
pub fn days_away(text: &str, today: Date) -> Option<i64> {
    let (day, month, _) = day_months(text).into_iter().next()?;
    let date = Date::new(today.year(), month, day).ok()?;
    let days = i64::from(today.until(date).ok()?.get_days());
    if days >= -182 {
        return Some(days);
    }
    Some(i64::from(today.until(date.checked_add(1.year()).ok()?).ok()?.get_days()))
}

/// The weekday something happens every week, as in "every Friday" or "on Fridays".
pub fn repeats_on(text: &str) -> Option<Weekday> {
    let lower = text.to_ascii_lowercase();
    let spans = word_spans(&lower);
    spans.iter().enumerate().find_map(|(i, span)| {
        let word = &lower[span.clone()];
        let every = i > 0 && &lower[spans[i - 1].clone()] == "every";
        WEEKDAYS.iter().find(|(name, _)| word.strip_suffix('s') == Some(*name) || (every && word == *name)).map(|(_, day)| *day)
    })
}

fn word_spans(text: &str) -> Vec<Range<usize>> {
    let (mut spans, mut start) = (Vec::new(), None);
    for (at, c) in text.char_indices().chain([(text.len(), ' ')]) {
        match (start, c.is_alphanumeric() || c == '\'') {
            (None, true) => start = Some(at),
            (Some(s), false) => {
                spans.push(s..at);
                start = None;
            }
            _ => {}
        }
    }
    spans
}

/// Days forward from one weekday to the next `to`, 1 to 7.
fn days_between(from: Weekday, to: Weekday) -> i64 {
    let gap = i64::from((to.to_monday_zero_offset() - from.to_monday_zero_offset()).rem_euclid(7));
    if gap == 0 { 7 } else { gap }
}

/// "3 days ago", "two weeks ago", "a couple of days ago", "a few days ago".
fn ago(words: &[&str], today: Date) -> Option<Asked> {
    let at = words.windows(2).position(|w| matches!(w[0], "day" | "days" | "week" | "weeks") && w[1] == "ago")?;
    let unit: i64 = if words[at].starts_with("week") { 7 } else { 1 };
    let mut before = words[..at].iter().rev().copied().filter(|w| *w != "of");
    let n = match before.next()? {
        "few" => {
            let first = today.checked_sub((5 * unit).days()).ok()?;
            let last = today.checked_sub((2 * unit).days()).ok()?;
            return Some(Asked::Days { first, last });
        }
        "a" | "an" | "one" => 1,
        "couple" | "two" => 2,
        "three" => 3,
        "four" => 4,
        "five" => 5,
        "six" => 6,
        "seven" => 7,
        "eight" => 8,
        "nine" => 9,
        "ten" => 10,
        number => number.parse::<i64>().ok()?,
    };
    let back = n * unit;
    // A week back is a rough guess, so the days either side count too.
    let spread = if unit == 7 { 3 } else { 0 };
    let first = today.checked_sub((back + spread).days()).ok()?;
    let last = today.checked_sub((back - spread).max(0).days()).ok()?;
    Some(Asked::Days { first, last })
}

/// "12 October", "the 3rd of October", "October 12th", "Oct 12", in this year.
fn named_date(words: &[&str], today: Date) -> Option<Date> {
    for (i, word) in words.iter().enumerate() {
        let Some(month) = month(word) else {
            continue;
        };
        let near = [i.checked_sub(1), i.checked_sub(2), Some(i + 1), Some(i + 2)];
        for j in near.into_iter().flatten() {
            if let Some(day) = words.get(j).and_then(|w| day_number(w))
                && let Ok(date) = Date::new(today.year(), month, day)
            {
                return Some(date);
            }
        }
    }
    None
}

fn month(word: &str) -> Option<i8> {
    let at = MONTHS.iter().position(|m| *m == word || (word.len() >= 3 && m.starts_with(word)));
    at.map(|i| i as i8 + 1)
}

fn day_number(word: &str) -> Option<i8> {
    let digits = word.trim_end_matches(|c: char| c.is_ascii_alphabetic());
    let suffix = &word[digits.len()..];
    if !matches!(suffix, "" | "st" | "nd" | "rd" | "th") {
        return None;
    }
    digits.parse().ok().filter(|d| (1..=31).contains(d))
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::civil::date;

    // A Wednesday.
    const TODAY: Date = date(2026, 10, 28);

    fn days(text: &str) -> Option<(Date, Date)> {
        match asked(text, TODAY) {
            Some(Asked::Days { first, last }) => Some((first, last)),
            _ => None,
        }
    }

    fn one(d: i8) -> Option<(Date, Date)> {
        Some((date(2026, 10, d), date(2026, 10, d)))
    }

    #[test]
    fn days_around_now() {
        assert_eq!(days("What did we talk about yesterday?"), one(27));
        assert_eq!(days("What did I tell you last night?"), one(27));
        assert_eq!(days("the day before yesterday"), one(26));
        assert_eq!(days("What did I say this morning?"), one(28));
    }

    #[test]
    fn weekdays_point_back() {
        assert_eq!(days("What did we discuss on Monday?"), one(26));
        assert_eq!(days("Remember last Monday?"), one(26));
        assert_eq!(days("What did I say on Thursday?"), one(22));
        assert_eq!(days("What did we say on Wednesday?"), one(21));
        assert_eq!(days("What did I say this Wednesday?"), one(28));
        assert_eq!(days("Last Sunday the water tank leaked."), one(25));
        assert_eq!(asked("What's on next Monday?", TODAY), None);
    }

    #[test]
    fn days_and_weeks_ago() {
        assert_eq!(days("three days ago"), one(25));
        assert_eq!(days("3 days ago"), one(25));
        assert_eq!(days("a couple of days ago"), one(26));
        assert_eq!(days("a few days ago"), Some((date(2026, 10, 23), date(2026, 10, 26))));
        assert_eq!(days("two weeks ago"), Some((date(2026, 10, 11), date(2026, 10, 17))));
    }

    #[test]
    fn weeks_and_months() {
        assert_eq!(days("What did we do last week?"), Some((date(2026, 10, 19), date(2026, 10, 25))));
        assert_eq!(days("What did we decide earlier this week?"), Some((date(2026, 10, 26), date(2026, 10, 28))));
        assert_eq!(days("last month"), Some((date(2026, 9, 1), date(2026, 9, 30))));
    }

    #[test]
    fn dates() {
        assert_eq!(days("What did I say on 12 October?"), one(12));
        assert_eq!(days("What happened on the 3rd of October?"), one(3));
        assert_eq!(days("What did we say October 12th?"), one(12));
        assert_eq!(days("remember oct 12"), one(12));
        assert_eq!(asked("The demo is on 12 November.", TODAY), None);
        assert_eq!(asked("May I ask something?", TODAY), None);
    }

    #[test]
    fn the_conversation_before() {
        assert_eq!(asked("What did we talk about last time?", TODAY), Some(Asked::LastTime));
    }

    #[test]
    fn words_about_now_or_later_need_a_look_back() {
        assert_eq!(asked("How are you today?", TODAY), None);
        assert_eq!(asked("Is my sister coming on Friday?", TODAY), None);
        assert_eq!(asked("It's hot this week.", TODAY), None);
        assert_eq!(asked("The visit is on 12 October.", TODAY), None);
        assert_eq!(days("What did we talk about today?"), one(28));
    }

    #[test]
    fn dates_the_day_words_that_are_certain() {
        let dated = |text| date_day_words(text, TODAY);
        assert_eq!(dated("Call the vet tomorrow."), "Call the vet tomorrow (Thursday 29 October).");
        assert_eq!(dated("Last Sunday the tank leaked."), "Last Sunday (Sunday 25 October) the tank leaked.");
        assert_eq!(dated("Last Wednesday, then."), "Last Wednesday (Wednesday 21 October), then.");
        assert_eq!(dated("See you this coming Friday!"), "See you this coming Friday (Friday 30 October)!");
        assert_eq!(dated("the day after tomorrow"), "the day after tomorrow (Friday 30 October)");
        assert_eq!(dated("Yesterday and last night"), "Yesterday (Tuesday 27 October) and last night (Tuesday 27 October)");
        assert_eq!(dated("Wanjiru is coming on Friday."), "Wanjiru is coming on Friday.");
    }

    #[test]
    fn finds_days_of_the_month() {
        let found: Vec<(i8, i8)> =
            day_months("On 29 October, the 3rd of Nov and December 1st.").into_iter().map(|(d, m, _)| (d, m)).collect();
        assert_eq!(found, [(29, 10), (3, 11), (1, 12)]);
        assert_eq!(lone_days("No, it's the 21st, not the 20th of November or 5 people."), [21]);
    }

    #[test]
    fn no_time_words() {
        assert_eq!(asked("How does Otieno like his tea?", TODAY), None);
        assert_eq!(asked("Go to the red tent.", TODAY), None);
    }

    #[test]
    fn a_day_ends_at_four_in_the_morning() {
        let at = |day: i8, hour: i8| date(2026, 11, day).at(hour, 0, 0, 0).to_zoned(jiff::tz::TimeZone::UTC).unwrap();
        let four_on_thursday = at(12, 4).timestamp().as_second();
        assert_eq!(day_ends(&at(11, 9)), four_on_thursday, "said in the morning, it lasts the night");
        assert_eq!(day_ends(&at(12, 1)), four_on_thursday, "after midnight it's still the night before");
        assert_eq!(day_ends(&at(11, 4)), four_on_thursday);
    }
}
