//! A plan laid out when it's asked for. Left to itself, the small Mind said it could make one, asked what they wanted, and
//! never wrote it: the engine catches the ask, and a note says to write it now.

use std::ops::Range;

use jiff::civil::Date;
use serde_json::Value;

use crate::Message;
use crate::advice;
use crate::layout::{MONTHS, day_number};
use crate::text::{self, Word};

/// Under their words when they ask for a plan: written now, numbered so the engine can keep it in view, and in one
/// paragraph, since a small Mind that put the list on new lines ended its reply at "Here's a step-by-step guide:".
pub const NOTE: &str = "(They asked you to lay it out, so write it all now, in this reply, as one paragraph with no line breaks: \
                        what it's for in a few words, then four to six steps numbered 1., 2. and so on, each one short \
                        sentence saying what to do and by when. Build it from what they've told you, naming only tools you're \
                        sure of; where you'd need to know more, make your best guess and say what you guessed in one sentence \
                        at the end. Don't ask them anything before it.)";

// What they want laid out. "Plans" too: "make plans for Saturday" asked of Fren is a plan for Saturday.
const PLANS: &[&str] = &[
    "plan",
    "plans",
    "roadmap",
    "road map",
    "timeline",
    "timelines",
    "milestone",
    "milestones",
    "steps",
    "step by step",
    "step-by-step",
    "schedule",
    "checklist",
    "to-do list",
    "todo list",
];

// Verbs that make a plan when one of PLANS follows in the clause: "make a plan", "help me with a roadmap". Those that only
// make one with the word after them ("put together", "draw up") are `makes`'s.
const MAKE: &[&str] = &["make", "create", "write", "draft", "build", "give", "set", "outline", "prepare", "design", "list", "help"];

// Words for drawing it: "sketch the plan" is the sketch skill's, chosen by the Mind.
const DRAWN: &[&str] = &["sketch", "whiteboard", "diagram", "mind map", "picture", "drawing"];
// Where it's drawn, only after "on the" or the like: "put the plan on the board". "The board meeting", "get the team on
// board" and "screen time" ask for a plan.
const DRAWN_ON: &[&str] = &["board", "screen"];

// Words just before a verb that leave it a request: "can you make", "please write", "help me create".
const LEADS: &[&str] = &["you", "please", "me", "us", "fren", "just", "now"];

// What "plan" asked as a verb starts on: "plan my week", not "plan is to leave at six".
const PLANNED: &[&str] = &["my", "a", "an", "the", "our", "out", "it", "this", "that", "me", "us", "everything"];

// Words that point back to a plan just talked about: "can you make it for me?"
const BACK: &[&str] = &["it", "that", "one", "this"];

// A clause of more words than this has moved on from the verb.
const MOST_WORDS: usize = 12;

// A yes to Fren's offer of one.
const GO_AHEAD: &[&str] = &[
    "please do",
    "go ahead",
    "do it",
    "do that",
    "yes please",
    "yes",
    "yeah",
    "yep",
    "yup",
    "sure",
    "okay",
    "ok",
    "alright",
    "all right",
    "go for it",
    "let's do it",
    "let's go",
    "let's see it",
    "please",
    "i'm ready",
    "ready",
];

// Words that turn a yes into a no or a not yet: "okay, not now".
const NOT_YET: &[&str] = &["no", "not", "don't", "dont", "later", "wait", "hold on", "never mind", "nevermind", "stop"];

// A yes runs a few words at most: "Okay, please do it now."
const MOST_YES: usize = 6;

// How Fren offers to do something: "I can create", "let's write", "want me to put together".
const OFFERS: &[&str] = &["i can", "i could", "i'll", "i will", "let's", "let me", "want me to", "shall i", "should i", "we'll", "we can"];

// The fewest steps that make a list worth keeping in view.
const FEWEST: usize = 3;

/// Whether their words ask Fren to lay out a plan now: a plan, steps or milestones asked for, or a yes to Fren's offer of
/// one it didn't write. `last` is Fren's last line.
pub fn asked(said: &str, last: &str) -> bool {
    let words = text::words(said);
    if drawn(&words) {
        return false;
    }
    let back = |at: usize| words.get(at + 1).is_some_and(|next| BACK.contains(&next.lower.as_str())) && wants_one(last);
    let asks = (0..words.len())
        .any(|at| makes(&words, at) && (words[at].lower == "plan" || names_one(&words[at + 1..]) || back(at)) && request(&words, at));
    asks || (goes_ahead(&words) && offered(last))
}

// Steps counted in words, by the small Mind as often as in numbers: "First, … Second, …" and "Step one: … Step two: …".
pub const ORDINALS: &[&str] = &["first", "second", "third", "fourth", "fifth", "sixth", "seventh", "eighth", "ninth", "tenth"];
pub(crate) const NUMBERS: &[&str] = &["one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten"];

/// How many steps a line counts off in order: "1." or "1)", "Step 1:", "First," or "Step one:" on. 0 when it counts none.
pub fn steps(say: &str) -> usize {
    markers(say).len()
}

// Words before a step's number that make it the step's own time: "Week 2: Run 4 km".
const LABELS: &[&str] = &["week", "day", "month", "phase"];

/// Where each step's number is in a line, in order, a "Step" before it included. One after a word of LABELS is where the
/// step starts, the label kept with it: UFren's "Week 1: … Week 2: …" left "Week" at the end of the step before.
fn markers(say: &str) -> Vec<Range<usize>> {
    let mut found: Vec<Range<usize>> = Vec::new();
    let mut before: Option<(usize, &str)> = None;
    for (at, token) in say.split_whitespace().map(|token| (token.as_ptr() as usize - say.as_ptr() as usize, token)) {
        if counts(token, found.len() + 1) {
            let labelled = before.filter(|(_, word)| LABELS.contains(&word.to_lowercase().as_str()));
            let start = before.filter(|(_, word)| word.eq_ignore_ascii_case("step")).map_or(at, |(start, _)| start);
            found.push(labelled.map_or(start..at + token.len(), |(label, _)| label..label));
        }
        before = Some((at, token));
    }
    found
}

