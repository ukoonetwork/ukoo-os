//! Words correcting what Fren made of their last ask ("Ukoo network, I meant"), and that ask redone with them.

use crate::Message;
use crate::contract::REPLY_IN;
use crate::text;

// Not a bare "I mean": as often a filler ("I mean, that was funny") as a correction.
const CORRECTING: &[&str] = &["i meant"];
const NO_I_MEAN: [&str; 3] = ["no", "i", "mean"];
// Words around "I meant" that only agree: "That's exactly what I meant."
const CONFIRMING: &[&str] = &["yes", "yeah", "yep", "that", "that's", "thats", "this", "it", "is", "what", "exactly", "just", "right"];

/// Whether `said` says "I meant" or opens with "No, I mean", and names what they meant.
pub fn corrects(said: &str) -> bool {
    let words = text::words(said);
    let lower: Vec<&str> = words.iter().map(|word| word.lower.as_str()).collect();
    let marked = text::holds_any(&words, CORRECTING) || lower.starts_with(&NO_I_MEAN);
    let marker = |word: &&str| ["no", "i", "meant", "mean"].contains(word);
    marked && lower.iter().any(|word| !marker(word) && !CONFIRMING.contains(word))
}

/// Their ask and `said` as one turn, when `said` corrects Fren's reply to that ask, which ends `history`.
pub fn redo(history: &[Message], said: &str) -> Option<String> {
    let [.., asked, replied] = history else { return None };
    let ends_on_an_answer = asked.role == "user" && replied.role == "assistant";
    (ends_on_an_answer && corrects(said)).then(|| format!("{} {}", their_words(&asked.content), said.trim()))
}

/// Their words in a message `contract::message` wrote, without the memories and the language under them.
fn their_words(message: &str) -> String {
    let lines: Vec<&str> = message.lines().take_while(|line| !line.starts_with("Remembered: ") && *line != REPLY_IN).collect();
    lines.join("\n").trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::contract::message;

    #[test]
    fn i_meant_corrects() {
        for said in [
            "Pika Pika I meant.",
            "Pika Pika, I meant",
            "I meant the Salt Road.",
            "No, I meant you should read it again.",
            "When I said draw, I meant on the board.",
            "What I meant was the blue one.",
            "No, I mean the one in Kisumu.",
            "no i mean wanjiru",
        ] {
            assert!(corrects(said), "{said}");
        }
    }

    #[test]
    fn saying_yes_or_talking_isnt_a_correction() {
        for said in [
            "That's exactly what I meant.",
            "Yes, I meant it.",
            "Yeah that's what I meant",
            "I mean, that was funny.",
            "I mean we're cool.",
            "No, I mean it.",
            "No, not really.",
            "Repeat what I said.",
        ] {
            assert!(!corrects(said), "{said}");
        }
    }

    #[test]
    fn redoes_the_ask_the_history_ends_on() {
        let asked = Message::user(message("Give me marketing ideas for Pita Pita.", &["Amina runs a bakery.".to_string()], None));
        let replied = Message::assistant(r#"{"say": "Pita Pita? Sounds like a fun new project.", "do": []}"#.to_string());
        let history = [Message::user(message("Hi.", &[], None)), Message::assistant("{}".to_string()), asked, replied];
        assert_eq!(redo(&history, " Pika Pika I meant. ").as_deref(), Some("Give me marketing ideas for Pita Pita. Pika Pika I meant."));
        assert_eq!(redo(&history, "Thanks."), None, "not a correction");
        assert_eq!(redo(&history[..3], "Pika Pika I meant."), None, "Fren hasn't answered");
        assert_eq!(redo(&[], "Pika Pika I meant."), None);
    }

    #[test]
    fn reads_their_words_back_out_of_a_message() {
        let remembered = ["Amina runs a bakery.".to_string(), "On 2 Nov: talked about cakes.".to_string()];
        assert_eq!(their_words(&message("Give me ideas.", &remembered, None)), "Give me ideas.");
        assert_eq!(their_words(&message("Give me ideas.", &[], None)), "Give me ideas.");
        assert_eq!(their_words(&message("Two lines\nas typed.", &[], None)), "Two lines\nas typed.");
    }
}
