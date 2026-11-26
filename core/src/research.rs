//! Research mode's decisions: what someone asks Fren to follow, the stories a news feed holds, an article's words, and
//! what the Mind reads about the news it read (contract v2.17; v2.16 is the hello's). Fetching, the Mind and memory are
//! the engine's.

use serde_json::{Value, json};

use crate::contract::{NAME, REPLY_IN};
use crate::lookup::Found;
use crate::text::{self, cut};

/// How often a topic is read: twice a day at most.
pub const READ_EVERY: i64 = 12 * 60 * 60;
/// A story read longer ago than this is old news, and isn't brought up any more.
pub const FRESH_FOR: i64 = 3 * 24 * 60 * 60;
/// The most of an article the Mind reads: with the rules and the note it fits the 4,096-token context.
pub const ARTICLE_CHARS: usize = 9_000;
/// Less than this from a page means its text loads by script or sits behind a wall, so the feed's summary stands in.
pub const ENOUGH_TEXT: usize = 800;
/// The most stories the Mind chooses from: one search's worth.
pub const MOST_STORIES: usize = 10;
/// How many turns a story Fren told stays with what the Mind reads, so it can go into detail without making any up.
const RIDES_FOR: u8 = 2;
// Shorter paragraphs are captions, bylines and buttons.
const PARAGRAPH_CHARS: usize = 60;
const MOST_TOPIC_WORDS: usize = 6;

// Said just before a topic to follow. Plain "follow X" is left out: "follow the red car" is a job for a body.
const FOLLOW: &[&str] = &[
    "keep me posted on",
    "keep me posted about",
    "keep me updated on",
    "keep me updated about",
    "keep me up to date on",
    "keep me up to date about",
    "keep me up to date with",
    "keep me in the loop on",
    "keep me in the loop about",
    "keep an eye on the news on",
    "keep an eye on the news about",
    "follow the news on",
    "follow the news about",
    "follow news on",
    "follow news about",
    "let me know when there's news on",
    "let me know when there's news about",
    "let me know if there's news on",
    "let me know if there's news about",
    "tell me when there's news on",
    "tell me when there's news about",
    "tell me if there's news on",
    "tell me if there's news about",
];
const DROP: &[&str] = &[
    "stop following the news on",
    "stop following the news about",
    "stop following",
    "unfollow",
    "stop keeping me posted on",
    "stop keeping me posted about",
    "stop keeping me updated on",
    "stop keeping me updated about",
    "no more news on",
    "no more news about",
    "stop the news on",
    "stop the news about",
];
const WHATS_NEW: &[&str] =
    &["anything new", "any news", "what's new", "whats new", "what's the news", "what did you read", "what have you read", "read anything"];
// A topic ends before these: "keep me posted on solar for my house", "… on batteries because I'm building one".
const ENDS_A_TOPIC: &[&str] = &[
    "for", "please", "because", "cause", "cuz", "since", "so", "if", "when", "every", "from", "i", "i'm", "im", "i'd", "we", "we're",
    "it's", "that's", "thanks", "thank", "fren", "okay", "ok", "too", "now", "daily", "as",
];
// "Stop following that" names the story Fren just told.
const POINTING: &[&str] = &["it", "that", "this", "them", "those", "these", "that one", "this one"];
// Only the news kind: "keep an eye on" and "I'll follow" answer a pot on the stove or a rover told to follow.
const PROMISES: &[&str] = &["keep you posted", "keep you updated", "keep you up to date", "keep you in the loop", "follow the news"];

/// What someone asked of research mode. An empty topic points at the story Fren just told.
#[derive(Debug, PartialEq)]
pub enum Asked {
    Follow(String),
    Drop(String),
    WhatsNew,
}

/// What the words ask of research mode, if anything.
pub fn asked(said: &str) -> Option<Asked> {
    let words = text::words(said);
    let topic = |phrases: &[&str]| text::after(&words, phrases, ENDS_A_TOPIC, MOST_TOPIC_WORDS).map(pointed);
    if let Some(topic) = topic(DROP) {
        return Some(Asked::Drop(topic));
    }
    if let Some(topic) = topic(FOLLOW) {
        return Some(Asked::Follow(topic));
    }
    text::holds_any(&words, WHATS_NEW).then_some(Asked::WhatsNew)
}

