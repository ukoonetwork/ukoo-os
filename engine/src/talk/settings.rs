//! The settings the page's Settings shows and changes, each kept in the memory so it lasts across restarts.

use anyhow::Result;
use ukoo_core::keeping::Keep;
use ukoo_protocol::{KeepFor, Setting, ToClient};

use crate::memory::speech;
use crate::memory::store::Store;

/// The settings as they are now, for the page.
pub(super) fn shown(store: &Store) -> Result<ToClient> {
    // The protocol's own copy of `Keep`, since the protocol crate uses nothing else of Ukoo OS.
    let keep_speech_for = match speech::keeps(store)? {
        Keep::Month => KeepFor::Month,
        Keep::MyVoice => KeepFor::MyVoice,
    };
    Ok(ToClient::Settings { keep_speech: speech::is_on(store)?, keep_speech_for, kept_speech_bytes: speech::kept(store)?.3 })
}

pub(super) fn set(store: &Store, setting: Setting) -> Result<()> {
    match setting {
        Setting::KeepSpeech(on) => speech::switch(store, on),
        Setting::KeepSpeechFor(KeepFor::Month) => speech::keep_for(store, Keep::Month),
        Setting::KeepSpeechFor(KeepFor::MyVoice) => speech::keep_for(store, Keep::MyVoice),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_is_kept_in_the_memory_and_shown_back() {
        let dir = std::env::temp_dir().join(format!("ukoo-settings-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        let store = Store::open(&dir.join("memory.sqlite")).unwrap();
        let fresh = ToClient::Settings { keep_speech: false, keep_speech_for: KeepFor::Month, kept_speech_bytes: 0 };
        assert_eq!(shown(&store).unwrap(), fresh);
        set(&store, Setting::KeepSpeech(true)).unwrap();
        set(&store, Setting::KeepSpeechFor(KeepFor::MyVoice)).unwrap();
        speech::keep(&store, 1, 1, &[0.1; 16_000]).unwrap();
        drop(store);
        let store = Store::open(&dir.join("memory.sqlite")).unwrap();
        let ToClient::Settings { keep_speech, keep_speech_for, kept_speech_bytes } = shown(&store).unwrap() else { unreachable!() };
        assert_eq!((keep_speech, keep_speech_for), (true, KeepFor::MyVoice), "after a restart");
        assert!(kept_speech_bytes > 32_000, "a second of sound");
        speech::forget_all(&store).unwrap();
        assert_eq!(
            shown(&store).unwrap(),
            ToClient::Settings { keep_speech: true, keep_speech_for: KeepFor::MyVoice, kept_speech_bytes: 0 }
        );
        set(&store, Setting::KeepSpeechFor(KeepFor::Month)).unwrap();
        assert_eq!(speech::keeps(&store).unwrap(), Keep::Month, "what upkeep goes by");
        std::fs::remove_dir_all(dir).ok();
    }
}
