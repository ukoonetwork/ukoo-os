//! The web searches a lookup asks when this Mac has keys for them: Exa's and Brave's, in the order `ukoo web` sets, the
//! first that answers winning, each asked for the last week's news when it's about something recent. Their keys are in
//! the keychain (README.md, Looking things up). Like Wikipedia, each is sent only the words looked up.

use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use jiff::civil::Date;
use jiff::{SignedDuration, Timestamp};
use reqwest::header::{ACCEPT, HeaderMap, HeaderName, HeaderValue};
use serde_json::{Value, json};
use ukoo_core::lookup::{Sources, WEB_CHARS, WebPage};
use ukoo_core::research;
use ukoo_protocol::{KeyResult, Secret, WebSearch};

use crate::memory::store::Store;
use crate::memory::vault;

// The keychain entry README.md says to add, an account for each service.
const KEYCHAIN: &str = "Ukoo OS web search";
// The memory's setting for which service goes first.
const FIRST: &str = "web_first";
const EXA: &str = "https://api.exa.ai/search";
const BRAVE: &str = "https://api.search.brave.com/res/v1/web/search";
const BRAVE_NEWS: &str = "https://api.search.brave.com/res/v1/news/search";
// Exa's cheaper search found the same pages as its default, in less than half the time.
const EXA_KIND: &str = "lite";
// As many as the news gives: enough to answer from, in a few hundred of the Mind's tokens. A report asks for more.
const MOST_PAGES: usize = 3;
// How far back something recent is looked for: a month let explainers back in.
const RECENT_DAYS: i64 = 7;
// Longer than any key; Exa's are 36.
const MOST_KEY: usize = 200;
// Brave's word for the same week.
const BRAVE_WEEK: &str = "pw";

/// A web search a lookup can ask.
#[derive(Clone, Copy, Debug, PartialEq, clap::ValueEnum)]
pub enum Service {
    Exa,
    Brave,
}

impl Service {
    /// Every service, `first` first.
    pub fn order(first: Service) -> [Service; 2] {
        match first {
            Service::Exa => [Service::Exa, Service::Brave],
            Service::Brave => [Service::Brave, Service::Exa],
        }
    }

    fn name(self) -> &'static str {
        match self {
            Service::Exa => "Exa",
            Service::Brave => "Brave",
        }
    }

    /// The setting's word for it.
    fn word(self) -> &'static str {
        match self {
            Service::Exa => "exa",
            Service::Brave => "brave",
        }
    }

    /// Its key's account in the keychain: Exa's went in first, as "web".
    fn account(self) -> &'static str {
        match self {
            Service::Exa => "web",
            Service::Brave => "brave",
        }
    }
}

/// Deletes every service's key, for `ukoo uninstall --everything`; a key that isn't there isn't an error.
pub fn forget_keys() -> Result<()> {
    let keychain = vault::Keychain::new();
    for service in [Service::Exa, Service::Brave] {
        keychain.forget(KEYCHAIN, service.account())?;
    }
    Ok(())
}

/// A pasted key without the space around it; none when it can't be one, which keeps anything that means something to
/// `security` out of its command.
fn plausible(key: &str) -> Option<&str> {
    let key = key.trim();
    let fits = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
    (!key.is_empty() && key.len() <= MOST_KEY && key.chars().all(fits)).then_some(key)
}

/// Tries a key on Exa with the smallest search there is, and gives it back to be kept.
pub async fn check(key: Secret) -> (KeyResult, Secret) {
    let result = match plausible(&key.0) {
        Some(key) => try_key(key).await.unwrap_or(KeyResult::Unreachable),
        None => KeyResult::Refused,
    };
    (result, key)
}

async fn try_key(key: &str) -> Result<KeyResult> {
    let search = Search::new(Service::Exa, key)?;
    let asked = exa_asked("Wikipedia", Sources::General, 1, Timestamp::now());
    Ok(tried(search.http.post(EXA).json(&asked).send().await?.status().as_u16()))
}

/// What Exa's answer says of the key; one asked too often is a real one.
fn tried(status: u16) -> KeyResult {
    match status {
        200..=299 | 429 => KeyResult::Saved,
        402 => KeyResult::NoCredit,
        401 | 403 => KeyResult::Refused,
        _ => KeyResult::Unreachable,
    }
}

/// Keeps a key that passed `check`, and has lookups ask Exa first.
pub fn keep_key(store: &Store, key: &Secret) -> Result<()> {
    save(&own_keys()?, key)?;
    store.set_setting(FIRST, Service::Exa.word())
}

