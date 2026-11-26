//! A website asked for by its address, said or written: "visit zuri dot io", "open example.org". The engine opens that
//! page instead of searching for its words, and what the page says is found the way a web search's page is (`Found`).

use super::{FILLER, LEADS, Lookup, Sources, WEB_CHARS, WebPage, names, personal};
use crate::research;
use crate::text;

// What an address ends with. Endings that are everyday words or file kinds ("it", "me", "so", "rs") are left out: a full
// stop missing its space ("done.So") would read as an address.
const ENDINGS: &[&str] = &[
    "com", "org", "net", "io", "ai", "co", "dev", "app", "tv", "xyz", "info", "edu", "gov", "tech", "network", "africa", "ng", "ke", "uk",
    "za", "gh", "ca", "de", "fr", "eu", "au", "nz", "jp", "cn", "br",
];
// Said as a request before an address: "go to example.org".
const VISIT: &[&str] =
    &["visit", "go to", "go on", "go onto", "open", "open up", "check", "check out", "look at", "pull up", "bring up", "browse", "read"];
// With little else said, an address alone asks for its site: "No, zuri dot io."
const MOST_OTHER_WORDS: usize = 4;
// Said around an address without making it a search: "the zuri.io website".
const AROUND: &[&str] = &["the", "website", "site", "page", "homepage", "web", "of", "for", "at", "on"];

/// A website to open: what it's called ("zuri.io") and the link that opens it.
#[derive(Debug, Clone, PartialEq)]
pub struct Site {
    pub address: String,
    pub link: String,
}

/// An address among the words: its host's parts, the path after it, and the words it takes up.
struct At {
    labels: Vec<String>,
    path: String,
    from: usize,
    to: usize,
}

/// The site their words ask to open: an address said as a request ("go to zuri dot io"), or with little else and
/// nothing about them ("Another one, zuri dot io"). "I usually go to example.com" and "my site is example.com" ask
/// nothing.
pub(super) fn visit(said: &str) -> Option<Lookup> {
    let tokens: Vec<&str> = said.split_whitespace().collect();
    let at = find(&tokens)?;
    let asked = text::asked_after(&text::words(said), VISIT, LEADS, &[], usize::MAX).is_some();
    let others: Vec<text::Word> = text::words(&[&tokens[..at.from], &tokens[at.to..]].concat().join(" "))
        .into_iter()
        .filter(|word| !FILLER.contains(&word.lower.as_str()) && !at.labels.contains(&word.lower))
        .collect();
    let alone = others.len() <= MOST_OTHER_WORDS && !others.iter().any(|word| personal(&word.text));
    (asked || alone).then(|| Lookup { query: at.address(), sources: Sources::General })
}

/// The site a lookup's words name, when they're an address and no more: "zuri.io", "the Zuri dot io website". Its name
/// is written the way `spelled` writes a name it was taught, so an address heard as "surrey dot io" opens zuri.io.
pub fn site(query: &str, spelled: &dyn Fn(&str) -> String) -> Option<Site> {
    let tokens: Vec<&str> = query.split_whitespace().collect();
    let mut at = find(&tokens)?;
    let around = |token: &&str| AROUND.contains(&token.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase().as_str());
    if !tokens[..at.from].iter().chain(&tokens[at.to..]).all(around) {
        return None;
    }
    if let Some(name) = at.labels.iter_mut().find(|label| *label != "www") {
        let mut heard = name.clone();
        heard[..1].make_ascii_uppercase();
        let taught = spelled(&heard).to_lowercase();
        if label(&taught) {
            *name = taught;
        }
    }
    Some(Site { address: at.address(), link: format!("https://{}", at.address()) })
}

/// What a site's page says, as a page found on the web: what the site says of itself, then its opening paragraphs. None
/// when the page holds no words to read, as one drawn only by its scripts.
pub fn visited(site: &Site, html: &str) -> Option<WebPage> {
    let about = research::page_description(html).unwrap_or_default();
    let opening = research::article_text(html, WEB_CHARS);
    let excerpt = [about, opening].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" ");
    (!excerpt.is_empty()).then(|| WebPage {
        title: research::page_title(html).unwrap_or_else(|| site.address.clone()),
        site: site.address.clone(),
        day: String::new(),
        excerpt,
        link: site.link.clone(),
    })
}

impl At {
    fn address(&self) -> String {
        format!("{}{}", self.labels.join("."), self.path)
    }
}

/// The first address among the words, as written ("example.org/about") or as said ("example dot org").
fn find(tokens: &[&str]) -> Option<At> {
    (0..tokens.len()).find_map(|from| {
        let said = spoken(&tokens[from..]).map(|(labels, took)| At { labels, path: String::new(), from, to: from + took });
        said.or_else(|| written(tokens[from]).map(|(labels, path)| At { labels, path, from, to: from + 1 }))
    })
}

fn written(token: &str) -> Option<(Vec<String>, String)> {
    let token = token.trim_matches(|c: char| !c.is_alphanumeric());
    let lower = token.to_ascii_lowercase();
    let rest = &token[["https://", "http://"].iter().find(|scheme| lower.starts_with(**scheme)).map_or(0, |scheme| scheme.len())..];
    let (host, path) = rest.find('/').map_or((rest, ""), |at| rest.split_at(at));
    let labels: Vec<String> = host.split('.').map(str::to_lowercase).collect();
    host_of(&labels).then(|| (labels, path.to_string()))
}