/// A topic that only points ("that") stands for the story Fren just told: it's left empty.
pub fn pointed(topic: String) -> String {
    if POINTING.contains(&topic.to_lowercase().as_str()) { String::new() } else { topic }
}

/// Whether a reply says Fren will keep them posted: with no topic set, that's a promise nothing keeps.
pub fn promises_news(say: &str) -> bool {
    let plain = say.to_lowercase().replace('\u{2019}', "'");
    PROMISES.iter().any(|promise| plain.contains(promise))
}

/// What's due: a topic not read in the last READ_EVERY.
pub fn due(read_at: Option<i64>, now: i64) -> bool {
    read_at.is_none_or(|at| now - at >= READ_EVERY)
}

/// One story from a news feed, with the address of the publisher's own page.
#[derive(Debug, Clone, PartialEq)]
pub struct Story {
    pub title: String,
    pub link: String,
    pub source: String,
    pub published: Option<i64>,
    pub summary: String,
}

/// The stories in an RSS feed, as Bing's news search writes them: its links carry the publisher's address in `url`.
pub fn stories(feed: &str) -> Result<Vec<Story>, String> {
    let doc = roxmltree::Document::parse(feed).map_err(|e| e.to_string())?;
    let stories = doc
        .descendants()
        .filter(|node| node.tag_name().name() == "item")
        .filter_map(|item| {
            // Bing's own fields sit in a namespace named after the search itself, so only the local name is matched.
            let field = |name: &str| {
                item.children().find(|child| child.tag_name().name() == name).and_then(|child| child.text()).unwrap_or("").trim()
            };
            let (title, link) = (plain(field("title")), publisher(field("link"))?);
            (!title.is_empty()).then(|| Story {
                title,
                link,
                source: plain(field("Source")),
                published: jiff::fmt::rfc2822::parse(field("pubDate")).ok().map(|when| when.timestamp().as_second()),
                summary: plain(field("description")),
            })
        })
        .collect();
    Ok(stories)
}

/// The publisher's address: Bing's link passes it on in `url`; any other link is the address already.
fn publisher(link: &str) -> Option<String> {
    let query = link.split_once('?').map_or("", |(_, query)| query);
    let address = query.split('&').find_map(|pair| pair.strip_prefix("url=")).map_or_else(|| link.to_string(), unescape_url);
    (address.starts_with("https://") || address.starts_with("http://")).then_some(address)
}

