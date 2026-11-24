//! Looking something up when asked, during the turn: the top pages on the web when this Mac has a web search, and when
//! it's about something recent the web's news of the last week and the top stories in the news; without one, the
//! opening of the best Wikipedia page and the news. Asked at once and each given IN_TIME, with the face looking
//! meanwhile. Only the words looked up leave the computer. What the words ask, where they're read and what the Mind
//! reads of the answer are `ukoo-core`'s (`lookup`).

use std::time::{Duration, Instant};

use anyhow::{Result, anyhow};
use ukoo_core::lookup::{self, Earlier, Found, Headline, Lookup, Outcome, Sources};
use ukoo_core::research::{Raised, Story};

use crate::body::guardian::{self, Claim};
use crate::body::show::Lookups;
use crate::body::web::{self, Service, Web};
use crate::memory::research;
use crate::memory::store::{Speaker, Store};
use crate::talk::screen::Screen;

// Long enough for Wikipedia, Bing and the web search, which answered within 2 s on 14 and 16 Nov; short enough not to
// stall a reply.
const IN_TIME: Duration = Duration::from_secs(3);
// Enough to answer from, in a few hundred of the Mind's 4,096 tokens.
const MOST_STORIES: usize = 3;

/// What a lookup puts under their words, and what rides with the next turns when it found something.
pub(super) struct Looked {
    pub(super) note: String,
    pub(super) riding: Option<Raised>,
    /// What the Mind reads instead of `note` when it had answered already: only what's new, when something was found.
    pub(super) adding: Option<String>,
}

impl Looked {
    /// What a lookup that didn't happen tells the Mind, even after it answered: "I can look it up for you" about the
    /// weather would otherwise be left standing.
    pub(super) fn not(note: String) -> Self {
        Self { note: note.clone(), riding: None, adding: Some(note) }
    }
}

/// What a running Fren looks things up with: the web searches as well, in the order `ukoo web` set, when this Mac's
/// keychain holds their keys. A keychain that won't answer is said on the screen, and lookups go on without the web.
pub(super) fn lookups(store: &Store, screen: &Screen) -> Result<Lookups> {
    let web = web::first(store).and_then(|first| Web::from_keychain(&Service::order(first))).unwrap_or_else(|e| {
        screen.note(&format!("No web search for lookups: {e:#}"));
        None
    });
    Ok(Lookups::new()?.with_web(web))
}

/// Looks up what they asked for. "Look it up" looks up what the turns before it named last; with nothing named, the note
/// asks what.
pub(super) async fn look_up(store: &Store, lookups: &Lookups, screen: &Screen, asked: Lookup, conversation: i64) -> Result<Looked> {
    let back = if asked.query.is_empty() { pointed_back(store, conversation)? } else { None };
    let Some((query, sources)) = lookup::what_to_look_up(asked, back) else {
        return Ok(Looked::not(lookup::nothing_to_look_up()));
    };
    Ok(find(lookups, screen, &query, sources).await)
}

/// What `query` finds, with the face looking meanwhile; the weather isn't looked up, since the news has no forecast for
/// where they are.
pub(super) async fn find(lookups: &Lookups, screen: &Screen, query: &str, sources: Sources) -> Looked {
    if lookup::forecast(query) {
        screen.note(&format!("Not looking up \"{query}\": a lookup doesn't know where you are."));
        return Looked::not(lookup::no_forecast());
    }
    screen.note(&format!("Looking up \"{query}\"…"));
    screen.looking(true);
    let started = Instant::now();
    let outcome = fetch(lookups, query, sources, screen).await;
    screen.looking(false);
    screen.note(&format!("{} in {:.1} s.", what_came_back(&outcome), started.elapsed().as_secs_f64()));
    looked(query, &outcome)
}

/// The note for "tell me more" just after a lookup or a story Fren told: more of the page it came from, the one Fren's
/// last words (`said_last`) told of, read in time, with the face looking meanwhile; or, as the error, the note saying it
/// wouldn't open.
pub(super) async fn read_on(lookups: &Lookups, screen: &Screen, raised: &Raised, said_last: &str) -> Result<String, String> {
    screen.note(&format!("Reading more on \"{}\"…", raised.topic));
    screen.looking(true);
    let page =
        in_time(async { research::article(lookups, raised.page(said_last)).await.ok_or_else(|| anyhow!("no words on the page")) }).await;
    screen.looking(false);
    match page {
        Ok(page) if !page.trim().is_empty() => Ok(lookup::read_on(&raised.topic, &page)),
        _ => {
            screen.note("Couldn't open the page.");
            Err(lookup::read_on_failed(&raised.topic))
        }
    }
}

