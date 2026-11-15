//! Looking something up when asked: what the words ask to look up, and what the Mind reads of what was found (contract
//! v2.27). The Mind can't go online, so the engine looks during the turn and its note under their words says what it
//! found. Fetching is the engine's.

use crate::research::{self, Asked as Research};
use crate::skills::Skill;
use crate::text::{self, cut};

/// Where a lookup reads.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Sources {
    /// "What's new in …": the news alone.
    News,
    /// "Look up …": the opening of the best Wikipedia page, and the news.
    WikipediaAndNews,
}

/// What they asked to look up. An empty query points back at what they said before: "look it up".
#[derive(Debug, PartialEq)]
pub struct Lookup {
    pub query: String,
    pub sources: Sources,
}

// Said just before what's new on something. With nothing after it, "what's new?" asks what research mode read for them.
const NEWS: &[&str] = &[
    "what's new in",
    "what's new on",
    "what's new with",
    "what's new about",
    "what's the latest in",
    "what's the latest on",
    "what's the latest with",
    "what's the latest about",
    "what's the latest news in",
    "what's the latest news on",
    "what's the latest news about",
    "what's the news on",
    "what's the news about",
    "what's in the news on",
    "what's in the news about",
    "any news on",
    "any news about",
    "anything new in",
    "anything new on",
    "anything new with",
    "anything new about",
    "tell me the latest in",
    "tell me the latest on",
    "tell me the latest about",
    "give me the latest in",
    "give me the latest on",
    "give me the latest about",
    "tell me something new in",
    "tell me something new about",
    "teach me something new in",
    "teach me something new about",
];
// Said with nothing after it, pointing back at what they asked before. "Google" goes no further: "Google released a phone".
const BACK: &[&str] = &[
    "look it up",
    "look that up",
    "look this up",
    "look them up",
    "look those up",
    "search it up",
    "search that up",
    "google it",
    "google that",
    "google this",
    "google them",
];
// The internet by name, before what to look up, or with nothing after it, which points back. Plain "search for" is left
// out: "search for the red ball" is a job for a body.
const ONLINE: &[&str] = &[
    "check online",
    "look online",
    "search online",
    "check the internet",
    "check on the internet",
    "look on the internet",
    "search the internet",
    "browse the internet",
    "check the web",
    "look on the web",
    "search the web",
    "browse the web",
    "check google",
    "search google",
    "look on google",
    "check wikipedia",
    "search wikipedia",
    "look on wikipedia",
];
const READ_UP: &[&str] = &["search up", "read up on", "read up about"];
// Asks only when said as a request: "find out when the bus comes", not "I'll find out tomorrow". With no body, as
// lookups run, "search for" can't mean the red ball.
const REQUESTS: &[&str] = &["find out", "search for", "look into"];
// What comes just before a request: "can you find out…", "please search for…", "Fren, look into…".
const LEADS: &[&str] = &["you", "please", "pls", "just", "go", "and", "then", "fren", "now"];
// "Look up" alone, or before where to look, is a job for a body: "look up at the sky", "look up here".
const LOOK_UP: &[&str] = &["look up"];
const BODY: &[&str] = &[
    "at", "to", "here", "there", "and", "into", "over", "from", "high", "again", "down", "ahead", "above", "toward", "towards", "straight",
];
// What's looked up ends before these: "look up flights to Mombasa please", "… the election because I missed it".
const ENDS: &[&str] = &[
    "please", "thanks", "thank", "fren", "okay", "ok", "because", "cause", "cuz", "since", "so", "i", "i'm", "im", "i'd", "we", "we're",
    "now", "today", "tonight", "lately", "recently",
];
// Taken off either end of what's looked up: "check online for X", "look up X for me", "look up X online".
const LEADING: &[&str] = &["for", "about", "if", "whether", "online"];
const TRAILING: &[&str] =
    &["for me", "for us", "online", "on the internet", "on the web", "on google", "on wikipedia", "real quick", "quickly"];