/// Whether a word is the number of step `next`.
fn counts(token: &str, next: usize) -> bool {
    let word = token.trim_end_matches(['.', ')', ':', ',']);
    let marked = |marks: &[char]| token[word.len()..].starts_with(marks);
    let said = word.to_lowercase();
    let named = |names: &[&str]| names.get(next - 1) == Some(&said.as_str());
    (word.parse::<usize>() == Ok(next) && marked(&['.', ')', ':']))
        || (named(ORDINALS) && marked(&[',', ':']))
        || (named(NUMBERS) && marked(&[':']))
}

/// A plan as Fren laid it out: its title, its steps, and what it said after them.
#[derive(Debug, PartialEq)]
pub struct LaidOut {
    pub topic: String,
    pub steps: Vec<String>,
    pub after: String,
}

/// The plan in a reply, split at its steps' numbers; none with fewer than three steps. The last step is its first
/// sentence, since the guess the note asks for comes after it. It's titled "Plan" until the Mind titles it (`TITLE`).
pub fn laid_out(say: &str) -> Option<LaidOut> {
    let marks = markers(say);
    if marks.len() < FEWEST {
        return None;
    }
    let tidy = |text: &str| capital(text.trim().trim_end_matches([',', ';']).trim());
    let mut steps: Vec<String> = marks.windows(2).map(|pair| tidy(&say[pair[0].end..pair[1].start])).collect();
    let (last, after) = first_sentence(&say[marks[marks.len() - 1].end..]);
    steps.push(tidy(last));
    Some(LaidOut { topic: UNNAMED.into(), steps, after: after.trim().to_string() })
}

// Words a step's time starts with: "by the end of next week", "within two weeks", "in March".
const WHEN_LEADS: &[&str] = &["by", "within", "in", "before", "until", "this", "next", "over"];
// What a time is counted in. Minutes and hours aren't: "for 30 minutes" is how long, not when.
const TIMES: &[&str] = &[
    "today",
    "tonight",
    "tomorrow",
    "day",
    "days",
    "week",
    "weeks",
    "weekend",
    "month",
    "months",
    "year",
    "years",
    "monday",
    "tuesday",
    "wednesday",
    "thursday",
    "friday",
    "saturday",
    "sunday",
    "january",
    "february",
    "march",
    "april",
    "may",
    "june",
    "july",
    "august",
    "september",
    "october",
    "november",
    "december",
];
// Words that can come between a time's first word and what it's counted in: "by the end of the second week".
const ON_THE_WAY: &[&str] = &["the", "end", "of", "next", "this", "coming", "following", "a", "an", "couple", "few", "early", "late"];
// A time doesn't run longer: "within the next couple of weeks".
const MOST_WHEN: usize = 8;
// Words just before a time that go with it: "starting in late November".
const OPENS_A_TIME: &[&str] = &["starting", "beginning", "from", "due"];

/// A step split into what to do and when, as the step said it: "Finalize the menu by the end of next week." is
/// ("Finalize the menu", "Next week"). The when is empty when it says none; the last time in it counts.
pub fn when(step: &str) -> (String, String) {
    let step = step.trim().trim_end_matches(['.', '!']);
    if let Some((label, rest)) = labelled(step) {
        return (capital(rest), label);
    }
    match times_in(step).pop() {
        Some(time) => (capital(&left_out(step, std::slice::from_ref(&time))), label(&step[time])),
        None => (capital(step.trim_end_matches([',', ';'])), String::new()),
    }
}

/// Where each time in a step is, in order: from a word of WHEN_LEADS to what it's counted in, with its number ("November
/// 30th"), and the month of "the first week of December".
fn times_in(step: &str) -> Vec<Range<usize>> {
    let tokens: Vec<(usize, &str)> =
        step.split_whitespace().map(|token| (token.as_ptr() as usize - step.as_ptr() as usize, token)).collect();
    let bare = |token: &str| token.trim_matches(|c: char| !c.is_alphanumeric() && c != '-').to_lowercase();
    let month = |at: usize| {
        tokens.get(at).is_some_and(|(_, token)| {
            let word = bare(token);
            MONTHS.contains(&word.strip_prefix("mid-").unwrap_or(&word))
        })
    };
    let mut found: Vec<(usize, usize)> = Vec::new();
    for start in 0..tokens.len() {
        // A start inside a time found is part of it: "this week" in "by the end of this week".
        if !WHEN_LEADS.contains(&bare(tokens[start].1).as_str()) || found.last().is_some_and(|(_, end)| start <= *end) {
            continue;
        }
        for at in start + 1..tokens.len().min(start + MOST_WHEN) {
            let word = bare(tokens[at].1);
            let word = word.strip_prefix("mid-").unwrap_or(&word);
            // "In May", not "this may help".
            let written = tokens[at].1.trim_start_matches(|c: char| !c.is_alphanumeric());
            if TIMES.contains(&word) && (word != "may" || written.starts_with('M')) {
                // Its number belongs to it: "week 3", "month one", "November 30th".
                let next = tokens.get(at + 1).map(|(_, next)| bare(next));
                let numbered = next.is_some_and(|next| number(&next).is_some() || (month(at) && day_number(&next).is_some()));
                let mut end = at + usize::from(numbered);
                if !month(at) && tokens.get(end + 1).is_some_and(|(_, of)| bare(of) == "of") && month(end + 2) {
                    end += 2;
                }
                let opened = start > 0 && OPENS_A_TIME.contains(&bare(tokens[start - 1].1).as_str());
                found.push((start - usize::from(opened), end));
                break;
            }
            let counted = word.parse::<u32>().is_ok() || day_number(word).is_some() || ORDINALS.contains(&word) || NUMBERS.contains(&word);
            if !counted && !ON_THE_WAY.contains(&word) {
                break;
            }
        }
    }
    let end = |at: usize| tokens[at].0 + tokens[at].1.trim_end_matches(|c: char| !c.is_alphanumeric()).len();
    found.into_iter().map(|(start, last)| tokens[start].0..end(last)).collect()
}

