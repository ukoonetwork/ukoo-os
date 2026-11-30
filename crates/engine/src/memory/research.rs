//! Research mode: the topics people ask Fren to follow, the news it reads on them in quiet spells, and the notes it
//! keeps to bring up. A topic's words go to the web search's news, when this computer has a key for one, and the chosen
//! story's own page is read; Fren keeps its note and the link, never the article.

use anyhow::{Context, Result, bail};
use jiff::Timestamp;
use jiff::civil::Date;
use jiff::tz::TimeZone;
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::Deserialize;
use ukoo_core::Message;
use ukoo_core::contract::{Abilities, Body};
use ukoo_core::lookup::{Sources, WebPage};
use ukoo_core::research::{self, Asked, Raised, Reading, Story};
use ukoo_core::skills;

use crate::body::show::Lookups;
use crate::body::web::{self, Service, Web};
use crate::memory::store::Store;
use crate::mind::ollama::Client;
use crate::mind::{Mind, pick};

const CHOICE_TOKENS: i32 = 16;
const NOTE_TOKENS: i32 = 300;

const TABLES: &str = "
CREATE TABLE IF NOT EXISTS topics (
    id INTEGER PRIMARY KEY,
    words TEXT NOT NULL,
    why TEXT NOT NULL,
    since INTEGER NOT NULL,
    read_at INTEGER,
    dropped_at INTEGER
);
CREATE TABLE IF NOT EXISTS readings (
    id INTEGER PRIMARY KEY,
    topic_id INTEGER NOT NULL REFERENCES topics (id) ON DELETE CASCADE,
    link TEXT NOT NULL UNIQUE,
    title TEXT NOT NULL,
    source TEXT NOT NULL,
    published_at INTEGER,
    read_at INTEGER NOT NULL,
    note TEXT NOT NULL,
    raised_at INTEGER
);";

const READING: &str =
    "SELECT r.id, t.words, t.why, r.title, r.source, r.link, r.note, r.read_at FROM readings r JOIN topics t ON t.id = r.topic_id";

/// A topic someone asked Fren to follow, in their words.
pub struct Followed {
    pub id: i64,
    pub words: String,
    pub why: String,
    pub read_at: Option<i64>,
}

impl Store {
    // Research mode's tables are made on first use, so a memory without them opens in any build, as the mood column did.
    fn research(&self) -> rusqlite::Result<&Connection> {
        let conn = self.conn();
        conn.execute_batch(TABLES)?;
        // Until 14 Nov a dropped topic was only marked, and kept the words that asked for it.
        conn.execute("DELETE FROM topics WHERE dropped_at IS NOT NULL", [])?;
        Ok(conn)
    }

