//! Words correcting what Fren made of their last ask ("Ukoo network, I meant") or saying its answer was wrong, and that
//! ask redone with them.

use crate::Message;
use crate::contract::REPLY_IN;
use crate::text;

// Not a bare "I mean": as often a filler ("I mean, that was funny") as a correction.
const CORRECTING: &[&str] = &["i meant"];
const NO_I_MEAN: [&str; 3] = ["no", "i", "mean"];
// Words around "I meant" that only agree: "That's exactly what I meant."
const CONFIRMING: &[&str] = &["yes", "yeah", "yep", "that", "that's", "thats", "this", "it", "is", "what", "exactly", "just", "right"];

// Saying its last answer was wrong. Left with that answer in view, the small Mind kept to it: "I'm Fran, spelled
// F-R-A-N." five times after "That is not how you spell your name. Your name is F-R-E-N.".
const WRONG: &[&str] = &[
    "that's wrong",
    "that is wrong",
    "you're wrong",
    "you are wrong",
    "that's not right",
    "that is not right",
    "that's not true",
    "that is not true",
    "that's not how",
    "that is not how",
    "that's incorrect",
    "that is incorrect",
    "you got it wrong",
    "you got that wrong",
    "not what i said",
];

// Fren saying it didn't follow what they said. A short line next is that word put right: after "I'm not sure what you
// mean by 'chart.'", "chat" got "Sure, I can chat." as if asked anew.
const DIDNT_FOLLOW: &[&str] = &[
    "what you mean",
    "what do you mean",
    "not sure what",
    "did you mean",
    "do you mean",
    "didn't catch",
    "did not catch",
    "don't follow",
    "didn't follow",
    "didn't get that",
    "didn't quite get",
];
/// The most words a line putting a word right has: "chat", "the chat", "I said chat".
const PUT_RIGHT: usize = 4;
const NOT_A_WORD: &[&str] = &["yes", "yeah", "yep", "no", "nope", "okay", "ok", "sure", "never mind", "nevermind", "forget it"];

/// What Fren's reply said aloud: its "say", or the reply itself when it isn't JSON.
fn spoken(reply: &str) -> String {
    serde_json::from_str::<serde_json::Value>(reply)
        .ok()
        .and_then(|reply| reply["say"].as_str().map(String::from))
        .unwrap_or_else(|| reply.to_string())
}

/// The words Fren quoted as the ones it didn't follow: "'chart.'" is "chart". A quote opens a word and closes one, so
/// the apostrophe in "I'm" is neither.
fn quoted(spoken: &str) -> Option<String> {
    let spoken: Vec<char> =
        spoken.chars().map(|c| if matches!(c, '\u{2018}' | '\u{2019}' | '\u{201c}' | '\u{201d}' | '"') { '\'' } else { c }).collect();
    let open = (0..spoken.len()).find(|&i| spoken[i] == '\'' && (i == 0 || spoken[i - 1].is_whitespace()))?;
    let close = (open + 1..spoken.len()).find(|&i| spoken[i] == '\'' && spoken.get(i + 1).is_none_or(|c| !c.is_alphanumeric()))?;
    let word: String = spoken[open + 1..close].iter().collect();
    let word = word.trim().trim_end_matches(['.', ',', '?', '!']).trim();
    (!word.is_empty() && word.split_whitespace().count() <= 3).then(|| word.to_string())
}