/// A step without the words of `times`, in order, its commas and stops tidied: "Call Wanjiku by Friday, then sign." is
/// "Call Wanjiku, then sign".
fn left_out(step: &str, times: &[Range<usize>]) -> String {
    let mut rest = String::new();
    let mut from = 0;
    for time in times {
        rest.push_str(step[from..time.start].trim_end());
        rest.push(' ');
        from = time.end;
    }
    rest.push_str(step[from..].trim_start());
    let rest = rest.replace(" ,", ",").replace(" .", ".");
    rest.trim().trim_start_matches([',', ';']).trim().trim_end_matches([',', ';']).trim().to_string()
}

// A month named without a year is this year's, unless that went by more days ago than this, when it's next year's: in
// December "by March" is next March, but "by the end of November", as UFren dated steps of a plan asked for on 1 December,
// is gone.
const MOST_DAYS_GONE: i32 = 92;

/// A plan's step with each time in it that `today` is past left out, and those times: on 1 December 2026, "Review the
/// terms by the end of November." is "Review the terms.". None when no time in it has gone, or nothing else would be left.
pub fn without_gone(step: &str, today: Date) -> Option<(String, Vec<String>)> {
    let trimmed = step.trim();
    let body = trimmed.trim_end_matches(['.', '!', ',', ';']);
    // A step's own week or day ("Week 2: …") is never gone, but the words after it may name a day that is.
    let (label, body) = body.split_at(labelled(body).map_or(0, |(_, rest)| rest.as_ptr() as usize - body.as_ptr() as usize));
    let gone: Vec<Range<usize>> = times_in(body).into_iter().filter(|time| passed(&body[time.clone()], today)).collect();
    let rest = left_out(body, &gone);
    if gone.is_empty() || rest.is_empty() {
        return None;
    }
    let rest = if body.starts_with(char::is_uppercase) { capital(&rest) } else { rest };
    let stop = &trimmed[label.len() + body.len()..];
    Some((format!("{label}{rest}{stop}"), gone.into_iter().map(|time| body[time].to_string()).collect()))
}

/// Whether a time names a day before `today`: the day of the month it names, or else the month's last, so "by the end of
/// November" is the 30th. With no year it's this year's, or next year's once this year's is MOST_DAYS_GONE behind.
fn passed(time: &str, today: Date) -> bool {
    let words: Vec<String> =
        time.split_whitespace().map(|word| word.trim_matches(|c: char| !c.is_alphanumeric() && c != '-').to_lowercase()).collect();
    let Some((at, month)) = words.iter().enumerate().find_map(|(at, word)| {
        let word = word.strip_prefix("mid-").unwrap_or(word);
        MONTHS.iter().position(|name| *name == word).map(|month| (at, month as i8 + 1))
    }) else {
        return false;
    };
    let before = |back: usize| at.checked_sub(back).map(|i| words[i].as_str());
    // "30 November", "November 30th", "the 30th of November"
    let of = if before(1) == Some("of") { before(2) } else { before(1) };
    let day = words.get(at + 1).and_then(|word| day_number(word)).or_else(|| of.and_then(day_number));
    let year = words.iter().find_map(|word| word.parse::<i16>().ok().filter(|year| (2000..=2100).contains(year)));
    let on = |year: i16| match day {
        Some(day) => Date::new(year, month, day).ok(),
        None => Date::new(year, month, 1).ok().map(|first| first.last_of_month()),
    };
    let Some(date) = on(year.unwrap_or(today.year())) else { return false };
    date < today && (year.is_some() || date.until(today).is_ok_and(|gone| gone.get_days() <= MOST_DAYS_GONE))
}

/// A step that starts with its own time, and the rest: "Week 2: Run 4 km" is ("Week 2", "Run 4 km").
fn labelled(step: &str) -> Option<(String, &str)> {
    let mut words = step.splitn(3, ' ');
    let (unit, n, rest) = (words.next()?.to_lowercase(), words.next()?, words.next()?);
    let n = number(&n.trim_end_matches([':', '.', ',']).to_lowercase()).filter(|_| LABELS.contains(&unit.as_str()))?;
    let rest = rest.trim_start_matches(['-', '–', ':']).trim();
    (!rest.is_empty()).then(|| (format!("{} {n}", capital(&unit)), rest))
}

/// A count written as digits or as a word up to ten.
fn number(word: &str) -> Option<usize> {
    word.parse().ok().or_else(|| NUMBERS.iter().position(|named| *named == word).map(|at| at + 1))
}