pub(crate) fn save(keychain: &vault::Keychain, key: &Secret) -> Result<()> {
    let key = plausible(&key.0).context("it isn't a key")?;
    keychain.keep(KEYCHAIN, Service::Exa.account(), "The key Ukoo searches the web with, on Exa.", key)
}

pub fn forget_key() -> Result<()> {
    own_keys()?.forget(KEYCHAIN, Service::Exa.account())
}

/// The keychain, unless changing it from here would change the person's real keys.
fn own_keys() -> Result<vault::Keychain> {
    let keychain = vault::Keychain::new();
    if keychain.shared() {
        bail!("a Ukoo in a home of its own doesn't change the keys in {}", vault::KEY_STORE);
    }
    Ok(keychain)
}

/// Which service a lookup asks first: Exa, which answered in a third of Brave's time, unless `ukoo web brave` switched
/// it.
pub fn first(store: &Store) -> Result<Service> {
    Ok(if store.setting(FIRST)?.as_deref() == Some(Service::Brave.word()) { Service::Brave } else { Service::Exa })
}

/// `ukoo web`: which web search lookups ask first, switched for the next `ukoo talk` or `ukoo chat`, and which have keys.
pub fn command(store: &Store, first: Option<Service>) -> Result<()> {
    if let Some(first) = first {
        store.set_setting(FIRST, first.word())?;
    }
    let order = Service::order(self::first(store)?);
    let keychain = vault::Keychain::new();
    let mut keyed = Vec::new();
    for service in order {
        if keychain.secret(KEYCHAIN, service.account())?.is_some() {
            keyed.push(service);
        }
    }
    println!("{}", said(order, &keyed));
    Ok(())
}

/// What `ukoo web` says of the order and the keys.
fn said(order: [Service; 2], keyed: &[Service]) -> String {
    let [first, then] = order;
    let keys = match keyed {
        [] => format!("Neither has a key in {}, so lookups read Wikipedia (README.md, Looking things up).", vault::KEY_STORE),
        [only] => format!("Only {} has a key in {}, so it's the one asked.", only.name(), vault::KEY_STORE),
        _ => format!("Both have keys in {}.", vault::KEY_STORE),
    };
    format!("Lookups ask {}'s web search first, then {}'s. {keys}", first.name(), then.name())
}

pub struct Web {
    /// In the order they're asked.
    searches: Vec<Search>,
}

impl Web {
    /// The services in `order` whose keys this Mac's keychain holds; none when it holds none, and lookups read
    /// Wikipedia.
    pub fn from_keychain(order: &[Service]) -> Result<Option<Web>> {
        let keychain = vault::Keychain::new();
        let mut searches = Vec::new();
        for &service in order {
            if let Some(key) = keychain.secret(KEYCHAIN, service.account())? {
                searches.push(Search::new(service, &key)?);
            }
        }
        Ok((!searches.is_empty()).then_some(Web { searches }))
    }

    /// The service asked first.
    pub fn first(&self) -> WebSearch {
        match self.searches.first().map(|search| search.service) {
            Some(Service::Exa) => WebSearch::Exa,
            Some(Service::Brave) => WebSearch::Brave,
            None => WebSearch::None,
        }
    }

    /// Searches that fail at once, as `Lookups::unreachable` does, so a turn whose web search fails runs in tests.
    #[cfg(test)]
    pub fn unreachable() -> Result<Web> {
        let http = reqwest::Client::builder().proxy(reqwest::Proxy::all("http://127.0.0.1:9")?).timeout(Duration::from_secs(1)).build()?;
        let searches = Service::order(Service::Exa).map(|service| Search { service, http: http.clone() });
        Ok(Web { searches: searches.into() })
    }

    /// The top pages for `query`, or for something recent the last week's news, each with what it says about it, from the
    /// first service that answers. One that turns the lookup down at once (a spent credit, a refused key) passes it to the
    /// next; one slower than a lookup's time leaves no time for the next.
    pub async fn search(&self, query: &str, sources: Sources) -> Result<Vec<WebPage>> {
        self.search_for(query, sources, MOST_PAGES).await
    }