    /// Follows a topic from now on; false when it already was.
    pub fn follow(&self, words: &str, why: &str, at: i64) -> Result<bool> {
        let conn = self.research()?;
        let known: Option<(i64, Option<i64>)> = conn
            .query_row("SELECT id, dropped_at FROM topics WHERE lower(words) = lower(?1)", [words], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?;
        match known {
            Some((_, None)) => return Ok(false),
            Some((id, Some(_))) => {
                conn.execute("UPDATE topics SET dropped_at = NULL, why = ?2, since = ?3 WHERE id = ?1", params![id, why, at])?
            }
            None => conn.execute("INSERT INTO topics (words, why, since) VALUES (?1, ?2, ?3)", params![words, why, at])?,
        };
        Ok(true)
    }

    /// Stops following a topic and deletes it, with what was read for it, since it keeps the words that asked for it;
    /// false when it wasn't followed.
    pub fn unfollow(&self, words: &str) -> Result<bool> {
        Ok(self.research()?.execute("DELETE FROM topics WHERE lower(words) = lower(?1)", [words])? > 0)
    }

    /// Deletes the topics followed during conversation `id`, with what was read for them, as it's forgotten. Topics
    /// don't record their conversation, so its time says which: conversations never overlap.
    pub(crate) fn forget_topics_of(&self, id: i64) -> rusqlite::Result<usize> {
        self.research()?.execute(
            "DELETE FROM topics WHERE since BETWEEN (SELECT started_at FROM conversations WHERE id = ?1)
             AND (SELECT max(at) FROM turns WHERE conversation_id = ?1)",
            [id],
        )
    }

    /// The topics followed, oldest first.
    pub fn followed(&self) -> Result<Vec<Followed>> {
        let conn = self.research()?;
        let mut stmt = conn.prepare("SELECT id, words, why, read_at FROM topics WHERE dropped_at IS NULL ORDER BY since, id")?;
        let rows = stmt.query_map([], |r| Ok(Followed { id: r.get(0)?, words: r.get(1)?, why: r.get(2)?, read_at: r.get(3)? }))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The topics whose news is due to be read.
    pub fn due_topics(&self, now: i64) -> Result<Vec<Followed>> {
        Ok(self.followed()?.into_iter().filter(|topic| research::due(topic.read_at, now)).collect())
    }

    fn knows(&self, link: &str) -> Result<bool> {
        let sql = "SELECT EXISTS (SELECT 1 FROM readings WHERE link = ?1)";
        Ok(self.research()?.query_row(sql, [link], |r| r.get(0))?)
    }

    fn keep_reading(&self, topic: i64, story: &Story, note: &str, at: i64) -> Result<()> {
        self.research()?.execute(
            "INSERT OR IGNORE INTO readings (topic_id, link, title, source, published_at, read_at, note)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![topic, story.link, story.title, story.source, story.published, at, note],
        )?;
        Ok(())
    }

    fn read_topic_at(&self, topic: i64, at: i64) -> Result<()> {
        self.research()?.execute("UPDATE topics SET read_at = ?2 WHERE id = ?1", params![topic, at])?;
        Ok(())
    }

    /// Stories read lately and not told yet, on topics still followed, newest first.
    pub fn untold(&self, now: i64, most: usize) -> Result<Vec<Reading>> {
        let sql = format!(
            "{READING} WHERE r.raised_at IS NULL AND t.dropped_at IS NULL AND r.read_at > ?1 ORDER BY r.read_at DESC, r.id DESC LIMIT ?2"
        );
        let conn = self.research()?;
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(params![now - research::FRESH_FOR, most as i64], reading)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Marks a story told, so it isn't brought up again.
    pub fn told(&self, reading: i64, at: i64) -> Result<()> {
        self.research()?.execute("UPDATE readings SET raised_at = ?2 WHERE id = ?1", params![reading, at])?;
        Ok(())
    }

    fn readings(&self, most: usize) -> Result<Vec<Reading>> {
        let conn = self.research()?;
        let mut stmt = conn.prepare(&format!("{READING} ORDER BY r.read_at DESC, r.id DESC LIMIT ?1"))?;
        let rows = stmt.query_map([most as i64], reading)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}

fn reading(r: &Row) -> rusqlite::Result<Reading> {
    Ok(Reading {
        id: r.get(0)?,
        topic: r.get(1)?,
        why: r.get(2)?,
        title: r.get(3)?,
        source: r.get(4)?,
        link: r.get(5)?,
        note: r.get(6)?,
        read_at: r.get(7)?,
    })
}

/// What a turn's words did in research mode.
pub struct Heard {
    /// What goes under their words for the Mind.
    pub note: String,
    /// What the screen says was done.
    pub done: Option<String>,
    /// The story the Mind is about to tell, to keep with the next turns.
    pub raised: Option<Raised>,
    /// They asked to follow a topic, so a reply saying it will keep them posted is true.
    pub follows: bool,
}

/// What research mode makes of someone's words: a topic followed or dropped, or the stories not told yet when they ask
/// what's new. `riding` is the story Fren told last, for "stop following that".
pub fn heard(store: &Store, said: &str, riding: Option<&Raised>, at: i64) -> Result<Option<Heard>> {
    let Some(asked) = research::asked(said) else {
        return Ok(None);
    };
    let pointed = |topic: String| match topic.is_empty() {
        true => riding.map(|raised| raised.topic.clone()).unwrap_or_default(),
        false => topic,
    };
    let heard = match asked {
        Asked::Follow(topic) => {
            let topic = pointed(topic);
            let new = !topic.is_empty() && store.follow(&topic, said, at)?;
            let done = new.then(|| format!("Following the news on \"{topic}\"."));
            Heard { note: research::followed(&topic, new), done, raised: None, follows: !topic.is_empty() }
        }
        Asked::Drop(topic) => {
            let topic = pointed(topic);
            let was = !topic.is_empty() && store.unfollow(&topic)?;
            let still: Vec<String> = store.followed()?.into_iter().map(|topic| topic.words).collect();
            let done = was.then(|| format!("Stopped following the news on \"{topic}\"."));
            Heard { note: research::dropped(&topic, was, &still), done, raised: None, follows: false }
        }
        Asked::WhatsNew => {
            let untold = store.untold(at, 2)?;
            let topics: Vec<String> = store.followed()?.into_iter().map(|topic| topic.words).collect();
            let Some(note) = research::whats_new(&untold, &topics) else {
                return Ok(None);
            };
            for reading in &untold {
                store.told(reading.id, at)?;
            }
            Heard { note, done: None, raised: untold.first().map(Raised::new), follows: false }
        }
    };
    Ok(Some(heard))
}

/// Reads the news on `topics`: for each, the Mind chooses the story most worth telling, reads it, and keeps a note.
/// Says what came of each, for the screen; a topic that failed is tried again at the next quiet spell.
pub async fn read(store: &Store, ollama: &Client, mind: &Mind, lookups: &Lookups, topics: &[Followed]) -> Result<Vec<String>> {
    let mut done = Vec::new();
    for topic in topics {
        done.push(match read_topic(store, ollama, mind, lookups, topic).await {
            Ok(Some(story)) => format!("Read about {}: \"{}\" ({}).", topic.words, story.title, story.source),
            Ok(None) => format!("Nothing new worth telling on {}.", topic.words),
            Err(e) => format!("Couldn't read the news on {}: {e:#}", topic.words),
        });
    }
    Ok(done)
}

/// One topic's news: the story chosen, read and noted, or none when nothing new was worth it.
async fn read_topic(store: &Store, ollama: &Client, mind: &Mind, lookups: &Lookups, topic: &Followed) -> Result<Option<Story>> {
    let mut stories = Vec::new();
    for story in search(lookups, &topic.words).await? {
        if stories.len() < research::MOST_STORIES && !store.knows(&story.link)? {
            stories.push(story);
        }
    }
    let chosen = match stories.is_empty() {
        true => None,
        false => choose(ollama, mind, topic, &stories).await?.map(|i| stories.swap_remove(i)),
    };
    let now = Timestamp::now().as_second();
    if let Some(story) = &chosen {
        let text = article(lookups, &story.link).await.filter(|text| text.len() >= research::ENOUGH_TEXT);
        let note = write_note(ollama, mind, story, text.as_deref().unwrap_or(&story.summary)).await?;
        store.keep_reading(topic.id, story, &note, now)?;
    }
    store.read_topic_at(topic.id, now)?;
    Ok(chosen)
}

/// The stories the web search has on `words` from the last week.
async fn search(lookups: &Lookups, words: &str) -> Result<Vec<Story>> {
    let web = lookups.web().context("there's no web search key in the keychain (README.md, Looking things up)")?;
    Ok(web.search_for(words, Sources::News, research::MOST_STORIES).await?.into_iter().map(story).collect())
}

/// A page from the web's news as a story; its day, written out, read back.
fn story(page: WebPage) -> Story {
    let published = Date::strptime("%d %B %Y", &page.day).ok().and_then(|day| day.to_zoned(TimeZone::system()).ok());
    Story {
        title: page.title,
        link: page.link,
        source: page.site,
        published: published.map(|at| at.timestamp().as_second()),
        summary: page.excerpt,
    }
}

/// The article's words from its page; none when the page can't be had or isn't one.
pub(crate) async fn article(lookups: &Lookups, link: &str) -> Option<String> {
    Some(research::article_text(&lookups.page(link).await.ok()?, research::ARTICLE_CHARS))
}

/// Which story the Mind would tell, from 0; none when none is worth it.
async fn choose(ollama: &Client, mind: &Mind, topic: &Followed, stories: &[Story]) -> Result<Option<usize>> {
    #[derive(Deserialize)]
    struct Choice {
        story: usize,
    }
    let messages = [Message::system(research::choosing()), Message::user(research::stories_to_choose(&topic.words, &topic.why, stories))];
    let generated =
        ollama.chat(&mind.contract.model, &messages, &mind.opts(CHOICE_TOKENS, research::choice_schema(stories.len())), |_| {}).await?;
    let choice: Choice = serde_json::from_str(skills::first_value(&generated.text)).context("the Mind's choice wasn't JSON")?;
    Ok(choice.story.checked_sub(1).filter(|i| *i < stories.len()))
}

async fn write_note(ollama: &Client, mind: &Mind, story: &Story, text: &str) -> Result<String> {
    #[derive(Deserialize)]
    struct Note {
        note: String,
    }
    let messages = [Message::system(research::noting()), Message::user(research::article_to_note(story, &day(story), text))];
    let generated = ollama.chat(&mind.contract.model, &messages, &mind.opts(NOTE_TOKENS, research::note_schema()), |_| {}).await?;
    let note: Note = serde_json::from_str(skills::first_value(&generated.text)).context("the Mind's note wasn't JSON")?;
    match note.note.trim() {
        "" => bail!("the Mind left the note empty"),
        note => Ok(note.to_string()),
    }
}

/// The day a story came out, as the Mind reads it.
pub(crate) fn day(story: &Story) -> String {
    story
        .published
        .and_then(|at| Timestamp::from_second(at).ok())
        .map_or_else(|| "a recent day".to_string(), |at| at.to_zoned(TimeZone::system()).strftime("%-d %B %Y").to_string())
}

#[derive(clap::Subcommand)]
pub enum Command {
    /// Follow the news on a topic, in a few words
    Follow { words: Vec<String> },
    /// Stop following a topic
    Drop { words: Vec<String> },
    /// Read the news on every topic now, without waiting for a quiet spell. Needs Ollama
    Now,
}

/// `ukoo research`: the topics followed and what was read, or a change to them.
pub async fn command(store: &Store, ollama: &Client, change: Option<Command>) -> Result<()> {
    let at = Timestamp::now().as_second();
    match change {
        None => list(store),
        Some(Command::Follow { words }) => {
            let words = words.join(" ");
            match store.follow(&words, "", at)? {
                true => println!("Following the news on \"{words}\". Fren reads it in a quiet spell, twice a day at most."),
                false => println!("Already following \"{words}\"."),
            }
            Ok(())
        }
        Some(Command::Drop { words }) => {
            let words = words.join(" ");
            match store.unfollow(&words)? {
                true => println!("Stopped following \"{words}\"."),
                false => println!("\"{words}\" wasn't followed."),
            }
            Ok(())
        }
        Some(Command::Now) => {
            let (model, fallback) = pick::starting(pick::DEFAULT, &ollama.installed().await?);
            if let Some(why) = fallback {
                println!("{why}");
            }
            let mind = Mind::new(ollama, &model, Body::Nothing, Abilities::default()).await?;
            let web = Web::from_keychain(&Service::order(web::first(store)?))?;
            for line in read(store, ollama, &mind, &Lookups::new()?.with_web(web), &store.followed()?).await? {
                println!("{line}");
            }
            Ok(())
        }
    }
}

fn list(store: &Store) -> Result<()> {
    let topics = store.followed()?;
    if topics.is_empty() {
        println!("No news followed. Tell Fren \"keep me posted on …\", or `ukoo research follow <topic>`.");
    }
    for topic in &topics {
        println!("{}: {}", topic.words, topic.read_at.map_or_else(|| "not read yet".to_string(), |at| format!("read {}", clock(at))));
    }
    for reading in store.readings(10)? {
        println!("\n{} · {} · {}\n  {}\n  {}", clock(reading.read_at), reading.topic, reading.title, reading.note, reading.link);
    }
    Ok(())
}

fn clock(at: i64) -> String {
    Timestamp::from_second(at).map_or_else(|_| at.to_string(), |at| at.to_zoned(TimeZone::system()).strftime("%a %-d %b %H:%M").to_string())
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use jiff::Zoned;
    use ukoo_core::contract;

    use super::*;
    use crate::memory::store::{MemoryId, Speaker};

    fn story(link: &str) -> Story {
        Story { title: format!("Story at {link}"), link: link.into(), source: "Example".into(), published: None, summary: "S".into() }
    }

    #[test]
    fn follows_and_drops_topics() {
        let store = Store::in_memory().unwrap();
        assert!(store.follow("cricket", "Keep me posted on cricket.", 1).unwrap());
        assert!(!store.follow("Cricket", "", 2).unwrap(), "the same topic, however it's written");
        assert_eq!(store.followed().unwrap().len(), 1);
        assert!(store.unfollow("CRICKET").unwrap());
        assert!(!store.unfollow("cricket").unwrap());
        assert!(store.followed().unwrap().is_empty());
        assert!(store.follow("cricket", "again", 5).unwrap(), "followed again");
        assert_eq!(store.followed().unwrap()[0].why, "again");
    }

    #[test]
    fn forgetting_a_conversation_forgets_the_topics_it_followed() {
        let store = Store::in_memory().unwrap();
        let first = store.start_conversation(100).unwrap();
        store.add_turn(first, 110, Speaker::Person, "Keep me posted on cricket.", None).unwrap();
        store.follow("cricket", "Keep me posted on cricket.", 110).unwrap();
        store.add_turn(first, 111, Speaker::Ukoo, "Will do.", None).unwrap();
        store.end_conversation(first).unwrap();
        let second = store.start_conversation(200).unwrap();
        store.add_turn(second, 210, Speaker::Person, "Follow farming too.", None).unwrap();
        store.follow("farming", "Follow farming too.", 210).unwrap();
        store.forget(MemoryId::Conversation(first)).unwrap();
        let left: Vec<String> = store.followed().unwrap().into_iter().map(|topic| topic.words).collect();
        assert_eq!(left, ["farming"]);
    }

    #[test]
    fn reads_each_topic_twice_a_day() {
        let store = Store::in_memory().unwrap();
        assert!(store.due_topics(0).unwrap().is_empty());
        store.follow("cricket", "", 0).unwrap();
        let topic = store.followed().unwrap().remove(0);
        assert_eq!(store.due_topics(10).unwrap().len(), 1);
        store.read_topic_at(topic.id, 10).unwrap();
        assert!(store.due_topics(10 + research::READ_EVERY - 1).unwrap().is_empty());
        assert_eq!(store.due_topics(10 + research::READ_EVERY).unwrap().len(), 1);
    }

    #[test]
    fn keeps_what_it_read_until_it_is_told() {
        let store = Store::in_memory().unwrap();
        store.follow("cricket", "why", 0).unwrap();
        store.follow("farming", "", 0).unwrap();
        let topics = store.followed().unwrap();
        store.keep_reading(topics[0].id, &story("https://a.example/1"), "Note one.", 100).unwrap();
        store.keep_reading(topics[0].id, &story("https://a.example/1"), "Read twice.", 200).unwrap();
        store.keep_reading(topics[1].id, &story("https://b.example/2"), "Note two.", 300).unwrap();
        assert!(store.knows("https://a.example/1").unwrap() && !store.knows("https://c.example").unwrap());
        let untold = store.untold(400, 5).unwrap();
        assert_eq!(untold.iter().map(|r| r.note.as_str()).collect::<Vec<_>>(), ["Note two.", "Note one."], "newest first, kept once");
        assert_eq!((untold[1].topic.as_str(), untold[1].why.as_str()), ("cricket", "why"));
        store.told(untold[0].id, 400).unwrap();
        store.unfollow("cricket").unwrap();
        assert!(store.untold(400, 5).unwrap().is_empty(), "told, or on a topic dropped");
        store.follow("cricket", "", 500).unwrap();
        assert!(store.untold(100 + research::FRESH_FOR, 5).unwrap().is_empty(), "old news");
        assert_eq!(store.readings(5).unwrap().len(), 1, "a dropped topic's reading goes with it");
    }

    #[test]
    fn hears_topics_and_what_s_new() {
        let store = Store::in_memory().unwrap();
        assert!(heard(&store, "Anything new?", None, 0).unwrap().is_none(), "nothing followed, so the Mind answers as it would");
        let follow = heard(&store, "Keep me posted on cricket, I'm in a league.", None, 0).unwrap().unwrap();
        assert!(follow.follows && follow.note.contains("naming \"cricket\"") && follow.done.is_some());
        assert_eq!(store.followed().unwrap()[0].why, "Keep me posted on cricket, I'm in a league.");
        let nothing = heard(&store, "Anything new?", None, 0).unwrap().unwrap();
        assert!(nothing.note.contains("haven't read anything new") && nothing.raised.is_none());
        let topic = store.followed().unwrap().remove(0);
        store.keep_reading(topic.id, &story("https://a.example/1"), "A record chase.", 10).unwrap();
        let news = heard(&store, "What's new, Fren?", None, 20).unwrap().unwrap();
        assert!(news.note.contains("A record chase.") && news.raised.is_some());
        assert!(store.untold(20, 5).unwrap().is_empty(), "told once");
        let dropped = heard(&store, "Stop following that.", news.raised.as_ref(), 30).unwrap().unwrap();
        assert!(dropped.note.contains("stop following the news on \"cricket\""), "{}", dropped.note);
        assert!(store.followed().unwrap().is_empty());
    }

    /// The names and numbers in `note` that the words read don't have.
    fn unfounded(note: &str, read: &str) -> Vec<String> {
        let read = read.to_lowercase();
        note.split(['.', '!', '?'])
            .flat_map(|sentence| sentence.split_whitespace().skip(1))
            .map(|word| word.trim_matches(|c: char| !c.is_alphanumeric()))
            // "I" and "I'll" are capitalised everywhere, and name no one.
            .filter(|word| *word != "I" && !word.starts_with("I'") && !word.starts_with("I\u{2019}"))
            .filter(|word| word.chars().any(|c| c.is_ascii_digit()) || word.starts_with(char::is_uppercase))
            .filter(|word| !read.contains(&word.to_lowercase()))
            .map(str::to_string)
            .collect()
    }

    /// cargo test --release -- --ignored reads_and_tells_the_news --nocapture: three topics nobody here asked for, read for
    /// real through the web search and the Mind. Checks each note's names and numbers against the words read, then has Fren bring
    /// each story up three times, open on it after a hello, and answer "Tell me more".
    #[tokio::test]
    #[ignore]
    async fn reads_and_tells_the_news() {
        let web = Web::from_keychain(&Service::order(Service::Exa)).unwrap();
        let (store, ollama, lookups) = (Store::in_memory().unwrap(), Client::for_evals(), Lookups::new().unwrap().with_web(web));
        let mind = Mind::new(&ollama, crate::mind::pick::DEFAULT, Body::Nothing, Abilities::default()).await.unwrap();
        for words in ["solid-state batteries", "cricket", "vertical farming"] {
            store.follow(words, "", 0).unwrap();
        }
        let (mut specifics, mut unfounded_all) = (0, Vec::new());
        for topic in store.followed().unwrap() {
            let started = Instant::now();
            let stories: Vec<Story> = search(&lookups, &topic.words).await.unwrap().into_iter().take(research::MOST_STORIES).collect();
            let Some(i) = choose(&ollama, &mind, &topic, &stories).await.unwrap() else {
                println!("\n{}: {} stories, none chosen", topic.words, stories.len());
                continue;
            };
            let chose = started.elapsed();
            let story = &stories[i];
            let page = article(&lookups, &story.link).await.filter(|text| text.len() >= research::ENOUGH_TEXT);
            let read = page.clone().unwrap_or_else(|| story.summary.clone());
            let note = write_note(&ollama, &mind, story, &read).await.unwrap();
            store.keep_reading(topic.id, story, &note, Timestamp::now().as_second()).unwrap();
            // What the Mind read: the article, and the line above it with the source, the day and the title.
            let missing = unfounded(&note, &format!("{} {} {} {read}", story.title, story.source, day(story)));
            specifics +=
                note.split_whitespace().filter(|w| w.chars().any(|c| c.is_ascii_digit()) || w.starts_with(char::is_uppercase)).count();
            println!(
                "\n{}: {} stories, chose {} \"{}\" ({}) in {:.1} s; read {} chars from {}; noted in {:.1} s\n  note: {note}\n  not in what it read: {missing:?}",
                topic.words,
                stories.len(),
                i + 1,
                story.title,
                story.source,
                chose.as_secs_f32(),
                read.len(),
                if page.is_some() { "the page" } else { "the feed's summary" },
                (started.elapsed() - chose).as_secs_f32(),
            );
            unfounded_all.extend(missing);
        }
        let system = mind.contract.system_prompt(&Zoned::now(), &[], &[]);
        let mut long = 0;
        for reading in store.untold(Timestamp::now().as_second(), 5).unwrap() {
            println!("\n[{}] {}", reading.topic, reading.title);
            for _ in 0..3 {
                let line = mind.after_quiet(&ollama, &system, &[], research::bring_up(&reading)).await.unwrap().unwrap_or_default();
                long += usize::from(line.split_whitespace().count() > 45);
                println!("  line:   {line}");
            }
            let hello =
                contract::message("Hi Fren.", &[], Some(&crate::mind::opening(&crate::talk::chatty::Topic::Reading(reading.clone()))));
            let opened = mind.after_quiet(&ollama, &system, &[], hello).await.unwrap().unwrap_or_default();
            println!("  hello:  {opened}");
            let history = [Message::assistant(serde_json::json!({ "say": opened, "do": [] }).to_string())];
            // As a turn now answers it (contract v2.29): the story's page read on, or what rides when it won't open.
            let mut raised = Raised::new(&reading);
            let note = match article(&lookups, &reading.link).await.filter(|page| !page.trim().is_empty()) {
                Some(page) => ukoo_core::lookup::read_on(&reading.topic, &page),
                None => format!("{}\n{}", raised.this_turn().unwrap_or_default(), ukoo_core::lookup::read_on_failed(&reading.topic)),
            };
            let more = contract::message("Tell me more about that.", &[], Some(&note));
            println!("  more:   {}", mind.after_quiet(&ollama, &system, &history, more).await.unwrap().unwrap_or_default());
        }
        println!(
            "\n{} of about {specifics} names and numbers not in what it read: {unfounded_all:?}; lines over 45 words: {long}",
            unfounded_all.len()
        );
        assert!(unfounded_all.len() * 10 <= specifics.max(10), "notes say more than they read");
    }

    /// cargo test --release -- --ignored says_what_it_follows --nocapture: told to follow or drop a topic, Fren names
    /// it, so a mishearing gets caught. Three runs a line at the chat temperature.
    #[tokio::test]
    #[ignore]
    async fn says_what_it_follows() {
        let (store, ollama) = (Store::in_memory().unwrap(), Client::for_evals());
        let mind = Mind::new(&ollama, crate::mind::pick::DEFAULT, Body::Nothing, Abilities::default()).await.unwrap();
        let system = mind.contract.system_prompt(&Zoned::now(), &[], &[]);
        let lines = [
            ("Fren, keep me posted on solid-state batteries.", "solid-state batteries"),
            ("Let me know when there's news about cricket, I'm in a fantasy league.", "cricket"),
            ("Keep me updated on vertical farming please.", "vertical farming"),
            ("Stop following cricket.", "cricket"),
        ];
        let (mut named, mut news) = (0, 0);
        for (said, topic) in lines {
            let note = heard(&store, said, None, 0).unwrap().expect("the engine hears it").note;
            for _ in 0..3 {
                let reply =
                    mind.after_quiet(&ollama, &system, &[], contract::message(said, &[], Some(&note))).await.unwrap().unwrap_or_default();
                let says = reply.to_lowercase().replace('-', " ").contains(&topic.replace('-', " "));
                named += usize::from(says);
                // Asked only to follow it, any name or number it brings is news it hasn't read.
                let added = unfounded(&reply, said);
                news += usize::from(!added.is_empty());
                println!(
                    "{} {said} -> {reply}{}",
                    if says { "✓" } else { "✗" },
                    if added.is_empty() { String::new() } else { format!("  [news of its own: {added:?}]") }
                );
            }
        }
        println!("named the topic {named} of 12; brought news of its own {news} of 12");
        assert!(named >= 10 && news <= 1);
    }
}