/// A time as the checklist says it: "by the end of the second week" is "Week 2", "within the next two weeks" is "Within two
/// weeks", "by the end of next week" is "Next week".
fn label(phrase: &str) -> String {
    let mut words: Vec<&str> = phrase.split_whitespace().collect();
    let lower = |words: &[&str], at: usize| words.get(at).map(|word| word.to_lowercase()).unwrap_or_default();
    let starts = |words: &[&str], start: &[&str]| words.len() >= start.len() && (0..start.len()).all(|i| lower(words, i) == start[i]);
    if starts(&words, &["by", "the", "end", "of"]) {
        words.drain(..4);
    }
    if starts(&words, &["within", "the", "next"]) {
        words.drain(1..3);
    }
    // "By next month" and "in the first month" say no more without their first word.
    if ["by", "in"].contains(&lower(&words, 0).as_str()) && ["this", "next", "the"].contains(&lower(&words, 1).as_str()) {
        words.remove(0);
    }
    if lower(&words, 0) == "the" {
        words.remove(0);
    }
    // "By month one" is "Month 1".
    if words.len() == 3 && ["by", "in"].contains(&lower(&words, 0).as_str()) && number(&lower(&words, 2)).is_some() {
        words.remove(0);
    }
    if words.len() == 2
        && ["day", "week", "month", "year"].contains(&lower(&words, 0).as_str())
        && let Some(n) = number(&lower(&words, 1))
    {
        return format!("{} {n}", capital(&lower(&words, 0)));
    }
    let unit = lower(&words, 1);
    if words.len() == 2
        && ["day", "week", "month", "year"].contains(&unit.as_str())
        && let Some(n) = ORDINALS.iter().position(|ordinal| *ordinal == lower(&words, 0))
    {
        return format!("{} {}", capital(&unit), n + 1);
    }
    if words.len() == 3 && lower(&words, 0) == "in" && ["week", "month"].contains(&unit.as_str()) {
        words.remove(0);
    }
    if words.len() == 1 && ["week", "month", "year"].contains(&lower(&words, 0).as_str()) {
        return format!("This {}", lower(&words, 0));
    }
    capital(&words.join(" "))
}

/// The title of a plan nothing titled.
pub const UNNAMED: &str = "Plan";

/// What the Mind reads to title a plan, in a request of its own: cut from the words before step 1, a plan Fren opened
/// "Here's a plan:" was titled "Plan".
pub const TITLE: &str = "Someone asked a friend for a plan, and the friend wrote it. Give the plan a title: what it's for, in \
two to six words, the way a document's title says it. Name the thing itself, what they're making, learning or getting ready \
for; never only \"Plan\". No full stop. Reply with JSON: {\"title\": \"...\"}";

/// What a plan's title is written from: the talk it came from, as an advice search reads it, then the plan.
pub fn title_talk(history: &[Message], said: &str, plan: &str) -> String {
    format!("{}\n\nThe plan: {plan}", advice::talk(history, said))
}

// Words before a title that leave it naming nothing: "Your plan".
const OWNERS: &[&str] = &["a", "an", "the", "your", "my", "our", "this"];
// A title past this many words is a sentence.
const MOST_TITLE: usize = 8;

/// The title the Mind wrote, tidied: quotes and a closing stop off, its first letter a capital. None when it's empty, runs
/// past eight words, opens "Here's", or names only a plan ("Your plan", "Steps").
pub fn title(written: &str) -> Option<String> {
    let title = written.trim().trim_matches(['"', '\'', '“', '”', '‘', '’']).trim().trim_end_matches(['.', '!', ':', ';', ',']).trim();
    let words: Vec<String> = title.split_whitespace().map(str::to_lowercase).collect();
    let named: Vec<&str> = words.iter().map(String::as_str).skip_while(|word| OWNERS.contains(word)).collect();
    let lower = title.to_lowercase();
    let lead_in = lower.starts_with("here's ") || lower.starts_with("here is ");
    let fits = !named.is_empty() && words.len() <= MOST_TITLE && !lead_in && !PLANS.contains(&named.join(" ").as_str());
    fits.then(|| capital(title))
}

/// A text's first sentence and the rest: one ends at ".", "!" or "?" before a capital, so "e.g. urban" and "13.1 miles"
/// go on.
fn first_sentence(text: &str) -> (&str, &str) {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    for (i, &(at, c)) in chars.iter().enumerate() {
        let ends = matches!(c, '.' | '!' | '?')
            && chars.get(i + 1).is_some_and(|&(_, space)| space.is_whitespace())
            && chars.get(i + 2).is_some_and(|&(_, next)| next.is_uppercase());
        if ends {
            return text.split_at(at + c.len_utf8());
        }
    }
    (text, "")
}

/// The text with its first letter a capital.
fn capital(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map(|first| first.to_uppercase().chain(chars).collect()).unwrap_or_default()
}

/// The line the voice ends a plan on when the rest waits on the screen.
pub const ON_SCREEN: &str = "The rest is on your screen.";

/// What the voice says of a plan as it's written: up to its second step, so the rest waits on the screen. A word waits for
/// the space after it, and the word before that too, which may be the "Step" of "Step 2:".
#[derive(Default)]
pub struct Gist {
    text: String,
    sent: usize,
    cut: bool,
}

impl Gist {
    /// What of the reply so far the voice can say now.
    pub fn push(&mut self, piece: &str) -> String {
        self.text.push_str(piece);
        if self.cut {
            return String::new();
        }
        let whole = after_space(&self.text);
        let until = match markers(&self.text[..whole]).get(1) {
            Some(second) => {
                self.cut = true;
                second.start
            }
            None => after_space(self.text[..whole].trim_end()),
        };
        let out = self.text[self.sent..until.max(self.sent)].to_string();
        self.sent = self.sent.max(until);
        out
    }

    /// The rest for the voice once the reply is whole, and whether the rest of a plan was left to the screen. A reply
    /// that turned out not to be a plan is said whole.
    pub fn finish(&mut self) -> (String, bool) {
        let left = self.cut && numbered(&self.text);
        let rest = if left { String::new() } else { self.text[self.sent..].to_string() };
        self.sent = self.text.len();
        (rest, left)
    }
}

/// Where the word being written starts: after the last space.
fn after_space(text: &str) -> usize {
    text.char_indices().rev().find(|(_, c)| c.is_whitespace()).map_or(0, |(at, c)| at + c.len_utf8())
}

/// Leaves the times already gone out of a plan's steps as the reply streams (`without_gone`): the words before step 1 go
/// out as they're written, and each step whole, once the next one starts or the reply ends. Off for a reply that doesn't
/// lay steps out, since a list of what happened names days gone.
pub struct NoGoneTimes {
    today: Option<Date>,
    text: String,
    /// How much of `text` has gone out, and how many of its steps.
    sent: usize,
    steps: usize,
    /// The times left out.
    pub left_out: Vec<String>,
}

