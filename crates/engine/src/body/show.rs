//! What Fren puts on the face page: a picture of something, from Wikipedia, or a map of a place, from OpenStreetMap.
//! Looking one up sends what was asked for to Wikipedia or OpenStreetMap; nothing else of the conversation leaves the
//! computer. The camp's map comes from the rover, and the camera's photo from the eyes. A lookup reads a Wikipedia page's
//! opening here too, and asks the web search (`web`) when there is one.

use std::net::IpAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result};
use serde_json::Value;
use ukoo_core::lookup::{Found, Page};
use ukoo_protocol::{Card, Shows};

use crate::body::web::Web;

// Both services ask callers to say who they are.
const USER_AGENT: &str = "Ukoo-OS/0.1 (Fren, a robot)";
// News sites and other pages get what any browser could send, nothing about whose computer asks.
const PLAIN_AGENT: &str = "Mozilla/5.0";
const WIKIPEDIA: &str = "https://en.wikipedia.org";
const NOMINATIM: &str = "https://nominatim.openstreetmap.org";
// The page's map is 512 pixels across: two of OpenStreetMap's tiles.
const MAP_TILES: f64 = 2.0;
// Wikimedia keeps copies of each picture at set widths; 960 fills the card, where an original can run to megabytes.
const WIDTH: &str = "960";
// Anything bigger isn't an article's page.
const MOST_BYTES: u64 = 4_000_000;
// A paragraph or two: about 200 tokens of the Mind's 4,096.
const INTRO_CHARS: &str = "800";

pub struct Lookups {
    http: reqwest::Client,
    pages: reqwest::Client,
    /// Swapped as a key is added or removed in Settings, while work under way holds the lookups.
    web: Mutex<Option<Arc<Web>>>,
    /// What every lookup finds, in evals that replay saved ones.
    canned: Option<Found>,
}

impl Lookups {
    pub fn new() -> Result<Self> {
        let http = reqwest::Client::builder().user_agent(USER_AGENT).timeout(Duration::from_secs(6)).build()?;
        let stays_out = reqwest::redirect::Policy::custom(|attempt| match attempt.previous().len() {
            10.. => attempt.error("too many redirects"),
            _ if public(attempt.url()) => attempt.follow(),
            _ => attempt.stop(),
        });
        let pages = reqwest::Client::builder().user_agent(PLAIN_AGENT).timeout(Duration::from_secs(6)).redirect(stays_out).build()?;
        Ok(Self { http, pages, web: Mutex::default(), canned: None })
    }

    /// The same, asking the web as well when there's a web search.
    pub fn with_web(self, web: Option<Web>) -> Self {
        self.set_web(web);
        self
    }

    /// The web search, when this Mac has one.
    pub fn web(&self) -> Option<Arc<Web>> {
        self.web.lock().unwrap().clone()
    }

    pub fn set_web(&self, web: Option<Web>) {
        *self.web.lock().unwrap() = web.map(Arc::new);
    }

    /// Lookups that fail at once, so whole turns that look something up run in tests with no network.
    #[cfg(test)]
    pub fn unreachable() -> Result<Self> {
        // Nothing listens on port 9, as with the scripted Mind's client.
        let client = || -> Result<reqwest::Client> {
            Ok(reqwest::Client::builder().proxy(reqwest::Proxy::all("http://127.0.0.1:9")?).timeout(Duration::from_secs(1)).build()?)
        };
        Ok(Self { http: client()?, pages: client()?, web: Mutex::default(), canned: None })
    }

    /// Lookups that all find `found`, so evals replay a saved lookup with no network.
    #[cfg(test)]
    pub fn canned(found: Found) -> Result<Self> {
        Ok(Self { canned: Some(found), ..Self::unreachable()? })
    }

    /// What every lookup finds, when these replay a saved one.
    pub fn canned_find(&self) -> Option<&Found> {
        self.canned.as_ref()
    }

    /// A web page's HTML, for its words: research mode's stories and pages read aloud, through the pages client. Anything
    /// else, bigger than an article's page, or on this computer or the local network, is refused.
    pub async fn page(&self, link: &str) -> Result<String> {
        let link = reqwest::Url::parse(link).ok().filter(public).context("it isn't a page on the internet")?;
        let page = self.pages.get(link).send().await?.error_for_status()?;
        let html =
            page.headers().get(reqwest::header::CONTENT_TYPE).and_then(|kind| kind.to_str().ok()).is_some_and(|kind| kind.contains("html"));
        anyhow::ensure!(html, "it isn't a web page");
        anyhow::ensure!(page.content_length().is_none_or(|bytes| bytes <= MOST_BYTES), "it's too big to be an article");
        Ok(page.text().await?)
    }