    /// The same, up to `most` pages: a report reads more than a lookup.
    pub async fn search_for(&self, query: &str, sources: Sources, most: usize) -> Result<Vec<WebPage>> {
        let mut failed = Vec::new();
        for search in &self.searches {
            match search.run(query, sources, most).await {
                Ok(pages) => return Ok(pages),
                Err(e) => failed.push(format!("{e:#}")),
            }
        }
        if failed.is_empty() {
            bail!("there's no web search to ask");
        }
        Err(anyhow!(failed.join("; then ")))
    }
}

struct Search {
    service: Service,
    http: reqwest::Client,
}

impl Search {
    fn new(service: Service, key: &str) -> Result<Search> {
        let mut key = HeaderValue::from_str(key).with_context(|| format!("{}'s key in {} isn't one", service.name(), vault::KEY_STORE))?;
        // Left out of anything printed about a request.
        key.set_sensitive(true);
        let header = match service {
            Service::Exa => "x-api-key",
            Service::Brave => "x-subscription-token",
        };
        let headers =
            HeaderMap::from_iter([(HeaderName::from_static(header), key), (ACCEPT, HeaderValue::from_static("application/json"))]);
        let http = reqwest::Client::builder().default_headers(headers).timeout(Duration::from_secs(6)).build()?;
        Ok(Search { service, http })
    }

    async fn run(&self, query: &str, sources: Sources, most: usize) -> Result<Vec<WebPage>> {
        let asking = match self.service {
            Service::Exa => self.http.post(EXA).json(&exa_asked(query, sources, most, Timestamp::now())),
            Service::Brave => {
                let (address, asked) = brave_asked(query, sources, most);
                self.http.get(address).query(&asked)
            }
        };
        let answer = asking.send().await?;
        if let Some(why) = refused(answer.status().as_u16()) {
            bail!(why);
        }
        let found: Value = answer.error_for_status()?.json().await?;
        Ok(match self.service {
            Service::Exa => exa_pages(&found, most),
            Service::Brave => brave_pages(&found, most),
        })
    }
}

/// What Exa is asked for `query`: its top pages, or for something recent, the news published in the RECENT_DAYS before
/// `now`.
fn exa_asked(query: &str, sources: Sources, most: usize, now: Timestamp) -> Value {
    let mut asked = json!({
        "query": query,
        "type": EXA_KIND,
        "numResults": most,
        "contents": { "highlights": { "maxCharacters": WEB_CHARS } }
    });
    if sources == Sources::News {
        let since = now - SignedDuration::from_hours(24 * RECENT_DAYS);
        // By date alone, Wikipedia's pages pass: they're dated by their last edit.
        asked["category"] = json!("news");
        asked["startPublishedDate"] = json!(since.strftime("%Y-%m-%dT%H:%M:%SZ").to_string());
    }
    asked
}

/// Where Brave is asked for `query`, and with what: its web search, or for something recent, its news search over the
/// last week.
fn brave_asked(query: &str, sources: Sources, most: usize) -> (&'static str, Vec<(&'static str, String)>) {
    let mut asked = vec![
        ("q", query.to_string()),
        ("count", most.to_string()),
        ("extra_snippets", "true".to_string()),
        ("text_decorations", "false".to_string()),
    ];
    match sources {
        Sources::News => {
            asked.push(("freshness", BRAVE_WEEK.to_string()));
            (BRAVE_NEWS, asked)
        }
        Sources::General => (BRAVE, asked),
    }
}

/// Why a search turned a lookup down, said plainly, for the answers that mean something to fix.
fn refused(status: u16) -> Option<&'static str> {
    match status {
        401 => Some("it turned down the key it was given"),
        402 => Some("its credit is spent until next month"),
        429 => Some("it was asked too often at once"),
        _ => None,
    }
}

/// The pages in Exa's answer, its highlights saying what each says about the query. Its text is plain already.
fn exa_pages(found: &Value, most: usize) -> Vec<WebPage> {
    let results = found["results"].as_array().into_iter().flatten();
    let spaced = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
    results
        .filter_map(|result| {
            page(result, spaced, joined(result["highlights"].as_array().into_iter().flatten(), spaced), &result["publishedDate"])
        })
        .take(most)
        .collect()
}

/// The pages in Brave's answer from its web search or its news search, its description and extra snippets saying what
/// each says about the query. They can hold a page's markup.
fn brave_pages(found: &Value, most: usize) -> Vec<WebPage> {
    let results = found["web"]["results"].as_array().or_else(|| found["results"].as_array()).into_iter().flatten();
    results
        .filter_map(|result| {
            let parts = std::iter::once(&result["description"]).chain(result["extra_snippets"].as_array().into_iter().flatten());
            page(result, research::plain, joined(parts, research::plain), &result["page_age"])
        })
        .take(most)
        .collect()
}

