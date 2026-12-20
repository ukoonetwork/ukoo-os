//! Looking something up when asked: what the words ask to look up, and where it's read. The Mind can't go online, so
//! the engine looks during the turn and its note under their words says what it found (`found`). Fetching is the
//! engine's.

use crate::research::{self, Asked as Research};
use crate::skills::Skill;
use crate::text;

mod found;
mod meant;
mod site;

pub use found::{
    Found, Outcome, Page, WEB_CHARS, WebPage, adding, answers, did_you_know, kept_home, looked_already, no_forecast, note,
    nothing_to_look_up, offered, outcome, read_on, read_on_failed, riding, top_find,
};
pub use meant::{Meant, meant};
pub use site::{Site, site, visited};

/// What kind of lookup it is, which says where it's read (`reads`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Sources {
    /// "What's new in …": the web's news of the last week when there's a web search; else what Wikipedia has.
    News,
    /// "Look up …": the web when there's a web search; else the opening of the best Wikipedia page.
    General,
}

/// The sources a lookup asks, all at once.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Reads {
    pub wikipedia: bool,
    pub web: bool,
}

/// Where a lookup is read, with or without a web search, whatever its kind: the kind only changes what the web is
/// asked. With a web search, Wikipedia isn't asked: the web's results held its page whenever that was the best answer,
/// and one source keeps the note short.
pub fn reads(web: bool) -> Reads {
    Reads { wikipedia: !web, web }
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
// Research asked for, often in words the engine can't take a topic from ("do some research online and tell me what's
// going on with physical AI"): the Mind's own lookup answers these.
const RESEARCH: &[&str] = &["research", "do some research", "do research", "do a bit of research", "do a little research", "dig into"];
// Beside LEADS, research is asked for together: "can we do some research…", "let's dig into…".
const TOGETHER: &[&str] = &["we", "let's", "lets"];
// Asked for, these let the Mind's own lookup go out, though the engine takes no topic from them: "check" can mean the
// oven, and only the Mind can tell that "can you check the latest news in China" means online.
const CHECKS: &[&str] = &["check", "find"];
// Beside LEADS, a check asked for help with: "can you help me check…". "Me" alone isn't one: "let me check".
const HELP: &[&str] = &["help me", "help us"];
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

/// What the words ask to look up, if anything: asked outright, or a question on facts a small Mind gets wrong.
pub fn asked(said: &str) -> Option<Lookup> {
    asked_knowing(said, &[])
}

/// What `asked` looks up, where a name of someone they know (`people`) names nothing new: "Is Amara coming today?" is
/// theirs, not the news.
pub fn asked_knowing(said: &str, people: &[String]) -> Option<Lookup> {
    outright(said).or_else(|| fact_knowing(said, people))
}

/// What the words ask in so many words to look up: "look up…", "check the news on…", an address to visit.
pub fn outright(said: &str) -> Option<Lookup> {
    // Following or dropping the news on something is research mode's, even when it says "what's new".
    if matches!(research::asked(said), Some(Research::Follow(_) | Research::Drop(_))) {
        return None;
    }
    let words = text::words(said);
    let topic = |phrases: &[&str]| text::after(&words, phrases, ENDS, MOST_WORDS).map(|topic| tidy(&topic));
    let sources = if text::holds_any(&words, RECENT) { Sources::News } else { Sources::General };
    let wide = |query: String| Lookup { query, sources };
    site::visit(said)
        .or_else(|| topic(NEWS).filter(|topic| !topic.is_empty()).and_then(query).map(|query| Lookup { query, sources: Sources::News }))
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

/// Whether the words ask Fren to look something up, though maybe not in words the engine takes a topic from: with
/// unasked lookups off, the Mind's own lookup goes out only then.
pub fn asks_to_look(said: &str) -> bool {
    let words = text::words(said);
    let asked = |phrases: &[&str], leads: &[&str]| text::asked_after(&words, phrases, leads, ENDS, MOST_WORDS).is_some();
    // Research on a named topic is a report's: the Mind's lookup would answer it from a few snippets instead.
    let researched = asked(RESEARCH, &[LEADS, TOGETHER].concat()) && crate::report::asked(said).is_none();
    outright(said).is_some() || researched || asked(CHECKS, &[LEADS, HELP].concat())
}

// Questions a small Mind answers from memory, and gets wrong: Once, UFren v5, which hadn't learned the `lookup`
// skill, answered a talk's question about a US policy from memory, wrongly. Laws and policies, prices, release dates, who
// holds a post or won, and anything current.
const FACTS: &[&str] = &[
    "law",
    "laws",
    "legal",
    "illegal",
    "policy",
    "policies",
    "regulation",
    "regulations",
    "ban",
    "bans",
    "banned",
    "tax",
    "taxes",
    "tariff",
    "tariffs",
    "sanctions",
    "visa",
    "price",
    "prices",
    "cost",
    "costs",
    "exchange rate",
    "release",
    "releases",
    "release date",
    "released",
    "launch",
    "launches",
    "launched",
    "election",
    "elections",
    "who won",
    "president",
    "prime minister",
    "ceo",
    "governor",
    "mayor",
    "latest",
    "current",
    "currently",
];
// What's released, asked when: "Oh, it comes with the house?" asks nothing to look up.
const RELEASES: &[&str] = &["come out", "comes out", "coming out"];
// Beside RECENT, said of something named, it's newer than a small Mind knows: asked how Tesla's new flying Roadster flies,
// UFren 0.3 made up propellers. Only as written, so "New York" isn't one.
const NEW: &[&str] = &["new", "newer", "newest", "upcoming"];
// What a question opens with, once what's said before it is off.
const QUESTIONS: &[&str] = &[
    "who", "who's", "what", "what's", "which", "when", "when's", "where", "how", "is", "are", "was", "were", "does", "do", "did", "can",
    "will", "has", "have",
];
// Said before a question: "Hey Fren, so…".
const OPENERS: &[&str] = &["so", "and", "but", "well", "oh", "okay", "ok", "hey", "hi", "hello", "fren", "yeah", "um", "uh", "alright"];
// Asking it without asking anything of its own: "Do you know when…".
const FRAMES: &[&str] = &["do you know", "can you tell me", "could you tell me", "tell me", "any idea", "i wonder"];
// About them, beside PERSONAL: "What's the latest you've stayed up?"
const THEIRS: &[&str] = &["you're", "you've", "you'd", "you'll", "we're", "we've", "we'd", "we'll", "i'd", "i'll"];
// Longer ones are more often talk than a question to look up.
const MOST_QUESTION_WORDS: usize = 20;

/// A question about something a small Mind gets wrong from memory (FACTS), or about something named that's new or
/// recent, looked up as asked: for a talk's question Exa found the law, where the Mind's few words found articles around
/// it. Not one about them, the time or the weather, nor one that names nothing else ("Is that legal?", "What's new?").
pub fn fact(said: &str) -> Option<Lookup> {
    fact_knowing(said, &[])
}

fn fact_knowing(said: &str, people: &[String]) -> Option<Lookup> {
    let known = |word: &str| people.iter().any(|name| name.eq_ignore_ascii_case(bare_name(word)));
    let question = |sentence: String| -> Option<Lookup> {
        let asked = unframed(&sentence);
        let words = text::words(&asked);
        let opening = words.first().map(|word| word.lower.as_str()).unwrap_or_default();
        let opens = QUESTIONS.contains(&opening);
        // Written as a name past its first word, which is capitalised anyway: "Tesla's", "iPhone", "5G".
        let written = words.iter().skip(1).any(|word| written_as_a_name(word) && !known(&word.text));
        let fresh = words.iter().any(|word| NEW.contains(&word.text.as_str())) || text::holds_any(&words, RECENT);
        let on_facts = text::holds_any(&words, FACTS)
            || (["when", "when's"].contains(&opening) && text::holds_any(&words, RELEASES))
            || (fresh && written);
        let theirs = words.iter().any(|word| personal(&word.text) || THEIRS.contains(&word.lower.as_str()));
        // A short word names something when it's written as a name: "the US", "AI".
        let named = words.iter().any(|word| {
            names(&word.text)
                && !FACTS.contains(&word.lower.as_str())
                && (word.text.chars().count() >= 4 || word.text.chars().any(|c| c.is_uppercase() || c.is_ascii_digit()))
        });
        // Opening like one, a sentence is a question unless it ends as a statement: "When administrations change, policies change."
        let asks = (sentence.ends_with('?') || (opens && !sentence.ends_with(['.', '!'])))
            && words.len() <= MOST_QUESTION_WORDS
            && on_facts
            && named
            && !theirs
            && !forecast(&asked)
            && !crate::contract::about_time(&asked);
        let news = text::holds_any(&words, RECENT) || text::holds_any(&words, NEWSY);
        asks.then(|| Lookup {
            query: asked.trim_end_matches(['?', '.', '!']).to_string(),
            sources: if news { Sources::News } else { Sources::General },
        })
    };
    crate::manners::sentences(said).into_iter().rev().find_map(question)
}

/// The words of `said` written as names past a sentence's first, as bare names: "Tesla's" is "Tesla". Who they are
/// decides whether a question about something new is news (`asked_knowing`).
pub fn written_names(said: &str) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    for sentence in crate::manners::sentences(said) {
        for word in text::words(&unframed(&sentence)).iter().skip(1).filter(|word| written_as_a_name(word)) {
            let name = bare_name(&word.text).to_string();
            if !found.contains(&name) {
                found.push(name);
            }
        }
    }
    found
}

fn written_as_a_name(word: &text::Word) -> bool {
    names(&word.text) && word.text.chars().any(|c| c.is_uppercase() || c.is_ascii_digit())
}

fn bare_name(word: &str) -> &str {
    let word = word.trim_matches(|c: char| !c.is_alphanumeric());
    word.strip_suffix("'s").or_else(|| word.strip_suffix("\u{2019}s")).unwrap_or(word)
}

// Who someone is to a person: "my sister Amara", "Amara is my best friend". Pets are someone too.
const RELATIONS: &[&str] = &[
    "friend",
    "friends",
    "bestie",
    "mate",
    "sister",
    "brother",
    "sibling",
    "mum",
    "mom",
    "mother",
    "dad",
    "father",
    "parent",
    "wife",
    "husband",
    "partner",
    "girlfriend",
    "boyfriend",
    "fiance",
    "fiancé",
    "fiancee",
    "fiancée",
    "ex",
    "son",
    "daughter",
    "kid",
    "child",
    "baby",
    "cousin",
    "aunt",
    "auntie",
    "uncle",
    "niece",
    "nephew",
    "grandma",
    "grandpa",
    "grandmother",
    "grandfather",
    "granny",
    "boss",
    "manager",
    "colleague",
    "coworker",
    "co-worker",
    "flatmate",
    "roommate",
    "housemate",
    "neighbour",
    "neighbor",
    "classmate",
    "teacher",
    "student",
    "dog",
    "cat",
    "puppy",
    "kitten",
];
// Between a relation and the name: "a friend called Kofi".
const CALLED: &[&str] = &["called", "named"];
// Before whose someone is: "Amara is my sister", "Amara is Zuri's best friend".
const WHOSE: &[&str] = &["my", "our", "his", "her", "their", "your"];
const INTRODUCES: &[&str] = &["meet"];

/// Whether one of `lines` they said, or kept of what they said, calls `name` someone to them: "my sister Amara", "a
/// friend called Kofi", "Amara is my best friend", "meet Amara". "Arsenal is Kofi's favourite team" doesn't.
pub fn someone(name: &str, lines: &[String]) -> bool {
    lines.iter().any(|line| {
        let words = text::words(line);
        let relation = |i: usize| words.get(i).is_some_and(|word| RELATIONS.contains(&word.lower.as_str()));
        words.iter().enumerate().filter(|(_, word)| bare_name(&word.text).eq_ignore_ascii_case(name)).any(|(at, word)| {
            let before = |back: usize| at.checked_sub(back).and_then(|i| words.get(i)).map(|word| word.lower.as_str());
            let called_by = relation(at.wrapping_sub(1)) && !words[at - 1].ends_sentence
                || before(1).is_some_and(|word| CALLED.contains(&word)) && relation(at.wrapping_sub(2))
                || before(1).is_some_and(|word| INTRODUCES.contains(&word));
            // "Amara is my sister", "Amara's my best friend", "Amara, Zuri's sister,".
            let mut next = at + 1;
            if !word.lower.ends_with("'s") && words.get(next).is_some_and(|word| ["is", "was"].contains(&word.lower.as_str())) {
                next += 1;
            }
            let whose = words.get(next).is_some_and(|word| WHOSE.contains(&word.lower.as_str()) || word.lower.ends_with("'s"));
            let is_someone = whose && (relation(next + 1) || relation(next + 2));
            called_by || is_someone
        })
    })
}

/// A sentence from its question on: "Hey Fren, do you know if the US bans…" asks "the US bans…".
fn unframed(sentence: &str) -> String {
    let bare = |word: &str| word.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase().replace('\u{2019}', "'");
    let mut words: Vec<&str> = sentence.split_whitespace().collect();
    while words.first().is_some_and(|word| OPENERS.contains(&bare(word).as_str())) {
        words.remove(0);
    }
    let starts = |words: &[&str], phrase: &str| {
        let n = phrase.split(' ').count();
        n <= words.len() && words[..n].iter().map(|word| bare(word)).collect::<Vec<_>>().join(" ") == phrase
    };
    if let Some(frame) = FRAMES.iter().find(|frame| starts(&words, frame)) {
        words.drain(..frame.split(' ').count());
        if words.first().is_some_and(|word| ["if", "whether"].contains(&bare(word).as_str())) {
            words.remove(0);
        }
    }
    words.join(" ")
}

// Beside RECENT, these ask for the news alone: "the latest on physical AI". Asked what's going on with physical AI,
// Wikipedia's best page was a company's, Vention.
const NEWSY: &[&str] = &["news", "latest", "headlines", "update", "updates", "going on", "happening"];
// Only a forecast for where they are answers these, and neither Wikipedia nor the news has one.
const WEATHER: &[&str] = &["weather", "forecast", "forecasts"];

/// Whether what's to be looked up is the weather: asked "What's the weather like today?", the news gave a forecast for
/// Galeton, PA, and the Mind told it as theirs.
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
    Some(Lookup { query, sources: if news { Sources::News } else { Sources::General } })
}

