//! How long Fren keeps the sound of what's said to it. A conversation's sound goes a month after it started, unless
//! the owner's voice is learned from it, and past a size cap the oldest goes first. Its words stay either way.

use std::collections::HashSet;

/// Days a conversation's sound is kept. The setup question says "for a month" (engine/src/talk/onboarding.rs).
pub const KEEP_DAYS: i64 = 30;
/// Past this, the oldest conversations' sound goes first: about 17 hours of speech.
pub const SIZE_CAP: u64 = 2 << 30;
const DAY: i64 = 24 * 60 * 60;

/// One conversation's kept sound.
pub struct Sound {
    pub conversation: i64,
    /// When the conversation started, in Unix seconds; none when the memory doesn't hold it.
    pub started_at: Option<i64>,
    pub bytes: u64,
}

/// The conversations whose sound goes, from `kept` oldest first: those that started more than `KEEP_DAYS` before
/// `now`, unless `voice` holds them, then, if what's left is over `cap`, its oldest until a tenth of the cap is free.
pub fn to_forget(kept: &[Sound], voice: &HashSet<i64>, now: i64, cap: u64) -> Vec<i64> {
    // A conversation the memory doesn't hold may be newer than it: a live eval's copy of the memory shares its folder.
    let old = |sound: &Sound| !voice.contains(&sound.conversation) && sound.started_at.is_some_and(|at| now - at > KEEP_DAYS * DAY);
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

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_800_000_000;

    fn sound(conversation: i64, days_old: Option<i64>, bytes: u64) -> Sound {
        Sound { conversation, started_at: days_old.map(|days| NOW - days * DAY), bytes }
    }

    #[test]
    fn sound_goes_a_month_after_its_conversation_unless_the_voice_is_learned_from_it() {
        let kept = [sound(1, Some(45), 10), sound(2, Some(31), 10), sound(3, Some(29), 10), sound(4, Some(0), 10)];
        assert_eq!(to_forget(&kept, &HashSet::new(), NOW, SIZE_CAP), [1, 2]);
        assert_eq!(to_forget(&kept, &HashSet::from([1]), NOW, SIZE_CAP), [2], "the owner's voice is learned from 1");
    }

    #[test]
    fn sound_of_a_conversation_the_memory_doesnt_hold_stays() {
        let kept = [sound(1, None, 10), sound(2, Some(45), 10)];
        assert_eq!(to_forget(&kept, &HashSet::new(), NOW, SIZE_CAP), [2]);
    }

    #[test]
    fn past_the_cap_the_oldest_left_goes_until_a_tenth_is_free() {
        let new = |conversation| sound(conversation, Some(1), 40);
        let three = [new(1), new(2), new(3)];
        assert!(to_forget(&three, &HashSet::new(), NOW, 120).is_empty());
        assert_eq!(to_forget(&three, &HashSet::new(), NOW, 100), [1]);
        assert_eq!(to_forget(&three, &HashSet::from([1]), NOW, 100), [1], "the cap holds for the voice's too");
        let month_old = [sound(1, Some(45), 100), new(2), new(3)];
        assert_eq!(to_forget(&month_old, &HashSet::new(), NOW, 100), [1], "what the month took counts");
    }
}
