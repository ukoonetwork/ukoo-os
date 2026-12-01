//! A plan laid out as a document once Fren has said it: a trip, a goal or steps; what it's for; its steps in groups, with
//! times, places and notes; and the lists beside them. The Mind writes it in a call of its own after the plan is kept
//! (`WRITE`, `schema`); `checked` holds what it wrote to the talk, and `card` words it for the card, with the dates and
//! weeks worked out there, never by the Mind.

use std::collections::{BTreeMap, HashSet};

use jiff::ToSpan;
use jiff::civil::Date;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::Message;
use crate::advice;
use crate::report;
use crate::skills::first_value;

mod card;

pub use card::{State, list_key, list_len, reach, shown};

/// What the Mind reads to lay a plan out, in a request of its own after the plan: the talk and the plan follow
/// (`steps::title_talk`).
pub const WRITE: &str = "Someone asked a friend for a plan, and the friend wrote it as numbered steps. Lay that plan out as a \
document, from the talk and the plan only. Reply with JSON.
form: \"trip\" if it's travel to a place, \"goal\" if it's reaching a goal over some weeks (getting fit, learning something, \
saving up), else \"steps\".
goal: one sentence on what the plan gets them, from where they are now to where they want to be.
start, end: a trip's first and last days, each date as they said it (\"10 March\"); else \"\".
where: a trip's place and its country. budget: the budget only as they gave it, with its currency; else \"\".
finish: a goal's finish line, in a few words. effort: the time a goal takes a week, in a few words.
steps: one for each step of the plan, in its order. phase: the part of the plan it's in, in two to four words, the same for \
the steps of one part. day: for a trip, the day of the trip it's on, 0 for before going. week: for a goal, the week it starts \
in. time: a time of day if it happens at one. place: a place if it's at one. note: a few words if they help. checkpoint: for a \
goal, on the last step of a part, what they can do by then, in a few words. Else \"\" or 0.
bring: for a trip, what to bring; for a goal, what helps; else what they'll need: up to five, a few words each.
bookings: what a trip needs booked, and when, if they said.
watch: up to three things to watch out for, one short sentence each.
check_in: for a goal, when to ask how it's going and about what, in a few words; else \"\".
Leave anything you don't know empty.";

// What of the talk before the ask the layout reads: a trip's dates and budget may have come a few turns before it.
const TALK_CHARS: usize = 1_500;

/// What the layout is written from: the talk the plan came from, as an advice search reads it but further back, then
/// the plan.
pub fn to_write(history: &[Message], said: &str, plan: &str) -> String {
    format!("{}\n\nThe plan: {plan}", advice::talk_within(history, said, TALK_CHARS))
}

/// What the Mind may write: a trip of six steps came to about 400 tokens, and a goal laid out a week at a phase ran past
/// 1,024 and broke off (30 Nov).
pub const TOKENS: i32 = 1_536;

// A goal of more weeks than this, or a trip of more days, isn't laid out in them; the schema offers a step a week up to
// a year.
const MOST_WEEKS: u32 = 104;
const MOST_WEEK_SAID: u32 = 52;
const MOST_DAYS: u32 = 31;
// The most each list holds.
const MOST_BRING: usize = 6;
const MOST_BOOKINGS: usize = 4;
const MOST_WATCH: usize = 3;
// The most characters each part may run to; a longer one isn't the few words asked for, and goes.
const MOST_GOAL: usize = 200;
const MOST_FACT: usize = 60;
const MOST_NAME: usize = 40;
const MOST_TIME: usize = 16;
const MOST_DETAIL: usize = 40;
const MOST_ITEM: usize = 60;
const MOST_SENTENCE: usize = 140;
const MOST_CHECK_IN: usize = 120;

/// The writing call's schema: one entry for each of the plan's `steps`, in order, which UFren couldn't leave out when it
/// grouped them itself (it wrote one group of step 1 in 24 layouts of 31, 30 Nov); and a day or a week no later than the
/// trip or the goal their words give (`theirs`, on `today`), as UFren gave a three-day trip five days.
pub fn schema(steps: usize, theirs: &str, today: Date) -> Value {
    let most_day = days_said(theirs).unwrap_or(MOST_DAYS).min(MOST_DAYS);
    let most_week = weeks_said(theirs, today).unwrap_or(MOST_WEEK_SAID).min(MOST_WEEK_SAID);
    let text = json!({ "type": "string" });
    let step = json!({
        "type": "object",
        "properties": {
            "phase": text,
            "day": { "type": "integer", "enum": (0..=most_day).collect::<Vec<_>>() },
            "week": { "type": "integer", "enum": (0..=most_week).collect::<Vec<_>>() },
            "time": text,
            "place": text,
            "note": text,
            "checkpoint": text
        },
        "required": ["phase", "day", "week", "time", "place", "note", "checkpoint"],
        "additionalProperties": false
    });
    let booking = json!({
        "type": "object",
        "properties": { "what": text, "when": text },
        "required": ["what", "when"],
        "additionalProperties": false
    });
    json!({
        "type": "object",
        "properties": {
            "form": { "type": "string", "enum": ["trip", "goal", "steps"] },
            "goal": text,
            "start": text,
            "end": text,
            "where": text,
            "budget": text,
            "finish": text,
            "effort": text,
            "steps": { "type": "array", "minItems": steps, "maxItems": steps, "items": step },
            "bring": { "type": "array", "maxItems": MOST_BRING, "items": text },
            "bookings": { "type": "array", "maxItems": MOST_BOOKINGS, "items": booking },
            "watch": { "type": "array", "maxItems": MOST_WATCH, "items": text },
            "check_in": text
        },
        "required": [
            "form", "goal", "start", "end", "where", "budget", "finish", "effort", "steps", "bring", "bookings", "watch", "check_in"
        ],
        "additionalProperties": false
    })
}