/// What the Mind is told of what came back for `query`, and what rides with the next turns.
fn looked(query: &str, outcome: &Outcome) -> Looked {
    let (riding, adding) = match outcome {
        Outcome::Found(found) => {
            (Some(Raised::looked_up(query, found.clone(), lookup::riding(query, found))), Some(lookup::adding(query, found)))
        }
        Outcome::Nothing | Outcome::Failed => (None, None),
    };
    Looked { note: lookup::note(query, outcome), riding, adding }
}

/// Whether a reply says it's about to look something up: "Let me look that up", "Let me try looking that up again".
pub(super) fn promises_a_lookup(say: &str) -> bool {
    guardian::unkept(say, &[], &[], &[Claim::LookingUp]).is_some()
}

/// What goes back to the Mind after the lookup it chose: what was found; or, when its first reply had answered already,
/// only what's new, and nothing at all when the lookup found nothing to add.
pub(super) fn answer_note(say: &str, looked: &Looked) -> Option<String> {
    if promises_a_lookup(say) || !lookup::answers(say) { Some(looked.note.clone()) } else { looked.adding.clone() }
}

/// What `query` finds in the sources its kind of lookup reads (`Sources::reads`), asked at once. A source that fails is
/// said on the screen, and what the others gave still counts.
pub(super) async fn fetch(lookups: &Lookups, query: &str, sources: Sources, screen: &Screen) -> Outcome {
    let reads = sources.reads(lookups.web().is_some());
    let wikipedia = async { if reads.wikipedia { in_time(lookups.intro(&lookup::keywords(query))).await } else { Ok(None) } };
    let news = async { if reads.news { in_time(research::search(lookups, query)).await } else { Ok(Vec::new()) } };
    let web = async {
        match lookups.web().filter(|_| reads.web) {
            Some(web) => in_time(web.search(query, sources)).await,
            None => Ok(Vec::new()),
        }
    };
    let (page, stories, pages) = tokio::join!(wikipedia, news, web);
    for (source, failed) in [("Wikipedia", page.as_ref().err()), ("The news", stories.as_ref().err()), ("The web", pages.as_ref().err())] {
        if let Some(e) = failed {
            screen.note(&format!("{source} didn't answer: {e:#}"));
        }
    }
    let failed = page.is_err() || stories.is_err() || pages.is_err();
    let news = stories.unwrap_or_default().iter().take(MOST_STORIES).map(headline).collect();
    lookup::outcome(Found { page: page.ok().flatten(), news, web: pages.unwrap_or_default() }, failed)
}

async fn in_time<T>(asking: impl Future<Output = Result<T>>) -> Result<T> {
    tokio::time::timeout(IN_TIME, asking).await.map_err(|_| anyhow!("no answer in {} s", IN_TIME.as_secs()))?
}

fn headline(story: &Story) -> Headline {
    Headline {
        title: story.title.clone(),
        source: story.source.clone(),
        day: research::day(story),
        summary: story.summary.clone(),
        link: story.link.clone(),
    }
}

/// What "look it up" points back at in the turns before their line being answered: what they said and what Fren chose.
fn pointed_back(store: &Store, conversation: i64) -> Result<Option<String>> {
    let turns = store.turns(conversation)?;
    let before = turns.iter().rev().skip_while(|turn| turn.speaker != Speaker::Person).skip(1).map(|turn| match turn.speaker {
        Speaker::Person => Earlier::Said(&turn.text),
        Speaker::Ukoo => Earlier::Chose(turn.actions.as_deref().and_then(|actions| serde_json::from_str(actions).ok()).unwrap_or_default()),
    });
    Ok(lookup::pointed_back(before))
}

/// What came back, for the screen.
fn what_came_back(outcome: &Outcome) -> String {
    match outcome {
        Outcome::Found(found) => {
            let page = found.page.as_ref().map(|page| format!("Wikipedia's \"{}\"", page.title));
            let news = (!found.news.is_empty()).then(|| format!("{} stories", found.news.len()));
            let web = (!found.web.is_empty()).then(|| format!("{} web pages", found.web.len()));
            format!("Found {}", page.into_iter().chain(news).chain(web).collect::<Vec<_>>().join(" and "))
        }
        Outcome::Nothing => "Found nothing".to_string(),
        Outcome::Failed => "Couldn't look it up".to_string(),
    }
}

#[cfg(test)]
mod tests;