/// An address said aloud at the start of the words, and how many words it took: "www dot example dot org" is five.
fn spoken(tokens: &[&str]) -> Option<(Vec<String>, usize)> {
    let mut labels = vec![tokens.first()?.trim_start_matches(|c: char| !c.is_alphanumeric()).to_lowercase()];
    let mut took = 1;
    while tokens.get(took).is_some_and(|dot| dot.eq_ignore_ascii_case("dot")) {
        let Some(next) = tokens.get(took + 1) else { break };
        let bare = next.trim_end_matches(|c: char| !c.is_alphanumeric());
        labels.push(bare.to_lowercase());
        took += 2;
        // A mark after it ends the address: "zuri dot io, please".
        if bare.len() < next.len() {
            break;
        }
    }
    host_of(&labels).then_some((labels, took))
}

/// Whether the parts make a site's name: a name, not a small word ("the dot com boom"), then a known ending.
fn host_of(labels: &[String]) -> bool {
    let named = labels.iter().find(|part| *part != "www").is_some_and(|name| names(name) && name.chars().any(char::is_alphabetic));
    labels.len() >= 2 && labels.iter().all(|part| label(part)) && named && labels.last().is_some_and(|end| ENDINGS.contains(&end.as_str()))
}

fn label(part: &str) -> bool {
    !part.is_empty() && part.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn as_heard(name: &str) -> String {
        name.to_string()
    }

    fn opens(said: &str) -> Option<String> {
        visit(said).map(|lookup| lookup.query)
    }

    #[test]
    fn hears_an_address_said_or_written() {
        assert_eq!(opens("Visit zuri dot io.").as_deref(), Some("zuri.io"));
        assert_eq!(opens("Can you go to www dot example dot org, please?").as_deref(), Some("www.example.org"));
        assert_eq!(opens("Open Example.com/About for me").as_deref(), Some("example.com/About"));
        assert_eq!(opens("Fren, check out https://bbc.co.uk/news.").as_deref(), Some("bbc.co.uk/news"));
        assert_eq!(opens("Look it up. Go to zuri dot io."), Some("zuri.io".into()), "the address, not what was said before");
    }

    #[test]
    fn an_address_with_little_else_asks_for_its_site() {
        // after a lookup found another Zuri, this was searched again, word for word.
        assert_eq!(opens("Another one, another one, surrey, surrey dot io.").as_deref(), Some("surrey.io"));
        assert_eq!(opens("No, zuri.io").as_deref(), Some("zuri.io"));
        assert_eq!(opens("Is socket.io any good?").as_deref(), Some("socket.io"));
    }

    #[test]
    fn leaves_talk_about_a_site_alone() {
        assert_eq!(opens("I usually go to example.com for that, and it takes a week to arrive."), None, "no request");
        assert_eq!(opens("My site is example.com"), None, "about them");
        assert_eq!(opens("Email me at someone@example.com"), None, "an email address");
        assert_eq!(opens("Go to the kitchen."), None);
        assert_eq!(opens("Read up on the dot com boom."), None, "\"the\" names no site");
        assert_eq!(opens("Open main.rs"), None, "a file");
        assert_eq!(opens("Check Node.js"), None);
        assert_eq!(opens("I'm done.So what now?"), None, "a full stop missing its space");
        assert_eq!(opens("It costs 3.50 today"), None);
    }

    #[test]
    fn a_lookup_of_an_address_alone_opens_it() {
        let site = |query: &str| site(query, &as_heard);
        let zuri = Some(Site { address: "zuri.io".into(), link: "https://zuri.io".into() });
        assert_eq!(site("Zuri.io"), zuri);
        assert_eq!(site("the zuri dot io website"), zuri);
        assert_eq!(site("zuri.io pricing plans"), None, "more than the address is a search");
        assert_eq!(site("Zuri"), None);
    }

    #[test]
    fn a_taught_name_is_spelled_right_in_its_address() {
        let taught = |name: &str| if name == "Surrey" { "Zuri".to_string() } else { name.to_string() };
        assert_eq!(site("surrey.io", &taught).map(|site| site.link).as_deref(), Some("https://zuri.io"));
        assert_eq!(site("www.surrey.io", &taught).map(|site| site.address).as_deref(), Some("www.zuri.io"));
        let two_words = |_: &str| "Zuri Pay".to_string();
        assert_eq!(site("surrey.io", &two_words).map(|site| site.address).as_deref(), Some("surrey.io"), "no address holds a space");
    }

    #[test]
    fn reads_what_a_site_says_of_itself() {
        let site = Site { address: "example.org".into(), link: "https://example.org".into() };
        let html = r#"<html><head><title>Example | Home</title><meta name="description" content="Payments for shops."></head>
            <body><p>We move money between shops and their suppliers in a day, with no forms to fill in at all.</p></body></html>"#;
        let page = visited(&site, html).unwrap();
        assert_eq!(page.title, "Example");
        assert_eq!(page.site, "example.org");
        assert_eq!(page.link, "https://example.org");
        assert!(page.excerpt.starts_with("Payments for shops. We move money"), "{}", page.excerpt);
        assert_eq!(visited(&site, "<html><body><div id=\"app\"></div><script>draw()</script></body></html>"), None, "drawn by scripts");
    }
}