// A question about someone, "what's new with you?", "any news on your trip?", isn't one for the internet.
const PERSONAL: &[&str] = &[
    "you", "your", "yours", "yourself", "me", "my", "mine", "myself", "him", "his", "her", "hers", "us", "our", "ours", "we", "i", "i'm",
    "i've",
];
const MOST_WORDS: usize = 10;
// What "look it up" looks up: the gist of a question fits in a dozen words.
const MOST_BACK_WORDS: usize = 12;
// A line of these alone asks nothing to look up.
const FILLER: &[&str] = &[
    "yeah", "yes", "yep", "yup", "no", "nope", "ok", "okay", "sure", "hmm", "mm", "right", "cool", "nice", "wow", "really", "what", "huh",
    "oh", "ah", "alright", "fine", "thanks", "so", "well", "and", "but", "fren",
];
// Beside FILLER, ASKING and PERSONAL, words that name nothing to look up: the talk itself ("Can you hear me?", "When I
// asked you to look…") and the small words between.
const ABOUT_THE_TALK: &[&str] = &[
    "hear",
    "heard",
    "hearing",
    "listen",
    "listening",
    "hello",
    "hi",
    "hey",
    "get",
    "got",
    "understand",
    "ask",
    "asked",
    "say",
    "said",
    "mean",
    "meant",
    "look",
    "looking",
    "talk",
    "talking",
    "still",
    "again",
    "just",
    "wait",
    "sorry",
    "that",
    "this",
    "to",
    "for",
    "of",
];
// How far back "look it up" points: a few exchanges.
const MOST_BACK: usize = 6;
// About 60 tokens of the Mind's 4,096 a story; Bing's summaries ran near 170 characters on 14 Nov.
const SUMMARY_CHARS: usize = 300;
// Only the news knows these: Wikipedia's best page for "who won the match last night" was a film, "Last Night in Soho".
const RECENT: &[&str] = &[
    "today",
    "tonight",
    "yesterday",
    "last night",
    "this morning",
    "this afternoon",
    "this evening",
    "this week",
    "this weekend",
    "right now",
];
// What makes a query a question, which Wikipedia's search matches as words: "Which country has the most lakes?" found
// Sweden's lakes, and "country most lakes" Canada's. "How" and "why" stay: "bees make honey" is a band's name.
const ASKING: &[&str] = &[
    "who", "what", "what's", "which", "where", "when", "whose", "whom", "is", "are", "was", "were", "do", "does", "did", "has", "have",
    "had", "the", "a", "an", "can", "could", "would", "will", "you", "me", "tell", "there", "it",
];

/// What the words ask to look up, if anything.
pub fn asked(said: &str) -> Option<Lookup> {
    // Following or dropping the news on something is research mode's, even when it says "what's new".
    if matches!(research::asked(said), Some(Research::Follow(_) | Research::Drop(_))) {
        return None;
    }
    let words = text::words(said);
    let topic = |phrases: &[&str]| text::after(&words, phrases, ENDS, MOST_WORDS).map(|topic| tidy(&topic));
    let sources = if text::holds_any(&words, RECENT) { Sources::News } else { Sources::WikipediaAndNews };
    let wide = |query: String| Lookup { query, sources };
    topic(NEWS)
        .filter(|topic| !topic.is_empty())
        .and_then(query)
        .map(|query| Lookup { query, sources: Sources::News })
        .or_else(|| text::holds_any(&words, BACK).then(|| wide(String::new())))
        .or_else(|| topic(ONLINE).and_then(query).map(wide))
        .or_else(|| topic(READ_UP).and_then(query).map(wide))
        .or_else(|| text::asked_after(&words, REQUESTS, LEADS, ENDS, MOST_WORDS).map(|topic| tidy(&topic)).and_then(query).map(wide))
        .or_else(|| {
            topic(LOOK_UP)
                .filter(|topic| topic.split_whitespace().next().is_some_and(|first| !BODY.contains(&first.to_lowercase().as_str())))
                .and_then(query)
                .map(wide)
        })
}

// Beside RECENT, these ask for the news alone: "the latest on physical AI". Asked what's going on with physical AI,
// Wikipedia's best page was a company's, Vention (15 Nov).
const NEWSY: &[&str] = &["news", "latest", "headlines", "update", "updates", "going on", "happening"];
// Only a forecast for where they are answers these, and neither Wikipedia nor the news has one.
const WEATHER: &[&str] = &["weather", "forecast", "forecasts"];

/// Whether what's to be looked up is the weather: asked "What's the weather like today?", the news gave a forecast for
/// Galeton, PA, and the Mind told it as theirs (15 Nov).
pub fn forecast(query: &str) -> bool {
    text::holds_any(&text::words(query), WEATHER)
}

/// What a lookup the Mind chose looks up, and where: its subject cut to MOST_WORDS words, without the words that only say
/// where or for whom to look, in the news alone when it or their words ask for news or something recent. An empty
/// subject points back, as "look it up" does; None when it's about them, which stays off the internet.
pub fn chosen(subject: &str, said: &str) -> Option<Lookup> {
    let words: Vec<&str> = subject.split_whitespace().take(MOST_WORDS).collect();
    let query = query(tidy(words.join(" ").trim_matches(['"', '\u{201c}', '\u{201d}', '.', ',', ';', ':', '!', '?'])))?;
    let both = text::words(&format!("{query} {said}"));
    let news = text::holds_any(&both, RECENT) || text::holds_any(&both, NEWSY);
    Some(Lookup { query, sources: if news { Sources::News } else { Sources::WikipediaAndNews } })
}

