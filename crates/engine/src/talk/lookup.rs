//! Looking something up when asked, during the turn: the top pages on the web when this Mac has a web search, the web's
//! news of the last week when it's about something recent; without one, the opening of the best Wikipedia page, and
//! nothing for what's new. Asked at once and each given IN_TIME, with the face looking it up
//! meanwhile. Only the words looked up leave the computer. What the words ask, where they're read and what the Mind
//! reads of the answer are `ukoo-core`'s (`lookup`). Asked for a website by its address, it opens that page instead.

use std::time::{Duration, Instant};

use anyhow::{Result, anyhow};
use ukoo_core::advice;
use ukoo_core::lookup::{self, Earlier, Found, Lookup, Outcome, Site, Sources};
use ukoo_core::research::Raised;
use ukoo_core::skills::Skill;
use ukoo_core::words;
use ukoo_protocol::{KeyResult, Secret, ToClient};

use crate::body::guardian::{self, Claim};
use crate::body::show::Lookups;
use crate::body::web::{self, Service, Web};
use crate::memory::research;
use crate::memory::store::{Speaker, Store};
use crate::memory::words as taught_words;
use crate::talk::screen::Screen;

// Long enough for Wikipedia and the web search, which answered within 2 s when measured; short enough not to stall a
// reply.
const IN_TIME: Duration = Duration::from_secs(3);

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

/// The setting that lets Fren look things up without being asked: fact questions, advice and its own choices to look
/// something up. Off until switched on, so only what someone asks for leaves the computer.
pub const UNASKED: &str = "look_up_unasked";

/// Whether Fren may look things up on the web without being asked.
pub fn unasked(store: &Store) -> Result<bool> {
    Ok(store.setting(UNASKED)?.as_deref() == Some("on"))
}

/// The names in `said` of someone they know, so a question about one isn't looked up as news: their own, and any
/// their past words or kept facts call someone ("my sister Amara", "Amara is my best friend").
pub fn people(store: &Store, said: &str) -> Result<Vec<String>> {
    let mut people: Vec<String> = store.setting(crate::talk::chatty::OWNER_NAME)?.into_iter().collect();
    for name in ukoo_core::lookup::written_names(said) {
        if ukoo_core::lookup::someone(&name, &store.lines_naming(&name)?) {
            people.push(name);
        }
    }
    Ok(people)
}

/// What a running Fren looks things up with: the web searches as well, when this Mac's keychain holds their keys.
pub(super) fn lookups(store: &Store, screen: &Screen) -> Result<Lookups> {
    Ok(Lookups::new()?.with_web(web(store, screen)))
}

/// The web searches with keys, in the order `ukoo web` set. A keychain that won't answer is said on the screen, and
/// lookups go on without the web.
fn web(store: &Store, screen: &Screen) -> Option<Web> {
    web::first(store).and_then(|first| Web::from_keychain(&Service::order(first))).unwrap_or_else(|e| {
        screen.note(&format!("No web search for lookups: {e:#}"));
        None
    })
}

/// A key from Settings, once it's been tried: kept if it works, and asked from the next lookup on.
pub(super) fn key_checked(store: &Store, lookups: &Lookups, screen: &Screen, result: KeyResult, key: &Secret) {
    let result = match result {
        KeyResult::Saved | KeyResult::NoCredit => match web::keep_key(store, key) {
            Ok(()) => {
                lookups.set_web(web(store, screen));
                result
            }
            Err(e) => {
                screen.note(&format!("The web search's key wasn't saved: {e:#}"));
                KeyResult::Failed
            }
        },
        _ => result,
    };
    screen.to_page(ToClient::WebKey { result });
}

pub(super) fn forget_key(store: &Store, lookups: &Lookups, screen: &Screen) {
    match web::forget_key() {
        Ok(()) => lookups.set_web(web(store, screen)),
        Err(e) => {
            screen.note(&format!("The web search's key wasn't removed: {e:#}"));
            screen.to_page(ToClient::WebKey { result: KeyResult::Failed });
        }
    }
}

/// Looks up what they asked for. "Look it up" looks up what the turns before it named last; with nothing named, the note
/// asks what. A website's address is opened, its name spelled as they taught it.
pub(super) async fn look_up(store: &Store, lookups: &Lookups, screen: &Screen, asked: Lookup, conversation: i64) -> Result<Looked> {
    let points = asked.query.is_empty() || lookup::points_back(&asked.query).is_some();
    let back = if points { pointed_back(store, conversation)? } else { None };
    let Some((query, sources)) = lookup::what_to_look_up(asked, back) else {
        return Ok(Looked::not(lookup::nothing_to_look_up()));
    };
    let taught = taught_words::taught(store)?;
    match lookup::site(&query, &|name| words::put_back(name, &taught, &taught_words::everyday)) {
        Some(site) => Ok(open(lookups, screen, &site, sources).await),
        None => Ok(find(lookups, screen, &query, sources).await),
    }
}

