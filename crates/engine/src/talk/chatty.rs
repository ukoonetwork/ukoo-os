//! Chatty mode: when Fren keeps a conversation going, what it brings up when the Mind has nothing more, and when the
//! mode ends. The when is plain code, because the Mind can't be left to choose: asked on its own, it said the same line
//! five times running and never once stayed quiet.

use std::ops::Range;
use std::time::Duration;

use jiff::Zoned;
use jiff::civil::Date;
use ukoo_core::Message;
use ukoo_core::contract;
use ukoo_core::manners::{asked_in_a_row, asks, minimal, short_in_a_row, trails_off};
use ukoo_core::research::Reading;
use ukoo_core::skills::Switch;

use crate::audio::speakers::Whose;
use crate::memory::when;
use crate::talk::aloud::Saved;

/// The setting that holds the name Fren calls its owner by.
pub const OWNER_NAME: &str = "owner_name";
/// After a normal reply, speech that starts this soon is taken as meant for Fren: as long as it listens when it
/// isn't chatty. At 15 s, someone stopping to think lost the conversation.
const REPLY_WINDOW: Duration = Duration::from_secs(30);
// People start answering a moment before Fren finishes. Before that, they weren't answering it. The clip Whisper gets
// starts 0.8 s ahead of the words, so 1.5 s here left only 0.7 s.
const EARLY_ANSWER: Duration = Duration::from_secs(3);
/// Speech that starts this soon after Fren's line is answering it. The README has why 8 s.
const QUICK_REPLY: Duration = Duration::from_secs(8);
// Shorter, a line doubted all through is mostly a name Fren doesn't know ("Draw the Maris."), worth a check, not a drop.
const UNCLEAR_FROM: usize = 4;
// Past this, "312 s after" says no more than "long after".
const WORTH_COUNTING: Duration = Duration::from_secs(120);
/// How long a line waits for an answer before Fren calls.
pub const ANSWER_WAIT: Duration = Duration::from_secs(10);
/// How long a call waits before Fren lets it go.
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
// The quiet after its line before Fren keeps the conversation going, at random so it doesn't feel like a clock.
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
    "password",
    "passwords",
    "passcode",
    "pin",
    "secret",
    "secrets",
    "bank",
    "salary",
    "money",
    "debt",
    "debts",
    "loan",
    "loans",
    "rent",
    "doctor",
    "hospital",
    "clinic",
    "sick",
    "ill",
    "illness",
    "allergic",
    "allergy",
    "pregnant",
    "medicine",
    "medication",
    "surgery",
    "cancer",
    "diabetes",
    "therapy",
    "therapist",
    "divorce",
    "heartbreak",
    "breakup",
];
// A line of theirs of this many words or more that isn't a question is them telling something: in the Santa Barbara
// corpus, friends only kept the other going after 55% of those, against 27% after three words or fewer.
const TELLING: usize = 11;
// How far back a plan they asked for still holds, in messages: the coach's week took eleven lines.
const PLANNING_FOR: usize = 12;
// What puts an item of a plan in its place, before a colon: "Monday: film study", "Afternoon: tackling".
const PLAN_PLACES: &[&str] = &[
    "monday",
    "tuesday",
    "wednesday",
    "thursday",
    "friday",
    "saturday",
    "sunday",
    "morning",
    "afternoon",
    "evening",
    "night",
    "tonight",
    "today",
    "tomorrow",
    "weekend",
    "week",
    "day",
    "step",
    "first",
    "then",
    "next",
    "after",
    "before",
    "lunch",
    "breakfast",
    "dinner",
];
const PLAN_WORDS: &[&str] = &["plan", "planning", "schedule", "itinerary", "timetable", "routine"];
// How a plan of their own is set out on, beside a request.
const SETTING_OUT: &[&str] = &["i need to", "we need to", "i want to", "let's", "help me", "i'm going to", "i have to"];
// Leaving it to Fren what to talk about. "What do you want to know?" too: talk 16 of holds_up_in_talk opened with it.
const HANDING_OVER: &[&str] = &[
    "what do you want to talk about",
    "what would you like to talk about",
    "what should we talk about",
    "what do you wanna talk about",
    "what shall we talk about",
    "what do you want to know",
    "what's on your mind",
    "what is on your mind",
    "you pick",
    "you choose",
    "your choice",
    "your call",
    "surprise me",
    "up to you",
    "anything you want",
    "whatever you want",
];
// A line that hands over is short: "What's on your mind, about the trip?" asks about the trip.
const MOST_HANDING_WORDS: usize = 10;
const GOODBYES: &[&str] = &[
    "bye",
    "goodbye",
    "good bye",
    "see you",
    "see ya",
    "good night",
    "goodnight",
    "that's all",
    "thats all",
    "that's it",
    "talk later",
    "talk to you later",
    "i'm done",
    "we're done",
];
// A hello and nothing else: anything more is something of their own to follow.
const HELLO: &[&str] = &[
    "hi",
    "hey",
    "hello",
    "hiya",
    "yo",
    "sup",
    "howdy",
    "good",
    "morning",
    "afternoon",
    "evening",
    "night",
    "day",
    "today",
    "weekend",
    "fren",
    "you",
    "your",
    "there",
    "are",
    "was",
    "awake",
    "how",
    "how's",
    "hows",
    "it",
    "going",
    "doing",
    "what's",
    "whats",
    "up",
    "i'm",
    "im",
    "back",
    "again",
    "bro",
];
// The Mind missed "You talk too much, stop bringing things up" in every skill test, and in chatty mode it has to work.
const TURN_OFF: &[&str] = &[
    "chatty mode off",
    "turn off chatty",
    "turn chatty off",
    "turn chatty mode off",
    "stop being chatty",
    "don't be chatty",
    "stop starting conversations",
    "stop bringing things up",
    "you talk too much",
];
// "Keep me company" is for the friend prompt, which answers it warmly and forgets the skill.
const TURN_ON: &[&str] =
    &["be chatty", "chatty mode on", "turn on chatty", "turn chatty on", "turn chatty mode on", "do some chatty mode", "keep me company"];