/// Whether a skill the Mind chose goes ahead in a turn that looked something up: not another lookup, nor the camera's
/// look, which would describe the room instead, nor a picture they didn't ask for, which takes more of Wikipedia's
/// requests and, when none is found, a line of its own, nor a rule: the Mind makes one from the note's own words
/// ("answer from what was looked up, always") in about one reply in ten.
pub fn keeps(skill: &Skill, said: &str) -> bool {
    match skill {
        Skill::Lookup { .. } | Skill::Look { .. } | Skill::Rule { .. } => false,
        Skill::Show { .. } => text::says_any(said, PICTURE),
        _ => true,
    }
}

// Asking to see it, beside looking it up.
const PICTURE: &[&str] = &["show", "picture", "pictures", "photo", "photos", "image", "images", "map", "look like", "see it"];

/// What a topic asks to look up: None when it's about a person ("your trip"), empty when it only points ("that").
fn query(topic: String) -> Option<String> {
    let first = topic.split_whitespace().next().unwrap_or_default().to_lowercase();
    (!PERSONAL.contains(&first.as_str())).then(|| research::pointed(topic))
}

/// The topic without the words around it that only say where or for whom to look.
fn tidy(topic: &str) -> String {
    let mut words: Vec<&str> = topic.split_whitespace().collect();
    let lower = |words: &[&str]| words.iter().map(|word| word.to_lowercase()).collect::<Vec<_>>().join(" ");
    loop {
        let trailing = TRAILING
            .iter()
            .map(|trail| trail.split(' ').count())
            .find(|&n| n <= words.len() && TRAILING.contains(&lower(&words[words.len() - n..]).as_str()));
        if words.first().is_some_and(|first| LEADING.contains(&first.to_lowercase().as_str())) {
            words.remove(0);
        } else if let Some(n) = trailing {
            words.truncate(words.len() - n);
        } else {
            return words.join(" ");
        }
    }
}

/// What to look up, and where: the query asked, or what "look it up" points back at (`pointed_back`), read in the news
/// alone when it's about something recent. None when "look it up" points at nothing.
pub fn what_to_look_up(asked: Lookup, back: Option<String>) -> Option<(String, Sources)> {
    if !asked.query.is_empty() {
        return Some((asked.query, asked.sources));
    }
    let query = back?;
    let recent = text::holds_any(&text::words(&query), RECENT);
    Some((query, if recent { Sources::News } else { asked.sources }))
}

/// A turn before "look it up", for what it points back at.
pub enum Earlier<'a> {
    Said(&'a str),
    /// What Fren chose to do.
    Chose(Vec<Skill>),
}

/// What "look it up" points back at, from the turns before it, newest first: whatever named something last within
/// MOST_BACK turns, a line of theirs or a lookup, picture or sketch Fren chose. Lines about the talk itself ("Can you hear
/// me?") and other "look it up"s are passed over.
pub fn pointed_back<'a>(earlier: impl IntoIterator<Item = Earlier<'a>>) -> Option<String> {
    earlier.into_iter().take(MOST_BACK).find_map(|turn| match turn {
        Earlier::Said(said) => match asked(said) {
            Some(lookup) if lookup.query.is_empty() => None,
            Some(lookup) => Some(lookup.query),
            None => pointed_at(said),
        },
        Earlier::Chose(skills) => skills.iter().find_map(subject),
    })
}

/// What a skill Fren chose was about, when it's something to look up; nothing about them goes online.
fn subject(skill: &Skill) -> Option<String> {
    let about = match skill {
        Skill::Lookup { query } => query,
        Skill::Show { query: Some(query), .. } => query,
        Skill::Sketch { topic, .. } => topic,
        _ => return None,
    };
    query(tidy(about)).filter(|query| !query.is_empty())
}

/// What Wikipedia's search is asked: the query without the words that only make it a question.
pub fn keywords(query: &str) -> String {
    let kept: Vec<&str> = query
        .split_whitespace()
        .map(|word| word.trim_matches(|c: char| !c.is_alphanumeric()))
        .filter(|word| !word.is_empty() && !ASKING.contains(&word.to_lowercase().replace('\u{2019}', "'").as_str()))
        .collect();
    if kept.is_empty() { query.to_string() } else { kept.join(" ") }
}

