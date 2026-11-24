//! A plan laid out when it's asked for. Left to the Mind, the 4B said it could make one, asked what they wanted, and
//! never wrote it: the engine catches the ask, and a note says to write it now.

use std::ops::Range;

use serde_json::Value;

use crate::Message;
use crate::text::{self, Word};

/// Under their words when they ask for a plan: written now, numbered so the engine can keep it in view, and in one
/// paragraph, since a 4B that put the list on new lines ended its reply at "Here's a step-by-step guide:".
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

// Words for what goes on the board: "put the plan on the board" is the sketch skill's, chosen by the Mind.
const DRAWN: &[&str] = &["sketch", "board", "whiteboard", "screen", "diagram", "mind map", "picture", "drawing"];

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

// Steps counted in words, by the 4B as often as in numbers: "First, … Second, …" and "Step one: … Step two: …".
pub(crate) const ORDINALS: &[&str] = &["first", "second", "third", "fourth", "fifth", "sixth", "seventh", "eighth", "ninth", "tenth"];
pub(crate) const NUMBERS: &[&str] = &["one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten"];

/// How many steps a line counts off in order: "1." or "1)", "Step 1:", "First," or "Step one:" on. 0 when it counts none.
pub fn steps(say: &str) -> usize {
    markers(say).len()
}

