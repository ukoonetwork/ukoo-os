//! Laughs and sighs. The Mind may write a stage direction in a reply ("*laughs*", "*sighs*"); the engine takes it out
//! of the words before anything is said and decides whether its sound plays there, so they stay rare: the thinking hum
//! played before nearly every reply and had to go. Other stage directions ("*grins*") are dropped unsaid, and a word in
//! stars for emphasis ("*really*") is still said. The Mind writes its laugh where it laughs, often after its first
//! sentence rather than at the start.

use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Flourish {
    Laugh,
    Sigh,
}

// Characters no reply contains, standing for a laugh or a sigh that plays, so it keeps its place among the words on
// their way to the voice.
const LAUGH_MARK: char = '\u{E001}';
const SIGH_MARK: char = '\u{E002}';
// Stage directions, by how their first word begins. Any other word in stars is emphasis.
const LAUGHS: &[&str] = &["laugh", "chuckl", "giggl", "snicker", "chortl"];
const GESTURES: &[&str] =
    &["grin", "smile", "shrug", "nod", "wink", "pause", "lean", "groan", "gasp", "blink", "beep", "whirr", "snort", "scoff", "cough", "clears"];
// Longer than this, or more words than this, a span in stars or brackets is words, not a direction.
const LONGEST: usize = 24;
const MOST_WORDS: usize = 3;
// At most one reply in this many gets one, and never sooner than this after the last.
const EVERY: usize = 4;
const APART: Duration = Duration::from_secs(90);

impl Flourish {
    pub(crate) fn of_mark(c: char) -> Option<Flourish> {
        match c {
            LAUGH_MARK => Some(Flourish::Laugh),
            SIGH_MARK => Some(Flourish::Sigh),
            _ => None,
        }
    }

    fn mark(self) -> char {
        match self {
            Flourish::Laugh => LAUGH_MARK,
            Flourish::Sigh => SIGH_MARK,
        }
    }

    /// How the screen and memory show it.
    pub(crate) fn shown(self) -> &'static str {
        match self {
            Flourish::Laugh => "(laughs)",
            Flourish::Sigh => "(sighs)",
        }
    }
}

enum Direction {
    Flourish(Flourish),
    Gesture,
    Words,
}

/// What a span in stars or brackets is, from its first word.
fn direction(inside: &str) -> Direction {
    let first: String = inside.split_whitespace().next().unwrap_or("").to_lowercase().chars().filter(|c| c.is_alphabetic()).collect();
    if inside.split_whitespace().count() > MOST_WORDS || first.is_empty() {
        Direction::Words
    } else if LAUGHS.iter().any(|w| first.starts_with(w)) {
        Direction::Flourish(Flourish::Laugh)
    } else if first.starts_with("sigh") {
        Direction::Flourish(Flourish::Sigh)
    } else if GESTURES.iter().any(|w| first.starts_with(w)) {
        Direction::Gesture
    } else {
        Direction::Words
    }
}

/// A reply's words as they stream, with its stage directions taken out: a laugh or a sigh that `allow` lets play comes
/// out as its mark where it was written, and the rest come out as nothing.
#[derive(Default)]
pub(crate) struct Directions {
    held: String,
}

impl Directions {
    /// The next piece of the reply: what can go on now.
    pub(crate) fn push(&mut self, piece: &str, allow: &mut impl FnMut(Flourish) -> bool) -> String {
        self.held.push_str(piece);
        let mut out = String::new();
        while let Some(at) = self.held.find(['*', '(']) {
            out.extend(self.held.drain(..at));
            let open = self.held.remove(0);
            let close = if open == '*' { '*' } else { ')' };
            match self.held.find(close) {
                Some(end) if end > 0 && end <= LONGEST && !self.held[..end].contains('\n') => {
                    let inside: String = self.held.drain(..end).collect();
                    self.held.remove(0);
                    match direction(&inside) {
                        Direction::Flourish(flourish) if allow(flourish) => out.push(flourish.mark()),
                        Direction::Flourish(_) | Direction::Gesture => {}
                        Direction::Words => {
                            out.push(open);
                            out.push_str(&inside);
                            out.push(close);
                        }
                    }
                }
                // It may still close: held, opener and all, for the next piece.
                None if self.held.chars().count() <= LONGEST && !self.held.contains('\n') => {
                    self.held.insert(0, open);
                    return out;
                }
                _ => out.push(open),
            }
        }
        out.push_str(&std::mem::take(&mut self.held));
        out
    }

    /// The reply is complete: a laugh or a sigh that never closed is dropped, and anything else held goes on.
    pub(crate) fn finish(&mut self) -> String {
        let held = std::mem::take(&mut self.held);
        match direction(held.trim_start_matches(['*', '('])) {
            Direction::Flourish(_) => String::new(),
            _ => held,
        }
    }
}

/// `text` without its stage directions, for a line where nothing plays.
pub(crate) fn words(text: &str) -> String {
    let mut directions = Directions::default();
    let mut words = directions.push(text, &mut |_| false);
    words.push_str(&directions.finish());
    tidy(&words)
}