/// Their ask with the word Fren didn't follow put right by `said`, when Fren's reply said it didn't follow and `said`
/// is a few words naming another: the quoted word swapped for `said` in their ask, or `said` after it.
fn put_right(asked: &str, replied: &str, said: &str) -> Option<String> {
    let said_aloud = spoken(replied);
    let didnt_follow = DIDNT_FOLLOW.iter().any(|words| said_aloud.to_lowercase().replace('\u{2019}', "'").contains(words));
    let fix = said.trim().trim_end_matches(['.', '!']).trim();
    let short = (1..=PUT_RIGHT).contains(&fix.split_whitespace().count()) && !fix.ends_with('?');
    if !didnt_follow || !short || NOT_A_WORD.contains(&fix.to_lowercase().as_str()) {
        return None;
    }
    let fix = fix.strip_prefix("I said ").or_else(|| fix.strip_prefix("i said ")).unwrap_or(fix);
    let asked = their_words(asked);
    let swapped = quoted(&said_aloud).and_then(|word| {
        let at = asked.to_lowercase().find(&word.to_lowercase())?;
        Some(format!("{}{fix}{}", &asked[..at], &asked[at + word.len()..]))
    });
    Some(swapped.unwrap_or_else(|| format!("{asked} {fix}")))
}

/// Whether `said` says Fren's last answer was wrong.
pub fn says_wrong(said: &str) -> bool {
    text::holds_any(&text::words(&said.replace('\u{2019}', "'")), WRONG)
}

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
    if asked.role != "user" || replied.role != "assistant" {
        return None;
    }
    if corrects(said) || says_wrong(said) {
        return Some(format!("{} {}", their_words(&asked.content), said.trim()));
    }
    put_right(&asked.content, &replied.content, said)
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
    fn saying_it_was_wrong_corrects() {
        for said in [
            "That is not how you spell your name. Your name is F-R-E-N.",
            "No, you're wrong, it's Tuesday.",
            "That\u{2019}s not true.",
            "You got it wrong.",
        ] {
            assert!(says_wrong(said), "{said}");
        }
        for said in ["No, not really.", "That's right.", "Is that wrong?", "My boss is wrong about it."] {
            assert!(!says_wrong(said), "{said}");
        }
    }

    #[test]
    fn a_short_line_after_fren_didnt_follow_puts_the_word_right() {
        let asked = Message::user(message("Can you tell me a little about our chart?", &[], None));
        let lost = Message::assistant(r#"{"say": "I'm not sure what you mean by 'chart.'", "do": []}"#.to_string());
        let history = [asked.clone(), lost];
        assert_eq!(redo(&history, "chat").as_deref(), Some("Can you tell me a little about our chat?"));
        assert_eq!(redo(&history, "I said chat.").as_deref(), Some("Can you tell me a little about our chat?"));
        assert_eq!(redo(&history, "Yes."), None, "a yes names nothing");
        assert_eq!(redo(&history, "Never mind, how was your day?"), None, "a new ask");
        let unquoted = Message::assistant(r#"{"say": "Sorry, I didn't catch that last word.", "do": []}"#.to_string());
        assert_eq!(redo(&[asked.clone(), unquoted], "Kisumu").as_deref(), Some("Can you tell me a little about our chart? Kisumu"));
        assert_eq!(quoted("I'm not sure what you mean by \u{2018}chart\u{2019}."), Some("chart".to_string()));
        assert_eq!(quoted("I didn't catch that."), None);
        let answered = Message::assistant(r#"{"say": "Our chat has been fun so far.", "do": []}"#.to_string());
        assert_eq!(redo(&[asked, answered], "chat"), None, "Fren followed, so a short line is just talk");
    }

    #[test]
    fn redoes_the_ask_the_history_ends_on() {
        let asked = Message::user(message("Give me marketing ideas for Pita Pita.", &["Amina runs a bakery.".to_string()], None));
        let replied = Message::assistant(r#"{"say": "Pita Pita? Sounds like a fun new project.", "do": []}"#.to_string());
        let history = [Message::user(message("Hi.", &[], None)), Message::assistant("{}".to_string()), asked, replied];
        assert_eq!(redo(&history, " Pika Pika I meant. ").as_deref(), Some("Give me marketing ideas for Pita Pita. Pika Pika I meant."));
        assert_eq!(redo(&history, "Thanks."), None, "not a correction");
        assert_eq!(
            redo(&history, "That's not right.").as_deref(),
            Some("Give me marketing ideas for Pita Pita. That's not right."),
            "its answer was wrong"
        );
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