fn unescape_url(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match (bytes[i], bytes.get(i + 1..i + 3).and_then(|hex| u8::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok())) {
            (b'%', Some(byte)) => {
                out.push(byte);
                i += 3;
            }
            (b'+', _) => {
                out.push(b' ');
                i += 1;
            }
            (byte, _) => {
                out.push(byte);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

// Never the article: menus, scripts, captions and forms around it.
const AROUND: &[&str] = &["script", "style", "noscript", "svg", "nav", "footer", "header", "aside", "form", "figure"];

/// An article's words from its page, up to `most` bytes: the publisher's own copy in the page's structured data, or its
/// paragraphs, whichever holds more. Some news sites keep the whole text only in the first.
pub fn article_text(html: &str, most: usize) -> String {
    let paragraphs = paragraphs(html, most);
    match structured(html, most) {
        Some(body) if body.len() > paragraphs.len() => body,
        _ => paragraphs,
    }
}

/// The page's title as its publisher gives it for sharing, else its `<title>` without the site's name after a bar.
pub fn page_title(html: &str) -> Option<String> {
    let lower = html.to_ascii_lowercase();
    let shared = meta(html, &lower, "property=\"og:title\"");
    let titled = || {
        let open = lower.find("<title")?;
        let inside = open + lower[open..].find('>')? + 1;
        let title = plain(&html[inside..inside + lower[inside..].find("</title")?]);
        Some(title.split(" | ").next().unwrap_or_default().trim().to_string())
    };
    shared.filter(|title| !title.is_empty()).or_else(titled).filter(|title| !title.is_empty())
}

/// What the page says it's about, for search results and sharing.
pub fn page_description(html: &str) -> Option<String> {
    let lower = html.to_ascii_lowercase();
    ["name=\"description\"", "property=\"og:description\""]
        .iter()
        .find_map(|named| meta(html, &lower, named).filter(|about| !about.is_empty()))
}

/// The content of the page's `<meta>` tag named so; `lower` is the page in lower case.
fn meta(html: &str, lower: &str, named: &str) -> Option<String> {
    let at = lower.find(named)?;
    let tag = lower[..at].rfind('<')?;
    let end = tag + lower[tag..].find('>')?;
    let content = lower[tag..end].find("content=\"")? + tag + "content=\"".len();
    Some(plain(&html[content..content + html[content..end].find('"')?]))
}

/// The longest `articleBody` in the page's JSON-LD blocks, as text.
fn structured(html: &str, most: usize) -> Option<String> {
    let lower = html.to_ascii_lowercase();
    let mut longest: Option<String> = None;
    let mut at = 0;
    while let Some(open) = lower[at..].find("<script").map(|i| at + i) {
        let Some(inside) = lower[open..].find('>').map(|i| open + i + 1) else { break };
        let end = lower[inside..].find("</script").map_or(lower.len(), |i| inside + i);
        if lower[open..inside].contains("application/ld+json")
            && let Ok(data) = serde_json::from_str::<Value>(&html[inside..end])
            && let Some(body) = bodies(&data).into_iter().max_by_key(|body| body.len())
            && longest.as_ref().is_none_or(|kept| body.len() > kept.len())
        {
            longest = Some(body.to_string());
        }
        at = end;
    }
    longest.map(|body| cut(&plain(&body), most))
}

fn bodies(value: &Value) -> Vec<&str> {
    match value {
        Value::Object(fields) => fields
            .iter()
            .flat_map(|(key, value)| match (key.as_str(), value) {
                ("articleBody", Value::String(body)) => vec![body.as_str()],
                _ => bodies(value),
            })
            .collect(),
        Value::Array(items) => items.iter().flat_map(bodies).collect(),
        _ => Vec::new(),
    }
}

/// The paragraphs inside the page's `<article>`, or the page's when it has none, without the short ones.
fn paragraphs(html: &str, most: usize) -> String {
    let page = without(html, AROUND);
    let lower = page.to_ascii_lowercase();
    let (from, to) = match lower.find("<article") {
        Some(start) => (start, lower[start..].find("</article").map_or(lower.len(), |end| start + end)),
        None => (0, lower.len()),
    };
    let mut text = String::new();
    let mut at = from;
    while text.len() < most
        && let Some(open) = lower[at..to].find("<p").map(|i| at + i)
    {
        // "<pre>", "<path>" and "<picture>" start with "<p" too.
        if !matches!(lower.as_bytes().get(open + 2), Some(b' ' | b'>' | b'\n' | b'\r' | b'\t')) {
            at = open + 2;
            continue;
        }
        let Some(inside) = lower[open..to].find('>').map(|i| open + i + 1) else { break };
        let end = lower[inside..to].find("</p").map_or(to, |i| inside + i);
        let paragraph = plain(&page[inside..end]);
        if paragraph.chars().count() >= PARAGRAPH_CHARS {
            if !text.is_empty() {
                text.push(' ');
            }
            text.push_str(&paragraph);
        }
        at = end;
    }
    cut(&text, most)
}

/// The page without the elements named, and what they hold.
fn without(html: &str, names: &[&str]) -> String {
    let lower = html.to_ascii_lowercase();
    let mut out = String::with_capacity(html.len());
    let mut at = 0;
    while let Some(open) = lower[at..].find('<').map(|i| at + i) {
        let tag = &lower[open + 1..];
        let named = names.iter().find(|name| tag.starts_with(**name) && tag[name.len()..].starts_with([' ', '>', '/', '\n', '\r', '\t']));
        out.push_str(&html[at..open]);
        at = match named {
            Some(name) => {
                let open_ends = lower[open..].find('>').map_or(lower.len(), |i| open + i + 1);
                lower[open..]
                    .find(&format!("</{name}"))
                    .and_then(|close| lower[open + close..].find('>').map(|i| open + close + i + 1))
                    .unwrap_or(open_ends)
            }
            None => {
                out.push('<');
                open + 1
            }
        };
    }
    out.push_str(&html[at..]);
    out
}

/// Text as it reads: no tags, entities written out, one space between words.
pub fn plain(html: &str) -> String {
    let mut text = String::with_capacity(html.len());
    let mut tag: Option<String> = None;
    for c in html.chars() {
        match (&mut tag, c) {
            (None, '<') => tag = Some(String::new()),
            (Some(name), '>') => {
                // A line break inside a paragraph still parts two words.
                if name.trim_start_matches('/').to_ascii_lowercase().starts_with("br") {
                    text.push(' ');
                }
                tag = None;
            }
            (Some(name), c) => name.push(c),
            (None, c) => text.push(c),
        }
    }
    unescape_html(&text).split_whitespace().collect::<Vec<_>>().join(" ")
}

fn unescape_html(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        let after = &rest[at + 1..];
        match after.find(';').filter(|&end| end <= 10).and_then(|end| entity(&after[..end]).map(|c| (c, end))) {
            Some((c, end)) => {
                out.push(c);
                rest = &after[end + 1..];
            }
            None => {
                out.push('&');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

fn entity(name: &str) -> Option<char> {
    if let Some(number) = name.strip_prefix('#') {
        let code = match number.strip_prefix(['x', 'X']) {
            Some(hex) => u32::from_str_radix(hex, 16).ok()?,
            None => number.parse().ok()?,
        };
        return char::from_u32(code);
    }
    Some(match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => ' ',
        "rsquo" => '\u{2019}',
        "lsquo" => '\u{2018}',
        "rdquo" => '\u{201d}',
        "ldquo" => '\u{201c}',
        "mdash" => '\u{2014}',
        "ndash" => '\u{2013}',
        "hellip" => '\u{2026}',
        _ => return None,
    })
}

/// A story Fren read and kept a note on.
#[derive(Debug, Clone, PartialEq)]
pub struct Reading {
    pub id: i64,
    /// The topic it was read for, in the words they asked with.
    pub topic: String,
    /// What they said when they asked to follow it.
    pub why: String,
    pub title: String,
    pub source: String,
    pub link: String,
    pub note: String,
    pub read_at: i64,
}

/// A story Fren told, or what it looked up, kept with the next few turns so a question about it gets the note, not a
/// guess.
#[derive(Debug, Clone, PartialEq)]
pub struct Raised {
    pub topic: String,
    /// The story's own page; after a lookup, the first of what it found.
    link: String,
    /// What a lookup found, so "read me that" opens the one Fren told of.
    found: Option<Found>,
    note: String,
    turns: u8,
}

impl Raised {
    pub fn new(reading: &Reading) -> Self {
        Self { topic: reading.topic.clone(), link: reading.link.clone(), found: None, note: about(reading), turns: RIDES_FOR }
    }

    /// What a lookup found, kept the same way: `note` rides, and "read me that" opens what Fren told of it (`page`).
    pub fn looked_up(query: &str, found: Found, note: String) -> Self {
        Self { topic: query.to_string(), link: found.link().to_string(), found: Some(found), note, turns: RIDES_FOR }
    }

    /// What a lookup found, when this is one.
    pub fn found(&self) -> Option<&Found> {
        self.found.as_ref()
    }

    /// The page "read me that" and "tell me more" open, given Fren's last words: a story's own; after a lookup, the
    /// one of what it found that they told of (`Found::told`), else the first (`Found::link`).
    pub fn page(&self, said_last: &str) -> &str {
        self.found.as_ref().and_then(|found| found.told(&self.topic, said_last)).unwrap_or(&self.link)
    }

    /// The note for this turn, while it still rides.
    pub fn this_turn(&mut self) -> Option<String> {
        (self.turns > 0).then(|| {
            self.turns -= 1;
            self.note.clone()
        })
    }

    /// Still what "that" points at: its note hasn't run out.
    pub fn fresh(&self) -> bool {
        self.turns > 0
    }

    /// Told or found in the turn just before, so "tell me more" is about it.
    pub fn just_told(&self) -> bool {
        self.turns == RIDES_FOR
    }
}

/// What the Mind is told when choosing a story; it answers with the story's number, or 0.
pub fn choosing() -> String {
    format!(
        "You choose the news for {NAME}, a robot, to bring up with someone who asked it to follow a topic. From today's \
         stories on it, choose the one they'd most want to hear about from a friend: real news about the topic itself, with \
         something new in it. Answer 0 when none is really about the topic or worth their time, such as gossip, an advert or \
         an old story told again."
    )
}

pub fn stories_to_choose(topic: &str, why: &str, stories: &[Story]) -> String {
    let mut text = format!("The topic: \"{topic}\".");
    if !why.is_empty() {
        text.push_str(&format!(" When they asked to follow it, they said: \"{why}\""));
    }
    text.push_str("\nStories:");
    for (n, story) in stories.iter().enumerate() {
        text.push_str(&format!("\n{}. {} ({}): {}", n + 1, story.title, story.source, story.summary));
    }
    text
}

pub fn choice_schema(stories: usize) -> Value {
    json!({
        "type": "object",
        "properties": { "story": { "type": "integer", "enum": (0..=stories).collect::<Vec<_>>() } },
        "required": ["story"],
        "additionalProperties": false,
    })
}

/// What the Mind is told when keeping a note on what it read. Asked for the specifics alone, it once said who issued a
/// coin when the story didn't, so guessing is named.
pub fn noting() -> String {
    format!(
        "You read the news for {NAME}, a robot, so it can tell someone about it later. Write \"note\": 2 or 3 short \
         sentences on what happened, with the specifics the article gives: names, numbers, dates and prices. Only what the \
         article says: leave out anything you'd have to guess, such as who makes or owns something when it doesn't say."
    )
}

pub fn article_to_note(story: &Story, day: &str, text: &str) -> String {
    format!("Article from {}, {day}: {}\n{text}", story.source, story.title)
}

pub fn note_schema() -> Value {
    json!({
        "type": "object",
        "properties": { "note": { "type": "string" } },
        "required": ["note"],
        "additionalProperties": false,
    })
}

fn why_clause(reading: &Reading) -> String {
    if reading.why.is_empty() { String::new() } else { format!(" When they asked, they said: \"{}\"", reading.why) }
}

/// Chatty mode's line about a story, once a conversation goes quiet. Contract v2.17.
pub fn bring_up(reading: &Reading) -> String {
    // With no reason given, asked what a story could mean for them, it made one up ("your phone could last days").
    let take = match reading.why.is_empty() {
        true => "why it's interesting",
        false => "what it could mean for them if it really touches what they told you, otherwise why it's interesting",
    };
    format!(
        "The conversation has gone quiet. You read this lately about {}, which they asked you to follow: \"{}\" (from {}).{} \
         Bring it up the way a friend would who just read it: what happened, with one specific detail, then your take: {take}. \
         Two short sentences, under 40 words. Don't add anything the note doesn't say.\n{REPLY_IN}",
        reading.topic,
        reading.note,
        reading.source,
        why_clause(reading)
    )
}

/// What goes under a hello that starts a conversation, when what Fren has to bring up is a story it read. `start` and
/// `hello` are the opening's own words (`mind::opening`), so a story answers the hello first, as a fact does.
pub fn opening(reading: &Reading, start: &str, hello: &str) -> String {
    format!(
        "{start} You read this lately about {}, which they asked you to follow: \"{}\" (from {}).{} {hello} tell them about it \
         in your own words: two short sentences, one specific detail and your take. Don't say \"I remember\", and don't add \
         anything the note doesn't say.)",
        reading.topic,
        reading.note,
        reading.source,
        why_clause(reading)
    )
}

/// The note that rides with the turns after Fren told a story.
fn about(reading: &Reading) -> String {
    format!(
        "(Something you read lately about {}, from {}, \"{}\": \"{}\" Beyond this note you don't know more about it; say so if \
         they ask.)",
        reading.topic, reading.source, reading.title, reading.note
    )
}

/// What goes under "anything new?": the stories not told yet, or that there's nothing new on what they follow.
pub fn whats_new(readings: &[Reading], topics: &[String]) -> Option<String> {
    if readings.is_empty() {
        return (!topics.is_empty())
            .then(|| format!("(You follow the news on {} for them, and haven't read anything new on it yet.)", topics.join(", ")));
    }
    let mut note = "(What you read lately on the topics they asked you to follow:".to_string();
    for (n, reading) in readings.iter().enumerate() {
        note.push_str(&format!(" {}) about {}, from {}: \"{}\"", n + 1, reading.topic, reading.source, reading.note));
    }
    note.push_str(
        " If they're asking what's new, tell them the one that fits best in your own words, with one specific detail; beyond \
         these notes you don't know more about them.)",
    );
    Some(note)
}

/// What goes under a request to follow a topic: `new` when it wasn't followed already.
pub fn followed(topic: &str, new: bool) -> String {
    if topic.is_empty() {
        "(They want you to follow the news on something, but you didn't catch what: ask them, in a few words.)".to_string()
    } else if new {
        format!(
            "(From now on you'll read the news on \"{topic}\" for them and bring up what's worth it. You haven't read any of \
             it yet, so say only that you will, in a few words, naming \"{topic}\" so they can tell you if you heard it wrong.)"
        )
    } else {
        format!("(You already follow the news on \"{topic}\" for them; say so.)")
    }
}

/// What goes under a request to stop following a topic: whether it was followed, and what still is.
pub fn dropped(topic: &str, was: bool, still: &[String]) -> String {
    match (was, still.is_empty()) {
        _ if topic.is_empty() => "(They want you to stop following something, but you didn't catch what: ask them which.)".to_string(),
        (true, _) => format!("(You'll stop following the news on \"{topic}\"; say so in a few words.)"),
        (false, true) => "(You weren't following any news for them; say so.)".to_string(),
        (false, false) => format!("(You weren't following \"{topic}\"; you follow {}. Say so.)", still.join(", ")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn follow(topic: &str) -> Option<Asked> {
        Some(Asked::Follow(topic.to_string()))
    }

    #[test]
    fn hears_a_topic_to_follow() {
        assert_eq!(asked("Fren, keep me posted on battery recycling, I'm building one."), follow("battery recycling"));
        assert_eq!(asked("Keep me updated on the Kenyan elections please"), follow("the Kenyan elections"));
        assert_eq!(asked("Can you let me know when there is news about AI chips?"), follow("AI chips"));
        assert_eq!(asked("keep me up to date with solid state batteries for my bike"), follow("solid state batteries"));
        assert_eq!(asked("Keep me posted on that."), follow(""));
        assert_eq!(
            asked("Keep me posted on the very long list of things that matter to my work"),
            follow("the very long list of things"),
            "six words at most"
        );
        assert_eq!(asked("Follow me."), None, "the rover's");
        assert_eq!(asked("Keep an eye on the pot."), None);
        assert_eq!(asked("I've been following the elections."), None);
    }

    #[test]
    fn hears_a_topic_to_drop() {
        assert_eq!(asked("Stop following crypto."), Some(Asked::Drop("crypto".into())));
        assert_eq!(asked("No more news on cricket, please"), Some(Asked::Drop("cricket".into())));
        assert_eq!(asked("Stop following that"), Some(Asked::Drop(String::new())), "the story just told");
        assert_eq!(asked("Stop keeping me posted on the elections"), Some(Asked::Drop("the elections".into())));
        assert_eq!(asked("Stop following the news on cricket."), Some(Asked::Drop("cricket".into())), "the longest phrase");
    }

    #[test]
    fn hears_what_s_new() {
        for text in ["Anything new?", "What's new, Fren?", "Any news on batteries?", "what is new", "Read anything good?"] {
            assert_eq!(asked(text), Some(Asked::WhatsNew), "{text}");
        }
        assert_eq!(asked("I need new shoes."), None);
    }

    #[test]
    fn catches_a_promise_nothing_keeps() {
        assert!(promises_news("Sure, I'll keep you posted on that."));
        assert!(promises_news("I\u{2019}ll keep you updated on that."));
        assert!(!promises_news("I'll keep an eye on the pot."));
        assert!(!promises_news("Batteries are getting cheaper."));
    }

    #[test]
    fn reads_twice_a_day() {
        assert!(due(None, 0));
        assert!(!due(Some(1_000), 1_000 + READ_EVERY - 1));
        assert!(due(Some(1_000), 1_000 + READ_EVERY));
    }

    const FEED: &str = r#"<?xml version="1.0" encoding="utf-8" ?><rss version="2.0" xmlns:News="https://www.bing.com/news/search?q=x&amp;format=rss"><channel><title>x - BingNews</title>
<item><title>Small farm &amp;amp; big yields</title><link>http://www.bing.com/news/apiclick.aspx?ref=FexRss&amp;aid=&amp;url=https%3a%2f%2fexample.com%2ffarm%3fid%3d7&amp;c=1&amp;mkt=en-ww</link><description>A farm grew &lt;b&gt;more&lt;/b&gt; with less water&amp;#8230;</description><pubDate>Thu, 12 Nov 2026 15:30:00 GMT</pubDate><News:Source>Example News</News:Source></item>
<item><title>No address</title><link>javascript:void(0)</link></item>
<item><title>Plain link</title><link>https://example.org/plain</link><pubDate>not a date</pubDate></item>
</channel></rss>"#;

    #[test]
    fn reads_a_news_feed() {
        let stories = stories(FEED).unwrap();
        assert_eq!(stories.len(), 2, "a story with no address to read is left out");
        assert_eq!(stories[0].title, "Small farm & big yields");
        assert_eq!(stories[0].link, "https://example.com/farm?id=7");
        assert_eq!(stories[0].source, "Example News");
        assert_eq!(stories[0].summary, "A farm grew more with less water\u{2026}");
        assert_eq!(stories[0].published, Some(1_794_497_400));
        assert_eq!((stories[1].link.as_str(), stories[1].published), ("https://example.org/plain", None));
        assert!(super::stories("<rss><channel>").is_err());
    }

    #[test]
    fn finds_an_article_s_words() {
        let long = "Engineers said on Monday that the new cell holds twice the charge of last year's design.";
        let page = format!(
            "<html><head><script>var p = '<p>not this</p>';</script><style>p {{}}</style></head><body>\
             <nav><p>{long} (menu)</p></nav><p>{long} (outside the article)</p>\
             <article><header><p>{long} (header)</p></header><p class=\"lead\">{long}</p><p>Share this</p>\
             <figure><p>{long} (caption)</p></figure><pre>code</pre><p>It costs &pound;40 &amp; ships in <a href=\"/x\">May</a>,<br>says Ann&#8217;s team&hellip; {long}</p></article>\
             <footer><p>{long} (footer)</p></footer></body></html>"
        );
        let text = article_text(&page, ARTICLE_CHARS);
        assert!(text.starts_with(long), "{text}");
        assert!(text.contains("ships in May, says Ann\u{2019}s team\u{2026}"), "{text}");
        for left_out in ["not this", "menu", "outside", "header", "Share this", "caption", "code", "footer"] {
            assert!(!text.contains(left_out), "{left_out} in {text}");
        }
        assert!(text.contains("&pound;40"), "an entity it doesn't know stays as written");
        let no_article = format!("<p>{long}</p><p>Too short.</p><p>{long}</p>");
        assert_eq!(article_text(&no_article, ARTICLE_CHARS), format!("{long} {long}"));
        let huge = format!("<p>{}</p>", "word ".repeat(5_000));
        assert_eq!(article_text(&huge, ARTICLE_CHARS).len(), ARTICLE_CHARS);
        assert_eq!(
            article_text("<p>An unclosed <header class=x> tag keeps the words that come after it in this paragraph.</p>", ARTICLE_CHARS),
            "An unclosed tag keeps the words that come after it in this paragraph.",
            "a tag that never closes takes only itself"
        );
    }

    #[test]
    fn reads_an_article_kept_as_structured_data() {
        let body = "The council voted 7 to 2 on Tuesday to fund a battery recycling plant that opens in May &amp; hires 40 people.";
        let page = format!(
            "<script type=\"application/ld+json\">{{ not json }}</script>\
             <script type='application/ld+json'>{{\"@graph\": [{{\"@type\": \"WebPage\"}}, {{\"@type\": \"NewsArticle\", \"articleBody\": \"{body}\"}}]}}</script>\
             <div class=\"story\">The text is drawn by a script here.</div><p>Subscribe for more stories like this one, every single morning.</p>"
        );
        assert_eq!(article_text(&page, ARTICLE_CHARS), body.replace("&amp;", "&"), "the longer of the two");
        let long = "A paragraph long enough to keep, about the same plant and when it opens to the public in May.";
        let both = format!("{page}<p>{long}</p><p>{long}</p>");
        assert!(article_text(&both, ARTICLE_CHARS).starts_with("Subscribe"), "paragraphs win when they hold more");
    }

    #[test]
    fn a_whole_article_when_asked_for_more() {
        let huge = format!("<p>{}</p>", "word ".repeat(5_000));
        assert_eq!(article_text(&huge, usize::MAX).len(), "word ".repeat(5_000).trim().len(), "reading aloud takes all of it");
    }

    #[test]
    fn titles_a_page_as_its_publisher_shares_it() {
        let shared = "<head><title>Batteries | The Daily</title>\
                      <meta content=\"Why batteries &amp; solar got cheap\" property=\"og:title\"></head>";
        assert_eq!(page_title(shared).as_deref(), Some("Why batteries & solar got cheap"));
        assert_eq!(page_title("<title>\n Batteries got cheap | The Daily</title>").as_deref(), Some("Batteries got cheap"));
        assert_eq!(page_title("<title></title><p>No title.</p>"), None);
        assert_eq!(page_title("<p>No head at all.</p>"), None);
    }

    fn reading() -> Reading {
        Reading {
            id: 3,
            topic: "vertical farming".into(),
            why: "Keep me posted on vertical farming, I grow greens.".into(),
            title: "A farm in a tower".into(),
            source: "Example News".into(),
            link: "https://example.com/tower".into(),
            note: "A 12-storey farm opened in Nairobi on 10 November.".into(),
            read_at: 0,
        }
    }

    #[test]
    fn keeps_a_told_story_for_two_turns() {
        let mut raised = Raised::new(&reading());
        assert_eq!(raised.page("A 12-storey vertical farm opened in Nairobi."), reading().link, "a story's own page");
        let note = raised.this_turn().unwrap();
        assert!(note.contains("12-storey") && note.contains("vertical farming"), "{note}");
        assert!(raised.this_turn().is_some());
        assert_eq!(raised.this_turn(), None);
    }

    #[test]
    fn tells_the_mind_what_it_read() {
        let reading = reading();
        for text in [bring_up(&reading), opening(&reading, "(Start.", "Hello first. Then,")] {
            assert!(text.contains(&reading.note) && text.contains("I grow greens") && text.contains("Example News"), "{text}");
        }
        let without_why = Reading { why: String::new(), ..reading.clone() };
        assert!(!bring_up(&without_why).contains("When they asked") && !bring_up(&without_why).contains("what it could mean"));
        let listed = stories_to_choose(
            "cricket",
            "",
            &[Story { title: "T".into(), link: "l".into(), source: "S".into(), published: None, summary: "U".into() }],
        );
        assert_eq!(listed, "The topic: \"cricket\".\nStories:\n1. T (S): U");
        assert_eq!(choice_schema(2)["properties"]["story"]["enum"], json!([0, 1, 2]));
        assert!(whats_new(std::slice::from_ref(&reading), &[]).unwrap().contains("12-storey"));
        assert_eq!(whats_new(&[], &[]), None);
        assert!(whats_new(&[], &["cricket".into()]).unwrap().contains("haven't read anything new"));
        assert!(followed("cricket", true).contains("naming \"cricket\""));
        assert!(followed("", true).contains("didn't catch what"));
        assert!(dropped("cricket", false, &["farming".into()]).contains("you follow farming"));
    }
}