impl NoGoneTimes {
    /// For a reply under a note to lay steps out (`lays_out`), on `today`.
    pub fn new(lays_out: bool, today: Date) -> Self {
        Self { today: lays_out.then_some(today), text: String::new(), sent: 0, steps: 0, left_out: Vec::new() }
    }

    /// What of the reply can go out now. A step's number is whole once a space follows it, and the word before it may be
    /// its "Step" or "Week".
    pub fn push(&mut self, piece: &str) -> String {
        let Some(today) = self.today else { return piece.to_string() };
        self.text.push_str(piece);
        let whole = after_space(&self.text);
        let marks = markers(&self.text[..whole]);
        let opening = marks.first().map_or_else(|| after_space(self.text[..whole].trim_end()), |first| first.start);
        let mut out = self.release(opening);
        while self.steps + 1 < marks.len() {
            out.push_str(&self.step(&marks[self.steps], marks[self.steps + 1].start, today));
        }
        out
    }

    /// The rest, once the reply is whole: its last step is its first sentence, as `laid_out` reads it.
    pub fn finish(&mut self) -> Option<String> {
        let today = self.today?;
        let marks = markers(&self.text);
        let mut out = String::new();
        while self.steps + 1 < marks.len() {
            out.push_str(&self.step(&marks[self.steps], marks[self.steps + 1].start, today));
        }
        if let Some(last) = marks.get(self.steps) {
            let (first, _) = first_sentence(&self.text[last.end..]);
            out.push_str(&self.step(last, last.end + first.len(), today));
        }
        out.push_str(&self.release(self.text.len()));
        (!out.is_empty()).then_some(out)
    }

    /// The text up to `until` that hasn't gone out.
    fn release(&mut self, until: usize) -> String {
        let out = self.text[self.sent..until.max(self.sent)].to_string();
        self.sent = self.sent.max(until);
        out
    }

    /// The step numbered at `mark`, up to `end`: its number as written, then the step without a time gone.
    fn step(&mut self, mark: &Range<usize>, end: usize, today: Date) -> String {
        let mut out = self.release(mark.end);
        let step = self.text[mark.end..end].to_string();
        match without_gone(&step, today) {
            Some((kept, times)) => {
                let (lead, body) = (step.len() - step.trim_start().len(), step.trim());
                out.push_str(&format!("{}{kept}{}", &step[..lead], &step[lead + body.len()..]));
                self.left_out.extend(times);
            }
            None => out.push_str(&step),
        }
        self.sent = end;
        self.steps += 1;
        out
    }
}

/// Whether a message to the Mind holds a note to lay steps out, a plan's or a step's smaller ones: the voice says only their
/// start.
pub fn lays_out(message: &str) -> bool {
    message.contains(NOTE) || message.contains(crate::smaller::SMALLER)
}

/// Whether a line is a list of steps: what Fren lays out when asked, and goes over again later.
pub fn numbered(say: &str) -> bool {
    steps(say) >= FEWEST
}

/// Whether a message is Fren's, with a list of steps in its words.
pub fn lists_steps(message: &Message) -> bool {
    message.role == "assistant"
        && serde_json::from_str::<Value>(&message.content).ok().and_then(|reply| reply["say"].as_str().map(numbered)) == Some(true)
}

/// Whether the word at `at` is a verb that makes a plan: "plan" itself only with what's planned after it, and "put",
/// "draw" and the like only as "put together" and "draw up".
fn makes(words: &[Word], at: usize) -> bool {
    let next = |ahead: usize| words.get(at + ahead).map(|word| word.lower.as_str());
    match words[at].lower.as_str() {
        "plan" => next(1).is_some_and(|next| PLANNED.contains(&next)),
        "put" => next(1) == Some("together"),
        "come" | "draw" => next(1) == Some("up"),
        "map" | "lay" | "work" => next(1) == Some("out"),
        "break" => next(1) == Some("down") || (next(1) == Some("it") && next(2) == Some("down")),
        verb => MAKE.contains(&verb),
    }
}

/// Whether the words are about drawing it rather than saying it: "draw" alone, a sketch, or the board or screen it goes on.
fn drawn(words: &[Word]) -> bool {
    let lower = |at: usize| words[at].lower.as_str();
    let on = |at: usize| {
        at >= 2
            && DRAWN_ON.contains(&lower(at))
            && matches!(lower(at - 2), "on" | "onto")
            && matches!(lower(at - 1), "the" | "a" | "my" | "your")
    };
    text::holds_any(words, DRAWN) || (0..words.len()).any(|at| on(at) || (lower(at) == "draw" && !makes(words, at)))
}

/// Whether the verb at `at` is said as a request: first, at the start of a clause, after a word that leaves it one ("can
/// you make"), or after "you to" ("I want you to write"). "I need to make a plan" tells; it doesn't ask.
fn request(words: &[Word], at: usize) -> bool {
    let before = |back: usize| at.checked_sub(back).map(|i| words[i].lower.as_str());
    at == 0
        || words[at - 1].ends_clause
        || before(1).is_some_and(|word| LEADS.contains(&word))
        || (before(1) == Some("to") && before(2) == Some("you"))
}

/// Whether the clause from here names a plan.
fn names_one(rest: &[Word]) -> bool {
    let end = rest.iter().position(|word| word.ends_clause).map_or(rest.len(), |end| end + 1).min(MOST_WORDS);
    text::holds_any(&rest[..end], PLANS)
}

/// Whether Fren's line talks of a plan it hasn't laid out.
fn wants_one(last: &str) -> bool {
    !numbered(last) && text::says_any(last, PLANS)
}

/// Whether the words are a yes and nothing more.
fn goes_ahead(words: &[Word]) -> bool {
    !words.is_empty() && words.len() <= MOST_YES && text::holds_any(words, GO_AHEAD) && !text::holds_any(words, NOT_YET)
}

