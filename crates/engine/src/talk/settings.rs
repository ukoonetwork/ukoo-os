//! The settings the page's Settings shows and changes, each kept in the memory so it lasts across restarts, and the words
//! Fren was taught, which it lists.

use anyhow::Result;
use ukoo_core::keeping::Keep;
use ukoo_protocol::{KeepFor, Setting, TaughtWord, ToClient, WebSearch};

use crate::audio::mouth::Mouth;
use crate::body::eyes;
use crate::body::show::Lookups;
use crate::memory::speech;
use crate::memory::store::Store;
use crate::memory::words as taught_words;
use crate::talk::library;
use crate::talk::lookup;
use crate::talk::people;
use crate::talk::sarcasm;
use crate::talk::screen::Screen;

/// The settings as they are now, for the page.
pub(super) fn shown(store: &Store, lookups: &Lookups) -> Result<ToClient> {
    // The protocol's own copy of `Keep`, since the protocol crate uses nothing else of Ukoo OS.
    let keep_speech_for = match speech::keeps(store)? {
        Keep::Month => KeepFor::Month,
        Keep::MyVoice => KeepFor::MyVoice,
    };
    Ok(ToClient::Settings {
        keep_speech: speech::is_on(store)?,
        keep_speech_for,
        kept_speech_bytes: speech::kept(store)?.3,
        voice_guard: store.setting(people::GUARD)?.as_deref() != Some("off"),
        only_me: people::only_me(store)?,
        look_up_unasked: lookup::unasked(store)?,
        sight: eyes::is_on(store)?,
        teach_turns_pages: library::turns_pages(store)?,
        sarcasm: sarcasm::is_on(store, jiff::Timestamp::now().as_second())?,
        web_search: lookups.web().map_or(WebSearch::None, |web| web.first()),
    })
}

/// The words Fren was taught, newest first, for Settings' list.
pub(super) fn words(store: &Store) -> Result<ToClient> {
    let mut taught = taught_words::taught(store)?;
    taught.sort_by_key(|known| std::cmp::Reverse(known.at));
    Ok(ToClient::Words {
        words: taught.into_iter().map(|known| TaughtWord { word: known.word, heard: known.heard, said: known.said }).collect(),
    })
}

/// After a word is learned or forgotten: the voice says the words as taught, and an open list shows the change.
pub(super) fn words_changed(store: &Store, mouth: Option<&Mouth>, screen: &Screen) -> Result<()> {
    if let Some(mouth) = mouth {
        mouth.say_as(taught_words::said(store)?);
    }
    screen.to_page(words(store)?);
    Ok(())
}

pub(super) fn set(store: &Store, setting: Setting) -> Result<()> {
    match setting {
        Setting::KeepSpeech(on) => speech::switch(store, on),
        Setting::KeepSpeechFor(KeepFor::Month) => speech::keep_for(store, Keep::Month),
        Setting::KeepSpeechFor(KeepFor::MyVoice) => speech::keep_for(store, Keep::MyVoice),
        Setting::VoiceGuard(on) => store.set_setting(people::GUARD, if on { "on" } else { "off" }),
        Setting::OnlyMe(on) => store.set_setting(people::ONLY_ME, if on { "on" } else { "off" }),
        Setting::LookUpUnasked(on) => store.set_setting(lookup::UNASKED, if on { "on" } else { "off" }),
        Setting::Sight(on) => eyes::switch(store, on),
        Setting::TeachTurnsPages(on) => store.set_setting(library::TURNS_PAGES, if on { "on" } else { "off" }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::body::web::Web;

    #[test]
    fn a_change_is_kept_in_the_memory_and_shown_back() {
        let dir = std::env::temp_dir().join(format!("ukoo-settings-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        let store = Store::open(&dir.join("memory.sqlite")).unwrap();
        let lookups = Lookups::unreachable().unwrap();
        let fresh = ToClient::Settings {
            keep_speech: false,
            keep_speech_for: KeepFor::Month,
            kept_speech_bytes: 0,
            voice_guard: true,
            only_me: false,
            look_up_unasked: false,
            sight: false,
            teach_turns_pages: false,
            sarcasm: false,
            web_search: WebSearch::None,
        };
        assert_eq!(shown(&store, &lookups).unwrap(), fresh);
        set(&store, Setting::KeepSpeech(true)).unwrap();
        set(&store, Setting::KeepSpeechFor(KeepFor::MyVoice)).unwrap();
        speech::keep(&store, 1, 1, &[0.1; 16_000]).unwrap();
        drop(store);
        let store = Store::open(&dir.join("memory.sqlite")).unwrap();
        let ToClient::Settings { keep_speech, keep_speech_for, kept_speech_bytes, .. } = shown(&store, &lookups).unwrap() else {
            unreachable!()
        };
        assert_eq!((keep_speech, keep_speech_for), (true, KeepFor::MyVoice), "after a restart");
        assert!(kept_speech_bytes > 32_000, "a second of sound");
        speech::forget_all(&store).unwrap();
        set(&store, Setting::VoiceGuard(false)).unwrap();
        set(&store, Setting::LookUpUnasked(true)).unwrap();
        set(&store, Setting::OnlyMe(true)).unwrap();
        set(&store, Setting::TeachTurnsPages(true)).unwrap();
        assert_eq!(
            shown(&store, &lookups).unwrap(),
            ToClient::Settings {
                keep_speech: true,
                keep_speech_for: KeepFor::MyVoice,
                kept_speech_bytes: 0,
                voice_guard: false,
                only_me: true,
                look_up_unasked: true,
                sight: false,
                teach_turns_pages: true,
                sarcasm: false,
                web_search: WebSearch::None,
            }
        );
        set(&store, Setting::KeepSpeechFor(KeepFor::Month)).unwrap();
        assert_eq!(speech::keeps(&store).unwrap(), Keep::Month, "what upkeep goes by");
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn a_web_search_added_or_removed_shows_at_once() {
        let (store, lookups) = (Store::in_memory().unwrap(), Lookups::unreachable().unwrap());
        let search = || match shown(&store, &lookups).unwrap() {
            ToClient::Settings { web_search, .. } => web_search,
            _ => unreachable!(),
        };
        assert_eq!(search(), WebSearch::None);
        lookups.set_web(Some(Web::unreachable().unwrap()));
        let held = lookups.web();
        assert_eq!(search(), WebSearch::Exa);
        lookups.set_web(None);
        assert_eq!(search(), WebSearch::None);
        assert!(held.is_some(), "a search under way keeps the one it began with");
    }

    #[test]
    fn the_taught_words_are_listed_newest_first() {
        use ukoo_core::words::How;
        let store = Store::in_memory().unwrap();
        assert_eq!(words(&store).unwrap(), ToClient::Words { words: Vec::new() });
        taught_words::learn(&store, "Zuri", How::Spelled, Some("Surrey".into()), 1, &|_| true).unwrap();
        taught_words::learn(&store, "Imani", How::Typed, None, 2, &|_| true).unwrap();
        taught_words::learn_said(&store, "Zuri", "zoo-ree", 3).unwrap();
        let listed = vec![
            TaughtWord { word: "Zuri".into(), heard: vec!["Surrey".into()], said: Some("zoo-ree".into()) },
            TaughtWord { word: "Imani".into(), heard: Vec::new(), said: None },
        ];
        assert_eq!(words(&store).unwrap(), ToClient::Words { words: listed });
    }
}