/// What a plan is laid out as.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Form {
    Trip,
    Goal,
    #[default]
    Steps,
}

impl Form {
    pub fn name(self) -> &'static str {
        match self {
            Form::Trip => "trip",
            Form::Goal => "goal",
            Form::Steps => "steps",
        }
    }
}

/// A plan's layout as kept: what the Mind wrote, held to the talk. Empty text is something it didn't know.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Layout {
    pub form: Form,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub goal: String,
    /// A trip's first and last days, as "2027-03-10".
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub start: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub end: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub place: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub budget: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub finish: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub effort: String,
    pub phases: Vec<Phase>,
    /// A step's time, place and note, by its number from 1.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub details: BTreeMap<usize, Detail>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bring: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bookings: Vec<Booking>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub watch: Vec<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub check_in: String,
}

/// A group of steps: what it's for, its steps numbered from 1 and in order, a trip's day it's on (0 for the time before),
/// a goal's weeks (0 when the goal isn't laid out in weeks), and what a goal's should reach.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Phase {
    pub name: String,
    pub steps: Vec<usize>,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub day: u32,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub weeks: u32,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub checkpoint: String,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Detail {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub time: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub place: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
}

/// Something a trip needs booked, and when, as they said it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Booking {
    pub what: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub when: String,
}

/// What the Mind wrote, as the schema shapes it.
#[derive(Deserialize)]
struct Written {
    #[serde(default)]
    form: String,
    #[serde(default)]
    goal: String,
    #[serde(default)]
    start: String,
    #[serde(default)]
    end: String,
    #[serde(default, rename = "where")]
    place: String,
    #[serde(default)]
    budget: String,
    #[serde(default)]
    finish: String,
    #[serde(default)]
    effort: String,
    #[serde(default)]
    steps: Vec<WrittenStep>,
    #[serde(default)]
    bring: Vec<String>,
    #[serde(default)]
    bookings: Vec<Booking>,
    #[serde(default)]
    watch: Vec<String>,
    #[serde(default)]
    check_in: String,
}

#[derive(Deserialize)]
struct WrittenStep {
    #[serde(default)]
    phase: String,
    #[serde(default)]
    day: u32,
    #[serde(default)]
    week: u32,
    #[serde(default)]
    time: String,
    #[serde(default)]
    place: String,
    #[serde(default)]
    note: String,
    #[serde(default)]
    checkpoint: String,
}

/// Their words in a talk, without Fren's or the notes under theirs: what a fact said to be theirs must come from.
pub fn theirs(history: &[Message], said: &str) -> String {
    let lines = history.iter().filter(|message| message.role == "user").filter_map(|message| message.content.lines().next());
    lines.chain([said]).collect::<Vec<_>>().join("\n")
}