// Words that lose their capital once a name goes in front of them.
const OPENERS: &[&str] = &[
    "Did", "Do", "Does", "Have", "Has", "Hey", "How", "Is", "Are", "Was", "Were", "What", "What's", "When", "Where", "Who", "Why", "Any",
    "Anything", "Can", "Could", "Will", "Would",
];

/// Chatty mode, while it's on: after each quiet spell Fren keeps the conversation going, and when nobody answers, the
/// mode ends.
pub struct Chatty {
    /// Replaces the random wait and the night, for trying it out.
    every: Option<Duration>,
}

impl Chatty {
    pub fn new(every: Option<Duration>) -> Self {
        Self { every }
    }

    /// How long the quiet after Fren's line lasts before it keeps the conversation going; `asked` if it was a question.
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
    /// A plan whose time went by without Fren hearing whether it happened, with its time as said: "did you?".
    Plan { said: String, due: String },
    /// A story research mode read and hasn't told yet.
    Reading(Reading),
    /// A page being read aloud that stopped partway on another day, offered once at a hello.
    Unfinished(Saved),
}

impl Topic {
    /// What it's about, as kept.
    pub fn text(&self) -> &str {
        match self {
            Topic::Fact { text, .. } => text,
            Topic::Question(i) => QUESTIONS[*i],
            Topic::Plan { said, .. } => said,
            Topic::Reading(reading) => &reading.title,
            Topic::Unfinished(saved) => &saved.title,
        }
    }
}

/// The setting that holds when one of QUESTIONS was last asked.
pub fn asked_setting(question: usize) -> String {
    format!("question_{question}_asked")
}

/// What to bring up with no news waiting, as the tests and evals ask.
#[cfg(test)]
pub fn pick(facts: &[Kept], asked: &[Option<i64>], now: &Zoned, roll: u32) -> Option<Topic> {
    pick_with(None, facts, asked, now, roll)
}

/// A fact as memory hands it over to raise: its id, its text and when it was learned.
pub type Kept = (i64, String, i64);

/// What to bring up, if anything: a fact due soon, then a story read lately and not told yet, then a fact learned lately,
/// then a question. `facts` are newest first, without the ones raised lately; `asked` is when each question last went
/// out.
pub fn pick_with(reading: Option<Reading>, facts: &[Kept], asked: &[Option<i64>], now: &Zoned, roll: u32) -> Option<Topic> {
    let topic = |fact: &Kept| Topic::Fact { id: fact.0, text: contract::named_now(&fact.1, fact.2) };
    if let Some(fact) = due(facts, now) {
        return Some(topic(fact));
    }
    if let Some(reading) = reading {
        return Some(Topic::Reading(reading));
    }
    if let Some(fact) = to_ask(facts, now) {
        return Some(topic(fact));
    }
    let free = rested(asked, now);
    (!free.is_empty()).then(|| Topic::Question(free[roll as usize % free.len()]))
}

/// The fact whose date comes soonest, within DUE_WITHIN_DAYS; private ones stay out.
pub(super) fn due<'a>(facts: &'a [Kept], now: &Zoned) -> Option<&'a Kept> {
    let today = now.date();
    facts
        .iter()
        .filter(|fact| !private(&fact.1))
        .filter_map(|fact| days_off(&fact.1, today).filter(|days| (0..=DUE_WITHIN_DAYS).contains(days)).map(|days| (days, fact)))
        .min_by_key(|(days, _)| *days)
        .map(|(_, fact)| fact)
}

/// A fact to ask about: one learned lately, else an older one; private ones stay out.
pub(super) fn to_ask<'a>(facts: &'a [Kept], now: &Zoned) -> Option<&'a Kept> {
    let (at, today) = (now.timestamp().as_second(), now.date());
    // A date still to come waits for its day: raised early, the Mind asks as if it had passed.
    let waits = |fact: &Kept| days_off(&fact.1, today).is_some_and(|days| days >= 0);
    let mut safe = facts.iter().filter(|fact| !private(&fact.1) && !waits(fact));
    let fresh = safe.clone().find(|fact| FRESH_FOR.contains(&(at - fact.2)));
    // Past its fortnight a fact is still about them, which beats the same six questions.
    fresh.or_else(|| safe.find(|fact| at - fact.2 >= FRESH_FOR.end))
}

/// The questions that haven't gone out for NOT_AGAIN.
pub(super) fn rested(asked: &[Option<i64>], now: &Zoned) -> Vec<usize> {
    let at = now.timestamp().as_second();
    (0..QUESTIONS.len()).filter(|&i| asked.get(i).copied().flatten().is_none_or(|last| at - last >= NOT_AGAIN)).collect()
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
    "what",
    "huh",
    "sorry",
    "pardon",
    "pardon me",
    "come again",
    "what was that",
    "what did you say",
    "what did you just say",
    "what'd you say",
    "say that again",
    "say it again",
    "repeat",
    "repeat that",
    "repeat yourself",
    "can you repeat that",
    "could you repeat that",
    "can you say that again",
    "could you say that again",
    "i didn't hear you",
    "i didn't hear that",
    "i didn't catch that",
    "i didn't get that",
    "one more time",
];
// Words around such a request that don't change it: "Sorry, Fren, what?"
const BESIDE_A_REPEAT: &[&str] = &["fren", "sorry", "please", "um", "uh", "hey", "oh", "ok", "okay", "wait"];

/// Whether the words, all of them, ask Fren to say again what it just said, once or more ("Huh? Say that again.").
pub fn asks_to_repeat(text: &str) -> bool {
    let mut asked = false;
    for piece in text.split(['.', ',', '?', '!', ';', '…']) {
        let all = words(piece);
        let core = request(&all);
        if REPEATS.contains(&all.join(" ").as_str()) || is_a_request(&core) {
            asked = true;
        } else if !core.is_empty() {
            return false;
        }
    }
    asked
}

