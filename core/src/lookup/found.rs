//! What a lookup found, and what the Mind reads of it: the note under their words, what rides with the next turns, and
//! more of the page when they ask for it (contract v2.27; pages from the web since v2.33).

use std::collections::BTreeSet;

use crate::text::cut;

// About 60 tokens of the Mind's 4,096 a story; Bing's summaries ran near 170 characters on 14 Nov.
const SUMMARY_CHARS: usize = 300;
/// The most of a web page the Mind reads: three pages come to about what a Wikipedia opening and three stories did.
pub const WEB_CHARS: usize = 400;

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

/// A page the web search found, with what it says about what was looked up.
#[derive(Debug, Clone, PartialEq)]
pub struct WebPage {
    pub title: String,
    /// The site it's on, as people say it: "example.org".
    pub site: String,
    /// The day it came out, written out; empty when the search doesn't know it.
    pub day: String,
    pub excerpt: String,
    pub link: String,
}

/// What a lookup found: the opening of the best Wikipedia page, the top stories in the news, and the top pages on the web.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Found {
    pub page: Option<Page>,
    pub news: Vec<Headline>,
    pub web: Vec<WebPage>,
}

impl Found {
    /// What "read me that" reads: the Wikipedia page, else the web's first page, else the first story.
    pub fn link(&self) -> &str {
        self.page
            .as_ref()
            .map(|page| page.link.as_str())
            .or_else(|| self.web.first().map(|page| page.link.as_str()))
            .or_else(|| self.news.first().map(|story| story.link.as_str()))
            .unwrap_or_default()
    }

    /// The link of the one thing found that `said` tells of: the one whose own words (that nothing else found has, nor
    /// `query`) it uses most, at least two of them. After lookups of what's new on 22 Nov, the 4B told of something
    /// other than `link`'s page in 29 of 36 replies.
    pub fn told(&self, query: &str, said: &str) -> Option<&str> {
        let each = self.each();
        let words: Vec<BTreeSet<String>> = each.iter().map(|(text, _)| telling(text)).collect();
        let (asked, said) = (telling(query), telling(said));
        let own = |i: usize| {
            words[i]
                .iter()
                .filter(|word| said.contains(*word) && !asked.contains(*word))
                .filter(|word| words.iter().enumerate().all(|(j, other)| j == i || !other.contains(*word)))
                .count()
        };
        let counts: Vec<usize> = (0..each.len()).map(own).collect();
        let most = counts.iter().copied().max().filter(|&most| most >= TOLD_WORDS)?;
        let mut top = (0..counts.len()).filter(|&i| counts[i] == most);
        match (top.next(), top.next()) {
            (Some(i), None) => Some(each[i].1),
            _ => None,
        }
    }

    /// Each thing found, with the words of it the note gives the Mind, and its link.
    fn each(&self) -> Vec<(String, &str)> {
        let page = self.page.iter().map(|page| (format!("{} {}", page.title, page.intro), page.link.as_str()));
        let news = self
            .news
            .iter()
            .map(|story| (format!("{} {} {}", story.title, story.source, cut(&story.summary, SUMMARY_CHARS)), story.link.as_str()));
        let web =
            self.web.iter().map(|page| (format!("{} {} {}", page.title, page.site, cut(&page.excerpt, WEB_CHARS)), page.link.as_str()));
        page.chain(news).chain(web).collect()
    }

    /// The words of each thing found, as the note gives them.
    pub(super) fn texts(&self) -> Vec<String> {
        self.each().into_iter().map(|(text, _)| text).collect()
    }

    fn is_empty(&self) -> bool {
        self.page.is_none() && self.news.is_empty() && self.web.is_empty()
    }

    /// What it found, as the Mind reads it. A web page's words are in quotes, as what that page says: a page can say
    /// anything.
    pub(crate) fn lines(&self) -> String {
        let mut lines = Vec::new();
        if let Some(page) = &self.page {
            lines.push(format!("Wikipedia's page \"{}\" begins: \"{}\"", page.title, page.intro));
        }
        if !self.news.is_empty() {
            let stories: Vec<String> = self
                .news
                .iter()
                .map(|story| {
                    let summary = cut(&story.summary, SUMMARY_CHARS);
                    let summary = if summary.is_empty() { String::new() } else { format!(": {summary}") };
                    format!("\"{}\"{}{summary}", story.title, from(&story.source, &story.day))
                })
                .collect();
            lines.push(format!("In the news: {}.", stories.join("; ")));
        }
        if !self.web.is_empty() {
            let pages: Vec<String> = self
                .web
                .iter()
                .map(|page| {
                    let excerpt = cut(&page.excerpt, WEB_CHARS);
                    let says = if excerpt.is_empty() { String::new() } else { format!(" says \"{excerpt}\"") };
                    format!("\"{}\"{}{says}", page.title, from(&page.site, &page.day))
                })
                .collect();
            lines.push(format!("On the web: {}.", pages.join("; ")));
        }
        lines.join(" ")
    }
}

// One word in common can be chance.
const TOLD_WORDS: usize = 2;

/// The words that can tell one thing found from another: four letters or more, lowercase.
fn telling(text: &str) -> BTreeSet<String> {
    text.split(|c: char| !c.is_alphanumeric()).filter(|word| word.chars().count() >= 4).map(str::to_lowercase).collect()
}

/// Where and when something came out, " (Example News, 12 November 2026)", or nothing when neither is known.
fn from(source: &str, day: &str) -> String {
    let parts: Vec<&str> = [source, day].into_iter().filter(|part| !part.is_empty()).collect();
    if parts.is_empty() { String::new() } else { format!(" ({})", parts.join(", ")) }
}