/// The layout from what the Mind `written` for a plan of `steps` steps, held to the talk: `theirs` is their words (a
/// budget, a trip's days and a booking's time must be in them) and `talk` the whole talk and the plan (a goal's finish
/// line's numbers must be in it). Its steps in phases, in order; a trip by its days or a goal by its weeks, or else
/// laid out as steps; and anything too long for what it is, gone. None when it isn't the schema's, or gives no steps.
pub fn checked(written: &str, steps: usize, theirs: &str, talk: &str, made: Date) -> Option<Layout> {
    let written: Written = serde_json::from_str(first_value(written.trim())).ok()?;
    let each = &written.steps[..written.steps.len().min(steps)];
    let said = numbers(theirs);
    // Days or weeks that go back, or past the trip's length they gave, say nothing of when; a step on no day (packing,
    // booking) may come anywhere, as UFren put packing last.
    let on_days: Vec<u32> = each.iter().map(|step| step.day).filter(|day| *day > 0).collect();
    let most_day = days_said(theirs).unwrap_or(MOST_DAYS).min(MOST_DAYS);
    let days = on_days.windows(2).all(|pair| pair[1] >= pair[0]) && on_days.iter().all(|day| *day <= most_day);
    let weeks = each.windows(2).all(|pair| pair[1].week >= pair[0].week);
    // A trip is laid out by its days, and one without is steps, as a move to a city is. A goal is laid out over the weeks
    // their words give it: UFren called a bakery's plan and a move goals too, and laid an eight-week plan over one week.
    let span = weeks_said(theirs, made);
    let form = match written.form.as_str() {
        "trip" if days && !on_days.is_empty() => Form::Trip,
        "goal" if span.is_some() => Form::Goal,
        _ => Form::Steps,
    };
    let (mut phases, details) = phased(each, steps, form, weeks, span)?;
    // A phase a step says nothing a checklist doesn't: UFren headed each of a bakery's six steps with the step again.
    if form == Form::Steps && phases.len() == steps {
        phases.clear();
    }
    if let Some(span) = span.filter(|_| form == Form::Goal) {
        let lengths: Vec<u32> = phases.iter().map(|phase| phase.weeks).collect();
        for (phase, weeks) in phases.iter_mut().zip(spread(&lengths, span)) {
            phase.weeks = weeks;
        }
    }
    let trip = form == Form::Trip;
    let goal = form == Form::Goal;
    let given = |date: &Date| trip && said.contains(&date.day().to_string());
    let start = date_said(&written.start, made).filter(given);
    let end = start.and_then(|start| {
        let end = date_said(&written.end, start).filter(given)?;
        let days = start.until(end).ok()?.get_days();
        (1..MOST_DAYS as i32).contains(&days).then_some(end)
    });
    let iso = |date: Option<Date>| date.map(|date| date.to_string()).unwrap_or_default();
    let budget = tidy(&written.budget, MOST_FACT);
    let budget = if !numbers(&budget).is_empty() && numbers(&budget).is_subset(&said) { budget } else { String::new() };
    let finish = told(&written.finish, MOST_FACT);
    let finish = if goal && numbers(&finish).is_subset(&numbers(talk)) { finish } else { String::new() };
    let effort = told(&written.effort, MOST_FACT);
    let effort = if goal && PER.iter().any(|per| effort.to_lowercase().contains(per)) { effort } else { String::new() };
    let bookings = if trip {
        let booked = written.bookings.iter().filter_map(|booking| {
            let what = told(&booking.what, MOST_ITEM);
            let when = tidy(&booking.when, MOST_FACT);
            let when = if numbers(&when).is_subset(&said) { when } else { String::new() };
            (!what.is_empty()).then_some(Booking { what, when })
        });
        unique(booked.collect(), |booking| booking.what.to_lowercase(), MOST_BOOKINGS)
    } else {
        Vec::new()
    };
    let items = |items: &[String], most_each: usize, sentences: bool| -> Vec<String> {
        let tidied = items.iter().map(|item| if sentences { sentence(item, most_each) } else { told(item, most_each) });
        unique(tidied.filter(|item| !item.is_empty()).collect(), |item| item.to_lowercase(), usize::MAX)
    };
    Some(Layout {
        form,
        goal: sentence(&written.goal, MOST_GOAL),
        start: iso(start),
        end: iso(end),
        place: if trip { told(&written.place, MOST_FACT) } else { String::new() },
        budget,
        finish,
        effort,
        phases,
        details,
        bring: items(&written.bring, MOST_ITEM, false).into_iter().take(MOST_BRING).collect(),
        bookings,
        watch: items(&written.watch, MOST_SENTENCE, true).into_iter().take(MOST_WATCH).collect(),
        check_in: if goal { told(&written.check_in, MOST_CHECK_IN) } else { String::new() },
    })
}

/// The plan's steps in phases, as each was written, and each step's details. A phase is a run of steps in the same part
/// and, for a trip, on the same day, for a goal, starting in the same week; a step with no part joins the one before it.
/// A goal's phase is weighed by the weeks to the next one's start, the last by those left of the `span` they gave, and its
/// checkpoint is the last its steps give. Steps the Mind left out join the last phase. None when it wrote none.
fn phased(
    written: &[WrittenStep],
    steps: usize,
    form: Form,
    weeks: bool,
    span: Option<u32>,
) -> Option<(Vec<Phase>, BTreeMap<usize, Detail>)> {
    let (mut phases, mut starts, mut details): (Vec<Phase>, Vec<u32>, _) = (Vec::new(), Vec::new(), BTreeMap::new());
    for (i, step) in written.iter().enumerate() {
        let number = i + 1;
        let detail =
            Detail { time: tidy(&step.time, MOST_TIME), place: tidy(&step.place, MOST_DETAIL), note: tidy(&step.note, MOST_DETAIL) };
        if detail != Detail::default() {
            details.insert(number, detail);
        }
        let name = told(&step.phase, MOST_NAME);
        let day = if form == Form::Trip { step.day } else { 0 };
        let week = if form == Form::Goal && weeks { step.week } else { 0 };
        let joins = phases.last().zip(starts.last()).is_some_and(|(phase, start)| {
            (name.is_empty() || name.eq_ignore_ascii_case(&phase.name)) && day == phase.day && week == *start
        });
        if !joins {
            phases.push(Phase { name, day, ..Phase::default() });
            starts.push(week);
        }
        let phase = phases.last_mut()?;
        phase.steps.push(number);
        let checkpoint = told(&step.checkpoint, MOST_ITEM);
        if form == Form::Goal && !checkpoint.is_empty() {
            phase.checkpoint = checkpoint;
        }
    }
    let last = phases.last_mut()?;
    last.steps.extend(written.len() + 1..=steps);
    if form == Form::Goal {
        let end = span.unwrap_or(0).max(starts.last().copied().unwrap_or(0));
        for (at, phase) in phases.iter_mut().enumerate() {
            let until = starts.get(at + 1).copied().unwrap_or(end + 1);
            phase.weeks = if starts[at] == 0 { 1 } else { until.saturating_sub(starts[at]).max(1) };
        }
    }
    Some((phases, details))
}