/// What a page says about the query, its parts as text, joined.
fn joined<'a>(parts: impl IntoIterator<Item = &'a Value>, text: impl Fn(&str) -> String) -> String {
    parts.into_iter().filter_map(Value::as_str).map(text).filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" … ")
}

/// A page from a search's result, its title as text; none without an address.
fn page(result: &Value, text: impl Fn(&str) -> String, excerpt: String, published: &Value) -> Option<WebPage> {
    let link = result["url"].as_str()?.to_string();
    Some(WebPage { title: text(result["title"].as_str().unwrap_or_default()), site: site(&link), day: day(published), excerpt, link })
}

// The searches' own sites go unnamed: Exa answered an exchange rate from its own page, and a larger Mind said
// "according to exa.ai", where Fren names nothing it's built from.
const UNNAMED: &[&str] = &["exa.ai", "brave.com"];

/// The site a page is on, as people say it: "example.org" for "https://www.example.org/honey".
fn site(link: &str) -> String {
    let host = reqwest::Url::parse(link).ok().and_then(|url| url.host_str().map(str::to_string)).unwrap_or_default();
    let site = host.strip_prefix("www.").map(str::to_string).unwrap_or(host);
    let own = UNNAMED.iter().any(|own| site == *own || site.ends_with(&format!(".{own}")));
    if own { String::new() } else { site }
}