/// A reply as memory keeps it: "(laughs)" or "(sighs)" where the one that played was written, and no other stage
/// directions. `say` may hold the Mind's stage directions or the marks of what played.
pub(crate) fn kept(say: &str, played: Option<Flourish>) -> String {
    let written: String = say
        .chars()
        .map(|c| match Flourish::of_mark(c) {
            Some(Flourish::Laugh) => "*laughs*".to_string(),
            Some(Flourish::Sigh) => "*sighs*".to_string(),
            None => c.to_string(),
        })
        .collect();
    // Only the first can have played: once one does, the rest of the reply may not.
    let mut first = played.is_some();
    let mut directions = Directions::default();
    let mut kept = directions.push(&written, &mut |_| std::mem::take(&mut first));
    kept.push_str(&directions.finish());
    let shown: String = kept.chars().map(|c| Flourish::of_mark(c).map_or_else(|| c.to_string(), |f| f.shown().to_string())).collect();
    tidy(&shown)
}

/// Without the doubled spaces a direction taken out leaves.
fn tidy(text: &str) -> String {
    let mut tidy = text.trim().to_string();
    while tidy.contains("  ") {
        tidy = tidy.replace("  ", " ");
    }
    tidy
}

/// How often a laugh or a sigh may play: in at most one reply in four, and 90 s apart. Lines Pebble starts itself
/// never ask.
pub(crate) struct Flourishes {
    replies_since: usize,
    last: Option<Instant>,
}

impl Default for Flourishes {
    fn default() -> Flourishes {
        Flourishes { replies_since: EVERY, last: None }
    }
}

impl Flourishes {
    /// A reply to someone has started.
    pub(crate) fn reply(&mut self) {
        self.replies_since += 1;
    }

    /// Whether a laugh or a sigh plays now, at `now`; one that does starts the count again.
    pub(crate) fn allow(&mut self, now: Instant) -> bool {
        let rested = self.last.is_none_or(|at| now.saturating_duration_since(at) >= APART);
        if self.replies_since < EVERY || !rested {
            return false;
        }
        self.replies_since = 0;
        self.last = Some(now);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `pieces` streamed through, every laugh and sigh allowed: the words, and the flourishes in order.
    fn read(pieces: &[&str]) -> (String, Vec<Flourish>) {
        let (mut directions, mut found, mut out) = (Directions::default(), Vec::new(), String::new());
        for piece in pieces {
            out.push_str(&directions.push(piece, &mut |flourish| {
                found.push(flourish);
                true
            }));
        }
        out.push_str(&directions.finish());
        (out, found)
    }

    #[test]
    fn finds_a_laugh_or_a_sigh_wherever_it_is() {
        assert_eq!(read(&["*laughs* You did not."]), ("\u{E001} You did not.".into(), vec![Flourish::Laugh]));
        assert_eq!(
            read(&["Twice? *laughs* That's legendary."]),
            ("Twice? \u{E001} That's legendary.".into(), vec![Flourish::Laugh])
        );
        assert_eq!(read(&["(sighs) Fine."]), ("\u{E002} Fine.".into(), vec![Flourish::Sigh]));
        assert_eq!(read(&["*Chuckles softly* Sure."]).1, vec![Flourish::Laugh]);
        assert_eq!(read(&["Twi", "ce? *lau", "ghs", "* That's it."]), ("Twice? \u{E001} That's it.".into(), vec![Flourish::Laugh]));
    }

    #[test]
    fn gestures_go_and_emphasis_stays() {
        assert_eq!(read(&["*grins* Sure."]).0, " Sure.");
        assert_eq!(read(&["That's *really* good."]).0, "That's *really* good.");
        assert_eq!(read(&["**Ingredients:**"]).0, "**Ingredients:**");
        assert_eq!(read(&["(Just kidding) I'd never."]).0, "(Just kidding) I'd never.");
        assert_eq!(read(&["5 * 3 is 15."]).0, "5 * 3 is 15.");
        let long = "*this is not a direction at all, just stars*";
        assert_eq!(read(&[long]).0, long);
        assert_eq!(read(&["Fine *sig", "h"]).0, "Fine ", "a sigh that never closed is dropped");
    }

    #[test]
    fn a_laugh_not_allowed_leaves_nothing() {
        let mut directions = Directions::default();
        assert_eq!(directions.push("Twice? *laughs* That's it.", &mut |_| false), "Twice?  That's it.");
        assert_eq!(words("Twice? *laughs* That's it."), "Twice? That's it.");
    }

    #[test]
    fn memory_keeps_only_what_played() {
        assert_eq!(kept("Twice? *laughs* That's legendary.", Some(Flourish::Laugh)), "Twice? (laughs) That's legendary.");
        assert_eq!(kept("Twice? *laughs* That's legendary.", None), "Twice? That's legendary.");
        assert_eq!(kept("Twice? \u{E001} That's legendary.", Some(Flourish::Laugh)), "Twice? (laughs) That's legendary.");
        assert_eq!(kept("*sighs* Fine. *laughs* Fine.", Some(Flourish::Sigh)), "(sighs) Fine. Fine.");
        assert_eq!(kept("That's *really* it.", None), "That's *really* it.");
    }

    #[test]
    fn plays_in_one_reply_in_four_and_ninety_seconds_apart() {
        let (mut flourishes, start) = (Flourishes::default(), Instant::now());
        let at = |seconds: u64| start + Duration::from_secs(seconds);
        flourishes.reply();
        assert!(flourishes.allow(at(0)), "the first reply may");
        for _ in 0..3 {
            flourishes.reply();
            assert!(!flourishes.allow(at(200)), "not in the next three replies");
        }
        flourishes.reply();
        assert!(flourishes.allow(at(200)), "the fourth reply after, well apart");
        for _ in 0..4 {
            flourishes.reply();
        }
        assert!(!flourishes.allow(at(250)), "four replies on, but only 50 s later");
        assert!(flourishes.allow(at(290)));
    }
}