/// `total` weeks shared among phases as the Mind weighed them (one it gave none counts as one), each at least a week:
/// eight weeks over phases written 1, 1 and 2 are 2, 2 and 4. Never fewer weeks than phases.
fn spread(written: &[u32], total: u32) -> Vec<u32> {
    let total = total.max(written.len() as u32);
    let weights: Vec<u32> = written.iter().map(|weeks| (*weeks).max(1)).collect();
    let all: u32 = weights.iter().sum();
    let share = |at: usize| f64::from(total) * f64::from(weights[at]) / f64::from(all);
    let mut weeks: Vec<u32> = (0..weights.len()).map(|at| (share(at).floor() as u32).max(1)).collect();
    // What rounding left goes a week at a time to the phase furthest below its share, or comes from the one most above it.
    let gap = |weeks: &[u32], at: usize| share(at) - f64::from(weeks[at]);
    while weeks.iter().sum::<u32>() < total {
        // Of phases as far below, the earliest.
        let at = (0..weeks.len()).rev().max_by(|a, b| gap(&weeks, *a).total_cmp(&gap(&weeks, *b))).unwrap_or(0);
        weeks[at] += 1;
    }
    while weeks.iter().sum::<u32>() > total {
        let Some(at) = (0..weeks.len()).filter(|at| weeks[*at] > 1).min_by(|a, b| gap(&weeks, *a).total_cmp(&gap(&weeks, *b))) else {
            break;
        };
        weeks[at] -= 1;
    }
    weeks
}

// How a goal's time is said, a day or a week at a time: UFren wrote how long the whole of it takes ("One week") there.
const PER: &[&str] = &[
    "a day",
    "a week",
    "a month",
    "per day",
    "per week",
    "per month",
    "each day",
    "each week",
    "every day",
    "every week",
    "daily",
    "weekly",
];

const NUMBER_WORDS: [&str; 12] = ["one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten", "eleven", "twelve"];

/// How many weeks their words give a plan, the latest first: "in eight weeks", "over the next three months", "a 12-week
/// plan", or a month it's for or by ("by June", "a half marathon in April"), counted from `today` to the month's first.
/// None when they give none.
pub fn weeks_said(theirs: &str, today: Date) -> Option<u32> {
    theirs.lines().rev().find_map(|line| weeks_in(line, today))
}

fn weeks_in(line: &str, today: Date) -> Option<u32> {
    let words: Vec<String> = line
        .split(|c: char| c.is_whitespace() || matches!(c, ',' | '.' | '?' | '!' | ';' | ':'))
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
        .collect();
    let counted = |n: &str, unit: &str| {
        let n = n.parse::<u32>().ok().or_else(|| NUMBER_WORDS.iter().position(|word| *word == n).map(|at| at as u32 + 1))?;
        let weeks = match unit.trim_end_matches('s') {
            "week" => n,
            "month" => (f64::from(n) * 52.0 / 12.0).round() as u32,
            "year" => n * 52,
            _ => return None,
        };
        (1..=MOST_WEEKS).contains(&weeks).then_some(weeks)
    };
    words.iter().enumerate().find_map(|(at, word)| {
        // "an 8-week plan"
        if let Some((n, unit)) = word.split_once('-')
            && let Some(weeks) = counted(n, unit)
        {
            return Some(weeks);
        }
        let lead = at.checked_sub(1).map(|before| words[before].as_str());
        if matches!(lead, Some("in" | "within" | "over" | "next"))
            && let Some(weeks) = words.get(at + 1).and_then(|unit| counted(word, unit))
        {
            return Some(weeks);
        }
        let month = MONTHS.iter().position(|name| word.len() >= 3 && name.starts_with(word.as_str()))?;
        if !matches!(lead, Some("by" | "before" | "until" | "in")) {
            return None;
        }
        let first = [today.year(), today.year() + 1]
            .into_iter()
            .find_map(|year| Date::new(year, month as i8 + 1, 1).ok().filter(|first| *first > today))?;
        let days = today.until(first).ok()?.get_days();
        u32::try_from((days + 6) / 7).ok().filter(|weeks| (1..=MOST_WEEKS).contains(weeks))
    })
}

/// A part tidied: one line and its quotes off; empty when it's longer than `most`, so not the few words asked for.
fn tidy(text: &str, most: usize) -> String {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let text = text.trim_matches(['"', '\'', '“', '”', '‘', '’']).trim();
    if text.chars().count() > most || text.chars().all(|c| !c.is_alphanumeric()) {
        return String::new();
    }
    text.to_string()
}

/// A part that starts a line, tidied, its first letter a capital.
fn told(text: &str, most: usize) -> String {
    capital(&tidy(text, most))
}

/// A part that should be a sentence: its first one, ending on its stop; empty when that's longer than `most`.
fn sentence(text: &str, most: usize) -> String {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let first = text
        .char_indices()
        .find(|&(at, c)| matches!(c, '.' | '!' | '?') && text[at + 1..].starts_with(' '))
        .map_or(text.as_str(), |(at, _)| &text[..=at]);
    let tidied = told(first, most);
    match tidied.chars().last() {
        None => String::new(),
        Some('.' | '!' | '?') => tidied,
        Some(_) => format!("{tidied}."),
    }
}

/// Up to `most` of them, the first of any two that `key` makes the same.
fn unique<T>(items: Vec<T>, key: impl Fn(&T) -> String, most: usize) -> Vec<T> {
    let mut keys = HashSet::new();
    items.into_iter().filter(|item| keys.insert(key(item))).take(most).collect()
}

fn capital(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map(|first| first.to_uppercase().chain(chars).collect()).unwrap_or_default()
}

/// The numbers in a text as written, without thousands' commas or leading zeros: "KSh 80,000" holds "80000" and "08:30"
/// holds "8" and "30".
fn numbers(text: &str) -> HashSet<String> {
    report::numbers(text)
        .into_iter()
        .map(|number| {
            let trimmed = number.trim_start_matches('0');
            if trimmed.is_empty() || trimmed.starts_with('.') { format!("0{trimmed}") } else { trimmed.to_string() }
        })
        .collect()
}