/// Words a topic shares with any other without saying what it's about.
const COMMON: &[&str] = &["in", "on", "of", "and", "to", "with", "new", "newest", "latest", "happening", "going", "news", "this", "that"];

/// What their words ask in so many words to look up or check ("check what's happening in big tech"), when the
/// engine can take a topic from them that isn't about them.
pub fn their_topic(said: &str) -> Option<String> {
    let words = text::words(said);
    outright(said)
        .map(|asked| asked.query)
        .or_else(|| text::asked_after(&words, CHECKS, &[LEADS, HELP].concat(), ENDS, MOST_WORDS).map(|topic| tidy(&topic)).and_then(query))
        .filter(|topic| !topic.trim().is_empty())
}

/// Their own topic, when the lookup the Mind chose shares no word of it: asked to "check what's happening in big tech",
/// the small Mind once looked up the Tesla feature talked about before. None when the engine can take no topic from
/// their words, or the Mind's has some of it.
pub fn their_topic_instead(subject: &str, said: &str) -> Option<String> {
    let topic = their_topic(said)?;
    let key = |text: &str| -> Vec<String> {
        text::words(text)
            .into_iter()
            .map(|word| word.lower)
            .filter(|word| ![ASKING, LEADING, OPENERS, NEWSY, RECENT, COMMON].iter().any(|common| common.contains(&word.as_str())))
            .collect()
    };
    let theirs = key(&topic);
    (!theirs.is_empty() && !key(subject).iter().any(|word| theirs.contains(word))).then_some(topic)
}

