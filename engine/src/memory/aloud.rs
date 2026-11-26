//! Reading aloud's place in memory, and its pages: the latest unfinished reading is kept among the settings (its link,
//! title and place, never its words), and its page is fetched again to go on with it.

use anyhow::Result;

use crate::body::show::Lookups;
use crate::memory::store::Store;
use crate::talk::aloud::{self, Reader, SAVED, Saved, Source, Unread};

/// The unfinished reading memory keeps, if there is one.
pub fn saved(store: &Store) -> Result<Option<Saved>> {
    Ok(store.setting(SAVED)?.and_then(|kept| serde_json::from_str(&kept).ok()))
}

pub fn keep(store: &Store, saved: &Saved) -> Result<()> {
    store.set_setting(SAVED, &serde_json::to_string(saved)?)
}

/// Finished, or stopped for good: there's nothing to go on with.
pub fn forget(store: &Store) -> Result<()> {
    store.remove_setting(SAVED)
}

/// The page to read, ready at its place: a link they gave, the page of the story just told (`told`), or the reading
/// memory keeps, found again in its page as it reads now.
pub async fn fetch(store: &Store, lookups: &Lookups, told: Option<&str>, source: Source) -> Result<Reader, Unread> {
    let (link, kept) = match source {
        Source::Link(link) => (link, None),
        Source::Told => (told.ok_or(Unread::Nothing)?.to_string(), None),
        Source::Saved => {
            let kept = saved(store).ok().flatten().ok_or(Unread::Nothing)?;
            (kept.link.clone(), Some(kept))
        }
        // A Library page is the Library's to fetch (talk::library).
        Source::Book(_) | Source::Here(_) => return Err(Unread::Nothing),
    };
    let html = lookups.page(&link).await.map_err(|_| Unread::Failed(aloud::COULDNT_OPEN))?;
    let text = aloud::text_of(&link, &html).map_err(Unread::Failed)?;
    Ok(match kept.map(|kept| kept.place_in(&text)) {
        None => Reader::new(text, 0, None),
        Some(Some(place)) => Reader::new(text, place, None),
        Some(None) => Reader::new(text, 0, Some(aloud::CHANGED)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::memory::store::MemoryId;

    #[test]
    fn forgetting_any_conversation_forgets_the_paused_reading() {
        let store = Store::in_memory().unwrap();
        let (first, second) = (store.start_conversation(100).unwrap(), store.start_conversation(200).unwrap());
        let reading = Saved {
            link: "https://example.com/grid".into(),
            title: "The grid".into(),
            place: 2,
            anchor: "the grid built for coal".into(),
            at: 250,
            offered: false,
        };
        keep(&store, &reading).unwrap();
        assert_eq!(store.forget(MemoryId::Conversation(second + 1)).unwrap(), None);
        assert_eq!(saved(&store).unwrap(), Some(reading), "nothing was forgotten");
        store.forget(MemoryId::Conversation(first)).unwrap();
        assert_eq!(saved(&store).unwrap(), None, "kept during the second, gone with the first");
    }
}