/// Whether the words are a request to say it again, with "now" or "there" after one of more than a word: "What did you
/// just say now?", but not "What now?".
fn is_a_request(core: &[&str]) -> bool {
    let listed = |words: &[&str]| !words.is_empty() && REPEATS.contains(&words.join(" ").as_str());
    let before = match core {
        [rest @ .., "just", "now"] | [rest @ .., "now" | "there"] => rest,
        _ => &[],
    };
    listed(core) || (before.len() > 1 && listed(before))
}

/// A piece's words without those that don't change a request: around it, or "to me" and "for me" inside it.
fn request(all: &[String]) -> Vec<&str> {
    let to_me = |at: usize| all.get(at..at + 2).is_some_and(|pair| matches!(pair[0].as_str(), "to" | "for") && pair[1] == "me");
    let beside = |at: usize| BESIDE_A_REPEAT.contains(&all[at].as_str()) || to_me(at) || (at > 0 && to_me(at - 1));
    (0..all.len()).filter(|&at| !beside(at)).map(|at| all[at].as_str()).collect()
}

// How Parakeet writes "Fren". "Friend" is everyday talk, so it calls only where people call someone, never mid-sentence.
const HEARD_AS: [&str; 2] = ["friend", "friends"];
const GREETINGS: [&str; 6] = ["hey", "hi", "hello", "yo", "ok", "okay"];

/// Whether the words call it, its name as Parakeet writes it: on its own or opening the line before a pause ("Friend,
/// what time is it?"), or after a greeting ("Yo friend"); or its name spelled out.
pub fn calls_it(text: &str) -> bool {
    let (words, name) = (words(text), contract::NAME.to_lowercase());
    let heard = |word: &str| HEARD_AS.contains(&word);
    words.contains(&name)
        || words.windows(2).any(|pair| GREETINGS.contains(&pair[0].as_str()) && heard(&pair[1]))
        || words.first().is_some_and(|first| heard(first) && (words.len() == 1 || set_off(text)))
}

/// Whether the line's first word ends at a punctuation mark, as a name said to someone does: "Friend, …", "Friend. …".
fn set_off(text: &str) -> bool {
    let first = text.trim_start_matches(|c: char| !c.is_alphanumeric());
    let after = first.trim_start_matches(|c: char| c.is_alphanumeric() || c == '\'' || c == '\u{2019}');
    after.starts_with([',', '.', '!', '?', ';', ':'])
}

/// Whether speech that began `began` ago and ended `ended` ago can be a reply to what Fren finished saying `quiet` ago:
/// it was still going when Fren finished, it started not long before that, and it started soon enough after. Words
/// said while the Mind was still writing are still waiting here when it's done.
pub fn is_a_reply(began: Duration, ended: Duration, quiet: Duration) -> bool {
    ended <= quiet && began <= quiet + EARLY_ANSWER && quiet.saturating_sub(began) <= REPLY_WINDOW
}

/// Whether Parakeet doubted so many of the words in `text`, `doubted` of them, that Fren couldn't make it out: two in
/// five or more, in a line long enough to be more than a name.
pub fn unclear(text: &str, doubted: usize) -> bool {
    let all = words(text).len();
    all >= UNCLEAR_FROM && doubted * 5 >= all * 2
}

// Thinking aloud as well, though "hmm" can be a reaction too: alone, it's taken as a pause.
const HUMS: &[&str] = &["hmm", "hm"];

/// Whether `text` is only sounds people make while they think ("Uh…", "Hmm."): a pause in their turn, not one of its
/// own. Asked as a question ("Hmm?") it's a question.
pub fn only_thinking(text: &str) -> bool {
    let thinking = |word: &String| ukoo_core::text::HESITATIONS.contains(&word.as_str()) || HUMS.contains(&word.as_str());
    let words = words(text);
    !words.is_empty() && words.iter().all(thinking) && !text.trim_end().ends_with('?')
}

/// A piece of speech heard while Fren is awake, as the rules for what it answers see it.
pub struct Piece {
    /// How long ago it began and ended.
    pub began: Duration,
    pub ended: Duration,
    /// Said over Fren, and it gave way.
    pub over: bool,
    /// It names Fren, or it's the first voice heard after someone called it.
    pub calls_it: bool,
    /// Fren's own voice, heard back.
    pub own_voice: bool,
    pub whose: Whose,
    /// Fren couldn't make out most of its words.
    pub unclear: bool,
    /// Only sounds made while thinking ("uh", "hmm").
    pub thinking: bool,
}

/// Where the conversation stands when a piece is heard.
#[derive(Clone, Copy)]
pub struct Floor {
    /// Everything said counts: awake, not chatty, and not quiet for long.
    pub open: bool,
    /// A line of Fren's is waiting for an answer.
    pub awaited: bool,
    /// Someone talked over Fren's last line, and not to it.
    pub talked_over: bool,
    /// How long Fren has been quiet.
    pub quiet: Duration,
    /// A voice it doesn't know was heard lately: a song's, a TV's or someone else's.
    pub strangers: bool,
    /// Every voice counts: someone was introduced.
    pub everyone: bool,
}

/// Why a piece of speech isn't for Fren.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NotForIt {
    /// Only sounds made while thinking.
    Thinking,
    /// Words it couldn't make out, neither an answer to it nor said over it.
    Unclear,
    /// A voice it doesn't know.
    Stranger,
    /// Too short to tell whose, with a voice it doesn't know near, and not said over Fren.
    ShortNearOthers,
    /// Neither a reply to Fren nor said over it, while only those and its name count.
    NotAReply,
}