/// Whether the Mind chose to look up what it already looked up in this talk: once it did so at "I'm not in a rush", and
/// they talked over the wait.
pub fn repeats(subject: &str, earlier: &[String]) -> bool {
    let key = |text: &str| text::words(text).into_iter().map(|word| word.lower).collect::<Vec<_>>();
    let wanted = key(subject);
    !wanted.is_empty() && earlier.iter().any(|before| key(before) == wanted)
}

/// Whether a skill the Mind chose goes ahead in a turn that looked something up: not another lookup, nor the camera's
/// look, which would describe the room instead, nor a rule: the Mind makes one from the note's own words ("answer from
/// what was looked up, always") in about one reply in ten. A map or a picture is held to being asked for, as in any turn
/// (`skills::unasked_show`).
pub fn keeps(skill: &Skill) -> bool {
    !matches!(skill, Skill::Lookup { .. } | Skill::Look { .. } | Skill::Rule { .. })
}

/// What a topic asks to look up: None when it's about a person ("your trip"), empty when it only points ("that").
fn query(topic: String) -> Option<String> {
    (!personal(topic.split_whitespace().next().unwrap_or_default())).then(|| research::pointed(topic))
}

/// Whether a word says whom it's about, "your" or "us", rather than naming something. "US" written so is the country:
/// once the Mind's "US military equipment purchases…" was kept home as if it were about them.
fn personal(word: &str) -> bool {
    word != "US" && PERSONAL.contains(&word.to_lowercase().as_str())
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
        let query = match (points_back(&asked.query), back) {
            (Some(question), Some(back)) => format!("{question} {back}").trim().to_string(),
            _ => asked.query,
        };
        return Some((query, asked.sources));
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
/// A line that itself points ("I need to know what's causing this") is passed over for what it points at, its question
/// kept: "look it up" after it looked up those words three times and found "Know Nothing" (holds_up_in_talk).
pub fn pointed_back<'a>(earlier: impl IntoIterator<Item = Earlier<'a>>) -> Option<String> {
    let mut question: Option<String> = None;
    for turn in earlier.into_iter().take(MOST_BACK) {
        let named = match turn {
            Earlier::Said(said) => match asked(said) {
                Some(lookup) if lookup.query.is_empty() => None,
                Some(lookup) => Some(lookup.query),
                None => pointed_at(said),
            },
            Earlier::Chose(skills) => skills.iter().find_map(subject),
        };
        let Some(named) = named else { continue };
        match points_back(&named) {
            Some(asks) => {
                question.get_or_insert(asks);
            }
            None => return Some(question.map_or(named.clone(), |question| format!("{question} {named}").trim().to_string())),
        }
    }
    None
}

