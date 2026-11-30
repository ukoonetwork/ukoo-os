//! Who Fren talks with besides the voices it knows. "Meet my friend" lets every voice in until the conversation ends,
//! and a voice it doesn't know that answers it is asked in, once a conversation.

use ukoo_core::contract;

use crate::audio::speakers::Whose;
use crate::talk::chatty::{self, Floor, Piece};

// At the start of a line, these let every voice in: someone is being introduced, or Fren is asked to.
const OPEN: [&str; 10] = [
    "meet my friend",
    "meet my friends",
    "say hi to my friend",
    "say hi to my friends",
    "say hello to my friend",
    "say hello to my friends",
    "talk to my friend",
    "talk to my friends",
    "talk to everyone",
    "listen to everyone",
];
// And these go back to the voices it knows.
const CLOSE: [&str; 4] = ["only listen to me", "just listen to me", "listen only to me", "ignore other voices"];
// What can come before such a line: its name as Parakeet writes it, a greeting, or asking nicely.
const LEAD_INS: [&str; 12] = ["friend", "hey", "hi", "hello", "yo", "ok", "okay", "please", "can", "could", "you", "now"];

/// Whether the line lets every voice in: "Meet my friend", "Fren, talk to everyone".
pub fn opens_up(text: &str) -> bool {
    starts_with_any(text, &OPEN)
}

/// Whether the line sends Fren back to the voices it knows: "Only listen to me".
pub fn closes_up(text: &str) -> bool {
    starts_with_any(text, &CLOSE)
}

/// Whether the line begins with one of `phrases` once its name, a greeting or a "please" is set aside, as something said
/// to Fren does: "Fren, meet my friend Sam", not "I'm going to meet my friend tomorrow".
fn starts_with_any(text: &str, phrases: &[&str]) -> bool {
    let name = contract::NAME.to_lowercase();
    let words = chatty::words(text);
    let rest: Vec<&str> = words.iter().map(String::as_str).skip_while(|word| LEAD_INS.contains(word) || *word == name).collect();
    let rest = format!("{} ", rest.join(" "));
    phrases.iter().any(|phrase| rest.starts_with(&format!("{phrase} ")))
}

/// Who counts besides the voices Fren knows, for the conversation under way.
#[derive(Default)]
pub struct Company {
    /// Someone was introduced, so every voice counts.
    everyone: bool,
    /// A voice it doesn't know has been asked in.
    asked_in: bool,
}

impl Company {
    pub fn everyone(&self) -> bool {
        self.everyone
    }

    /// Every voice counts from now until the conversation ends.
    pub fn open(&mut self) {
        self.everyone = true;
    }

    /// Only the voices it knows count again.
    pub fn close(&mut self) {
        self.everyone = false;
    }

    /// The conversation is over: the next starts with the voices it knows, and may ask a new voice in again.
    pub fn end(&mut self) {
        *self = Company::default();
    }

    /// What Fren says, once a conversation, to a voice it doesn't know that answered it quickly; `roll` picks the line.
    pub fn ask_in(&mut self, piece: &Piece, floor: &Floor, roll: u32) -> Option<String> {
        let answered = piece.whose == Whose::Stranger && !piece.own_voice && !piece.thinking && chatty::answers_quickly(piece, floor);
        if self.asked_in || self.everyone || !answered {
            return None;
        }
        self.asked_in = true;
        Some(welcome(roll))
    }
}

fn welcome(roll: u32) -> String {
    let call = contract::CALL;
    match roll % 3 {
        0 => format!("Ooh, a new voice! Say \"{call}\" and you're in."),
        1 => format!("Who's that? Introduce us, or say \"{call}\"."),
        _ => format!("Hello, stranger! A \"{call}\" and I'm all yours."),
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn hears_an_introduction_said_to_it() {
        assert!(opens_up("Meet my friend."));
        assert!(opens_up("Friend, meet my friend Sam."), "its name as Parakeet writes it");
        assert!(opens_up("Hey Fren, say hi to my friends!"));
        assert!(opens_up("Can you talk to my friend?"));
        assert!(opens_up("Listen to everyone now."));
        assert!(!opens_up("I'm going to meet my friend tomorrow."), "about meeting someone, not an introduction");
        assert!(!opens_up("My friend said hi."));
        assert!(!opens_up("Talk to me."));
        assert!(closes_up("Only listen to me."));
        assert!(closes_up("Fren, just listen to me."));
        assert!(!closes_up("She only listens to me."));
    }

    #[test]
    fn asks_a_new_voice_in_once_a_conversation() {
        let secs = Duration::from_secs_f32;
        // Begun 2 s after Fren's line ended.
        let answer = Piece {
            began: secs(3.0),
            ended: secs(1.0),
            over: false,
            calls_it: false,
            own_voice: false,
            whose: Whose::Stranger,
            unclear: false,
            thinking: false,
        };
        let floor = Floor { open: true, awaited: false, talked_over: false, quiet: secs(5.0), strangers: true, everyone: false };
        let mut company = Company::default();
        assert!(company.ask_in(&Piece { own_voice: true, ..answer }, &floor, 0).is_none(), "its own voice");
        assert!(company.ask_in(&Piece { thinking: true, ..answer }, &floor, 0).is_none(), "only \"uh\"");
        assert!(company.ask_in(&Piece { whose: Whose::Unsure, ..answer }, &floor, 0).is_none(), "too short to tell whose");
        let late = Piece { began: secs(15.0), ..answer };
        assert!(company.ask_in(&late, &Floor { quiet: secs(30.0), ..floor }, 0).is_none(), "begun 15 s after its line");
        assert!(company.ask_in(&answer, &floor, 0).is_some_and(|line| line.contains(contract::CALL)));
        assert!(company.ask_in(&answer, &floor, 1).is_none(), "once a conversation");
        company.end();
        company.open();
        assert!(company.ask_in(&answer, &floor, 1).is_none(), "every voice counts already");
        company.close();
        assert!(company.ask_in(&answer, &floor, 1).is_some(), "a new conversation");
        let lines: Vec<String> = (0..3).map(welcome).collect();
        assert!(lines[0] != lines[1] && lines[1] != lines[2] && lines[0] != lines[2], "three ways to ask");
    }
}
