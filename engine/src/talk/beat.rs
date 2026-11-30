//! The line after Fren's once a quiet spell follows: one more beat outside chatty mode, and in it the line that keeps
//! the conversation going. Only the timing lives here; the chat loop asks it what to do.

use std::time::{Duration, Instant};

use crate::talk::chatty::Chatty;

// Longer after a question, to give room. In a call on 5 Nov, the reference speaker went on by itself after about 7 s of quiet.
const BEAT_AFTER: Duration = Duration::from_secs(5);
const BEAT_AFTER_QUESTION: Duration = Duration::from_secs(8);
// Held up longer than this, a beat no longer follows on from the line before.
const TOO_LATE: Duration = Duration::from_secs(3);
const RECHECK: Duration = Duration::from_millis(250);

pub struct Beat {
    /// Fren's line was a question.
    pub asked: bool,
    /// Chatty mode's line, which keeps the conversation going and is never too late.
    pub keeps_going: bool,
    wait: Duration,
    /// When it next looks.
    pub at: Instant,
    /// When speech that wasn't for Fren last ended: the quiet counts from there.
    others_ended: Option<Instant>,
}

#[derive(Debug, PartialEq)]
pub enum Step {
    Wait,
    Go,
    /// Too late to follow on: let it go.
    Drop,
}

impl Beat {
    /// The beat after a line of Fren's that finished being written at `now`.
    pub fn after(now: Instant, asked: bool, chatty: Option<&Chatty>, roll: u32) -> Self {
        let wait = match chatty {
            Some(chatty) => chatty.wait(asked, roll),
            None if asked => BEAT_AFTER_QUESTION,
            None => BEAT_AFTER,
        };
        Self { asked, keeps_going: chatty.is_some(), wait, at: now + wait, others_ended: None }
    }

    /// After talk that wasn't to Fren ended at `now`: the quiet counts from there, not from Fren's last word.
    pub fn after_others(now: Instant) -> Self {
        Self { asked: false, keeps_going: false, wait: BEAT_AFTER, at: now + BEAT_AFTER, others_ended: Some(now) }
    }

    /// What to do at `now`, with Fren quiet for `quiet` and someone talking or not. Waiting moves `at`.
    pub fn step(&mut self, now: Instant, quiet: Duration, talking: bool) -> Step {
        let quiet = self.others_ended.map_or(quiet, |ended| quiet.min(now.saturating_duration_since(ended)));
        if !self.keeps_going && quiet > self.wait + TOO_LATE {
            Step::Drop
        } else if quiet < self.wait || talking {
            self.at = now + self.wait.saturating_sub(quiet).max(RECHECK);
            Step::Wait
        } else {
            Step::Go
        }
    }

    /// Something that wasn't a turn for Fren ended at `now`: talk in the room, or typing on the page. That isn't a quiet
    /// spell to fill, so a beat lets it go; chatty mode waits for a new quiet spell after it, of a new length.
    pub fn held_up(self, now: Instant, chatty: Option<&Chatty>, roll: u32) -> Option<Self> {
        let chatty = chatty.filter(|_| self.keeps_going)?;
        let wait = chatty.wait(self.asked, roll);
        Some(Self { wait, at: now + wait, others_ended: Some(now), ..self })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: Duration = Duration::from_secs(1);

    #[test]
    fn a_beat_comes_once_the_quiet_has_lasted() {
        let now = Instant::now();
        let mut beat = Beat::after(now, false, None, 0);
        assert_eq!(beat.at, now + 5 * S);
        // Fren was still talking for 2 of those seconds, so the quiet has 2 to go.
        assert_eq!(beat.step(now + 5 * S, 3 * S, false), Step::Wait);
        assert_eq!(beat.at, now + 7 * S);
        assert_eq!(beat.step(now + 7 * S, 5 * S, false), Step::Go);
    }

    #[test]
    fn a_beat_waits_while_someone_talks_then_lets_go() {
        let now = Instant::now();
        let mut beat = Beat::after(now, true, None, 0);
        assert_eq!(beat.step(now + 8 * S, 8 * S, true), Step::Wait);
        assert_eq!(beat.at, now + 8 * S + RECHECK);
        assert_eq!(beat.step(now + 12 * S, 12 * S, false), Step::Drop);
    }

    #[test]
    fn talk_in_the_room_ends_a_beat() {
        assert!(Beat::after(Instant::now(), false, None, 0).held_up(Instant::now(), None, 0).is_none());
    }

    #[test]
    fn chatty_mode_is_never_too_late() {
        let now = Instant::now();
        let chatty = Chatty::new(None);
        let mut line = Beat::after(now, false, Some(&chatty), 0);
        assert!(line.keeps_going);
        assert_eq!(line.step(now + 60 * S, 60 * S, false), Step::Go);
    }

    #[test]
    fn chatty_mode_waits_for_quiet_after_others_talk() {
        let now = Instant::now();
        let chatty = Chatty::new(Some(4 * S));
        let line = Beat::after(now, false, Some(&chatty), 0);
        // Someone else talked until 10 s after Fren's line: the quiet starts again from there.
        let mut line = line.held_up(now + 10 * S, Some(&chatty), 0).unwrap();
        assert_eq!(line.at, now + 14 * S);
        assert_eq!(line.step(now + 12 * S, 12 * S, false), Step::Wait);
        assert_eq!(line.at, now + 14 * S);
        assert_eq!(line.step(now + 14 * S, 14 * S, false), Step::Go);
    }
}
