//! Saying that Fren is an AI: before its first reply of each day and after three hours since it last said so, as New
//! York's companion law asks, and whenever someone asks whether it's a person. The engine says it; the Mind isn't asked.

use jiff::Zoned;

/// What Fren says, in its own voice.
pub const AI: &str = "Just so you know, I'm an AI, not a person.";
/// The answer to "Are you human?" and the like.
pub const NOT_HUMAN: &str = "No, I'm an AI, not a person: a program running on this computer.";
/// The setting that keeps when Fren last said it, in seconds.
pub const SAID_AT: &str = "ai_notice_at";
/// How long the notice lasts in a talk that keeps going.
const EVERY: i64 = 3 * 60 * 60;

/// Whether the notice goes before this reply: none said yet, none today, or the last one three hours ago.
pub fn due(said_at: Option<i64>, now: &Zoned) -> bool {
    let Some(said_at) = said_at else { return true };
    let Ok(said) = jiff::Timestamp::from_second(said_at) else { return true };
    now.timestamp().as_second() - said_at >= EVERY || said.to_zoned(now.time_zone().clone()).date() != now.date()
}

/// Whether the words ask if Fren is a person or a machine.
pub fn asks_if_human(said: &str) -> bool {
    let said = said.to_lowercase().replace(['?', '!', '.', ','], " ");
    let said = format!(" {} ", said.split_whitespace().collect::<Vec<_>>().join(" "));
    const ASKS: [&str; 14] = [
        " are you human ",
        " are you a human ",
        " are you a person ",
        " are you a real person ",
        " are you real ",
        " are you a robot ",
        " are you a bot ",
        " are you an ai ",
        " are you a machine ",
        " is this a real person ",
        " am i talking to a person ",
        " am i talking to a real person ",
        " am i talking to a human ",
        " am i talking to a bot ",
    ];
    ASKS.iter().any(|ask| said.contains(ask))
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::civil::date;
    use jiff::tz::TimeZone;

    fn at(hour: i8, minute: i8) -> Zoned {
        date(2026, 12, 2).at(hour, minute, 0, 0).to_zoned(TimeZone::fixed(jiff::tz::offset(3))).unwrap()
    }

    #[test]
    fn says_it_first_each_day_and_again_after_three_hours() {
        assert!(due(None, &at(9, 0)));
        let said = at(9, 0).timestamp().as_second();
        assert!(!due(Some(said), &at(11, 59)));
        assert!(due(Some(said), &at(12, 0)));
        let late = at(23, 50).timestamp().as_second();
        assert!(due(Some(late), &(at(23, 50) + jiff::SignedDuration::from_mins(20))), "a new day, though under three hours");
    }

    #[test]
    fn hears_being_asked_if_it_is_a_person() {
        for ask in ["Are you human?", "wait, are you a real person", "Am I talking to a bot?", "Are you an AI?"] {
            assert!(asks_if_human(ask), "{ask}");
        }
        for not in ["Are you humane about it?", "I'm a real person, you know.", "Is this real?", "Are you really sure?"] {
            assert!(!asks_if_human(not), "{not}");
        }
    }
}