/// Whether Fren's line offered to make a plan it didn't write: "I can help you create a project plan".
fn offered(last: &str) -> bool {
    let words = text::words(last);
    wants_one(last) && text::holds_any(&words, OFFERS) && (0..words.len()).any(|at| makes(&words, at))
}

#[cfg(test)]
mod tests {
    use super::*;

    // Fren's lines once, each after an ask for a plan it never wrote.
    const OFFERED: &str = "Absolutely, I can help you create a project plan with timelines and milestones.";
    const STARTED: &str = "Sure, I can create a step-by-step plan for you. Let's start by outlining the key components of your software and then move on to the implementation.";

    #[test]
    fn asks_for_a_plan_are_caught() {
        for said in [
            "Can you create a plan for me so we can go work through it step by step?",
            "So can you help me create that project plan and timelines?",
            "Make me a plan with milestones for the next three months.",
            "Give me a training roadmap.",
            "Okay, write a plan for the launch.",
            "I want you to put together a timeline for the move.",
            "Break it down into steps for me.",
            "Help me plan my week.",
            "Can you plan out the trip?",
            "Could you draw up a schedule for my exams?",
            "Please give me the steps to set it up.",
            "Make me a plan to get ready for the board meeting on 10 December.",
            "Give me a plan to present to the board of directors.",
            "Help me plan a board game night for Friday.",
            "Can you make a plan to get my team on board with the new rota?",
            "Make me a plan to cut down my screen time.",
        ] {
            assert!(asked(said, ""), "{said}");
        }
    }

    #[test]
    fn a_plan_talked_about_is_not_an_ask() {
        for said in [
            "I have a plan for the weekend.",
            "My plan is to quit in March.",
            "What are your plans for today?",
            "The plan fell through.",
            "We're taking it step by step.",
            "I made a timeline at work today.",
            "I need to make a plan for my exams.",
            "Plan is to leave at six.",
            "I'll go home and write a plan tonight.",
            "Give me some hard facts about tech that will blow my mind.",
            "What's the next step?",
        ] {
            assert!(!asked(said, ""), "{said}");
        }
    }

    #[test]
    fn a_plan_for_the_board_is_the_sketch_skills() {
        for said in [
            "Put the plan on the board.",
            "Can you sketch that out for me?",
            "Draw the plan for me.",
            "Map out what we said.",
            "Show me the steps on the screen.",
            "Make me a plan and put it on the board.",
            "Make a plan, then put it up on the board.",
            "Write the steps on the whiteboard.",
            "Can you make a plan on the screen?",
        ] {
            assert!(!asked(said, "A plan for your balcony is the right call."), "{said}");
        }
        assert!(asked("Can you draw up a plan for the move?", ""));
    }

    #[test]
    fn a_yes_to_an_offer_of_a_plan_is_an_ask() {
        assert!(asked("Okay, please do.", OFFERED));
        assert!(asked("Sure.", STARTED));
        assert!(asked("Yes please", "Let's create a project plan with clear milestones and timelines."));
        assert!(asked("Can you make it for me?", "A plan for your exams is the right call."));
    }

    #[test]
    fn a_yes_to_anything_else_is_not() {
        assert!(!asked("Okay.", "Stick to the plan."));
        assert!(!asked("Yeah.", "I can tell you're worried about the plan."));
        assert!(!asked("Okay, not now.", OFFERED));
        assert!(!asked("Sure.", "Here's the plan: 1. Read the docs. 2. Install it. 3. Run the demo."));
        assert!(!asked("Sure, I'll think about it and get back to you tomorrow.", OFFERED));
    }

    #[test]
    fn steps_are_counted_in_order() {
        assert_eq!(steps("Here's the plan. 1. Install it this week. 2. Try the demo. 3. Write your own by Friday."), 3);
        assert_eq!(steps("1) Read 2) Build 3) Test 4) Ship"), 4);
        assert_eq!(steps("Step 1: read. Step 2: build."), 2);
        assert_eq!(steps("It costs 1.5 million and takes 2 years."), 0);
        assert_eq!(steps("First, define the goals. Second, pick a simulator. Third, test it there."), 3);
        assert_eq!(steps("Step one: read. Step two: build. Step three: test."), 3);
        assert_eq!(steps("The first time, I tried it on my own, one day at a time."), 0);
        assert!(numbered("For the bakery: 1. Bake three recipes. 2. Price them. 3. Find a stall."));
        assert!(!numbered("Two things: 1. sleep, 2. eat."));
    }

    #[test]
    fn a_plan_is_split_into_its_steps_and_guess() {
        let plan = laid_out(
            "Project plan for opening a small bakery: 1. Secure a location within the next two weeks. 2. Finalize the license \
             by the end of the month. 3. Launch with a soft opening by the sixth week. I'm guessing the soft opening matters most.",
        )
        .unwrap();
        assert_eq!(plan.topic, UNNAMED, "titled by the Mind, not by its opening");
        assert_eq!(
            plan.steps,
            [
                "Secure a location within the next two weeks.",
                "Finalize the license by the end of the month.",
                "Launch with a soft opening by the sixth week."
            ]
        );
        assert_eq!(plan.after, "I'm guessing the soft opening matters most.");
        let worded =
            laid_out("First, define the goals. Second, pick a simulator, e.g. CARLA. Third, test it in 13.1 km of roads.").unwrap();
        assert_eq!(worded.steps, ["Define the goals.", "Pick a simulator, e.g. CARLA.", "Test it in 13.1 km of roads."]);
        let stepped = laid_out("Step 1: Read the docs. Step 2: Install it. Step 3: Run the demo.").unwrap();
        assert_eq!(stepped.steps, ["Read the docs.", "Install it.", "Run the demo."]);
        assert_eq!(laid_out("Two things: 1. sleep, 2. eat."), None);
    }

