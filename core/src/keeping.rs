//! How long Fren keeps the sound of what's said to it. A conversation's sound goes a month after it started, unless
//! the owner's voice is learned from it, and past a size cap the oldest goes first. Its words stay either way. Asked to
//! keep the owner's voice, a month-old conversation is sorted instead: the owner's lines stay and the rest go.

use std::collections::HashSet;

/// Days a conversation's sound is kept. The setup question says "for a month" (engine/src/talk/onboarding.rs).
pub const KEEP_DAYS: i64 = 30;
/// Past this, the oldest conversations' sound goes first: about 17 hours of speech.
pub const SIZE_CAP: u64 = 2 << 30;
const DAY: i64 = 24 * 60 * 60;

/// What happens to a conversation's sound a month after it started.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Keep {
    /// All of it goes.
    #[default]
    Month,
    /// The owner's lines stay, to learn their voice from; everyone else's go.
    MyVoice,
}

impl Keep {
    /// As the memory's setting holds it; anything else is a month, as before the choice existed.
    pub fn from_setting(value: Option<&str>) -> Keep {
        if value == Some("my_voice") { Keep::MyVoice } else { Keep::Month }
    }

    pub fn as_setting(self) -> &'static str {
        match self {
            Keep::Month => "month",
            Keep::MyVoice => "my_voice",
        }
    }
}

/// One conversation's kept sound.
pub struct Sound {
    pub conversation: i64,
    /// When the conversation started, in Unix seconds; none when the memory doesn't hold it.
    pub started_at: Option<i64>,
    pub bytes: u64,
    /// Already sorted: only the owner's lines are left.
    pub sorted: bool,
}

fn month_old(sound: &Sound, now: i64) -> bool {
    // A conversation the memory doesn't hold may be newer than it: a live eval's copy of the memory shares its folder.
    sound.started_at.is_some_and(|at| now - at > KEEP_DAYS * DAY)
}

/// The conversations whose sound goes, from `kept` oldest first: those that started more than `KEEP_DAYS` before
/// `now`, unless `voice` holds them or `keep` is the owner's voice, then, if what's left is over `cap`, its oldest until
/// a tenth of the cap is free.
pub fn to_forget(kept: &[Sound], voice: &HashSet<i64>, keep: Keep, now: i64, cap: u64) -> Vec<i64> {
    let old = |sound: &Sound| keep == Keep::Month && !voice.contains(&sound.conversation) && month_old(sound, now);
    let mut left: u64 = kept.iter().filter(|sound| !old(sound)).map(|sound| sound.bytes).sum();
    let over = left > cap;
    let mut gone = Vec::new();
    for sound in kept {
        if old(sound) {
            gone.push(sound.conversation);
        } else if over && left > cap / 10 * 9 {
            left -= sound.bytes;
            gone.push(sound.conversation);
        }
    }
    gone
}

/// The conversations to sort when the owner's voice is kept, oldest first: those a month old not sorted yet. The ones
/// the owner's voice is learned from are sorted too, since a guest's lines are in them all the same.
pub fn to_sort(kept: &[Sound], keep: Keep, now: i64) -> Vec<i64> {
    let due = |sound: &&Sound| keep == Keep::MyVoice && !sound.sorted && month_old(sound, now);
    kept.iter().filter(due).map(|sound| sound.conversation).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_800_000_000;

    fn sound(conversation: i64, days_old: Option<i64>, bytes: u64) -> Sound {
        Sound { conversation, started_at: days_old.map(|days| NOW - days * DAY), bytes, sorted: false }
    }

    #[test]
    fn sound_goes_a_month_after_its_conversation_unless_the_voice_is_learned_from_it() {
        let kept = [sound(1, Some(45), 10), sound(2, Some(31), 10), sound(3, Some(29), 10), sound(4, Some(0), 10)];
        assert_eq!(to_forget(&kept, &HashSet::new(), Keep::Month, NOW, SIZE_CAP), [1, 2]);
        assert_eq!(to_forget(&kept, &HashSet::from([1]), Keep::Month, NOW, SIZE_CAP), [2], "the owner's voice is learned from 1");
    }

    #[test]
    fn sound_of_a_conversation_the_memory_doesnt_hold_stays() {
        let kept = [sound(1, None, 10), sound(2, Some(45), 10)];
        assert_eq!(to_forget(&kept, &HashSet::new(), Keep::Month, NOW, SIZE_CAP), [2]);
    }

    #[test]
    fn past_the_cap_the_oldest_left_goes_until_a_tenth_is_free() {
        let new = |conversation| sound(conversation, Some(1), 40);
        let three = [new(1), new(2), new(3)];
        assert!(to_forget(&three, &HashSet::new(), Keep::Month, NOW, 120).is_empty());
        assert_eq!(to_forget(&three, &HashSet::new(), Keep::Month, NOW, 100), [1]);
        assert_eq!(to_forget(&three, &HashSet::from([1]), Keep::Month, NOW, 100), [1], "the cap holds for the voice's too");
        let month_old = [sound(1, Some(45), 100), new(2), new(3)];
        assert_eq!(to_forget(&month_old, &HashSet::new(), Keep::Month, NOW, 100), [1], "what the month took counts");
    }

    #[test]
    fn keeping_the_owners_voice_sorts_month_old_sound_once_instead_of_deleting_it() {
        let kept = [sound(1, Some(45), 10), Sound { sorted: true, ..sound(2, Some(40), 10) }, sound(3, Some(29), 10), sound(4, None, 10)];
        assert!(to_forget(&kept, &HashSet::new(), Keep::MyVoice, NOW, SIZE_CAP).is_empty());
        assert_eq!(to_sort(&kept, Keep::MyVoice, NOW), [1], "2 is sorted, 3 is new, and the memory doesn't hold 4");
        assert!(to_sort(&kept, Keep::Month, NOW).is_empty());
        let big = [sound(1, Some(45), 60), sound(2, Some(1), 60)];
        assert_eq!(to_forget(&big, &HashSet::new(), Keep::MyVoice, NOW, 100), [1], "the cap holds for the owner's voice too");
    }

    #[test]
    fn the_setting_reads_back_and_anything_else_is_a_month() {
        for keep in [Keep::Month, Keep::MyVoice] {
            assert_eq!(Keep::from_setting(Some(keep.as_setting())), keep);
        }
        assert_eq!(Keep::from_setting(None), Keep::Month);
        assert_eq!(Keep::from_setting(Some("forever")), Keep::Month);
    }
}