    async fn get(&self, url: &str, query: &[(&str, &str)]) -> Result<Value> {
        Ok(self.http.get(url).query(query).send().await?.error_for_status()?.json().await?)
    }

    /// The opening of the Wikipedia page that best matches `query`, found and read in one request, since Wikipedia
    /// limits how often a caller that gives no contact may ask. None when no page matches.
    pub async fn intro(&self, query: &str) -> Result<Option<Page>> {
        Ok(intro(&self.openings(query, INTRO_CHARS).await?))
    }

    /// The openings of the Wikipedia pages that best match `query`, best first, up to `chars` characters each: what a
    /// report is written from on a Mac with no web search.
    pub async fn intros(&self, query: &str, chars: usize) -> Result<Vec<Page>> {
        Ok(intros(&self.openings(query, &chars.to_string()).await?))
    }

    /// Wikipedia's top three pages for `query`, each with its opening up to `chars` characters, in one request.
    async fn openings(&self, query: &str, chars: &str) -> Result<Value> {
        self.get(
            &format!("{WIKIPEDIA}/w/api.php"),
            &[
                ("action", "query"),
                ("format", "json"),
                ("formatversion", "2"),
                ("generator", "search"),
                ("gsrsearch", query),
                ("gsrlimit", "3"),
                ("prop", "extracts|info|pageprops"),
                ("inprop", "url"),
                ("ppprop", "disambiguation"),
                ("exintro", "1"),
                ("explaintext", "1"),
                ("exchars", chars),
            ],
        )
        .await
    }

    /// The main picture of the Wikipedia page that best matches `query`, as a card for the face page. A drawing (the
    /// Eiffel Tower's page leads with its logo) gives way to the page's first photo.
    pub async fn picture(&self, query: &str) -> Result<Card> {
        self.lead(query, false).await
    }

    /// The same, keeping a drawing: asked to sketch a molecule or an atom, its page's diagram is what's wanted.
    pub async fn diagram(&self, query: &str) -> Result<Card> {
        self.lead(query, true).await
    }

    async fn lead(&self, query: &str, drawings: bool) -> Result<Card> {
        let found = self.get(&format!("{WIKIPEDIA}/w/rest.php/v1/search/page"), &[("q", query), ("limit", "1")]).await?;
        let key = found["pages"][0]["key"].as_str().context("no page")?;
        let page = self.get(page_url("summary", key)?.as_str(), &[]).await?;
        let image = match lead_image(&page, drawings) {
            Some(image) => image,
            None => first_photo(&self.get(page_url("media-list", key)?.as_str(), &[]).await?).context("its page has no photo")?,
        };
        Ok(picture_card(&page, &image))
    }

    /// Where `query` is, as a map card for the face page.
    pub async fn place(&self, query: &str) -> Result<Card> {
        let found = self.get(&format!("{NOMINATIM}/search"), &[("q", query), ("format", "jsonv2"), ("limit", "1")]).await?;
        map_card(&found[0]).context("no such place")
    }
}

/// The best page a search found that isn't a list of pages sharing a name ("Bees Make Honey" is a band and a film), with
/// its opening: none when it found none, or the page opens with nothing to read.
/// Every page found but a disambiguation, best first, with its opening.
fn intros(found: &Value) -> Vec<Page> {
    let mut pages: Vec<&Value> =
        found["query"]["pages"].as_array().into_iter().flatten().filter(|page| page["pageprops"].get("disambiguation").is_none()).collect();
    pages.sort_by_key(|page| page["index"].as_u64().unwrap_or(u64::MAX));
    pages
        .into_iter()
        .filter_map(|page| {
            let intro = page["extract"].as_str()?.trim();
            (!intro.is_empty()).then(|| Page { title: text(&page["title"]), intro: intro.to_string(), link: text(&page["fullurl"]) })
        })
        .collect()
}