    #[test]
    fn a_week_or_a_day_before_a_number_stays_with_its_step_as_its_time() {
        // UFren's eight weeks, cut down.
        let plan = laid_out(
            "Running 10 km in eight weeks is a solid goal. Week 1: Run 3 km, rest for 10 minutes, repeat 3 times. Week 2: Run 4 km. \
             Week 3: Run 5 km. I'm guessing you can run 2 km now.",
        )
        .unwrap();
        assert_eq!(plan.steps, ["Week 1: Run 3 km, rest for 10 minutes, repeat 3 times.", "Week 2: Run 4 km.", "Week 3: Run 5 km."]);
        assert_eq!(plan.after, "I'm guessing you can run 2 km now.");
        assert_eq!(when("Week 2: Run 4 km."), ("Run 4 km".to_string(), "Week 2".to_string()));
        assert_eq!(when("Day one: land at Manda"), ("Land at Manda".to_string(), "Day 1".to_string()));
        assert_eq!(when("Week of rest"), ("Week of rest".to_string(), String::new()), "no number");
        assert_eq!(steps("Day 1: arrive. Day 2: the old town. Day 3: the beach."), 3);
        assert_eq!(
            voiced("For Lamu: Day 1: arrive. Day 2: the old town. Day 3: the beach.", 5),
            ("For Lamu: Day 1: arrive.".to_string(), true)
        );
    }

    #[test]
    fn a_title_written_is_tidied_or_turned_down() {
        for (written, tidied) in [
            ("DIY Tesla coil", Some("DIY Tesla coil")),
            ("\"Opening a small bakery.\"", Some("Opening a small bakery")),
            ("half marathon training", Some("Half marathon training")),
            ("Three-month guitar plan", Some("Three-month guitar plan")),
            ("Your Plan", None),
            ("Steps", None),
            ("", None),
            ("Here's a plan for your bakery", None),
            ("Here is the plan", None),
            ("A plan to open a small bakery in town with a stall first", None),
        ] {
            assert_eq!(title(written), tidied.map(String::from), "{written}");
        }
    }

    #[test]
    fn a_title_is_written_from_the_talk_and_the_plan() {
        let history = [
            Message::user("Look up a DIY project I could try.\n[reply in English]".into()),
            Message::assistant(serde_json::json!({ "say": "You could build a Tesla coil.", "do": [] }).to_string()),
        ];
        assert_eq!(
            title_talk(&history, "Can you make a plan for that?", "Here's a plan: 1. Get wire. 2. Wind it. 3. Test it."),
            "Earlier:\nThey: Look up a DIY project I could try.\nFriend: You could build a Tesla coil.\n\nThey ask now: Can you make a \
             plan for that?\n\nThe plan: Here's a plan: 1. Get wire. 2. Wind it. 3. Test it."
        );
    }

    #[test]
    fn a_step_is_split_into_what_and_when() {
        // Steps UFren 0.1 wrote under the note.
        for (step, what, time) in [
            ("Finalize your bakery concept and menu by the end of this week.", "Finalize your bakery concept and menu", "This week"),
            ("Secure a location and lease it by the end of next week.", "Secure a location and lease it", "Next week"),
            ("Order equipment and supplies by the end of the second week.", "Order equipment and supplies", "Week 2"),
            ("Secure a location and lease it within the next two weeks.", "Secure a location and lease it", "Within two weeks"),
            (
                "Finalize the business license and permits by the end of the month.",
                "Finalize the business license and permits",
                "This month",
            ),
            ("Learn the open chords (G, C, D, A, E) by the end of the first month.", "Learn the open chords (G, C, D, A, E)", "Month 1"),
            (
                "Begin networking with professionals in Berlin through LinkedIn by January.",
                "Begin networking with professionals in Berlin through LinkedIn",
                "By January",
            ),
            ("Check out the cost of living by mid-December.", "Check out the cost of living", "By mid-December"),
            ("Start researching Berlin's job market by next month.", "Start researching Berlin's job market", "Next month"),
            ("Start with a 5K run in March to build endurance.", "Start with a 5K run to build endurance", "In March"),
            ("Design your branding by the end of the following week.", "Design your branding", "Following week"),
            ("Learn a few songs, aiming for at least one song by month one.", "Learn a few songs, aiming for at least one song", "Month 1"),
            ("Play a song in front of someone by the end of month three.", "Play a song in front of someone", "Month 3"),
            ("Book the venue in week 4.", "Book the venue", "Week 4"),
            (
                "Finalize your concept and menu within the next 2 weeks, focusing on local ingredients.",
                "Finalize your concept and menu, focusing on local ingredients",
                "Within 2 weeks",
            ),
            (
                "Practice for 30 minutes a day, five days a week, to build stamina.",
                "Practice for 30 minutes a day, five days a week, to build stamina",
                "",
            ),
            ("Run 3 times a week, increasing by 5 minutes each week.", "Run 3 times a week, increasing by 5 minutes each week", ""),
            ("Conduct a market analysis to understand local demand.", "Conduct a market analysis to understand local demand", ""),
            ("open a stall in the market.", "Open a stall in the market", ""),
        ] {
            assert_eq!(when(step), (what.to_string(), time.to_string()), "{step}");
        }
    }

    #[test]
    fn a_day_of_a_month_is_a_steps_time() {
        // UFren 0.1's.
        for (step, what, time) in [
            ("Promote your shop by the 10th of December.", "Promote your shop", "10th of December"),
            ("File your taxes by January 15th.", "File your taxes", "By January 15th"),
            ("Launch by the first week of December, with a sale.", "Launch, with a sale", "First week of December"),
            ("Practice daily, as this may take time.", "Practice daily, as this may take time", ""),
            ("Book the stall in May.", "Book the stall", "In May"),
            ("Post twice a week, starting next week.", "Post twice a week", "Starting next week"),
        ] {
            assert_eq!(when(step), (what.to_string(), time.to_string()), "{step}");
        }
    }

    fn on(month: i8, day: i8) -> Date {
        Date::new(2026, month, day).unwrap()
    }