/// Where each step's number is in a line, in order, a "Step" before it included.
fn markers(say: &str) -> Vec<Range<usize>> {
    let mut found: Vec<Range<usize>> = Vec::new();
    let mut before: Option<(usize, &str)> = None;
    for (at, token) in say.split_whitespace().map(|token| (token.as_ptr() as usize - say.as_ptr() as usize, token)) {
        if counts(token, found.len() + 1) {
            let start = before.filter(|(_, word)| word.eq_ignore_ascii_case("step")).map_or(at, |(start, _)| start);
            found.push(start..at + token.len());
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

/// A plan as Fren laid it out: what it's for, its steps, and what it said after them.
#[derive(Debug, PartialEq)]
pub struct LaidOut {
    pub topic: String,
    pub steps: Vec<String>,
    pub after: String,
}

/// The plan in a reply, split at its steps' numbers; none with fewer than three steps. The last step is its first
/// sentence, since the guess the note asks for comes after it.
pub fn laid_out(say: &str) -> Option<LaidOut> {
    let marks = markers(say);
    if marks.len() < FEWEST {
        return None;
    }
    let tidy = |text: &str| capital(text.trim().trim_end_matches([',', ';']).trim());
    let mut steps: Vec<String> = marks.windows(2).map(|pair| tidy(&say[pair[0].end..pair[1].start])).collect();
    let (last, after) = first_sentence(&say[marks[marks.len() - 1].end..]);
    steps.push(tidy(last));
    Some(LaidOut { topic: topic(&say[..marks[0].start]), steps, after: after.trim().to_string() })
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

/// A step split into what to do and when, as the step said it: "Finalize the menu by the end of next week." is
/// ("Finalize the menu", "Next week"). The when is empty when it says none; the last time in it counts.
pub fn when(step: &str) -> (String, String) {
    let step = step.trim().trim_end_matches(['.', '!']);
    let tokens: Vec<(usize, &str)> =
        step.split_whitespace().map(|token| (token.as_ptr() as usize - step.as_ptr() as usize, token)).collect();
    let bare = |token: &str| token.trim_matches(|c: char| !c.is_alphanumeric() && c != '-').to_lowercase();
    let mut found = None;
    for start in 0..tokens.len() {
        if !WHEN_LEADS.contains(&bare(tokens[start].1).as_str()) {
            continue;
        }
        for at in start + 1..tokens.len().min(start + MOST_WHEN) {
            let word = bare(tokens[at].1);
            let word = word.strip_prefix("mid-").unwrap_or(&word);
            if TIMES.contains(&word) {
                // Its number belongs to it: "week 3", "month one".
                let numbered = tokens.get(at + 1).is_some_and(|(_, next)| number(&bare(next)).is_some());
                let end = at + usize::from(numbered);
                // A later start ending on the same time is part of it: "this week" in "by the end of this week".
                if found.is_none_or(|(_, before)| before != end) {
                    found = Some((start, end));
                }
                break;
            }
            let counted = word.parse::<u32>().is_ok() || ORDINALS.contains(&word) || NUMBERS.contains(&word);
            if !counted && !ON_THE_WAY.contains(&word) {
                break;
            }
        }
    }
    let Some((start, end)) = found else { return (capital(step.trim_end_matches([',', ';'])), String::new()) };
    let (from, to) = (tokens[start].0, tokens[end].0 + tokens[end].1.trim_end_matches(|c: char| !c.is_alphanumeric()).len());
    let rest = format!("{} {}", step[..from].trim_end(), step[to..].trim_start()).replace(" ,", ",");
    let what = rest.trim().trim_start_matches([',', ';']).trim().trim_end_matches([',', ';']).trim();
    (capital(what), label(&step[from..to]))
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

// What a plan is called in the words before its steps: "a project plan for your bakery".
const CALLED: &[&str] = &["plan", "roadmap", "timeline", "guide", "breakdown", "approach", "schedule", "steps"];
// Words that end the name of what it's for: "your bakery involves…", "opening a bakery, broken into steps".
const VERBS: &[&str] = &["is", "are", "involves", "means", "starts", "begins", "requires", "takes", "needs", "will", "should", "can"];
const NAME_ENDS: &[&str] = &["broken", "with", "that", "which", "starting", "so", "and", "where", "in", "by"];
// Words before a name that say nothing of it: "Sure. Here's a plan…".
const LEAD_INS: &[&str] = &["sure", "thing", "okay", "ok", "here's", "here", "this", "let's", "so", "great", "for", "a", "an", "the"];
// Words a name doesn't end on, once cut to its most words.
const TRAILING: &[&str] = &["a", "an", "the", "in", "for", "of", "to", "and", "with", "on", "at", "your", "my"];
const MOST_NAME: usize = 8;
// The name of a plan that names nothing.
const UNNAMED: &str = "Plan";

/// What a plan is for, from the words before its first step: "Project plan for opening a small bakery:" is "Opening a
/// small bakery", "Here's a three-month guitar plan:" is "Three-month guitar plan", and "A half marathon is 13.1 miles,
/// so…" is "Half marathon".
fn topic(intro: &str) -> String {
    let sentences: Vec<Vec<Word>> =
        intro.split_inclusive(['.', '!', '?', ':']).map(text::words).filter(|words| !words.is_empty()).collect();
    let for_what = |words: &[Word]| {
        words.windows(2).position(|pair| CALLED.contains(&pair[0].lower.as_str()) && ["for", "to", "on"].contains(&pair[1].lower.as_str()))
    };
    let Some(words) = sentences.iter().find(|words| for_what(words).is_some()).or(sentences.first()) else {
        return UNNAMED.into();
    };
    let up_to = |from: usize, ends: &dyn Fn(&Word) -> bool| -> Vec<&Word> {
        let mut name = Vec::new();
        for word in &words[from.min(words.len())..] {
            if ends(word) {
                break;
            }
            name.push(word);
            if word.ends_clause {
                break;
            }
        }
        name
    };
    let ending = |word: &Word| VERBS.contains(&word.lower.as_str()) || NAME_ENDS.contains(&word.lower.as_str());
    let name = if let Some(at) = for_what(words) {
        up_to(at + 2, &ending)
    } else if let Some(verb) = words.iter().position(|word| VERBS.contains(&word.lower.as_str())).filter(|&at| at > 0) {
        words[..verb].iter().collect()
    } else if let Some(called) = words.iter().position(|word| CALLED.contains(&word.lower.as_str())) {
        words[..=called].iter().collect()
    } else {
        up_to(0, &|_| false)
    };
    let mut name: Vec<&Word> = name.into_iter().skip_while(|word| LEAD_INS.contains(&word.lower.as_str())).take(MOST_NAME).collect();
    while name.last().is_some_and(|word| TRAILING.contains(&word.lower.as_str())) {
        name.pop();
    }
    let named = name.iter().map(|word| word.text.as_str()).collect::<Vec<_>>().join(" ");
    if named.is_empty() || CALLED.contains(&named.to_lowercase().as_str()) { UNNAMED.into() } else { capital(&named) }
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
        let after_space = |text: &str| text.char_indices().rev().find(|(_, c)| c.is_whitespace()).map_or(0, |(at, c)| at + c.len_utf8());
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

/// Whether the words are about drawing it rather than saying it: "draw" alone, or the board.
fn drawn(words: &[Word]) -> bool {
    text::holds_any(words, DRAWN) || words.iter().enumerate().any(|(at, word)| word.lower == "draw" && !makes(words, at))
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

    // Fren's lines Once, each after an ask for a plan it never wrote.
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
    fn a_plan_is_split_into_its_name_steps_and_guess() {
        let plan = laid_out(
            "Project plan for opening a small bakery: 1. Secure a location within the next two weeks. 2. Finalize the license \
             by the end of the month. 3. Launch with a soft opening by the sixth week. I'm guessing the soft opening matters most.",
        )
        .unwrap();
        assert_eq!(plan.topic, "Opening a small bakery");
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
        assert_eq!(worded.topic, "Plan");
        assert_eq!(worded.steps, ["Define the goals.", "Pick a simulator, e.g. CARLA.", "Test it in 13.1 km of roads."]);
        let stepped = laid_out("Step 1: Read the docs. Step 2: Install it. Step 3: Run the demo.").unwrap();
        assert_eq!(stepped.steps, ["Read the docs.", "Install it.", "Run the demo."]);
        assert_eq!(laid_out("Two things: 1. sleep, 2. eat."), None);
    }

    #[test]
    fn a_plan_is_named_from_the_words_before_it() {
        // Openings UFren 0.1 wrote under the note (24 Nov).
        for (intro, name) in [
            ("Project plan for opening a small bakery:", "Opening a small bakery"),
            ("Creating a project plan for your bakery involves setting clear goals, identifying key tasks.", "Your bakery"),
            ("Sure thing. Here's a project plan for your bakery, broken into steps with estimated timelines.", "Your bakery"),
            ("Let's build a project plan for your small bakery, starting with the essentials.", "Your small bakery"),
            ("Here's a three-month guitar plan:", "Three-month guitar plan"),
            ("Moving to Berlin for work is a big step, and here's how to break it down:", "Moving to Berlin for work"),
            ("A half marathon is 13.1 miles, so you need to build endurance gradually.", "Half marathon"),
            ("Opening a small bakery starts with a business plan, which includes a market analysis.", "Opening a small bakery"),
            ("Building software for a self-driving car in a simulator is a great plan.", "Building software for a self-driving car"),
            (
                "Here's a plan for building software for a self-driving car, tested in a simulator first.",
                "Building software for a self-driving car",
            ),
            ("For your bakery:", "Your bakery"),
            ("Here's a plan:", "Plan"),
            ("", "Plan"),
        ] {
            assert_eq!(topic(intro), name, "{intro}");
        }
    }

    #[test]
    fn a_step_is_split_into_what_and_when() {
        // Steps UFren 0.1 wrote under the note (24 Nov).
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