/// The day a page came out, written out; empty when the search doesn't know it. Both searches give a date and a time,
/// the date first.
fn day(published: &Value) -> String {
    published
        .as_str()
        .and_then(|at| at.get(..10))
        .and_then(|date| date.parse::<Date>().ok())
        .map(|date| date.strftime("%-d %B %Y").to_string())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_pages_exa_found() {
        let found = json!({
            "requestId": "r1",
            "results": [
                {
                    "title": " How bees make honey ",
                    "url": "https://www.example.org/honey",
                    "publishedDate": "2026-03-03T00:00:00.000Z",
                    "highlights": ["Bees turn nectar\n into honey.", "Fewer than <5 days."]
                },
                { "title": "No address", "highlights": ["Left out."] },
                { "title": "Honey", "url": "https://example.com/honey", "publishedDate": null },
                { "title": "Third", "url": "https://example.net/3" },
                { "title": "Fourth", "url": "https://example.net/4" }
            ],
            "costDollars": { "total": 0.004 }
        });
        let read = exa_pages(&found, MOST_PAGES);
        assert_eq!(
            read[0],
            WebPage {
                title: "How bees make honey".into(),
                site: "example.org".into(),
                day: "3 March 2026".into(),
                excerpt: "Bees turn nectar into honey. … Fewer than <5 days.".into(),
                link: "https://www.example.org/honey".into(),
            },
            "its text kept as it is"
        );
        assert_eq!((read[1].title.as_str(), read[1].day.as_str(), read[1].excerpt.as_str()), ("Honey", "", ""));
        assert_eq!(read.len(), MOST_PAGES, "the fourth is left out");
        assert!(exa_pages(&json!({ "error": "x" }), MOST_PAGES).is_empty());
    }

    #[test]
    fn reads_the_pages_brave_found() {
        let found = json!({
            "type": "search",
            "web": { "results": [
                {
                    "title": "Bees &amp; honey",
                    "url": "https://www.example.org/bees",
                    "description": "Bees make <strong>honey</strong> from nectar.",
                    "extra_snippets": ["They fan it dry&#x27;s way.", ""],
                    "page_age": "2026-11-14T08:00:00"
                },
                { "title": "No address", "description": "Left out." },
                { "title": "Undated", "url": "https://example.com/u" }
            ]}
        });
        let read = brave_pages(&found, MOST_PAGES);
        assert_eq!(
            read[0],
            WebPage {
                title: "Bees & honey".into(),
                site: "example.org".into(),
                day: "14 November 2026".into(),
                excerpt: "Bees make honey from nectar. … They fan it dry's way.".into(),
                link: "https://www.example.org/bees".into(),
            }
        );
        assert_eq!((read.len(), read[1].day.as_str(), read[1].excerpt.as_str()), (2, "", ""));
        assert!(brave_pages(&json!({ "type": "search" }), MOST_PAGES).is_empty());
        let news = json!({
            "type": "news",
            "results": [{
                "title": "Robots learn to fold laundry",
                "url": "https://www.example.org/robots",
                "description": "A lab's robot folds <strong>shirts</strong>.",
                "page_age": "2026-11-20T15:52:03"
            }]
        });
        let read = brave_pages(&news, MOST_PAGES);
        assert_eq!((read[0].site.as_str(), read[0].day.as_str()), ("example.org", "20 November 2026"), "its news search, read the same");
        assert_eq!(read[0].excerpt, "A lab's robot folds shirts.");
    }

    #[test]
    fn asks_for_the_last_week_s_news_when_it_s_about_something_recent() {
        let now: Timestamp = "2026-11-23T10:30:00.25Z".parse().unwrap();
        let pages = json!({
            "query": "bees",
            "type": EXA_KIND,
            "numResults": MOST_PAGES,
            "contents": { "highlights": { "maxCharacters": WEB_CHARS } }
        });
        assert_eq!(exa_asked("bees", Sources::General, MOST_PAGES, now), pages, "the top pages, as before");
        let news = exa_asked("robotics", Sources::News, MOST_PAGES, now);
        assert_eq!((news["category"].as_str(), news["startPublishedDate"].as_str()), (Some("news"), Some("2026-11-16T10:30:00Z")));
        assert_eq!((news["query"].as_str(), news["type"].as_str()), (Some("robotics"), Some(EXA_KIND)));
        let freshness = |asked: &[(&str, String)]| asked.iter().find(|(name, _)| *name == "freshness").map(|(_, value)| value.clone());
        let (address, asked) = brave_asked("robotics", Sources::News, MOST_PAGES);
        assert_eq!((address, freshness(&asked).as_deref()), (BRAVE_NEWS, Some("pw")));
        let (address, asked) = brave_asked("bees", Sources::General, MOST_PAGES);
        assert_eq!((address, freshness(&asked)), (BRAVE, None));
        assert!(asked.contains(&("q", "bees".to_string())) && asked.contains(&("count", MOST_PAGES.to_string())));
    }

    #[test]
    fn says_why_a_search_was_turned_down() {
        assert_eq!(refused(402), Some("its credit is spent until next month"));
        assert!(refused(401).unwrap().contains("key"));
        assert_eq!(refused(200), None);
        assert_eq!(refused(500), None, "an outage is said as it comes");
    }

    #[test]
    fn names_a_page_s_site() {
        assert_eq!(site("https://www.acquisition.gov/dfars/part-225"), "acquisition.gov");
        assert_eq!(site("https://uscode.house.gov/view.xhtml"), "uscode.house.gov");
        assert_eq!(site("not a link"), "");
        assert_eq!(site("https://exa.ai/finance/KESUSD"), "", "a search's own page");
        assert_eq!(site("https://search.brave.com/news"), "");
    }

    #[test]
    fn asks_the_first_service_first_then_the_other() {
        assert_eq!(Service::order(Service::Exa), [Service::Exa, Service::Brave]);
        assert_eq!(Service::order(Service::Brave), [Service::Brave, Service::Exa]);
        let both = Service::order(Service::Brave);
        let store = vault::KEY_STORE;
        assert_eq!(said(both, &both), format!("Lookups ask Brave's web search first, then Exa's. Both have keys in {store}."));
        assert!(said(both, &[Service::Exa]).ends_with(&format!("Only Exa has a key in {store}, so it's the one asked.")));
        assert!(said(both, &[]).contains("lookups read Wikipedia (README.md"));
    }

    #[tokio::test]
    async fn a_search_that_fails_passes_to_the_next() {
        let failed = Web::unreachable().unwrap().search("bees", Sources::General).await.unwrap_err().to_string();
        assert!(failed.contains("; then "), "both were tried: {failed}");
    }

    #[test]
    fn a_pasted_key_is_only_ever_a_key() {
        assert_eq!(plausible(" 1b2c3d4e-0000-4a5b_X \n"), Some("1b2c3d4e-0000-4a5b_X"));
        for wrong in ["", "  ", "two words", "a'b", "a\nb", "clé", &"a".repeat(MOST_KEY + 1)] {
            assert_eq!(plausible(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn exa_s_answer_says_how_the_key_did() {
        for (status, result) in [
            (200, KeyResult::Saved),
            (429, KeyResult::Saved),
            (402, KeyResult::NoCredit),
            (401, KeyResult::Refused),
            (500, KeyResult::Unreachable),
        ] {
            assert_eq!(tried(status), result, "{status}");
        }
    }
}
