//! What the log says about speech Fren didn't take as a turn: each piece dropped and the rule that dropped it, when it
//! fell asleep or woke (asleep it hears only its name), and when the microphone lost sound. Never the words: the log
//! isn't sealed as the memory is.

use std::time::Duration;

use jiff::Zoned;

/// A piece of speech heard that wasn't a turn. `why` is fixed text, so no words heard can reach the log through it.
pub struct Dropped {
    pub why: &'static str,
    pub lasted: Duration,
    /// How like the closest voice Fren knows, when the piece was long enough to tell.
    pub voice: Option<f32>,
    /// How long Fren had been quiet, once the turn logic weighed it.
    pub quiet: Option<Duration>,
}

impl Dropped {
    /// Its line in the log, weighed at `wall`.
    pub fn line(&self, wall: &Zoned) -> String {
        let voice = self.voice.map(|like| format!(" · voice {like:.2}")).unwrap_or_default();
        let quiet = match self.quiet {
            Some(quiet) if quiet.is_zero() => " · Fren talking".to_string(),
            Some(quiet) => format!(" · Fren quiet {} s", quiet.as_secs()),
            None => String::new(),
        };
        format!("dropped: {} · {} · {:.1} s{voice}{quiet}", clock(wall), self.why, self.lasted.as_secs_f32())
    }
}

/// The log's line as Fren falls asleep at `wall`, `why` as the screen says it.
pub fn asleep(wall: &Zoned, why: &'static str) -> String {
    format!("asleep: {} · {why}", clock(wall))
}

/// The log's line as Fren wakes at `wall`.
pub fn awake(wall: &Zoned) -> String {
    format!("awake: {}", clock(wall))
}

/// The log's line when the microphone lost sound `times` since the last, so words could go missing.
pub fn lost_sound(wall: &Zoned, times: u64) -> String {
    format!("microphone: {} · lost sound {times} times", clock(wall))
}

fn clock(wall: &Zoned) -> String {
    wall.strftime("%H:%M:%S").to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn says_when_why_and_how_long_never_what() {
        let wall: Zoned = "2026-12-08T14:55:02[UTC]".parse().unwrap();
        let stranger = Dropped {
            why: "a voice it doesn't know",
            lasted: Duration::from_millis(3140),
            voice: Some(0.153),
            quiet: Some(Duration::from_secs(12)),
        };
        assert_eq!(stranger.line(&wall), "dropped: 14:55:02 · a voice it doesn't know · 3.1 s · voice 0.15 · Fren quiet 12 s");
        let faint = Dropped { why: "said over Fren, mostly too faint", lasted: Duration::from_millis(400), voice: None, quiet: None };
        assert_eq!(faint.line(&wall), "dropped: 14:55:02 · said over Fren, mostly too faint · 0.4 s", "the ears know no more");
        let over = Dropped { quiet: Some(Duration::ZERO), ..faint };
        assert!(over.line(&wall).ends_with("0.4 s · Fren talking"));
        assert_eq!(asleep(&wall, "Asleep, as asked."), "asleep: 14:55:02 · Asleep, as asked.");
        assert_eq!(awake(&wall), "awake: 14:55:02");
        assert_eq!(lost_sound(&wall, 3), "microphone: 14:55:02 · lost sound 3 times");
    }
}