/// Why Fren doesn't take `piece` as a turn, if it doesn't. Only thinking sounds never count, even straight after a call,
/// which then waits for the line after them. Otherwise its name always counts, and a piece it couldn't make out counts
/// only as an answer to it or said over it. Unless every voice counts, a voice it doesn't know never does otherwise, and
/// while one is near, a piece too short to tell whose it is counts only if said over Fren.
pub fn not_for_it(piece: &Piece, floor: &Floor) -> Option<NotForIt> {
    // Answered, a lone "Uh" got a ramble made of old memories and made-up plans. Words with its name in
    // them are more than thinking, so here only a call before them is passed over.
    if piece.thinking {
        return Some(NotForIt::Thinking);
    }
    if !piece.own_voice && piece.calls_it {
        return None;
    }
    let reply = !floor.talked_over && is_a_reply(piece.began, piece.ended, floor.quiet);
    // Out of the blue, words it can't make out are likelier a song or talk to someone else than words for Fren.
    if piece.unclear && !(reply || piece.over || floor.awaited) {
        return Some(NotForIt::Unclear);
    }
    if !floor.everyone {
        if piece.whose == Whose::Stranger {
            return Some(NotForIt::Stranger);
        }
        // A talk playing on starts its short pieces soon after Fren's line too, so answering quickly proves nothing.
        if floor.strangers && piece.whose == Whose::Unsure {
            return (piece.own_voice || !piece.over).then_some(NotForIt::ShortNearOthers);
        }
    }
    let taken = floor.open || (!piece.own_voice && (floor.awaited || piece.over || reply));
    (!taken).then_some(NotForIt::NotAReply)
}

/// Whether `piece` answered Fren's line quickly, as most of its owner's replies do.
pub fn answers_quickly(piece: &Piece, floor: &Floor) -> bool {
    !floor.talked_over && is_a_reply(piece.began, piece.ended, floor.quiet) && floor.quiet.saturating_sub(piece.began) <= QUICK_REPLY
}

/// What the screen says about a piece that wasn't for Fren, `why`, heard where `floor` says.
pub fn dropped(floor: &Floor, why: NotForIt) -> String {
    match why {
        NotForIt::Thinking => return "Only a thinking sound: still listening.".to_string(),
        NotForIt::Stranger => return format!("Heard a voice it doesn't know: dropped. Say \"{}\" to talk to it.", contract::CALL),
        NotForIt::Unclear => return format!("Couldn't make out most of that: dropped. Say \"{}\" to talk to it.", contract::CALL),
        NotForIt::ShortNearOthers | NotForIt::NotAReply => {}
    }
    let when = if floor.talked_over {
        "after someone talked over Fren".to_string()
    } else if floor.quiet.is_zero() {
        "while Fren was talking".to_string()
    } else if floor.quiet > WORTH_COUNTING {
        "long after Fren last spoke".to_string()
    } else {
        format!("{} s after Fren last spoke", floor.quiet.as_secs())
    };
    let near = if floor.strangers { ", with other voices near" } else { "" };
    format!("Heard someone {when}{near}: dropped. Say \"{}\" to talk to it.", contract::CALL)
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

/// Whether the words try to stop Fren talking. These count from anyone, name or no name.
pub fn says_stop(text: &str) -> bool {
    let words = words(text);
    words.len() <= 4 && words.iter().any(|word| matches!(word.as_str(), "stop" | "wait" | "quiet" | "enough" | "hush" | "shut"))
}

/// What the words, all of them beside its name or a please, ask of the mute: `Some(true)` for "mute", "mute yourself" or
/// "go on mute", `Some(false)` for "unmute". "Mute the TV" asks nothing of it, and "be quiet" is a stop.
pub fn asks_to_mute(text: &str) -> Option<bool> {
    const MUTE: &[&str] = &["mute", "mute yourself", "go on mute", "go mute", "put yourself on mute"];
    const UNMUTE: &[&str] = &["unmute", "unmute yourself"];
    const BESIDE: &[&str] = &["hey", "fren", "friend", "okay", "ok", "please", "now", "just", "can", "could", "you"];
    let asked = words(text).into_iter().filter(|word| !BESIDE.contains(&word.as_str())).collect::<Vec<_>>().join(" ");
    if MUTE.contains(&asked.as_str()) { Some(true) } else { UNMUTE.contains(&asked.as_str()).then_some(false) }
}

/// Whether the words end a conversation, and with it chatty mode.
pub fn is_goodbye(text: &str) -> bool {
    let plain = format!(" {} ", words(text).join(" "));
    GOODBYES.iter().any(|goodbye| plain.contains(&format!(" {goodbye} ")))
}

/// The note that goes under their words, if any. Someone telling something at length who stopped part way is kept
/// going, unless they asked anything in it or Fren's last two lines did only that: "Did you send it? Or you can…" got
/// "Right.". A whole line told gets no note since v2.51: people answering one took a turn of their own almost every
/// time, where Fren, told to, only reacted. Since v2.19,
/// a few words right after a line of Fren's that asked nothing only kept it going, and get no note: friends asked back
/// after 4 of 13 such lines in the Santa Barbara corpus, and Fren, told to, answered "Nice." with "Nice is a good
/// start." and a question. Otherwise a reply ends on one specific question, the way the reference speaker keeps a call going: in
/// chatty mode unless Fren's last two lines both did, since a question every time is an interview; outside it, only
/// after a line of theirs that isn't a question, when Fren's last one wasn't either. A goodbye gets neither.
/// Whether they're laying out a plan, so Fren replies as usual rather than just reacting: a line placing items by day or
/// time ("Tuesday: drills. Afternoon: tackling."), or any line soon after they asked for a plan. Told to just react,
/// Fren met a coach's week with "Yeah." five times (holds_up_in_talk, 1 Dec).
pub fn planning(history: &[Message], said: &str) -> bool {
    let parts: Vec<&str> = said.split(':').collect();
    let placed = parts[..parts.len() - 1].iter().any(|before| {
        before
            .split_whitespace()
            .last()
            .is_some_and(|word| PLAN_PLACES.contains(&word.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase().as_str()))
    });
    let theirs = history.iter().rev().take(PLANNING_FOR).filter(|message| message.role == "user");
    placed || asks_for_a_plan(said) || theirs.map(|message| message.content.lines().next().unwrap_or_default()).any(asks_for_a_plan)
}

/// Whether a line of theirs sets out to make a plan: "I need to plan a training week", "Help me with a schedule".
fn asks_for_a_plan(line: &str) -> bool {
    let plain = line.to_lowercase().replace('\u{2019}', "'");
    let words = words(&plain);
    let planned = words.iter().any(|word| PLAN_WORDS.contains(&word.as_str()));
    planned && (ukoo_core::steps::asked(line, "") || asks(line) || SETTING_OUT.iter().any(|lead| plain.contains(lead)))
}

/// Whether the line leaves it to Fren what to talk about: "What's on your mind?", "You pick.".
pub fn hands_over(said: &str) -> bool {
    let plain = said.to_lowercase().replace('\u{2019}', "'");
    plain.split_whitespace().count() <= MOST_HANDING_WORDS && HANDING_OVER.iter().any(|words| plain.contains(words))
}

pub fn note(chatty: bool, history: &[Message], said: &str) -> Option<&'static str> {
    let question = said.trim_end().ends_with('?');
    // A request gets the reply it asks for: told to just react unless they asked, the 4B answered one with "Yeah.".
    let telling = !said.contains('?') && said.split_whitespace().count() >= TELLING && !asks(said);
    let asked = asked_in_a_row(history);
    let kept_it_going = minimal(said) && asked == 0 && history.last().is_some_and(|m| m.role == "assistant");
    let asks_back = if chatty { asked < 2 } else { asked == 0 && !question };
    if is_goodbye(said) || kept_it_going || (telling && (planning(history, said) || !trails_off(said))) {
        None
    } else if telling && short_in_a_row(history) < 2 {
        Some(contract::KEEP_GOING)
    } else {
        asks_back.then_some(contract::ASK_BACK)
    }
}