/// How a lookup went.
#[derive(Debug, PartialEq)]
pub enum Outcome {
    Found(Found),
    /// Every source asked answered, with nothing on it.
    Nothing,
    /// Nothing came back, and something didn't answer.
    Failed,
}

/// How a lookup went: what was found counts even when the rest failed.
pub fn outcome(found: Found, failed: bool) -> Outcome {
    match (found.is_empty(), failed) {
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

/// What the Mind reads when it was asked to look up the weather: a lookup doesn't say where they are.
pub fn no_forecast() -> String {
    "(You can't look up the weather: your lookups don't know where they are, so a forecast you found would be for somewhere \
     else. Say so in a few words, and don't guess it.)"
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

/// The note that rides after Fren offered to tell what it looked up unasked ("Want to hear a fun fact about …?").
pub fn offered(query: &str, found: &Found) -> String {
    format!(
        "(You offered to tell them about this, and looked \"{query}\" up: {} If they say yes, tell them the one most \
         surprising thing in it, in a sentence or two; if they say no, leave it. Beyond this you don't know more about it; \
         say so if they ask.)",
        found.lines()
    )
}

/// What the Mind reads to tell, unasked, the best of what Fren looked up in a quiet spell.
pub fn did_you_know(query: &str, found: &Found) -> String {
    format!(
        "The conversation has gone quiet, and you looked \"{query}\" up: {} Tell them the one most surprising thing in \
         it, the way a friend would: start with \"Did you know\" or \"I just found out\", in one or two short sentences, \
         with only what's written there.",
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
            web: Vec::new(),
        }
    }

    fn honey(excerpt: &str) -> WebPage {
        WebPage {
            title: "How bees make honey".into(),
            site: "example.org".into(),
            day: "3 March 2026".into(),
            excerpt: excerpt.into(),
            link: "https://example.org/honey".into(),
        }
    }

    #[test]
    fn tells_the_mind_what_the_web_says() {
        let undated = WebPage { title: "Honey".into(), site: "example.com".into(), day: String::new(), ..honey("") };
        let web = Found { web: vec![honey("Bees turn nectar into honey by drying it."), undated], ..Found::default() };
        let told = note("how bees make honey", &Outcome::Found(web));
        assert!(
            told.contains(
                "On the web: \"How bees make honey\" (example.org, 3 March 2026) says \"Bees turn nectar into honey by drying it.\"; \
                 \"Honey\" (example.com)."
            ),
            "{told}"
        );
        let long = Found { web: vec![honey(&"Bees turn nectar into honey. ".repeat(100))], ..Found::default() };
        let long = note("bees", &Outcome::Found(long));
        assert!(long.len() < WEB_CHARS + 500, "cut to what the Mind has room for: {long}");
    }

    #[test]
    fn reads_the_web_s_first_page_when_wikipedia_has_none() {
        let with_web = |page| Found { page, web: vec![honey("")], ..found() };
        assert_eq!(with_web(None).link(), "https://example.org/honey", "before the news");
        assert_eq!(with_web(found().page).link(), "https://en.wikipedia.org/wiki/Battery_recycling");
        assert!(matches!(outcome(Found { web: vec![honey("")], ..Found::default() }, true), Outcome::Found(_)), "what came back counts");
    }

    #[test]
    fn cant_look_up_the_weather() {
        assert!(no_forecast().contains("your lookups don't know where they are"));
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
        let found = Found { web: vec![honey("")], ..Found::default() };
        let mut raised = crate::research::Raised::looked_up("bees", found, String::new());
        assert!(raised.just_told(), "the turn after it was found");
        raised.this_turn();
        assert!(!raised.just_told() && raised.fresh(), "a turn later it still rides, but more isn't about it");
    }

    fn mars() -> Found {
        let story = |title: &str, summary: &str, link: &str| Headline {
            title: title.into(),
            source: "Example News".into(),
            day: "22 November 2026".into(),
            summary: summary.into(),
            link: link.into(),
        };
        Found {
            page: None,
            news: vec![
                story("Rover spots chip-shaped rocks on Mars", "Scientists are puzzled by thin curled rocks.", "https://example.com/chips"),
                story("A Mars lander passes its last engine test", "The lander fired for 40 seconds.", "https://example.com/lander"),
            ],
            web: vec![WebPage {
                title: "Every mission to Mars ever".into(),
                site: "example.org".into(),
                day: String::new(),
                excerpt: "Perseverance is NASA's newest rover.".into(),
                link: "https://example.org/missions".into(),
            }],
        }
    }

    #[test]
    fn tells_which_thing_found_was_told_of() {
        let (found, query) = (mars(), "the Mars missions");
        assert_eq!(found.told(query, "Scientists are puzzled by thin curled rocks the rover spotted."), Some("https://example.com/chips"));
        assert_eq!(found.told(query, "A lander fired its engine for 40 seconds in its last test."), Some("https://example.com/lander"));
        assert_eq!(
            found.told(query, "Perseverance is NASA's newest rover, from a list of every mission."),
            Some("https://example.org/missions")
        );
        assert_eq!(found.told(query, "There's a lot going on with the Mars missions."), None, "only what was asked");
        assert_eq!(found.told(query, "Something about rocks."), None, "one word can be chance");
        assert_eq!(found.told(query, "Curled rocks, and a lander's engine."), None, "two things, as much of each");
        let raised = crate::research::Raised::looked_up(query, found, String::new());
        assert_eq!(raised.page(""), "https://example.org/missions", "nothing told of it yet: the web's first page");
        assert_eq!(raised.page("A lander fired its engine for 40 seconds in its last test."), "https://example.com/lander");
    }
}
