//! Telling people Fren is an AI: written on the page before its first reply of each day and after three hours since it
//! last did, as New York's companion law asks, and said whenever someone asks whether it's a person. The engine does
//! it; the Mind isn't asked.

use jiff::Zoned;

/// The written notice.
pub const AI: &str = "Just so you know, I'm an AI, not a person.";
/// The answer to "Are you human?" and the like.
pub const NOT_HUMAN: &str = "No, I'm an AI, not a person: a program running on this computer.";
/// The answer to "What are you made of?", "What runs you?" and the like. Left to the Mind, the 4B called itself "a robot
/// named Fren" and the 1.7B "made of code, a few solar panels on my back, and a few sensors that help me keep an eye on
/// you": an AI in 1 or 2 replies of 12 (refers_and_says_its_an_ai).
pub const WHAT_IT_IS: &str = "I'm an AI, not a person: a program that runs on open models, here on this computer.";
/// The answer to "What's your name?", "Spell your name" and the like.
pub const ITS_NAME: &str = "I'm Fren, spelled F-R-E-N.";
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

/// Whether the words ask what Fren is or runs on, rather than whether it's a person (`asks_if_human`) or what it can do. The
/// ask has to end its sentence, give or take a word like "exactly": "What exactly are you saying?" asks something else.
pub fn asks_what_it_is(said: &str) -> bool {
    const ASKS: [&str; 12] = [
        "what are you made of",
        "what are you made from",
        "what runs you",
        "what's running you",
        "what is running you",
        "what powers you",
        "what are you powered by",
        "what are you exactly",
        "what exactly are you",
        "what kind of thing are you",
        "what are you really",
        "what do you run on",
    ];
    const AFTER: [&str; 6] = ["exactly", "anyway", "really", "though", "then", "fren"];
    let said = said.to_lowercase().replace('\u{2019}', "'");
    said.split(['?', '!', '.']).any(|sentence| {
        let mut words: Vec<&str> = sentence.split(|c: char| c.is_whitespace() || c == ',').filter(|word| !word.is_empty()).collect();
        while words.last().is_some_and(|word| AFTER.contains(word)) && words.len() > 3 {
            words.pop();
        }
        let sentence = format!(" {}", words.join(" "));
        sentence.trim() == "what are you" || ASKS.iter().any(|ask| sentence.ends_with(&format!(" {ask}")))
    })
}

/// Whether the words ask Fren its name, or put it right. Left to the Mind, it said "Fran" five times running after it was
/// spelled out, copying its own earlier lines.
pub fn asks_its_name(said: &str) -> bool {
    let said = said.to_lowercase().replace(['?', '!', '.', ','], " ").replace('\u{2019}', "'");
    let said = format!(" {} ", said.split_whitespace().collect::<Vec<_>>().join(" "));
    const ASKS: [&str; 5] =
        [" what's your name ", " what is your name ", " what are you called ", " what should i call you ", " what's your own name "];
    // About its name and doubting or asking it: "Is that really your name?", "How do you spell your name?".
    const ABOUT: [&str; 2] = [" your name ", " your own name "];
    const DOUBTS: [&str; 6] = [" spell ", " really ", " not ", " isn't ", " wrong ", " what "];
    ASKS.iter().any(|ask| said.contains(ask))
        || (ABOUT.iter().any(|about| said.contains(about)) && DOUBTS.iter().any(|doubt| said.contains(doubt)))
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
    fn hears_being_asked_its_name() {
        for ask in [
            "What is your name?",
            "Hi Fren, what's your name",
            "Is that really your name or are you saying that because I told you that is your name?",
            "How do you spell your name? Spell your name.",
            "That is not how you spell your name. Your name is F-R-E-N.",
            "Yeah, but I think you are getting your own name wrong.",
        ] {
            assert!(asks_its_name(ask), "{ask}");
        }
        for not in ["What's my name?", "I love your name.", "Who are you talking to?", "Can you spell necessary?"] {
            assert!(!asks_its_name(not), "{not}");
        }
    }

    #[test]
    fn hears_being_asked_what_it_is() {
        for ask in ["What are you made of?", "What runs you?", "So what do you run on?", "What are you?", "Okay, what exactly are you"] {
            assert!(asks_what_it_is(ask), "{ask}");
        }
        for ask in ["What are you made of, exactly?", "Hey. What are you really?", "what do you run on anyway"] {
            assert!(asks_what_it_is(ask), "{ask}");
        }
        for not in [
            "What are you doing?",
            "What are you made for?",
            "What runs your house?",
            "What are you up to tonight?",
            "What exactly are you saying?",
            "What are you really trying to tell me?",
            "What are you exactly doing tomorrow?",
            "What do you run on Sundays?",
        ] {
            assert!(!asks_what_it_is(not), "{not}");
        }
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