/// Whether the words are only a hello, leaving the start of the conversation to Fren.
pub fn is_hello(text: &str) -> bool {
    let words = words(text);
    words.iter().all(|word| HELLO.contains(&word.as_str())) && words.iter().any(|word| word != "fren")
}

/// The line again, called out to its owner by name when Fren knows it.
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

    fn is_for_it(piece: &Piece, floor: &Floor) -> bool {
        not_for_it(piece, floor).is_none()
    }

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
        let (ask, said) = (Some(contract::ASK_BACK), "I'm building a drone.");
        assert_eq!(note(true, &[], said), ask);
        assert_eq!(note(true, &replied(&["Why?"]), "What do you think of drones?"), ask);
        assert_eq!(note(true, &replied(&["Why?", "How?"]), said), None);
        assert_eq!(note(true, &[], "Okay, bye!"), None);
        assert_eq!(note(false, &[], said), ask);
        assert_eq!(note(false, &replied(&["Why?"]), said), None);
        assert_eq!(note(false, &[], "What do you think of drones?"), None);
    }

    #[test]
    fn keeps_them_going_while_they_tell_something() {
        let telling = "So we got to the market and the whole place was flooded, stalls floating down the road, and";
        assert_eq!(note(false, &[], telling), Some(contract::KEEP_GOING));
        let told = "So we got to the market and the whole place was flooded, stalls floating down the road.";
        assert_eq!(note(false, &[], told), None, "a whole line gets a turn of its own");
        assert_eq!(note(true, &[], told), None);
        let asked_twice = replied(&["What made you pick that one over the others?", "And how did your sister take it?"]);
        assert_eq!(note(true, &asked_twice, telling), Some(contract::KEEP_GOING));
        assert_eq!(note(false, &replied(&["Oh no.", "No way."]), telling), Some(contract::ASK_BACK), "its own turn after two");
        assert_eq!(note(false, &replied(&["No way.", "Seriously?"]), telling), None);
        assert_eq!(note(false, &[], "I was thinking we could go to the market tomorrow if it stops raining, what do you think?"), None);
        let asked_first = "Did you send the text to my phone? Or you could put it in the chat like the first one.";
        assert_eq!(note(false, &[], asked_first), Some(contract::ASK_BACK));
        assert_eq!(note(false, &[], "Okay, I have to go now, my mum is calling me, talk to you later."), None);
        let request = "give me some hard facts about tech that will blow my mind";
        assert_eq!(note(false, &[], request), Some(contract::ASK_BACK), "a request, not telling");
        let typed = "what does it take for me to be a badass rust systems engineer";
        assert_eq!(note(false, &[], typed), Some(contract::ASK_BACK), "a question typed without its mark");
        let need = "I'm not facing any challenge. I just need to know how to monetize it. You're not even helping.";
        assert_ne!(note(false, &[], need), Some(contract::KEEP_GOING), "a need, not telling");
    }

    #[test]
    fn a_plan_laid_out_gets_a_reply_not_a_nod() {
        // The coach of holds_up_in_talk, 1 Dec, met with "Yeah." five times.
        let day = "Monday morning: film study. Afternoon: strength and conditioning. Evening: team meeting.";
        assert!(planning(&[], day));
        assert_eq!(note(false, &[], day), None);
        let asked = vec![
            Message::user(contract::message("Okay, Fren, I need to plan a training week for my football team.", &[], None)),
            Message::assistant(r#"{"say": "Sure, where do we start?", "do": []}"#.into()),
        ];
        let drills = "Offensive line pass protection, defensive line stunts and wide receiver route running in the morning.";
        assert!(planning(&asked, drills), "soon after a plan was asked for");
        assert_eq!(note(false, &asked, drills), None);
        let story = "So we got to the market and the whole place was flooded, stalls floating down the road.";
        assert!(!planning(&[], story));
        let first = "Alright, let's plan a training week for the team. Start with Monday being light, focusing on conditioning.";
        assert_eq!(note(false, &[], first), None, "the line that asks for it too: it got \"Yeah.\" live");
        let passing = vec![Message::user(contract::message("My plan fell through when the bus never came.", &[], None))];
        assert!(!planning(&passing, story), "a plan named in passing isn't one being made");
        assert!(
            !planning(&[], "My reason: I was tired, and the bus never came, so I walked home in the rain."),
            "a colon that places nothing"
        );
    }

    #[test]
    fn hears_the_choice_left_to_it() {
        for handed in
            ["What's on your mind?", "Fren, what do you want to talk about?", "You pick.", "Okay, what do you want to know?", "Surprise me"]
        {
            assert!(hands_over(handed), "{handed}");
        }
        for theirs in [
            "What's on your mind about the trip to Lagos next week with my sister and her kids?",
            "I'll pick the blue one.",
            "What do you want for dinner?",
        ] {
            assert!(!hands_over(theirs), "{theirs}");
        }
    }

    #[test]
    fn goes_on_after_a_few_words_of_theirs() {
        let told = replied(&["Quantum computers could crack a lot of today's encryption."]);
        assert_eq!(note(false, &told, "Nice."), None);
        assert_eq!(note(true, &told, "Oh wow, cool."), None);
        assert_eq!(note(true, &replied(&["Want to hear how?"]), "Yeah."), Some(contract::ASK_BACK), "an answer to its question");
        assert_eq!(note(false, &told, "I'm building a drone."), Some(contract::ASK_BACK), "news of their own");
        assert_eq!(note(false, &[], "Nice."), Some(contract::ASK_BACK), "nothing of Fren's before it");
    }

    /// A conversation in which Fren replied each of `says` in turn.
    fn replied(says: &[&str]) -> Vec<Message> {
        says.iter()
            .flat_map(|say| [Message::user("Okay.".into()), Message::assistant(serde_json::json!({ "say": say, "do": [] }).to_string())])
            .collect()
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
    fn news_comes_after_a_date_coming_up() {
        let now = at(2, 10, 0);
        let reading = Reading {
            id: 4,
            topic: "cricket".into(),
            why: String::new(),
            title: "A record chase".into(),
            source: "Example".into(),
            link: "https://example.com".into(),
            note: "A side chased 400.".into(),
            read_at: secs(&now) - HOUR,
        };
        let lately = [fact(1, "Grace is learning Python.", secs(&now) - DAY)];
        assert_eq!(pick_with(Some(reading.clone()), &lately, &[], &now, 0), Some(Topic::Reading(reading.clone())));
        let due = [fact(3, "The demo is on 3 November.", secs(&now) - 20 * DAY)];
        assert!(matches!(pick_with(Some(reading), &due, &[], &now, 0), Some(Topic::Fact { id: 3, .. })));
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
        assert_eq!(pick(std::slice::from_ref(&stale), &[], &now, 0), Some(Topic::Fact { id: 1, text: stale.1.clone() }));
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
        assert!(calls_it("Hey friend, what time is it?"), "\"Hey Fren\" as Parakeet writes it");
        assert!(calls_it("Hey, friend."));
        assert!(calls_it("Hi friend."), "\"Hi Fren\" as Parakeet writes it");
        assert!(calls_it("Hello friend, are you there?"));
        assert!(calls_it("Yo, friend."));
        assert!(calls_it("Fren, what time is it?"), "typed");
        assert!(calls_it("Friend."), "the name alone, as Parakeet writes it");
        assert!(calls_it("Friends?"));
        assert!(calls_it("friend"));
        assert!(calls_it("Friend, what time is it?"), "opening the line before a pause");
        assert!(calls_it("Yo friends."));
        assert!(calls_it("Okay friend."));
        assert!(!calls_it("My friend is coming over later."));
        assert!(!calls_it("I said hi to my friend."), "a greeting, but not right before it");
        assert!(!calls_it("What's the weather like, friend?"), "a bare friend is everyday talk");
        assert!(!calls_it("Friends are the best thing in life."), "opening a sentence, not called");
        assert!(!calls_it("A friend."));
        assert!(!calls_it("Yo, I need to get a girlfriend."));
        assert!(!calls_it("The people next door are loud tonight."));

        assert!(says_stop("Stop!"));
        assert!(says_stop("Hold on, wait."));
        assert!(!says_stop("Wait until you see what the stop signs on the highway say."));

        assert_eq!(asks_to_mute("Mute."), Some(true));
        assert_eq!(asks_to_mute("Hey Fren, mute yourself."), Some(true));
        assert_eq!(asks_to_mute("Okay friend, go on mute please."), Some(true));
        assert_eq!(asks_to_mute("Can you mute yourself?"), Some(true));
        assert_eq!(asks_to_mute("Unmute."), Some(false));
        assert_eq!(asks_to_mute("Mute the TV."), None, "it's the TV they want quiet");
        assert_eq!(asks_to_mute("My uncle is mute."), None);
        assert_eq!(asks_to_mute("Be quiet."), None, "a stop, not a mute");
        assert_eq!(asks_to_mute("Are you mute?"), None);

        assert!(is_goodbye("Okay, bye Fren."));
        assert!(is_goodbye("Thanks, that's all for now."));
        assert!(is_goodbye("Talk to you later."));
        assert!(!is_goodbye("Be quiet, I'm on a call."));
        assert!(!is_goodbye("Go away."));
    }

    #[test]
    fn a_hello_is_nothing_of_their_own() {
        for hello in [
            "Hi Fren.",
            "Hey, good morning!",
            "Fren, you there?",
            "How are you?",
            "What's up, bro?",
            "I'm back.",
            "Good evening Fren, how's it going?",
        ] {
            assert!(is_hello(hello), "{hello}");
        }
        for theirs in [
            "What's the capital of Ethiopia?",
            "Hi Fren, what did we talk about yesterday?",
            "I just got back from the gym.",
            "Fren.",
            "Hey, show me a map of Nairobi.",
            "",
        ] {
            assert!(!is_hello(theirs), "{theirs}");
        }
    }

    #[test]
    fn a_reply_comes_after_what_it_answers() {
        let secs = Duration::from_secs_f32;
        assert!(is_a_reply(secs(2.0), secs(0.4), secs(5.0)), "3 s after Fren finished");
        assert!(is_a_reply(secs(3.0), secs(0.4), secs(2.0)), "starting just before it finished");
        assert!(is_a_reply(secs(4.5), secs(0.4), secs(2.0)), "a quick answer: the clip starts 0.8 s early");
        assert!(!is_a_reply(secs(6.0), secs(0.4), secs(2.0)), "well before it finished: the room, not an answer");
        assert!(!is_a_reply(secs(2.0), secs(0.4), secs(0.0)), "during the reply it's still speaking");
        assert!(!is_a_reply(secs(4.0), secs(3.0), secs(2.0)), "over before it finished");
        assert!(is_a_reply(secs(2.0), secs(0.4), secs(25.0)), "23 s after: someone stopped to think");
        assert!(!is_a_reply(secs(2.0), secs(0.4), secs(33.0)), "31 s after it finished");
    }

    #[test]
    fn names_the_rule_that_drops_a_piece() {
        let closed =
            Floor { open: false, awaited: false, talked_over: false, quiet: Duration::from_secs(133), strangers: false, everyone: false };
        let piece = Piece {
            began: Duration::from_secs(2),
            ended: Duration::ZERO,
            over: false,
            calls_it: false,
            own_voice: false,
            whose: Whose::Known,
            unclear: false,
            thinking: false,
        };
        assert_eq!(not_for_it(&piece, &closed), Some(NotForIt::NotAReply), "long after Fren's line");
        assert_eq!(not_for_it(&piece, &Floor { open: true, ..closed }), None);
        assert_eq!(not_for_it(&Piece { thinking: true, ..piece }, &closed), Some(NotForIt::Thinking));
        assert_eq!(not_for_it(&Piece { whose: Whose::Stranger, ..piece }, &closed), Some(NotForIt::Stranger));
        let unclear = Piece { unclear: true, whose: Whose::Stranger, ..piece };
        assert_eq!(not_for_it(&unclear, &closed), Some(NotForIt::Unclear), "the first rule that drops it");
        let near = Floor { open: true, strangers: true, ..closed };
        assert_eq!(not_for_it(&Piece { whose: Whose::Unsure, ..piece }, &near), Some(NotForIt::ShortNearOthers));
        assert_eq!(not_for_it(&Piece { whose: Whose::Unsure, over: true, ..piece }, &near), None, "said over Fren");
        assert_eq!(not_for_it(&Piece { calls_it: true, whose: Whose::Stranger, ..piece }, &closed), None, "its name always counts");
    }

    #[test]
    fn says_why_it_dropped_something() {
        let quiet = |secs| Floor {
            open: false,
            awaited: false,
            talked_over: false,
            quiet: Duration::from_secs(secs),
            strangers: false,
            everyone: false,
        };
        assert!(dropped(&quiet(33), NotForIt::NotAReply).contains("33 s after Fren last spoke"));
        assert!(dropped(&quiet(0), NotForIt::NotAReply).contains("while Fren was talking"));
        assert!(dropped(&quiet(900), NotForIt::NotAReply).contains("long after"));
        assert!(dropped(&Floor { talked_over: true, ..quiet(5) }, NotForIt::NotAReply).contains("talked over"));
        assert!(dropped(&quiet(5), NotForIt::Stranger).contains("a voice it doesn't know"));
        assert!(
            dropped(&Floor { strangers: true, ..quiet(12) }, NotForIt::ShortNearOthers)
                .contains("12 s after Fren last spoke, with other voices near")
        );
        assert!(dropped(&quiet(33), NotForIt::NotAReply).ends_with("Say \"Hey Fren\" to talk to it."));
        assert_eq!(dropped(&quiet(133), NotForIt::Unclear), "Couldn't make out most of that: dropped. Say \"Hey Fren\" to talk to it.");
        assert_eq!(dropped(&quiet(5), NotForIt::Thinking), "Only a thinking sound: still listening.");
    }

    #[test]
    fn uh_or_hmm_alone_is_no_turn() {
        for said in ["Uh", "Um.", "Uh, um…", "Öhm.", "Hmm.", "hmm"] {
            assert!(only_thinking(said), "{said}");
        }
        for said in ["Hmm?", "Uh-huh.", "Um, what time is it?", "Uh, Fren.", "Okay.", ""] {
            assert!(!only_thinking(said), "{said}");
        }
        let secs = Duration::from_secs_f32;
        // "Uh" in the owner's voice, a few seconds after Fren's line.
        let uh = Piece {
            began: secs(1.0),
            ended: secs(0.5),
            over: false,
            calls_it: false,
            own_voice: false,
            whose: Whose::Known,
            unclear: false,
            thinking: true,
        };
        let open = Floor { open: true, awaited: false, talked_over: false, quiet: secs(5.0), strangers: false, everyone: false };
        assert!(!is_for_it(&uh, &open), "on an open floor");
        assert!(!is_for_it(&uh, &Floor { awaited: true, ..open }), "a line of Fren's waits: they're thinking about it");
        assert!(!is_for_it(&Piece { over: true, ..uh }, &open), "said over Fren");
        assert!(!is_for_it(&Piece { calls_it: true, ..uh }, &open), "straight after a call: it waits for the line after");
    }

    #[test]
    fn knows_when_it_is_asked_to_say_it_again() {
        for asked in [
            "What?",
            "What did you say?",
            "Sorry, what?",
            "Sorry?",
            "Fren, can you repeat that please?",
            "Come again?",
            "Say that again.",
            "I didn't catch that.",
            "Huh?",
            "What was that, Fren?",
            "Say it again, say it again.",
            "What? What did you say?",
            "Huh? Say that again.",
            "Can you say that to me again?",
            "Could you repeat that for me?",
            "What? What did you just say now?",
            "What was that just now?",
        ] {
            assert!(asks_to_repeat(asked), "{asked}");
        }
        for not in [
            "What do you mean?",
            "What? No way.",
            "What should I eat?",
            "Fren.",
            "Sorry I'm late.",
            "Sorry, I'm late.",
            "Say something.",
            "Repeat after me: I am a robot.",
            "What for?",
            "What now?",
            "What? Say it in French.",
            // a talk's, misheard: the Mind's to answer.
            "Can you say that to you in?",
        ] {
            assert!(!asks_to_repeat(not), "{not}");
        }
    }

    #[test]
    fn takes_turns_from_voices_it_knows() {
        let secs = Duration::from_secs_f32;
        let piece = |whose| Piece {
            began: secs(3.0),
            ended: secs(0.5),
            over: false,
            calls_it: false,
            own_voice: false,
            whose,
            unclear: false,
            thinking: false,
        };
        let open = Floor { open: true, awaited: false, talked_over: false, quiet: secs(5.0), strangers: false, everyone: false };
        assert!(is_for_it(&piece(Whose::Known), &open));
        assert!(is_for_it(&piece(Whose::Unsure), &open), "too short to tell: as before the voice check");
        assert!(!is_for_it(&piece(Whose::Stranger), &open), "a voice it doesn't know, mid-conversation");
        assert!(is_for_it(&piece(Whose::Stranger), &Floor { everyone: true, ..open }), "after someone was introduced");
        // 9 Nov: a YouTube video began 17 s after Fren's line and went on for 22 s.
        let video = Piece { began: secs(22.0), ..piece(Whose::Stranger) };
        assert!(!is_for_it(&video, &Floor { quiet: secs(39.0), ..open }));
        assert!(is_for_it(&Piece { calls_it: true, ..piece(Whose::Stranger) }, &open), "its name always counts");
        let room = Floor { open: false, ..open };
        assert!(!is_for_it(&Piece { calls_it: true, own_voice: true, ..piece(Whose::Unsure) }, &room), "its own voice saying its name");
        assert!(is_for_it(&piece(Whose::Known), &room), "a reply 2 s after its line");
        assert!(!is_for_it(&piece(Whose::Stranger), &room));
        assert!(!is_for_it(&piece(Whose::Known), &Floor { quiet: secs(40.0), ..room }), "long after its line it needs its name");
        assert!(is_for_it(&piece(Whose::Known), &Floor { awaited: true, ..room }));
        assert!(!is_for_it(&piece(Whose::Stranger), &Floor { awaited: true, ..room }), "a TV can't answer a line of Fren's");
    }

    #[test]
    fn with_other_voices_near_a_short_piece_needs_its_name() {
        let secs = Duration::from_secs_f32;
        // 1 s long, too short to tell whose: a sung line, a TV's scrap, or the owner's "Okay."
        let short = Piece {
            began: secs(1.5),
            ended: secs(0.5),
            over: false,
            calls_it: false,
            own_voice: false,
            whose: Whose::Unsure,
            unclear: false,
            thinking: false,
        };
        let near = Floor { open: true, awaited: false, talked_over: false, quiet: secs(7.5), strangers: true, everyone: false };
        let later = Floor { quiet: secs(21.5), ..near };
        assert!(!is_for_it(&short, &near), "begun 6 s after its line: a talk playing on begins that soon too");
        assert!(answers_quickly(&short, &near) && !answers_quickly(&short, &later));
        assert!(is_for_it(&short, &Floor { everyone: true, ..later }), "after someone was introduced");
        assert!(!is_for_it(&short, &later), "begun 20 s after: likelier the song than an answer");
        assert!(is_for_it(&short, &Floor { strangers: false, ..later }), "with no other voice near, as before");
        assert!(!is_for_it(&short, &Floor { awaited: true, ..later }), "not even while a line of Fren's waits");
        assert!(is_for_it(&Piece { calls_it: true, ..short }, &later), "its name always counts");
        assert!(is_for_it(&Piece { over: true, ..short }, &Floor { quiet: secs(0.0), ..near }), "said over it, and it gave way");
        assert!(!is_for_it(&short, &Floor { talked_over: true, ..near }), "after someone talked over its line");
        assert!(!is_for_it(&Piece { own_voice: true, ..short }, &near), "its own voice heard back");
        let known = Piece { began: secs(3.5), whose: Whose::Known, ..short };
        assert!(is_for_it(&known, &later), "a voice it knows, long enough to tell, as before");
    }

    #[test]
    fn knows_a_line_it_could_not_make_out() {
        // the owner rapping a song's lines, 6 of 13 words doubted when heard again (8 live).
        assert!(unclear("I'm on a kunkunchi nakoho tunchi. I got some fine riches I can", 6));
        assert!(unclear("Reach, um, identifying keywords.", 2), "2 of 4");
        assert!(!unclear("Just remind me to call Esther in five minutes.", 2), "a name in a line it made out");
        assert!(!unclear("Draw the Maris.", 2), "too short: a name worth checking");
        assert!(!unclear("", 0));
    }

    #[test]
    fn a_line_it_could_not_make_out_counts_only_as_an_answer() {
        let secs = Duration::from_secs_f32;
        // in the owner's voice, 2 min after Fren's last line, with the window open.
        let rapped = Piece {
            began: secs(9.0),
            ended: secs(1.0),
            over: false,
            calls_it: false,
            own_voice: false,
            whose: Whose::Known,
            unclear: true,
            thinking: false,
        };
        let open = Floor { open: true, awaited: false, talked_over: false, quiet: secs(133.0), strangers: false, everyone: false };
        assert!(!is_for_it(&rapped, &open), "out of the blue");
        assert!(is_for_it(&Piece { unclear: false, ..rapped }, &open), "made out, as before");
        assert!(is_for_it(&rapped, &Floor { quiet: secs(10.0), ..open }), "an answer to its line gets its check");
        assert!(is_for_it(&Piece { calls_it: true, ..rapped }, &open), "its name always counts");
        assert!(is_for_it(&Piece { over: true, ..rapped }, &open), "said over it, and it gave way");
        assert!(is_for_it(&rapped, &Floor { awaited: true, ..open }), "a line of Fren's waits for an answer");
        assert!(!is_for_it(&rapped, &Floor { everyone: true, ..open }), "every voice counts, still not words it can't make out");
    }

    #[test]
    fn hears_being_asked_to_be_chatty() {
        assert_eq!(asked_for("Be chatty today."), Some(Switch::On));
        assert_eq!(asked_for("Fren, turn on chatty mode."), Some(Switch::On));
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