/// What "look it up" looks up: the last question in what they said before, else its last sentence, at most
/// MOST_BACK_WORDS words. None when it says nothing to look up, such as "Yeah, okay."
pub fn pointed_at(before: &str) -> Option<String> {
    let mut sentences: Vec<(String, bool)> = Vec::new();
    let mut current = String::new();
    for c in before.chars() {
        current.push(c);
        if matches!(c, '.' | '!' | '?') {
            sentences.push((current.trim().to_string(), c == '?'));
            current.clear();
        }
    }
    sentences.push((current.trim().to_string(), false));
    let gist = |sentence: &str| -> Option<String> {
        let words: Vec<&str> = sentence.split_whitespace().take(MOST_BACK_WORDS).collect();
        words.iter().any(|word| names(word)).then(|| words.join(" "))
    };
    let question = sentences.iter().rev().filter(|(_, asks)| *asks).find_map(|(sentence, _)| gist(sentence));
    question.or_else(|| sentences.iter().rev().find_map(|(sentence, _)| gist(sentence)))
}

/// Whether a word, as said, names something to look up.
fn names(word: &str) -> bool {
    let word = word.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase().replace('\u{2019}', "'");
    !word.is_empty() && ![FILLER, ASKING, PERSONAL, ABOUT_THE_TALK].iter().any(|words| words.contains(&word.as_str()))
}

/// The opening of a Wikipedia page.
#[derive(Debug, Clone, PartialEq)]
pub struct Page {
    pub title: String,
    pub intro: String,
    pub link: String,
}

/// A story in the news, as the Mind reads it after a lookup.
#[derive(Debug, Clone, PartialEq)]
pub struct Headline {
    pub title: String,
    pub source: String,
    /// The day it came out, written out.
    pub day: String,
    pub summary: String,
    pub link: String,
}

/// What a lookup found: the opening of the best Wikipedia page, and the top stories in the news.
#[derive(Debug, Default, PartialEq)]
pub struct Found {
    pub page: Option<Page>,
    pub news: Vec<Headline>,
}

impl Found {
    /// What "read me that" reads: the Wikipedia page, else the first story.
    pub fn link(&self) -> &str {
        self.page.as_ref().map(|page| page.link.as_str()).or_else(|| self.news.first().map(|story| story.link.as_str())).unwrap_or_default()
    }

    /// What it found, as the Mind reads it.
    fn lines(&self) -> String {
        let mut lines = Vec::new();
        if let Some(page) = &self.page {
            lines.push(format!("Wikipedia's page \"{}\" begins: \"{}\"", page.title, page.intro));
        }
        if !self.news.is_empty() {
            let stories: Vec<String> = self
                .news
                .iter()
                .map(|story| {
                    let from: Vec<&str> = [story.source.as_str(), story.day.as_str()].into_iter().filter(|part| !part.is_empty()).collect();
                    let from = if from.is_empty() { String::new() } else { format!(" ({})", from.join(", ")) };
                    let summary = cut(&story.summary, SUMMARY_CHARS);
                    let summary = if summary.is_empty() { String::new() } else { format!(": {summary}") };
                    format!("\"{}\"{from}{summary}", story.title)
                })
                .collect();
            lines.push(format!("In the news: {}.", stories.join("; ")));
        }
        lines.join(" ")
    }
}

/// How a lookup went.
#[derive(Debug, PartialEq)]
pub enum Outcome {
    Found(Found),
    /// Wikipedia and the news answered, with nothing on it.
    Nothing,
    /// Nothing came back, and something didn't answer.
    Failed,
}

/// How a lookup went: what was found counts even when the rest failed.
pub fn outcome(found: Found, failed: bool) -> Outcome {
    match (found.page.is_none() && found.news.is_empty(), failed) {
        (false, _) => Outcome::Found(found),
        (true, true) => Outcome::Failed,
        (true, false) => Outcome::Nothing,
    }
}

/// What goes under their words after a lookup. Asked without being told what it couldn't find, the Mind made the news
/// up in research mode's evals (2 of 12), so a lookup that found nothing says so too.
pub fn note(query: &str, outcome: &Outcome) -> String {
    match outcome {
        Outcome::Found(found) => format!(
            "(You just looked \"{query}\" up online for them. {} Answer from what you found, in your own words, with one specific \
             detail, and say where it's from. Don't add names, numbers or dates it doesn't give; if it doesn't answer what they \
             asked, say so.)",
            found.lines()
        ),
        Outcome::Nothing => {
            format!(
                "(You looked \"{query}\" up online just now and found nothing on it. Say so in a few words, and don't make anything up.)"
            )
        }
        Outcome::Failed => format!(
            "(You tried to look \"{query}\" up online just now and couldn't get through. Say so in a few words, and don't make \
             anything up.)"
        ),
    }
}

