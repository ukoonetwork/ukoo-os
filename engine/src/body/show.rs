//! What Fren puts on the face page: a picture of something, from Wikipedia, or a map of a place, from OpenStreetMap.
//! Looking one up sends what was asked for to Wikipedia or OpenStreetMap; nothing else of the conversation leaves the
//! computer. The camp's map comes from the rover, and the camera's photo from the eyes.

use std::time::Duration;

use anyhow::{Context, Result};
use serde_json::Value;
use ukoo_protocol::{Card, Shows};

// Both services ask callers to say who they are.
const USER_AGENT: &str = "Ukoo-OS/0.1 (Fren, a robot; https://github.com/ukoonetwork/ukoo-os)";
const WIKIPEDIA: &str = "https://en.wikipedia.org";
const NOMINATIM: &str = "https://nominatim.openstreetmap.org";
// The page's map is 512 pixels across: two of OpenStreetMap's tiles.
const MAP_TILES: f64 = 2.0;
// Wikimedia keeps copies of each picture at set widths; 960 fills the card, where an original can run to megabytes.
const WIDTH: &str = "960";

pub struct Lookups {
    http: reqwest::Client,
}

impl Lookups {
    pub fn new() -> Result<Self> {
        let http = reqwest::Client::builder().user_agent(USER_AGENT).timeout(Duration::from_secs(6)).build()?;
        Ok(Self { http })
    }

    /// The same client for research mode's reading, so both say who they are the same way.
    pub(crate) fn client(&self) -> &reqwest::Client {
        &self.http
    }

    async fn get(&self, url: &str, query: &[(&str, &str)]) -> Result<Value> {
        Ok(self.http.get(url).query(query).send().await?.error_for_status()?.json().await?)
    }

    /// The main picture of the Wikipedia page that best matches `query`, as a card for the face page. A drawing (the
    /// Eiffel Tower's page leads with its logo) gives way to the page's first photo.
    pub async fn picture(&self, query: &str) -> Result<Card> {
        let found = self.get(&format!("{WIKIPEDIA}/w/rest.php/v1/search/page"), &[("q", query), ("limit", "1")]).await?;
        let key = found["pages"][0]["key"].as_str().context("no page")?;
        let page = self.get(&format!("{WIKIPEDIA}/api/rest_v1/page/summary/{key}"), &[]).await?;
        let image = match lead_image(&page) {
            Some(image) => image,
            None => first_photo(&self.get(&format!("{WIKIPEDIA}/api/rest_v1/page/media-list/{key}"), &[]).await?)
                .context("its page has no photo")?,
        };
        Ok(picture_card(&page, &image))
    }

    /// Where `query` is, as a map card for the face page.
    pub async fn place(&self, query: &str) -> Result<Card> {
        let found = self.get(&format!("{NOMINATIM}/search"), &[("q", query), ("format", "jsonv2"), ("limit", "1")]).await?;
        map_card(&found[0]).context("no such place")
    }
}

/// The page's own picture, WIDTH wide when the original is wider, unless it's a drawing.
fn lead_image(page: &Value) -> Option<String> {
    let original = page["originalimage"]["source"].as_str()?;
    if original.contains(".svg") {
        return None;
    }
    let wide = page["originalimage"]["width"].as_u64().is_some_and(|width| width > 960);
    match page["thumbnail"]["source"].as_str() {
        Some(thumbnail) if wide => at_width(thumbnail),
        _ => Some(original.to_string()),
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
        let image = lead_image(&page).unwrap();
        assert_eq!(image, "https://thumb.wikimedia.org/thumb/a/a6/Lion.jpg/960px-Lion.jpg?utm_source=api", "not the 5168-pixel original");
        let card = picture_card(&page, &image);
        assert_eq!((card.shows, card.title.as_str()), (Shows::Image { src: image }, "Lion"));
        let small = json!({ "originalimage": { "source": "https://upload.wikimedia.org/z.jpg", "width": 800 } });
        assert_eq!(lead_image(&small).as_deref(), Some("https://upload.wikimedia.org/z.jpg"));
        let logo = json!({ "originalimage": { "source": "https://upload.wikimedia.org/Eiffel_Tower_logo.svg" } });
        assert!(lead_image(&logo).is_none() && lead_image(&json!({ "title": "Nothing" })).is_none());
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