pub(crate) const MONTHS: [&str; 12] =
    ["january", "february", "march", "april", "may", "june", "july", "august", "september", "october", "november", "december"];

const WEEKDAYS: [&str; 7] = ["monday", "tuesday", "wednesday", "thursday", "friday", "saturday", "sunday"];

/// How many days their words give a trip, the latest first: "three days in Kyoto", "a 4-day trip", "Friday to Sunday",
/// "from the 10th to the 14th", or three at most for a weekend. None when they give none.
pub fn days_said(theirs: &str) -> Option<u32> {
    theirs.lines().rev().find_map(days_in)
}

fn days_in(line: &str) -> Option<u32> {
    let words: Vec<String> = line
        .split(|c: char| c.is_whitespace() || matches!(c, ',' | '.' | '?' | '!' | ';' | ':'))
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
        .collect();
    let count = |n: &str| {
        let n = n.parse::<u32>().ok().or_else(|| NUMBER_WORDS.iter().position(|word| *word == n).map(|at| at as u32 + 1))?;
        (1..=MOST_DAYS).contains(&n).then_some(n)
    };
    let weekday = |word: &str| WEEKDAYS.iter().position(|day| word.len() >= 3 && day.starts_with(word));
    let to = |word: Option<&String>| matches!(word.map(String::as_str), Some("to" | "till" | "until" | "through"));
    words.iter().enumerate().find_map(|(at, word)| {
        let next = |ahead: usize| words.get(at + ahead);
        if word == "weekend" {
            return Some(3);
        }
        if let Some((n, unit)) = word.split_once('-')
            && unit.trim_end_matches('s') == "day"
        {
            return count(n);
        }
        if next(1).is_some_and(|unit| unit.trim_end_matches('s') == "day") {
            return count(word);
        }
        if let Some(first) = weekday(word)
            && to(next(1))
            && let Some(last) = next(2).and_then(|day| weekday(day))
        {
            return Some((last + 7 - first) as u32 % 7 + 1);
        }
        let first = day_number(word)?;
        let last = if next(2).is_some_and(|word| word == "the") { next(3) } else { next(2) };
        let last = last.and_then(|word| day_number(word)).filter(|last| *last >= first && to(next(1)))?;
        Some((last - first) as u32 + 1)
    })
}

/// A day of a month as written: "10", "10th", "1st", or the first of "10–14".
pub(crate) fn day_number(word: &str) -> Option<i8> {
    let digits = &word[..word.len() - word.trim_start_matches(|c: char| c.is_ascii_digit()).len()];
    let rest = &word[digits.len()..];
    let counted = matches!(rest, "" | "st" | "nd" | "rd" | "th") || rest.starts_with(['-', '–']);
    digits.parse::<i8>().ok().filter(|day| counted && (1..=31).contains(day))
}