/// What goes under "look it up" when nothing said before says what.
pub fn nothing_to_look_up() -> String {
    "(They asked you to look something up, but you didn't catch what: ask them, in a few words.)".to_string()
}

/// What the Mind reads when the lookup it chose was about them: nothing about them goes online.
pub fn kept_home(subject: &str) -> String {
    format!("(\"{subject}\" is about them, and nothing about them goes online, so you didn't look it up. Say so in a few words.)")
}

/// What the Mind reads when it was asked to look up the weather.
pub fn no_forecast() -> String {
    "(You can't look up the weather: Wikipedia and the news, all your lookups read, have no forecast for where they are. \
     Say so in a few words, and don't guess it.)"
        .to_string()
}

/// What the Mind reads when it said it would look up what the engine had already looked up: the note again. With no
/// connection it said "Let me try looking that up again." 3 times in 3 (15 Nov).
pub fn looked_already(note: &str) -> String {
    format!("(You've looked it up already, so don't say you'll look again.)\n{note}")
}

// A reply this long that doesn't say it's about to look is already an answer.
const ANSWER_WORDS: usize = 8;

/// Whether a reply that chose a lookup, and doesn't say it's about to look, has answered already from what the Mind knows:
/// asked how far the moon is, it gave the distance and looked it up as well (15 Nov).
pub fn answers(say: &str) -> bool {
    say.split_whitespace().count() >= ANSWER_WORDS
}

/// What goes back to the Mind when the lookup it chose found something after it had already answered: only what's new.
pub fn adding(query: &str, found: &Found) -> String {
    format!(
        "(You've answered from what you know, and now your lookup of \"{query}\" is back. {} Add only what this says that you \
         didn't, in a sentence or two, and where it's from. If it adds nothing, leave \"say\" empty.)",
        found.lines()
    )
}

/// The note that rides with the turns after a lookup found something.
pub fn riding(query: &str, found: &Found) -> String {
    format!(
        "(What you found when you looked \"{query}\" up: {} Beyond this you don't know more about it; say so if they ask.)",
        found.lines()
    )
}

// Enough of the page for a full answer, in about as much of the Mind's 4,096 tokens as a lookup's note.
const READ_ON_CHARS: usize = 1_800;

/// What goes under "tell me more" just after a lookup or a story Fren told (contract v2.29): more of the page it came
/// from, in place of the note riding with the turn, which says there's no more to know.
pub fn read_on(topic: &str, page: &str) -> String {
    let page = page.trim();
    let read = cut(page, READ_ON_CHARS);
    let more = if read.len() < page.len() { "…" } else { "" };
    format!(
        "(They want more on \"{topic}\", so you opened the page it came from and read on: \"{read}{more}\" Tell them more from \
         it in your own words, in eight to twelve spoken sentences, without saying again what you've told them. Only what \
         the page says: no names, numbers or dates it doesn't give.)"
    )
}