    #[test]
    fn a_time_gone_is_left_out_of_a_step() {
        // UFren 0.1, as if on 1 December 2026, asked for plans by the end of the year and before Christmas, or like them.
        for (step, kept, gone) in [
            ("Review the current contract terms by the end of November.", "Review the current contract terms.", "by the end of November"),
            (
                "Contact Wanjiku in finance by 30 November to confirm the 1,150-shilling price.",
                "Contact Wanjiku in finance to confirm the 1,150-shilling price.",
                "by 30 November",
            ),
            ("By the end of October, list what changed.", "List what changed.", "By the end of October"),
            ("Draft the new terms by mid-November.", "Draft the new terms.", "by mid-November"),
            ("Call Wanjiku by November 30th, then send the draft.", "Call Wanjiku, then send the draft.", "by November 30th"),
            ("Agree the price by the 28th of November.", "Agree the price.", "by the 28th of November"),
            ("Sign in November 2026.", "Sign.", "in November 2026"),
            ("Promote the shop online, starting in late November.", "Promote the shop online.", "starting in late November"),
            (
                "Book a meeting by the first week of November and sign by 15 December.",
                "Book a meeting and sign by 15 December.",
                "by the first week of November",
            ),
        ] {
            assert_eq!(without_gone(step, on(12, 1)), Some((kept.to_string(), vec![gone.to_string()])), "{step}");
        }
        assert_eq!(without_gone("Send it by 15 December.", on(12, 20)).map(|(kept, _)| kept).as_deref(), Some("Send it."));
    }

    #[test]
    fn a_time_to_come_stays() {
        for step in [
            "Sign the renewal by 1 December.",
            "Sign the renewal by 18 December.",
            "Agree the prices by the 10th of December.",
            "Launch by the first week of December.",
            "Start training in March.",
            "Book the venue by the end of June.",
            "Sign it by November 2027.",
            "Finalize the menu by the end of next week.",
            "Run 4 km in week 3.",
            "Week 2: Run 4 km.",
            "Practice daily, as this may take time.",
            "By the end of November.",
        ] {
            assert_eq!(without_gone(step, on(12, 1)), None, "{step}");
        }
        assert_eq!(without_gone("Reach the goal by December.", Date::new(2026, 1, 5).unwrap()), None, "this December");
    }

    /// What goes out of `reply` streamed `size` characters at a time, and the times left out.
    fn kept(reply: &str, size: usize, lays_out: bool) -> (String, Vec<String>) {
        let (mut gone, mut out) = (NoGoneTimes::new(lays_out, on(12, 1)), String::new());
        let chars: Vec<char> = reply.chars().collect();
        for piece in chars.chunks(size) {
            out.push_str(&gone.push(&piece.iter().collect::<String>()));
        }
        out.push_str(&gone.finish().unwrap_or_default());
        (out, gone.left_out)
    }

    #[test]
    fn a_plan_streams_without_its_times_gone() {
        let plan = "Renewing the contract by the end of the year takes four steps. 1. Review the current terms by the end of \
                    November. 2. Contact Wanjiku by 30 November to confirm the price. 3. Draft the new terms by 10 December. 4. \
                    Sign it by the 28th of November. I'm guessing it ends on 31 December.";
        let without = "Renewing the contract by the end of the year takes four steps. 1. Review the current terms. 2. Contact \
                       Wanjiku to confirm the price. 3. Draft the new terms by 10 December. 4. Sign it. I'm guessing it ends on 31 \
                       December.";
        let worded = "First, review the terms by the end of October. Second, call Wanjiku. Third, sign by 18 December.";
        let labelled = "Week 1: Review the terms. Week 2: Call Wanjiku by 30 November. Week 3: Sign.";
        for size in [1, 3, 7, 500] {
            let left_out = ["by the end of November", "by 30 November", "by the 28th of November"].map(String::from);
            assert_eq!(kept(plan, size, true), (without.to_string(), left_out.to_vec()), "{size}");
            assert_eq!(kept(worded, size, true).0, "First, review the terms. Second, call Wanjiku. Third, sign by 18 December.");
            assert_eq!(kept(labelled, size, true).0, "Week 1: Review the terms. Week 2: Call Wanjiku. Week 3: Sign.");
            assert_eq!(kept(plan, size, false), (plan.to_string(), Vec::new()), "a reply that lays nothing out goes as written");
            let told = "I can't lay that out by the end of November.";
            assert_eq!(kept(told, size, true), (told.to_string(), Vec::new()), "words with no steps go as written");
        }
    }

    /// What the voice says of `reply` streamed `size` characters at a time, and whether the rest was left to the screen.
    fn voiced(reply: &str, size: usize) -> (String, bool) {
        let (mut gist, mut said) = (Gist::default(), String::new());
        let chars: Vec<char> = reply.chars().collect();
        for piece in chars.chunks(size) {
            said.push_str(&gist.push(&piece.iter().collect::<String>()));
        }
        let (rest, left) = gist.finish();
        said.push_str(&rest);
        (said.trim().to_string(), left)
    }

    #[test]
    fn the_voice_says_a_plan_up_to_its_second_step() {
        let plan = "For the bakery: 1. Bake three recipes this week. 2. Price them by Friday. 3. Find a stall by May.";
        for size in [1, 3, 7, 200] {
            assert_eq!(voiced(plan, size), ("For the bakery: 1. Bake three recipes this week.".to_string(), true), "{size}");
            assert_eq!(voiced("Step 1: Read. Step 2: Build. Step 3: Test.", size), ("Step 1: Read.".to_string(), true));
            assert_eq!(voiced("Sleep now, eat later.", size), ("Sleep now, eat later.".to_string(), false));
            assert_eq!(voiced("Two things: 1. sleep, 2. eat.", size), ("Two things: 1. sleep, 2. eat.".to_string(), false), "not a plan");
        }
    }
}
