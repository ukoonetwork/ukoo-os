//! Whether anyone is still listening to a long reading. A document read aloud turns its own pages, so once nothing has
//! come from anyone for a long while Fren asks before the next page; with no answer the reading waits there and Fren
//! sleeps. Whose turn it is stays with `Turns`.

use std::time::{Duration, Instant};

use crate::talk::aloud;

/// How long a reading goes on with nothing from anyone before Fren asks, at the next page's end.
pub const ASK_AFTER: Duration = Duration::from_secs(30 * 60);
/// How long the question waits for an answer.
pub const WAIT: Duration = Duration::from_secs(30);
pub const ASK: &str = "Still listening?";
// Said back to it, with only words that don't change it around them (`aloud::whole`): "Yeah, I'm here, Fren."
const HERE: &[&str] = &[
    "here",
    "i'm here",
    "i am here",
    "still here",
    "i'm still here",
    "i am still here",
    "listening",
    "i'm listening",
    "i am listening",
    "still listening",
    "i'm still listening",
    "i am still listening",
    "i'm awake",
    "still awake",
    "i'm still awake",
    "i'm with you",
    "still with you",
    "i'm still with you",
    "i am",
    "i'm still",
];

/// When someone last showed they're there, and whether Fren has asked if they still are.
#[derive(Debug)]
pub struct Listener {
    last: Instant,
    asked: bool,
}

impl Listener {
    pub fn new(now: Instant) -> Self {
        Self { last: now, asked: false }
    }

    /// Someone said or did something: anything Fren asked is settled, and the wait starts again.
    pub fn here(&mut self, at: Instant) {
        (self.last, self.asked) = (at, false);
    }

    /// At a page's end: whether to ask before the next one.
    pub fn ask(&mut self, at: Instant) -> bool {
        let due = !self.asked && at.saturating_duration_since(self.last) >= ASK_AFTER;
        self.asked |= due;
        due
    }

    /// Fren has asked, and nobody has said or done anything since.
    pub fn asked(&self) -> bool {
        self.asked
    }

    /// Whether the question has now gone unanswered for good, with Fren quiet for `quiet` since asking it.
    pub fn unanswered(&mut self, quiet: Duration) -> bool {
        let gone = self.asked && quiet >= WAIT;
        self.asked &= !gone;
        gone
    }
}

/// Whether the words, all of them, say they're still there: "I'm here", "Yeah, still listening."
pub fn still_here(text: &str) -> bool {
    aloud::whole(text, HERE)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asks_once_nothing_has_come_from_anyone_for_long_enough() {
        let start = Instant::now();
        let mut listener = Listener::new(start);
        assert!(!listener.ask(start + ASK_AFTER - Duration::from_secs(1)), "a page ends just before");
        assert!(listener.ask(start + ASK_AFTER));
        assert!(listener.asked() && !listener.ask(start + ASK_AFTER * 2), "asked already");
        listener.here(start + ASK_AFTER + Duration::from_secs(5));
        assert!(!listener.asked() && !listener.ask(start + ASK_AFTER * 2), "an answer starts the wait again");
        assert!(listener.ask(start + ASK_AFTER * 2 + Duration::from_secs(5)));
    }

    #[test]
    fn the_question_waits_its_time_then_goes_unanswered_once() {
        let start = Instant::now();
        let mut listener = Listener::new(start);
        assert!(!listener.unanswered(WAIT), "nothing asked");
        listener.ask(start + ASK_AFTER);
        assert!(!listener.unanswered(WAIT - Duration::from_secs(1)));
        assert!(listener.unanswered(WAIT) && !listener.asked());
        assert!(!listener.unanswered(WAIT * 2), "once");
    }

    #[test]
    fn hears_still_being_there_however_its_said() {
        for here in ["I'm here.", "Yeah, I'm here, Fren.", "Still listening!", "yes, still here", "I am.", "I'm still awake"] {
            assert!(still_here(here), "{here}");
        }
        for not in ["I'm here to ask what that word means.", "Who's listening?", "Not here.", "I'm still confused."] {
            assert!(!still_here(not), "{not}");
        }
    }
}