/// What goes under "tell me more" when that page wouldn't open: what rides with the turn is all it knows.
pub fn read_on_failed(topic: &str) -> String {
    format!(
        "(They want more on \"{topic}\", but the page it came from wouldn't open, so you know no more than you've told them. \
         Say so in a sentence or two, and don't make anything up.)"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn news(query: &str) -> Option<Lookup> {
        Some(Lookup { query: query.to_string(), sources: Sources::News })
    }

    fn wide(query: &str) -> Option<Lookup> {
        Some(Lookup { query: query.to_string(), sources: Sources::WikipediaAndNews })
    }

    #[test]
    fn hears_what_s_new_on_something() {
        assert_eq!(asked("What's new in battery recycling?"), news("battery recycling"));
        assert_eq!(asked("Fren, what's the latest on the Mars missions?"), news("the Mars missions"));
        assert_eq!(asked("Any news about electric buses, please"), news("electric buses"));
        assert_eq!(asked("Tell me something new about volcanoes."), news("volcanoes"));
        assert_eq!(asked("what is new in tech today"), news("tech"), "spelled out, and the day left off");
        assert_eq!(asked("whats new with Nvidia"), news("Nvidia"), "as speech recognition writes it");
        assert_eq!(asked("Any news on that?"), news(""), "points back");
    }

    #[test]
    fn hears_something_to_look_up() {
        assert_eq!(asked("Look up the tallest building in Africa."), wide("the tallest building in Africa"));
        assert_eq!(asked("Can you look up who won the match last night?"), news("who won the match last night"), "recent: the news alone");
        assert_eq!(asked("Read up on the James Webb telescope for me."), wide("the James Webb telescope"));
        assert_eq!(asked("Search online for the history of the bicycle"), wide("the history of the bicycle"));
        assert_eq!(asked("Check online who won the election in Ghana"), wide("who won the election in Ghana"));
        assert_eq!(asked("search up cheap flights to Mombasa"), wide("cheap flights to Mombasa"));
        assert_eq!(asked("Hey Fren, look up Nairobi weather please"), wide("Nairobi weather"));
        assert_eq!(asked("Look up bees online"), wide("bees"));
    }

    #[test]
    fn hears_a_request_to_find_out() {
        assert_eq!(asked("Find out when the next iPhone comes out."), wide("when the next iPhone comes out"));
        assert_eq!(asked("Can you search for the best phone under 200 dollars?"), wide("the best phone under 200 dollars"));
        assert_eq!(asked("Fren, look into solar loans for me."), wide("solar loans"));
        assert_eq!(asked("Could you look into it?"), wide(""), "points back");
    }

    #[test]
    fn keeps_only_the_skills_a_lookup_leaves_room_for() {
        let picture = Skill::Show { kind: crate::skills::ShowKind::Image, query: Some("Iconic Tower".into()) };
        let said = "Look up the tallest building in Africa.";
        assert!(!keeps(&Skill::Look { direction: None }, said), "the camera would describe the room");
        assert!(!keeps(&picture, said), "a picture nobody asked for");
        let rule = Skill::Rule { rule: "Answer from what was looked up".into(), lasts: crate::skills::Lasts::Always };
        assert!(!keeps(&rule, said), "a rule made from the note's words");
        assert!(!keeps(&Skill::Lookup { query: "tallest building in Africa".into() }, said), "one lookup a turn");
        assert!(keeps(&picture, "Look up the tallest building in Africa and show me a picture."));
        assert!(keeps(&Skill::Sleep {}, "Look it up, then go to sleep."));
    }

    #[test]
    fn looks_up_what_the_mind_chose() {
        let latest = "Just do some research, do some research online, and tell me what's the latest.";
        assert_eq!(chosen("physical AI", latest), news("physical AI"), "the latest: the news alone");
        assert_eq!(chosen("physical AI", "Just check what's going on with physical AI."), news("physical AI"));
        assert_eq!(chosen("Mars missions", "What's happening with the Mars missions?"), news("Mars missions"));
        assert_eq!(chosen("the history of Lagos.", "Dig into the history of Lagos for me."), wide("the history of Lagos"));
        assert_eq!(chosen("\"who won the match last night\"", "Who won?"), news("who won the match last night"), "recent");
        assert_eq!(chosen("best phones under 200 dollars for me", "Help me pick a phone."), wide("best phones under 200 dollars"));
        assert_eq!(chosen("", "Research that."), wide(""), "points back, as look it up does");
        assert_eq!(chosen("my flight to Mombasa", "Is my flight on time?"), None, "about them: it stays home");
        let long = chosen("one two three four five six seven eight nine ten eleven twelve", "").unwrap();
        assert_eq!(long.query.split_whitespace().count(), MOST_WORDS);
        assert!(kept_home("my flight").contains("nothing about them goes online"));
    }

    #[test]
    fn leaves_the_weather_alone() {
        for query in ["weather today", "the weather for tomorrow in Nairobi", "Weather forecast", "rain forecast"] {
            assert!(forecast(query), "{query}");
        }
        for query in ["physical AI", "whether it's worth it", "the history of Lagos"] {
            assert!(!forecast(query), "{query}");
        }
        assert!(no_forecast().contains("no forecast for where they are"));
    }

    #[test]
    fn after_an_answer_a_lookup_only_adds() {
        assert!(answers("The moon is about 384,400 kilometers away from Earth on average."));
        assert!(!answers("Let me look that up.") && !answers(""));
        let note = adding("distance to the moon", &found());
        assert!(note.contains("You've answered from what you know") && note.contains("Battery recycling reuses"), "{note}");
        assert!(note.ends_with("If it adds nothing, leave \"say\" empty.)"));
        let again = looked_already("(You tried to look \"bees\" up online just now and couldn't get through.)");
        assert!(again.starts_with("(You've looked it up already") && again.ends_with("couldn't get through.)"));
    }

    #[test]
    fn hears_look_it_up() {
        for said in ["Look it up.", "Can you google it?", "Just check online.", "look that up for me", "Search the web."] {
            assert_eq!(asked(said), wide(""), "{said}");
        }
    }

    #[test]
    fn leaves_the_rest_alone() {
        for said in [
            "What's new with you?",
            "What's new in your life?",
            "Anything new?",
            "What's new?",
            "Look up at the sky.",
            "Look up!",
            "Look up here, Fren.",
            "I looked it up yesterday.",
            "Search the room for my keys.",
            "Google released a new phone.",
            "I learned something new about bees.",
            "Teach me something about tech today.",
            "Look up my flight.",
            "Keep me posted on what's new in tech.",
            "I'll find out tomorrow.",
            "We need to find out what happened.",
            "I was searching for my keys.",
            "I'll look into it.",
            "Look into my eyes.",
        ] {
            assert_eq!(asked(said), None, "{said}");
        }
    }

    #[test]
    fn asks_wikipedia_in_keywords() {
        assert_eq!(keywords("Which country has the most lakes?"), "country most lakes");
        assert_eq!(keywords("Who invented the telephone?"), "invented telephone");
        assert_eq!(keywords("the tallest building in Africa"), "tallest building in Africa");
        assert_eq!(keywords("where is the tallest waterfall"), "tallest waterfall");
        assert_eq!(keywords("how bees make honey"), "how bees make honey", "a process asked how, kept whole");
        assert_eq!(keywords("What is it?"), "What is it?", "nothing left to ask with");
    }

    #[test]
    fn knows_what_to_look_up_and_where() {
        let back = |sources| Lookup { query: String::new(), sources };
        let wide = Sources::WikipediaAndNews;
        let pointed = |said: &str| Some(said.to_string());
        assert_eq!(what_to_look_up(back(wide), pointed("Who invented the telephone?")), Some(("Who invented the telephone?".into(), wide)));
        assert_eq!(
            what_to_look_up(back(wide), pointed("Who won the game last night?")),
            Some(("Who won the game last night?".into(), Sources::News)),
            "recent: the news alone"
        );
        assert_eq!(what_to_look_up(back(wide), None), None);
        let asked = Lookup { query: "bees".into(), sources: Sources::News };
        assert_eq!(what_to_look_up(asked, pointed("Who invented the telephone?")), Some(("bees".into(), Sources::News)));
    }

    #[test]
    fn look_it_up_points_back_past_the_talk_itself() {
        // "I meant to look on the internet" after "Can you hear me?" looked up "hear", Wikipedia's "Hear, hear".
        let looked = vec![Skill::Look { direction: None }, Skill::Lookup { query: "quantum superposition diagram".into() }];
        let turns = [
            Earlier::Chose(Vec::new()),
            Earlier::Said("Can you hear me?"),
            Earlier::Said("When I asked you to look right, can you hear me?"),
            Earlier::Chose(looked),
            Earlier::Said("Reaching into a closet. No, I asked you for superposition, yeah."),
        ];
        assert_eq!(pointed_back(turns).as_deref(), Some("quantum superposition diagram"));
    }

    #[test]
    fn look_it_up_points_back_at_what_named_something_last() {
        use crate::skills::ShowKind;
        let looked = || Earlier::Chose(vec![Skill::Lookup { query: "Atom Computing".into() }]);
        let telephone = "Who invented the telephone?";
        assert_eq!(pointed_back([Earlier::Chose(Vec::new()), Earlier::Said(telephone), looked()]).as_deref(), Some(telephone));
        assert_eq!(pointed_back([Earlier::Said("Yeah."), looked()]).as_deref(), Some("Atom Computing"), "past a line that names nothing");
        assert_eq!(
            pointed_back([Earlier::Said("Look it up."), Earlier::Said(telephone)]).as_deref(),
            Some(telephone),
            "past another look it up"
        );
        assert_eq!(
            pointed_back([Earlier::Said("Look up the tallest building in Africa.")]).as_deref(),
            Some("the tallest building in Africa")
        );
        let drawn = Earlier::Chose(vec![Skill::Sketch { topic: "bridges".into(), ideas: Vec::new() }]);
        assert_eq!(pointed_back([drawn]).as_deref(), Some("bridges"));
        let mapped = Earlier::Chose(vec![Skill::Show { kind: ShowKind::Map, query: Some("Lagos".into()) }]);
        assert_eq!(pointed_back([mapped]).as_deref(), Some("Lagos"));
        assert_eq!(
            pointed_back([Earlier::Chose(vec![Skill::Show { kind: ShowKind::Camera, query: None }])]),
            None,
            "the camera names nothing"
        );
        let theirs = Earlier::Chose(vec![Skill::Lookup { query: "my dentist appointment".into() }]);
        assert_eq!(pointed_back([theirs]), None, "nothing about them goes online");
    }

    #[test]
    fn look_it_up_points_back_only_a_few_turns() {
        let mut turns: Vec<Earlier> = (0..MOST_BACK).map(|_| Earlier::Said("Are you there?")).collect();
        turns.push(Earlier::Said("Who invented the telephone?"));
        assert_eq!(pointed_back(turns), None);
        assert_eq!(pointed_back([]), None);
    }

    #[test]
    fn finds_what_look_it_up_points_at() {
        assert_eq!(pointed_at("Who invented the telephone?").as_deref(), Some("Who invented the telephone?"));
        assert_eq!(
            pointed_at("I was reading about bridges. Which is the longest in Africa? Right?").as_deref(),
            Some("Which is the longest in Africa?"),
            "the last question that asks something"
        );
        assert_eq!(pointed_at("The new bridge in Lagos is huge").as_deref(), Some("The new bridge in Lagos is huge"));
        assert_eq!(pointed_at("Yeah, okay."), None);
        assert_eq!(pointed_at(""), None);
        for about_the_talk in ["Can you hear me?", "Are you there?", "Hello?", "Did you get that?", "What do you mean?"] {
            assert_eq!(pointed_at(about_the_talk), None, "{about_the_talk:?}");
        }
        assert_eq!(pointed_at("When I asked you to look right, can you hear me?"), None, "a real talk");
        assert_eq!(
            pointed_at("How many people live in the biggest city in the whole of West Africa these days?").as_deref(),
            Some("How many people live in the biggest city in the whole of"),
            "a dozen words at most"
        );
    }

    fn found() -> Found {
        Found {
            page: Some(Page {
                title: "Battery recycling".into(),
                intro: "Battery recycling reuses the materials in batteries.".into(),
                link: "https://en.wikipedia.org/wiki/Battery_recycling".into(),
            }),
            news: vec![
                Headline {
                    title: "A plant opens in Nakuru".into(),
                    source: "Example News".into(),
                    day: "12 November 2026".into(),
                    summary: "It takes 40 tonnes a day.".into(),
                    link: "https://example.com/plant".into(),
                },
                Headline {
                    title: "No summary".into(),
                    source: String::new(),
                    day: String::new(),
                    summary: String::new(),
                    link: "l".into(),
                },
            ],
        }
    }

    #[test]
    fn tells_the_mind_what_it_found() {
        assert_eq!(found().link(), "https://en.wikipedia.org/wiki/Battery_recycling");
        let note = note("battery recycling", &Outcome::Found(found()));
        assert!(note.contains("Wikipedia's page \"Battery recycling\" begins: \"Battery recycling reuses"), "{note}");
        assert!(
            note.contains(
                "In the news: \"A plant opens in Nakuru\" (Example News, 12 November 2026): It takes 40 tonnes a day.; \"No summary\"."
            ),
            "{note}"
        );
        assert!(note.contains("Don't add names, numbers or dates"), "{note}");
        let news_only = Found { page: None, ..found() };
        assert_eq!(news_only.link(), "https://example.com/plant");
        assert!(riding("battery recycling", &news_only).contains("Beyond this you don't know more"));
    }

    #[test]
    fn says_when_it_found_nothing_or_couldn_t_look() {
        assert_eq!(outcome(Found::default(), false), Outcome::Nothing);
        assert_eq!(outcome(Found::default(), true), Outcome::Failed);
        assert!(matches!(outcome(found(), true), Outcome::Found(_)), "what came back counts");
        assert!(note("bees", &Outcome::Nothing).contains("found nothing on it"));
        assert!(note("bees", &Outcome::Failed).contains("couldn't get through"));
    }

    #[test]
    fn reads_on_in_the_page_it_came_from() {
        let read = read_on("Atom Computing", "  Atom Computing won a $100 million award to build fault-tolerant machines.\n");
        assert!(read.contains("read on: \"Atom Computing won a $100 million award to build fault-tolerant machines.\" Tell"), "{read}");
        assert!(read.contains("eight to twelve spoken sentences") && read.contains("no names, numbers or dates it doesn't give"), "{read}");
        let long = read_on("bees", &"Bees make honey. ".repeat(200));
        assert!(long.len() < READ_ON_CHARS + 600 && long.contains("honey…\" Tell"), "cut, and said so: {long}");
        assert!(read_on_failed("bees").contains("wouldn't open, so you know no more than you've told them"));
        let mut raised = crate::research::Raised::looked_up("bees", "https://example.com/bees", String::new());
        assert!(raised.just_told(), "the turn after it was found");
        raised.this_turn();
        assert!(!raised.just_told() && raised.fresh(), "a turn later it still rides, but more isn't about it");
    }
}