/// What the site's own page says, with the face looking it up meanwhile. One that won't open or holds no words to read
/// is looked up by its address instead.
async fn open(lookups: &Lookups, screen: &Screen, site: &Site, sources: Sources) -> Looked {
    screen.note(&format!("Opening {}…", site.address));
    screen.looking_up(true);
    let started = Instant::now();
    let page = in_time(lookups.page(&site.link)).await.map(|html| lookup::visited(site, &html));
    let outcome = match page {
        Ok(Some(page)) => Outcome::Found(Found { web: vec![page], ..Found::default() }),
        Ok(None) => {
            screen.note("Its page holds no words to read: looking it up instead.");
            fetch(lookups, &site.address, sources, screen).await
        }
        Err(e) => {
            screen.note(&format!("It wouldn't open ({e:#}): looking it up instead."));
            fetch(lookups, &site.address, sources, screen).await
        }
    };
    screen.looking_up(false);
    screen.note(&format!("{} in {:.1} s.", what_came_back(&outcome), started.elapsed().as_secs_f64()));
    looked(&site.address, &outcome)
}

/// What `query` finds, with the face looking it up meanwhile; the weather isn't looked up, since the news has no
/// forecast for where they are.
pub(super) async fn find(lookups: &Lookups, screen: &Screen, query: &str, sources: Sources) -> Looked {
    if lookup::forecast(query) {
        screen.note(&format!("Not looking up \"{query}\": a lookup doesn't know where you are."));
        return Looked::not(lookup::no_forecast());
    }
    looked(query, &shown(lookups, screen, query, sources).await)
}

/// What the search behind an ask for advice finds, with the note to advise from it; none when nothing came back, and
/// Fren answers as it would have.
pub(super) async fn for_advice(lookups: &Lookups, screen: &Screen, query: &str) -> Option<Looked> {
    let outcome = shown(lookups, screen, query, Sources::General).await;
    let note = advice::note(query, &outcome)?;
    Some(Looked { note, ..looked(query, &outcome) })
}

/// What a lookup Fren starts itself finds, to bring up in a quiet spell; none when nothing came back.
pub(super) async fn found(lookups: &Lookups, screen: &Screen, query: &str, sources: Sources) -> Option<Found> {
    match shown(lookups, screen, query, sources).await {
        Outcome::Found(found) => Some(found),
        Outcome::Nothing | Outcome::Failed => None,
    }
}

/// Fetches with the face looking it up meanwhile, and says on the screen what came back.
async fn shown(lookups: &Lookups, screen: &Screen, query: &str, sources: Sources) -> Outcome {
    screen.note(&format!("Looking up \"{query}\"…"));
    screen.looking_up(true);
    let started = Instant::now();
    let outcome = fetch(lookups, query, sources, screen).await;
    screen.looking_up(false);
    screen.note(&format!("{} in {:.1} s.", what_came_back(&outcome), started.elapsed().as_secs_f64()));
    outcome
}