fn intro(found: &Value) -> Option<Page> {
    let page = found["query"]["pages"]
        .as_array()?
        .iter()
        .filter(|page| page["pageprops"].get("disambiguation").is_none())
        .min_by_key(|page| page["index"].as_u64().unwrap_or(u64::MAX))?;
    let intro = page["extract"].as_str()?.trim();
    (!intro.is_empty()).then(|| Page { title: text(&page["title"]), intro: intro.to_string(), link: text(&page["fullurl"]) })
}

/// Wikipedia's address for one of a page's `parts`, its name escaped: "AC/DC" and "What?" are page names too.
fn page_url(part: &str, key: &str) -> Result<reqwest::Url> {
    let mut url = reqwest::Url::parse(WIKIPEDIA)?;
    url.path_segments_mut().ok().context("Wikipedia's address takes no path")?.extend(["api", "rest_v1", "page", part, key]);
    Ok(url)
}

/// Whether a link goes out to the internet rather than to this computer or the local network: a search result's links are
/// written by strangers. A public name that resolves to a local address isn't caught here.
pub(crate) fn public(url: &reqwest::Url) -> bool {
    let local = |ip: IpAddr| match ip {
        IpAddr::V4(ip) => {
            let [a, b, ..] = ip.octets();
            // 100.64.0.0/10 is shared space: carrier networks and Tailscale.
            ip.is_loopback()
                || ip.is_private()
                || ip.is_link_local()
                || ip.is_unspecified()
                || ip.is_broadcast()
                || (a == 100 && b & 0xc0 == 64)
        }
        IpAddr::V6(ip) => ip.is_loopback() || ip.is_unspecified() || ip.is_unique_local() || ip.is_unicast_link_local(),
    };
    let Some(host) = url.host_str().filter(|_| matches!(url.scheme(), "http" | "https")) else {
        return false;
    };
    match host.trim_start_matches('[').trim_end_matches(']').parse::<IpAddr>() {
        Ok(ip) => !local(ip.to_canonical()),
        Err(_) => {
            let name = host.trim_end_matches('.').to_ascii_lowercase();
            !(name == "localhost" || [".localhost", ".local", ".internal", ".lan", ".home.arpa"].iter().any(|end| name.ends_with(end)))
        }
    }
}

/// The page's own picture, WIDTH wide when the original is wider, unless it's a drawing and `drawings` aren't wanted. A
/// drawing comes as Wikimedia's PNG of it, which any page can show.
fn lead_image(page: &Value, drawings: bool) -> Option<String> {
    let original = page["originalimage"]["source"].as_str()?;
    let thumbnail = page["thumbnail"]["source"].as_str();
    if original.contains(".svg") {
        return drawings.then(|| thumbnail.and_then(at_width).or_else(|| thumbnail.map(str::to_string))).flatten();
    }
    let wide = page["originalimage"]["width"].as_u64().is_some_and(|width| width > 960);
    match thumbnail {
        Some(thumbnail) if wide => at_width(thumbnail),
        _ => Some(original.to_string()),
    }
}

/// Why a lookup failed, for the log: never its address, which holds what was asked for.
pub(crate) fn why_failed(e: &anyhow::Error) -> String {
    match e.downcast_ref::<reqwest::Error>() {
        Some(e) if e.is_timeout() => "it timed out".to_string(),
        Some(e) if e.is_connect() => "it couldn't connect".to_string(),
        Some(e) => match e.status() {
            Some(status) => format!("it answered {status}"),
            None if e.is_decode() => "its answer wasn't readable".to_string(),
            None => "the request failed".to_string(),
        },
        None => e.to_string(),
    }
}

/// The first photo among a page's pictures, at the largest size listed.
fn first_photo(media: &Value) -> Option<String> {
    let photo = media["items"].as_array()?.iter().find(|item| {
        item["type"] == "image"
            && item["showInGallery"] == true
            && !item["title"].as_str().unwrap_or(".svg").to_lowercase().ends_with(".svg")
    })?;
    let src = photo["srcset"].as_array()?.last()?["src"].as_str()?;
    Some(if src.starts_with("//") { format!("https:{src}") } else { src.to_string() })
}

/// A Wikimedia thumbnail's address at WIDTH: its last part starts with the width ("330px-Lion.jpg").
fn at_width(thumbnail: &str) -> Option<String> {
    let (path, file) = thumbnail.rsplit_once('/')?;
    let (pixels, rest) = file.split_once("px-")?;
    pixels.parse::<u32>().ok()?;
    Some(format!("{path}/{WIDTH}px-{rest}"))
}