/// The date a text names: a day and a month in either order ("10 March", "March 10th", "the 10th of Mar", the first of
/// "10–14 March") or "2027-03-10". Its year is the one the text gives, or else the first that doesn't put it more than a
/// week before `made`. None when it names no date, or one that doesn't exist.
pub fn date_said(text: &str, made: Date) -> Option<Date> {
    let words: Vec<String> = text
        .split(|c: char| c.is_whitespace() || matches!(c, ',' | '.' | '/'))
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
        .collect();
    if let Some(iso) = words.iter().find_map(|word| word.parse::<Date>().ok()) {
        return Some(iso);
    }
    let month = |word: &str| MONTHS.iter().position(|name| word.len() >= 3 && name.starts_with(word));
    let day = day_number;
    let year = words.iter().find_map(|word| word.parse::<i16>().ok().filter(|year| (2000..=2100).contains(year)));
    // "May" may be a month or a verb: the first month with a day beside it counts.
    let (month, day) = words.iter().enumerate().find_map(|(at, word)| {
        let month = month(word)? as i8 + 1;
        let before = |back: usize| at.checked_sub(back).and_then(|i| words.get(i));
        let day = words.get(at + 1).and_then(|word| day(word)).or_else(|| before(1).and_then(|word| day(word))).or_else(|| {
            // "the 10th of March"
            (before(1).map(String::as_str) == Some("of")).then(|| before(2).and_then(|word| day(word))).flatten()
        })?;
        Some((month, day))
    })?;
    match year {
        Some(year) => Date::new(year, month, day).ok(),
        None => [made.year(), made.year() + 1]
            .into_iter()
            .filter_map(|year| Date::new(year, month, day).ok())
            .find(|date| made.checked_sub(7.days()).is_ok_and(|week_before| *date >= week_before)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TALK: &str = "Earlier:\nThey: I'm going to Lamu from the 10th to the 14th of March, about 80,000 shillings all in.\n\
                        Friend: Lamu in March is hot and slow, which is the point.\n\nThey ask now: Make me a plan for it.\n\n\
                        The plan: For Lamu: 1. Book the flight to Manda this week. 2. Pack light. 3. Land at Manda and take the \
                        boat to Shela. 4. Walk the old town early. 5. Take a dhow at sunset. I guessed you fly from Nairobi.";
    const THEIRS: &str = "I'm going to Lamu from the 10th to the 14th of March, about 80,000 shillings all in.\nMake me a plan for it.";

    fn made() -> Date {
        Date::new(2026, 11, 24).unwrap()
    }

    /// A step as the schema has the Mind write it.
    fn step(phase: &str, day: u32, week: u32, time: &str, place: &str, note: &str, checkpoint: &str) -> Value {
        json!({ "phase": phase, "day": day, "week": week, "time": time, "place": place, "note": note, "checkpoint": checkpoint })
    }

    /// A layout as the schema has the Mind write it, of `form` and its `steps`, with nothing else known.
    fn written(form: &str, steps: Vec<Value>) -> String {
        json!({ "form": form, "goal": "", "start": "", "end": "", "where": "", "budget": "", "finish": "", "effort": "",
            "steps": steps, "bring": [], "bookings": [], "watch": [], "check_in": "" })
        .to_string()
    }

    // What UFren could write for the trip above: before going, then a day each, its days as numbered.
    fn trip_on(days: [u32; 3]) -> String {
        json!({
            "form": "trip",
            "goal": "Four easy days: the beach at Shela, the old town on foot, and a dhow at sunset",
            "start": "10 March",
            "end": "14th March",
            "where": "Lamu, Kenya",
            "budget": "KSh 80,000",
            "finish": "", "effort": "",
            "steps": [
                step("Before you go", 0, 0, "", "", "", ""),
                step("Before you go", 0, 0, "", "", "one small bag", ""),
                step("Arrive", days[0], 0, "09:40", "Manda jetty", "10 min", ""),
                step("The old town", days[1], 0, "07:30", "Lamu Fort", "3 h", ""),
                step("The old town", days[2], 0, "17:30", "", "book a day ahead", "")
            ],
            "bring": ["Passport or ID", "Cash for the boats", "Sandals", "Hat and sunscreen", "sandals"],
            "bookings": [ { "what": "Flight to Manda", "when": "Wed 10 Mar · 08:30" }, { "what": "Room in Shela", "when": "4 nights" } ],
            "watch": ["Sunset dhows fill up in March: book the day before.", "The midday sun is strong: walk early or late."],
            "check_in": "Every evening"
        })
        .to_string()
    }

    fn trip_written() -> String {
        trip_on([1, 2, 2])
    }

    #[test]
    fn a_trip_is_held_to_what_they_said() {
        let layout = checked(&trip_written(), 5, THEIRS, TALK, made()).unwrap();
        assert_eq!(layout.form, Form::Trip);
        assert_eq!(layout.goal, "Four easy days: the beach at Shela, the old town on foot, and a dhow at sunset.");
        assert_eq!((layout.start.as_str(), layout.end.as_str()), ("2027-03-10", "2027-03-14"));
        assert_eq!((layout.place.as_str(), layout.budget.as_str()), ("Lamu, Kenya", "KSh 80,000"));
        assert_eq!(
            layout.phases.iter().map(|phase| (phase.name.as_str(), phase.steps.clone(), phase.day)).collect::<Vec<_>>(),
            [("Before you go", vec![1, 2], 0), ("Arrive", vec![3], 1), ("The old town", vec![4, 5], 2)]
        );
        assert!(layout.phases.iter().all(|phase| phase.weeks == 0 && phase.checkpoint.is_empty()));
        assert_eq!(layout.details[&3], Detail { time: "09:40".into(), place: "Manda jetty".into(), note: "10 min".into() });
        assert_eq!(layout.bring, ["Passport or ID", "Cash for the boats", "Sandals", "Hat and sunscreen"], "the same thing once");
        assert_eq!(layout.bookings[0].when, "", "they never said 08:30");
        assert_eq!(layout.bookings[1].when, "", "nor 4 nights, though it's right");
        assert_eq!(layout.check_in, "", "a trip has no check-in");
    }

    #[test]
    fn a_budget_or_a_day_they_never_gave_goes() {
        let written = trip_written().replace("KSh 80,000", "KSh 50,000").replace("10 March", "12 March");
        let layout = checked(&written, 5, THEIRS, TALK, made()).unwrap();
        assert_eq!((layout.budget.as_str(), layout.start.as_str(), layout.end.as_str()), ("", "", ""), "no start, so no end");
        let before = trip_written().replace("14th March", "9 March");
        assert_eq!(checked(&before, 5, THEIRS, TALK, made()).unwrap().end, "", "an end before the start");
        let unpriced = trip_written().replace("KSh 80,000", "Not much");
        assert_eq!(checked(&unpriced, 5, THEIRS, TALK, made()).unwrap().budget, "", "a budget is a number they gave");
    }

    #[test]
    fn a_trip_with_no_days_or_days_going_back_is_laid_out_as_steps() {
        for days in [[0, 0, 0], [2, 1, 1]] {
            let layout = checked(&trip_on(days), 5, THEIRS, TALK, made()).unwrap();
            assert_eq!((layout.form, layout.start.as_str(), layout.place.as_str(), layout.bookings.len()), (Form::Steps, "", "", 0));
            assert!(layout.phases.iter().all(|phase| phase.day == 0), "{days:?}");
            assert_eq!(layout.budget, "KSh 80,000", "any plan keeps the budget they gave");
        }
    }

    #[test]
    fn a_phase_is_a_run_of_steps_in_the_same_part() {
        let parts = |names: &[&str]| names.iter().map(|name| step(name, 0, 0, "", "", "", "")).collect::<Vec<_>>();
        let phases = |layout: Layout| layout.phases.iter().map(|phase| (phase.name.clone(), phase.steps.clone())).collect::<Vec<_>>();
        let named = checked(&written("steps", parts(&["Start", "start", "", "Then", "Then"])), 5, "", "", made()).unwrap();
        assert_eq!(phases(named), [("Start".to_string(), vec![1, 2, 3]), ("Then".to_string(), vec![4, 5])], "no part joins the one before");
        let short = checked(&written("steps", parts(&["Start", "Then"])), 4, "", "", made()).unwrap();
        assert_eq!(phases(short), [("Start".to_string(), vec![1]), ("Then".to_string(), vec![2, 3, 4])], "steps left out join the last");
        let long = checked(&written("steps", parts(&["Start", "Start", "More"])), 2, "", "", made()).unwrap();
        assert_eq!(phases(long), [("Start".to_string(), vec![1, 2])], "no more steps than the plan's");
        assert_eq!(checked(&written("steps", Vec::new()), 3, "", "", made()), None, "no steps");
        assert_eq!(checked("{\"form\": \"trip\"", 3, "", "", made()), None, "not the schema's");
    }

    fn goal(weeks: [u32; 2]) -> String {
        json!({ "form": "goal", "goal": "From 2 km to 10 km.", "start": "", "end": "", "where": "Home", "budget": "",
            "finish": "10 km, no walking", "effort": "About 3 h a week", "steps": [
                step("Build the habit", 2, weeks[0], "", "", "", "3 km without stopping"),
                step("Go longer", 0, weeks[1], "Mornings", "", "", "6 km without stopping") ],
            "bring": ["Running shoes that fit"], "bookings": [{ "what": "A race", "when": "" }], "watch": [], "check_in": "Sundays at 6 pm" })
        .to_string()
    }

    const RUN: &str = "They ask now: Help me get to 10 km in eight weeks. The plan: 1. Run 2 km. 2. Run 6 km.";
    const RUN_THEIRS: &str = "I can run about 2 km.\nHelp me get to 10 km in eight weeks.";

    #[test]
    fn steps_in_a_phase_each_are_left_as_a_checklist() {
        let parts = |names: &[&str]| names.iter().map(|name| step(name, 0, 0, "", "", "", "")).collect::<Vec<_>>();
        let each = checked(&written("steps", parts(&["Choose a location", "Start a menu", "Open"])), 3, "", "", made()).unwrap();
        assert!(each.phases.is_empty());
        let grouped = checked(&written("steps", parts(&["At home", "At home", "At the market"])), 3, "", "", made()).unwrap();
        assert_eq!(grouped.phases.len(), 2);
        let weekly = (1..=3).map(|week| step("Run", 0, week, "", "", "", "")).collect();
        assert_eq!(checked(&written("goal", weekly), 3, RUN_THEIRS, RUN, made()).unwrap().phases.len(), 3, "a goal's weeks stay");
    }

    #[test]
    fn a_goal_is_laid_out_over_the_weeks_they_gave_it() {
        let layout = checked(&goal([1, 3]), 2, RUN_THEIRS, RUN, made()).unwrap();
        assert_eq!(layout.form, Form::Goal);
        assert_eq!(layout.phases.iter().map(|phase| (phase.weeks, phase.day)).collect::<Vec<_>>(), [(2, 0), (6, 0)]);
        assert_eq!(
            layout.phases.iter().map(|phase| phase.checkpoint.as_str()).collect::<Vec<_>>(),
            ["3 km without stopping", "6 km without stopping"]
        );
        assert_eq!((layout.place.as_str(), layout.bookings.len(), layout.check_in.as_str()), ("", 0, "Sundays at 6 pm"));
        assert_eq!((layout.finish.as_str(), layout.effort.as_str()), ("10 km, no walking", "About 3 h a week"));
        let unweighed = checked(&goal([0, 0]), 2, RUN_THEIRS, RUN, made()).unwrap();
        assert_eq!(unweighed.phases.iter().map(|phase| phase.weeks).collect::<Vec<_>>(), [4, 4], "even, with no weeks written");
        let back = checked(&goal([3, 1]), 2, RUN_THEIRS, RUN, made()).unwrap();
        assert_eq!(back.phases.iter().map(|phase| phase.weeks).collect::<Vec<_>>(), [4, 4], "weeks going back say nothing");
        let far = checked(&goal([1, 3]).replace("10 km, no walking", "42 km"), 2, RUN_THEIRS, RUN, made()).unwrap();
        assert_eq!(far.finish, "", "a finish line's numbers come from the talk");
        let long = checked(&goal([1, 3]).replace("About 3 h a week", "One week"), 2, RUN_THEIRS, RUN, made()).unwrap();
        assert_eq!(long.effort, "", "how long it takes a week, not how long it takes");
    }

    #[test]
    fn a_step_a_week_is_a_phase_a_week() {
        // UFren's eight weeks of running, each its own step (30 Nov).
        let steps = (1..=8).map(|week| step("Build endurance", 1, week, "morning", "", "", &format!("Run {} km", week + 2))).collect();
        let layout = checked(&written("goal", steps), 8, RUN_THEIRS, RUN, made()).unwrap();
        assert_eq!(layout.phases.iter().map(|phase| phase.steps.clone()).collect::<Vec<_>>(), (1..=8).map(|n| vec![n]).collect::<Vec<_>>());
        assert!(layout.phases.iter().all(|phase| phase.weeks == 1 && phase.day == 0));
        assert_eq!((layout.phases[7].checkpoint.as_str(), layout.details.len()), ("Run 10 km", 8));
    }

    #[test]
    fn a_goal_they_gave_no_time_is_laid_out_as_steps() {
        let talk = "They ask now: Help me open a bakery. The plan: 1. Bake. 2. Sell.";
        let layout = checked(&goal([2, 3]), 2, "Help me open a bakery.", talk, made()).unwrap();
        assert_eq!(layout.form, Form::Steps);
        assert!(layout.phases.iter().all(|phase| phase.weeks == 0 && phase.checkpoint.is_empty()));
        assert_eq!((layout.finish.as_str(), layout.effort.as_str(), layout.check_in.as_str()), ("", "", ""));
    }

    #[test]
    fn weeks_are_read_from_the_span_they_gave() {
        let today = Date::new(2026, 11, 30).unwrap();
        for (said, weeks) in [
            ("Make me a plan to run 10 km in eight weeks.", Some(8)),
            ("Give me a plan to learn conversational Spanish in three months.", Some(13)),
            ("Make me a plan with milestones for the next three months.", Some(13)),
            ("I want a 12-week plan.", Some(12)),
            ("Get me there within 6 weeks.", Some(6)),
            ("I want to save 300,000 shillings by June for a motorbike.\nCan you make me a plan for that?", Some(27)),
            ("I signed up for a half marathon in April.\nGive me a training roadmap.", Some(18)),
            ("I've been running for two years and I run three times a week.", None),
            ("I'm moving to Berlin next year for work.", None),
            ("I may go running.", None),
            ("Help me open a bakery.", None),
        ] {
            assert_eq!(weeks_said(said, today), weeks, "{said}");
        }
    }

    #[test]
    fn a_trips_length_is_read_from_what_they_said() {
        for (said, days) in [
            ("Make me a plan for three days in Kyoto in April.", Some(3)),
            ("We're doing a 4-day trip to Mombasa.", Some(4)),
            ("My partner and I are spending a weekend in Zanzibar, Friday to Sunday.\nPlan it out for us.", Some(3)),
            ("I'm going to Lamu from the 10th to the 14th of March.", Some(5)),
            ("Saturday to Monday at the coast.", Some(3)),
            ("I run three days a week.", Some(3)),
            ("Plan my trip to Berlin.", None),
            ("I'm on the 3rd floor.", None),
        ] {
            assert_eq!(days_said(said), days, "{said}");
        }
    }

    #[test]
    fn a_step_on_no_day_may_come_last_but_days_may_not_go_back_or_past_the_trip() {
        let days = |days: &[u32]| days.iter().map(|day| step("Part", *day, 0, "", "", "", "")).collect::<Vec<_>>();
        let zanzibar = "We're spending a weekend in Zanzibar, Friday to Sunday.";
        let packed = checked(&written("trip", days(&[0, 1, 2, 3, 0])), 5, zanzibar, "", made()).unwrap();
        assert_eq!(packed.form, Form::Trip, "packing last");
        assert_eq!(packed.phases.iter().map(|phase| phase.day).collect::<Vec<_>>(), [0, 1, 2, 3, 0]);
        assert_eq!(checked(&written("trip", days(&[0, 1, 2, 3, 4])), 5, zanzibar, "", made()).unwrap().form, Form::Steps, "a fourth day");
        assert_eq!(checked(&written("trip", days(&[0, 2, 1])), 3, "", "", made()).unwrap().form, Form::Steps, "back a day");
    }

    #[test]
    fn weeks_are_shared_as_the_mind_weighed_them() {
        assert_eq!(spread(&[1, 1, 2], 8), [2, 2, 4]);
        assert_eq!(spread(&[2, 3], 8), [3, 5]);
        assert_eq!(spread(&[0, 0, 0], 26), [9, 9, 8]);
        assert_eq!(spread(&[1], 13), [13]);
        assert_eq!(spread(&[1; 10], 8), [1; 10], "never fewer weeks than phases");
        assert_eq!(spread(&[12, 1], 4), [3, 1]);
    }

    #[test]
    fn dates_are_read_as_they_were_said() {
        let made = made();
        for (said, date) in [
            ("10 March", Some("2027-03-10")),
            ("March 10th", Some("2027-03-10")),
            ("the 10th of Mar", Some("2027-03-10")),
            ("Wed 10 Mar", Some("2027-03-10")),
            ("10–14 March", Some("2027-03-10")),
            ("I may go on 10 March", Some("2027-03-10")),
            ("2027-03-10", Some("2027-03-10")),
            ("10 March 2028", Some("2028-03-10")),
            ("28 November", Some("2026-11-28")),
            ("20 November", Some("2026-11-20")),
            ("10 November", Some("2027-11-10")),
            ("30 February", None),
            ("next Friday", None),
            ("", None),
        ] {
            assert_eq!(date_said(said, made).map(|date| date.to_string()), date.map(String::from), "{said}");
        }
    }

    #[test]
    fn their_words_are_the_first_line_of_each_of_theirs() {
        let history = [
            Message::user("I'm off to Lamu in March.\n(a note under it)".into()),
            Message::assistant(json!({ "say": "Lovely, 40 degrees.", "do": [] }).to_string()),
        ];
        assert_eq!(theirs(&history, "Make me a plan."), "I'm off to Lamu in March.\nMake me a plan.");
    }
}