/// The note for "tell me more" just after a lookup or a story Fren told: more of the page it came from, the one Fren's
/// last words (`said_last`) told of, read in time, with the face looking it up meanwhile; or, as the error, the note
/// saying it wouldn't open.
pub(super) async fn read_on(lookups: &Lookups, screen: &Screen, raised: &Raised, said_last: &str) -> Result<String, String> {
    screen.note(&format!("Reading more on \"{}\"…", raised.topic));
    screen.looking_up(true);
    let page =
        in_time(async { research::article(lookups, raised.page(said_last)).await.ok_or_else(|| anyhow!("no words on the page")) }).await;
    screen.looking_up(false);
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

/// Puts right, in memory's turn `turn`, a name in the line they spoke that what was found shows Fren misheard
/// (`lookup::meant`), and says so on the screen. The Mind's history keeps the line as heard: it answered from the note.
pub(super) fn put_right(store: &Store, screen: &Screen, turn: i64, spoken: &str, found: &Found) -> Result<()> {
    if let Some(meant) = lookup::meant(spoken, found, &taught_words::everyday) {
        store.set_turn_text(turn, &meant.line)?;
        for (heard, name) in &meant.names {
            screen.note(&format!("Heard \"{heard}\": took it as {name}, from what the lookup found."));
        }
        let heard = meant.names.into_iter().map(|(heard, _)| heard).collect();
        screen.to_page(ToClient::Meant { text: meant.line, heard });
    }
    Ok(())
}

/// What Fren says after promising a lookup it didn't make, since nobody asked and unasked lookups are off.
pub(super) const NOT_LOOKED_UP: &str = "Actually, I didn't look it up. Say \"look it up\" and I will.";

/// A reply as its history keeps it after a promised lookup was taken back: without the promise and without
/// NOT_LOOKED_UP, so neither is copied into the next reply.
pub(super) fn taken_back(say: &str) -> String {
    let without = say.replace(NOT_LOOKED_UP, "");
    without
        .split_inclusive(['.', '!', '?'])
        .map(str::trim)
        .filter(|sentence| !sentence.is_empty() && !promises_a_lookup(sentence))
        .collect::<Vec<_>>()
        .join(" ")
}

/// What history keeps of a reply cut short: a promise to look something up that never went out is left out, or the
/// next reply says it's still looking.
pub(super) fn cut_short_in_history(said: &str, did: &[Skill]) -> String {
    let looked = did.iter().any(|skill| matches!(skill, Skill::Lookup { .. }));
    if looked { said.to_string() } else { taken_back(said) }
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
    if let Some(found) = lookups.canned_find() {
        return lookup::outcome(found.clone(), false);
    }
    let reads = lookup::reads(lookups.web().is_some());
    let wikipedia = async { if reads.wikipedia { in_time(lookups.intro(&lookup::keywords(query))).await } else { Ok(None) } };
    let web = async {
        match lookups.web().filter(|_| reads.web) {
            Some(web) => in_time(web.search(query, sources)).await,
            None => Ok(Vec::new()),
        }
    };
    let (page, pages) = tokio::join!(wikipedia, web);
    for (source, failed) in [("Wikipedia", page.as_ref().err()), ("The web", pages.as_ref().err())] {
        if let Some(e) = failed {
            screen.note(&format!("{source} didn't answer: {e:#}"));
        }
    }
    let failed = page.is_err() || pages.is_err();
    lookup::outcome(Found { page: page.ok().flatten(), web: pages.unwrap_or_default() }, failed)
}

async fn in_time<T>(asking: impl Future<Output = Result<T>>) -> Result<T> {
    tokio::time::timeout(IN_TIME, asking).await.map_err(|_| anyhow!("no answer in {} s", IN_TIME.as_secs()))?
}

/// What "look it up" points back at in the turns before their line being answered: what they said and what Fren chose.
pub(super) fn pointed_back(store: &Store, conversation: i64) -> Result<Option<String>> {
    let turns = store.turns(conversation)?;
    let before = turns.iter().rev().skip_while(|turn| turn.speaker != Speaker::Person).skip(1).map(|turn| match turn.speaker {
        Speaker::Person => Earlier::Said(&turn.text),
        Speaker::Ukoo => Earlier::Chose(turn.actions.as_deref().and_then(|actions| serde_json::from_str(actions).ok()).unwrap_or_default()),
    });
    Ok(lookup::pointed_back(before))
}

/// What Fren looked up earlier in this talk, from the lookups each of its turns chose.
pub(super) fn looked_up_before(store: &Store, conversation: i64) -> Result<Vec<String>> {
    let turns = store.turns(conversation)?;
    let chosen = turns.iter().filter(|turn| turn.speaker == Speaker::Ukoo).filter_map(|turn| turn.actions.as_deref());
    Ok(chosen
        .filter_map(|actions| serde_json::from_str::<Vec<Skill>>(actions).ok())
        .flatten()
        .filter_map(|skill| match skill {
            Skill::Lookup { query } => Some(query),
            _ => None,
        })
        .collect())
}

/// What came back, for the screen.
fn what_came_back(outcome: &Outcome) -> String {
    match outcome {
        Outcome::Found(found) => {
            let page = found.page.as_ref().map(|page| format!("Wikipedia's \"{}\"", page.title));
            let web = (!found.web.is_empty()).then(|| format!("{} web pages", found.web.len()));
            format!("Found {}", page.into_iter().chain(web).collect::<Vec<_>>().join(" and "))
        }
        Outcome::Nothing => "Found nothing".to_string(),
        Outcome::Failed => "Couldn't look it up".to_string(),
    }
}

#[cfg(test)]
mod tests;