// Where a question starts, so "I need to know what's causing this" asks "what's causing" of what came before.
const QUESTION_WORDS: &[&str] = &["what", "what's", "whats", "why", "how", "which", "who", "whose", "where", "when"];

/// The question a query asks of something said before, when it ends on a word that points back: "what's causing" for
/// "what's causing that", from its last question word on. "Look up what's causing that" found "Causing a Commotion".
pub fn points_back(query: &str) -> Option<String> {
    let words: Vec<&str> = query.split_whitespace().collect();
    let plain = |word: &str| {
        word.trim_matches(|c: char| !c.is_alphanumeric() && c != '\'' && c != '\u{2019}').to_lowercase().replace('\u{2019}', "'")
    };
    let (last, head) = words.split_last()?;
    if !research::POINTING.contains(&plain(last).as_str()) {
        return None;
    }
    let from = head.iter().rposition(|word| QUESTION_WORDS.contains(&plain(word).as_str())).unwrap_or(0);
    Some(head[from..].join(" "))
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

#[cfg(test)]
mod tests {
    #[test]
    fn a_lookup_already_made_in_the_talk_is_a_repeat() {
        let earlier = vec!["Visa rules for Ghana".to_string()];
        assert!(repeats("visa rules for Ghana.", &earlier));
        assert!(!repeats("visa rules for Kenya", &earlier));
        assert!(!repeats("", &[String::new()]));
        assert!(asks_to_look("Look it up again."), "asked outright, it looks again");
    }

    use super::*;

    fn news(query: &str) -> Option<Lookup> {
        Some(Lookup { query: query.to_string(), sources: Sources::News })
    }

    fn wide(query: &str) -> Option<Lookup> {
        Some(Lookup { query: query.to_string(), sources: Sources::General })
    }

    #[test]
    fn reads_the_web_when_there_is_one() {
        assert_eq!(reads(false), Reads { wikipedia: true, web: false }, "no news without a web search: Wikipedia's page at least");
        assert_eq!(reads(true), Reads { wikipedia: false, web: true }, "the web's results hold Wikipedia's page");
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
    fn hears_research_asked_for() {
        for said in [
            "Just do some research online and tell me what's going on with physical AI.",
            "Can we do some research on physical AI?",
            "Research that.",
            "Let's dig into the history of Lagos.",
            "Look up the tallest building in Africa.",
            "Can you help me check the latest news in China about tech?",
            "Check who won the match last night.",
            "Please find the cheapest flight to Mombasa.",
        ] {
            assert!(asks_to_look(said), "{said}");
        }
        for said in [
            "I did some research on bees yesterday.",
            "My research on bees is done.",
            "I'm doing research on batteries.",
            "How far away is the moon?",
            "Let me check the oven.",
            "I'll check the news later.",
            "I can't find my keys.",
            "Can you research electric buses for me?",
            "I need you to do detailed research on the technical implications of MPC wallets.",
        ] {
            assert!(!asks_to_look(said), "{said}");
        }
    }

    #[test]
    fn keeps_only_the_skills_a_lookup_leaves_room_for() {
        assert!(!keeps(&Skill::Look { direction: None }), "the camera would describe the room");
        let rule = Skill::Rule { rule: "Answer from what was looked up".into(), lasts: crate::skills::Lasts::Always };
        assert!(!keeps(&rule), "a rule made from the note's words");
        assert!(!keeps(&Skill::Lookup { query: "tallest building in Africa".into() }), "one lookup a turn");
        assert!(keeps(&Skill::Sleep {}));
        assert!(
            keeps(&Skill::Show { kind: crate::skills::ShowKind::Image, query: Some("Iconic Tower".into()) }),
            "asked or not, as anywhere"
        );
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
    fn looks_up_the_us_but_nothing_about_us() {
        let question = "US military equipment purchases from outside the US";
        assert_eq!(chosen(question, "Check the internet."), wide(question), "a real talk");
        assert_eq!(asked("Look up US election results."), wide("US election results"));
        assert_eq!(asked("What's new with us?"), None);
        assert_eq!(chosen("us and our plans", "Look it up."), None);
    }

    #[test]
    fn looks_up_questions_a_small_mind_gets_wrong() {
        let question = "Is there a policy that stops the US from buying military equipment from abroad?";
        assert_eq!(asked(question), wide(question.trim_end_matches('?')), "answered from memory, wrongly, once");
        for (said, query) in [
            ("When does the next iPhone come out?", "When does the next iPhone come out"),
            ("Hey Fren, do you know when the next iPhone comes out?", "when the next iPhone comes out"),
            ("Can you tell me if the UK bans TikTok?", "the UK bans TikTok"),
            ("Is weed legal in Kenya?", "Is weed legal in Kenya"),
            ("How much does a Tesla Model 3 cost?", "How much does a Tesla Model 3 cost"),
            ("Who is the president of Ghana?", "Who is the president of Ghana"),
            ("I'm driving to Mombasa. What's the price of fuel in Kenya?", "What's the price of fuel in Kenya"),
        ] {
            assert_eq!(fact(said), wide(query), "{said}");
        }
        assert_eq!(fact("Who won the election in Ghana last night?"), news("Who won the election in Ghana last night"));
        // About them, the time or the weather, naming nothing else, or not a question.
        for said in [
            "When does my flight leave?",
            "How much did your phone cost?",
            "What do you think about the new tax law?",
            "What's the latest you've stayed up?",
            "What time is the launch?",
            "Is there a weather forecast for the election?",
            "Is that legal?",
            "Who won?",
            "What's the capital of Kenya?",
            "How do I make chapati?",
            "The new tax law starts in January.",
            // In the friends' corpus.
            "Oh it comes with the house?",
            "And when administrations change, policies change.",
            "How much money this costs.",
        ] {
            assert_eq!(fact(said), None, "{said}");
        }
    }

    #[test]
    fn looks_up_something_named_that_is_new_or_recent() {
        let question = "How does Tesla's new flying Roadster actually fly?";
        assert_eq!(fact(question), wide(question.trim_end_matches('?')), "answered from memory, wrongly, once");
        for (said, query) in [
            ("What can the new iPhone do?", "What can the new iPhone do"),
            ("Hey Fren, how fast is Nvidia's newest chip?", "how fast is Nvidia's newest chip"),
            ("Is the upcoming Avatar film any good?", "Is the upcoming Avatar film any good"),
        ] {
            assert_eq!(fact(said), wide(query), "{said}");
        }
        for (said, query) in [
            ("What did Safaricom announce yesterday?", "What did Safaricom announce yesterday"),
            ("Who scored for Arsenal last night?", "Who scored for Arsenal last night"),
        ] {
            assert_eq!(fact(said), news(query), "{said}");
        }
        // Nothing named, "New" as a name, about them or the time, or not a question.
        for said in [
            "What's new?",
            "What's a good name for a new puppy?",
            "Why do new shoes hurt?",
            "Will it rain today?",
            "Is New York expensive to live in?",
            "Did you watch the new show on Netflix?",
            "How was your day today?",
            "What time does the Arsenal game start tonight?",
            "Google released a new phone today.",
        ] {
            assert_eq!(fact(said), None, "{said}");
        }
    }

    #[test]
    fn someone_they_know_is_not_news() {
        let people = ["Amara".to_string(), "Kofi".to_string()];
        for said in ["Is Amara coming today?", "How's Kofi's new job going?", "Did Amara see the new place yesterday?"] {
            assert!(fact(said).is_some(), "a name it doesn't know is looked up: {said}");
            assert_eq!(asked_knowing(said, &people), None, "{said}");
        }
        assert_eq!(asked_knowing("Is Amara's new Tesla any good?", &people), wide("Is Amara's new Tesla any good"));
        assert_eq!(asked_knowing("Look up Kofi Annan.", &people), asked("Look up Kofi Annan."), "asked outright, it looks");
    }

    #[test]
    fn tells_someone_they_know_from_a_thing() {
        let lines = |lines: &[&str]| lines.iter().map(|line| line.to_string()).collect::<Vec<_>>();
        for (name, said) in [
            ("Amara", "My sister Amara is visiting next week."),
            ("Kofi", "I had lunch with a friend called Kofi."),
            ("Wanjiru", "My boss, Wanjiru, wants the report by Friday."),
            ("Amara", "Amara is my best friend from school."),
            ("Amara", "Amara's my cousin."),
            ("Amara", "Amara is Zuri's sister."),
            ("Zawadi", "Zuri's daughter Zawadi turns five on 20 November."),
            ("Rex", "Our dog Rex ate my shoe."),
            ("Kofi", "Fren, meet Kofi."),
        ] {
            assert!(someone(name, &lines(&[said])), "{name} in {said:?}");
        }
        for (name, said) in [
            ("Tesla", "Tesla makes their car."),
            ("Arsenal", "Arsenal is Kofi's favourite team."),
            ("Tesla", "My friend drives a Tesla."),
            ("Apple", "Apple is my dad's favourite company."),
            ("Amara", "I asked about Amara."),
            ("Kofi", "I met my friend. Kofi Annan was on TV."),
        ] {
            assert!(!someone(name, &lines(&[said])), "{name} in {said:?}");
        }
        assert_eq!(written_names("Hey Fren, is Amara's new Tesla any good?"), ["Amara", "Tesla"]);
        assert_eq!(written_names("What's new?"), Vec::<String>::new());
    }

    #[test]
    fn leaves_the_weather_alone() {
        for query in ["weather today", "the weather for tomorrow in Nairobi", "Weather forecast", "rain forecast"] {
            assert!(forecast(query), "{query}");
        }
        for query in ["physical AI", "whether it's worth it", "the history of Lagos"] {
            assert!(!forecast(query), "{query}");
        }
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
        let wide = Sources::General;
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
    fn a_question_that_points_asks_it_of_what_came_before() {
        // The corn talk of holds_up_in_talk.
        let holes = "It's got holes in the stalks and the leaves are turning yellow.";
        assert_eq!(points_back("what's causing that").as_deref(), Some("what's causing"));
        assert_eq!(points_back("I need to know what's causing this.").as_deref(), Some("what's causing"));
        assert_eq!(points_back("the tallest building in Africa"), None);
        assert_eq!(points_back("Lagos"), None);
        let asked = Lookup { query: "what's causing that".into(), sources: Sources::General };
        let (query, _) = what_to_look_up(asked, pointed_back([Earlier::Said(holes)])).unwrap();
        assert_eq!(query, "what's causing It's got holes in the stalks and the leaves are turning yellow.");
        let looked = Earlier::Chose(vec![Skill::Lookup { query: "what's causing that".into() }]);
        let turns =
            [Earlier::Said("Keep looking. I need to know what's causing this."), looked, Earlier::Said("Oh no."), Earlier::Said(holes)];
        assert_eq!(
            pointed_back(turns).as_deref(),
            Some("what's causing It's got holes in the stalks and the leaves are turning yellow."),
            "past the lines that only point"
        );
        assert_eq!(pointed_back([Earlier::Said("I need to know what's causing this.")]), None, "nothing it points at: asked what");
        let plain = Lookup { query: "the tallest building in Africa".into(), sources: Sources::General };
        assert_eq!(what_to_look_up(plain, Some("Lagos".into())).unwrap().0, "the tallest building in Africa");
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

    #[test]
    fn a_lookup_off_their_topic_takes_theirs() {
        let said = "nothing, i want to learn something new today, check what's happening in big tech";
        let instead = their_topic_instead("Elon Musk's new Reality View feature on Tesla", said);
        assert!(instead.as_deref().is_some_and(|topic| topic.contains("big tech")), "{instead:?}");
        assert_eq!(their_topic_instead("big tech news this week", said), None, "shares their words");
        assert_eq!(their_topic_instead("Tesla Reality View", "check what's new on it"), None, "theirs only points back");
        assert_eq!(their_topic_instead("Tesla Reality View", "how are you doing"), None, "nothing asked to look up");
    }

    #[test]
    fn an_ask_to_check_gives_its_topic_unless_its_theirs() {
        let said = "nothing, i want to learn something new today, check what's happening in big tech";
        assert!(their_topic(said).is_some_and(|topic| topic.contains("big tech")));
        assert_eq!(their_topic("can you check my calendar"), None, "about them");
        assert_eq!(their_topic("I had a long day at work today."), None, "nothing asked");
    }
}