fn picture_card(page: &Value, image: &str) -> Card {
    Card {
        shows: Shows::Image { src: image.to_string() },
        title: text(&page["title"]),
        caption: text(&page["description"]),
        source: Some("Wikipedia".to_string()),
        link: page["content_urls"]["desktop"]["page"].as_str().map(str::to_string),
    }
}

fn map_card(place: &Value) -> Option<Card> {
    let lat: f64 = place["lat"].as_str()?.parse().ok()?;
    let lon: f64 = place["lon"].as_str()?.parse().ok()?;
    let bounds: Vec<f64> = place["boundingbox"].as_array()?.iter().filter_map(|b| b.as_str()?.parse().ok()).collect();
    Some(Card {
        shows: Shows::Map { lat, lon, zoom: zoom_for(&bounds, lat) },
        title: text(&place["name"]),
        caption: text(&place["display_name"]),
        source: Some("© OpenStreetMap contributors".to_string()),
        link: None,
    })
}

fn text(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_string()
}

/// The closest zoom whose map still holds the place's bounds, [south, north, west, east], from a city to a country.
fn zoom_for(bounds: &[f64], lat: f64) -> u8 {
    let [south, north, west, east] = bounds[..] else { return 10 };
    // A tile spans 360 / 2^zoom degrees of longitude, and fewer of latitude away from the equator.
    let span = (east - west).max((north - south) / lat.to_radians().cos().max(0.1)).max(1e-4);
    (MAP_TILES * 360.0 / span).log2().floor().clamp(2.0, 17.0) as u8
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reads_a_page_s_opening() {
        let found = json!({
            "batchcomplete": true,
            "query": { "pages": [
                { "index": 3, "title": "Recycling", "extract": "Recycling is…", "fullurl": "https://en.wikipedia.org/wiki/Recycling" },
                {
                    "index": 2,
                    "title": "Battery recycling",
                    "extract": " Battery recycling is a recycling activity... ",
                    "fullurl": "https://en.wikipedia.org/wiki/Battery_recycling"
                },
                { "index": 1, "title": "Batteries (disambiguation)", "extract": "Batteries may refer to:", "pageprops": { "disambiguation": "" } }
            ]}
        });
        assert_eq!(
            intro(&found),
            Some(Page {
                title: "Battery recycling".into(),
                intro: "Battery recycling is a recycling activity...".into(),
                link: "https://en.wikipedia.org/wiki/Battery_recycling".into()
            })
        );
        assert_eq!(intro(&json!({ "batchcomplete": true })), None, "no page matched");
        assert_eq!(intro(&json!({ "query": { "pages": [{ "title": "Empty", "extract": "" }] } })), None);
        let titles: Vec<String> = intros(&found).into_iter().map(|page| page.title).collect();
        assert_eq!(titles, ["Battery recycling", "Recycling"], "a report's pages: best first, no disambiguation");
        assert!(intros(&json!({ "batchcomplete": true })).is_empty());
    }

    #[test]
    fn escapes_page_names() {
        assert_eq!(page_url("summary", "AC/DC").unwrap().as_str(), "https://en.wikipedia.org/api/rest_v1/page/summary/AC%2FDC");
        assert_eq!(page_url("media-list", "What?").unwrap().as_str(), "https://en.wikipedia.org/api/rest_v1/page/media-list/What%3F");
    }

    #[test]
    fn follows_links_out_to_the_internet_only() {
        let public = |link: &str| public(&reqwest::Url::parse(link).unwrap());
        assert!(public("https://www.bbc.co.uk/news/articles/c1"));
        assert!(public("http://93.184.216.34/page"));
        for local in [
            "http://localhost:7700/",
            "http://127.0.0.1/",
            "http://2130706433/",
            "http://192.168.1.1/admin",
            "http://10.0.0.5/",
            "http://169.254.169.254/latest",
            "http://100.100.100.100/",
            "http://[::1]:7700/",
            "http://[::ffff:127.0.0.1]/",
            "http://[fd00::1]/",
            "http://printer.local/",
            "file:///etc/passwd",
        ] {
            assert!(!public(local), "{local}");
        }
    }

    #[test]
    fn fits_the_map_to_the_place() {
        assert_eq!(zoom_for(&[-1.444, -1.163, 36.65, 37.105], -1.29), 10, "Nairobi");
        assert_eq!(zoom_for(&[-4.9, 5.03, 33.9, 41.9], 0.0), 6, "Kenya");
        assert_eq!(zoom_for(&[51.28, 51.69, -0.51, 0.33], 51.5), 9, "London, far from the equator");
        assert_eq!(zoom_for(&[], 0.0), 10);
    }

    #[test]
    fn reads_the_lookups() {
        let page = json!({
            "title": "Lion", "description": "Large cat of the genus Panthera",
            "originalimage": { "source": "https://upload.wikimedia.org/a/a6/Lion.jpg", "width": 5168 },
            "thumbnail": { "source": "https://thumb.wikimedia.org/thumb/a/a6/Lion.jpg/330px-Lion.jpg?utm_source=api" },
            "content_urls": { "desktop": { "page": "https://en.wikipedia.org/wiki/Lion" } },
        });
        let image = lead_image(&page, false).unwrap();
        assert_eq!(image, "https://thumb.wikimedia.org/thumb/a/a6/Lion.jpg/960px-Lion.jpg?utm_source=api", "not the 5168-pixel original");
        let card = picture_card(&page, &image);
        assert_eq!((card.shows, card.title.as_str()), (Shows::Image { src: image }, "Lion"));
        let small = json!({ "originalimage": { "source": "https://upload.wikimedia.org/z.jpg", "width": 800 } });
        assert_eq!(lead_image(&small, false).as_deref(), Some("https://upload.wikimedia.org/z.jpg"));
        let logo = json!({ "originalimage": { "source": "https://upload.wikimedia.org/Eiffel_Tower_logo.svg" } });
        assert!(lead_image(&logo, false).is_none() && lead_image(&json!({ "title": "Nothing" }), true).is_none());
        let water = json!({
            "originalimage": { "source": "https://thumb.wikimedia.org/b/b7/H2O_2D_labelled.svg/960px-H2O_2D_labelled.svg.png" },
            "thumbnail": { "source": "https://thumb.wikimedia.org/b/b7/H2O_2D_labelled.svg/330px-H2O_2D_labelled.svg.png" },
        });
        assert!(lead_image(&water, false).is_none(), "a picture wants a photo");
        assert_eq!(
            lead_image(&water, true).as_deref(),
            Some("https://thumb.wikimedia.org/b/b7/H2O_2D_labelled.svg/960px-H2O_2D_labelled.svg.png"),
            "a drawing comes as its PNG"
        );
        let media = json!({ "items": [
            { "type": "image", "showInGallery": true, "title": "File:Eiffel_Tower_logo.svg", "srcset": [{ "src": "//thumb.wikimedia.org/logo.png" }] },
            { "type": "image", "showInGallery": true, "title": "File:Tour_Eiffel.jpg", "srcset": [{ "src": "//thumb.wikimedia.org/500px-Tour.jpg" }, { "src": "//thumb.wikimedia.org/1000px-Tour.jpg" }] },
        ] });
        assert_eq!(first_photo(&media).as_deref(), Some("https://thumb.wikimedia.org/1000px-Tour.jpg"));
        let place = json!({ "lat": "-1.2864", "lon": "36.8172", "name": "Nairobi", "display_name": "Nairobi, Kenya",
                            "boundingbox": ["-1.444", "-1.163", "36.65", "37.105"] });
        let card = map_card(&place).unwrap();
        assert_eq!(card.shows, Shows::Map { lat: -1.2864, lon: 36.8172, zoom: 10 });
        assert!(map_card(&Value::Null).is_none());
    }

    /// cargo test --release -- --ignored looks_things_up --nocapture: real lookups, over the internet.
    #[tokio::test]
    #[ignore]
    async fn looks_things_up() {
        let lookups = Lookups::new().unwrap();
        for query in ["lion", "Eiffel Tower", "a zebra"] {
            let card = lookups.picture(query).await;
            println!("picture of {query}: {:?}", card.map(|card| (card.title, card.shows)));
        }
        for query in ["Nairobi", "Mombasa", "Kenya", "Atlantis"] {
            let card = lookups.place(query).await;
            println!("map of {query}: {:?}", card.map(|card| (card.caption, card.shows)));
        }
    }
}
