//! Phone numbers nobody gave: Once, the 4B gave "Tunde's number is 0712 345 678", made up, for a
//! friend someone was about to call. A number like one goes out only if the Mind was given it.

use crate::Message;
use crate::manners::sentence_end;

/// What's said in place of the rest of a sentence whose start had gone out before its number came.
pub const GUESSING: &str = "… no, I'd be guessing that number. ";
/// What's said when a made-up number was all there was.
pub const NOT_GIVEN: &str = "I don't have that number.";

/// The phone-like numbers in `text`, as digits only: one word of 7 digits or more ("0712345678", "555-1234"), or
/// groups of 2 to 4 digits in a row, 9 or more in all ("0712 345 678", "+254 712 345 678"). A year, a time or a price
/// isn't one: "1876", "12:16", "10,000".
pub fn phone_numbers(text: &str) -> Vec<String> {
    let (mut found, mut run, mut groups) = (Vec::new(), String::new(), 0);
    let close = |run: &mut String, groups: &mut usize, found: &mut Vec<String>| {
        if *groups >= 2 && run.len() >= 9 {
            found.push(std::mem::take(run));
        }
        run.clear();
        *groups = 0;
    };
    for word in text.split_whitespace() {
        let word = word.trim_matches(|c: char| matches!(c, '.' | ',' | '!' | '?' | ';' | ':' | '"' | '\'' | '…' | '“' | '”'));
        let numeric =
            word.chars().any(|c| c.is_ascii_digit()) && word.chars().all(|c| c.is_ascii_digit() || matches!(c, '-' | '(' | ')' | '+'));
        if !numeric {
            close(&mut run, &mut groups, &mut found);
            continue;
        }
        let digits: String = word.chars().filter(char::is_ascii_digit).collect();
        if digits.len() >= 2 || word.starts_with('+') {
            run.push_str(&digits);
            groups += 1;
            // A long one alone is a number already: "0712345678", "555-1234".
            if digits.len() >= 7 && groups == 1 {
                found.push(std::mem::take(&mut run));
                groups = 0;
            }
        } else {
            close(&mut run, &mut groups, &mut found);
        }
    }
    close(&mut run, &mut groups, &mut found);
    found
}

/// The numbers the Mind was given, in the system prompt, their words and the notes; never in Fren's own lines.
#[derive(Debug, Clone, Default)]
pub struct Given(Vec<String>);

impl Given {
    pub fn from(messages: &[Message]) -> Self {
        Self(messages.iter().filter(|m| m.role != "assistant").flat_map(|m| phone_numbers(&m.content)).collect())
    }

    /// The same number, or the same past a country code: "+254 712 345 678" for "0712 345 678".
    fn has(&self, number: &str) -> bool {
        let tail = |digits: &str| digits[digits.len().saturating_sub(9)..].to_string();
        self.0.iter().any(|given| given == number || tail(given) == tail(number))
    }
}

/// Whether `line` has a phone number the Mind wasn't given.
pub fn makes_up(line: &str, given: &Given) -> bool {
    phone_numbers(line).iter().any(|number| !given.has(number))
}

/// Leaves out a made-up phone number as a reply streams: a sentence goes out as it's written until a digit comes, then
/// waits until it's whole. One that makes a number up goes no further, and if its start had gone out, it ends with
/// GUESSING.
pub struct NoMadeUpNumber {
    given: Given,
    sentence: String,
    /// How much of `sentence` has gone out.
    sent: usize,
    pub changed: bool,
}

impl NoMadeUpNumber {
    pub fn new(given: Given) -> Self {
        Self { given, sentence: String::new(), sent: 0, changed: false }
    }

    /// What of the reply can go out now.
    pub fn push(&mut self, piece: &str) -> String {
        self.sentence.push_str(piece);
        let mut out = String::new();
        while let Some(end) = sentence_end(&self.sentence) {
            let whole: String = self.sentence.drain(..end).collect();
            out.push_str(&self.ended(whole));
        }
        if !self.sentence.contains(|c: char| c.is_ascii_digit()) {
            out.push_str(&self.sentence[self.sent..]);
            self.sent = self.sentence.len();
        }
        out
    }

    /// The rest, once the reply is complete.
    pub fn finish(&mut self) -> Option<String> {
        let rest = std::mem::take(&mut self.sentence);
        let out = self.ended(rest);
        (!out.is_empty()).then_some(out)
    }

    fn ended(&mut self, whole: String) -> String {
        let sent = std::mem::take(&mut self.sent);
        if !makes_up(&whole, &self.given) {
            return whole[sent.min(whole.len())..].to_string();
        }
        self.changed = true;
        if whole[..sent.min(whole.len())].trim().is_empty() { String::new() } else { GUESSING.to_string() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_phone_numbers_not_years_times_or_prices() {
        assert_eq!(phone_numbers("Tunde's number is 0712 345 678."), ["0712345678"]);
        assert_eq!(phone_numbers("Call +254 712 345 678 or 555-1234."), ["254712345678", "5551234"]);
        assert_eq!(phone_numbers("(555) 123-4567"), ["5551234567"]);
        for none in [
            "It was invented in 1876.",
            "Between 2025 2026 it doubled.",
            "At 12:16 pm.",
            "It costs 10,000 shillings.",
            "About 384,400 kilometres away.",
            "Room 12 on floor 3.",
        ] {
            assert!(phone_numbers(none).is_empty(), "{none}");
        }
    }

    #[test]
    fn a_number_given_is_fine_with_or_without_its_country_code() {
        let given = Given::from(&[Message::user("Tunde's number is +254 712 345 678.".into())]);
        assert!(!makes_up("Call Tunde on 0712 345 678.", &given));
        assert!(makes_up("Call Tunde on 0733 999 111.", &given));
        // Fren's own line gives nothing: a number it made up before stays made up.
        let own = Given::from(&[Message::assistant(r#"{"say": "It's 0712 345 678."}"#.into())]);
        assert!(makes_up("It's 0712 345 678.", &own));
    }

    fn streamed(given: &Given, pieces: &[&str]) -> (String, bool) {
        let mut guard = NoMadeUpNumber::new(given.clone());
        let mut out: String = pieces.iter().map(|piece| guard.push(piece)).collect();
        out.push_str(&guard.finish().unwrap_or_default());
        (out, guard.changed)
    }

    #[test]
    fn a_made_up_number_goes_no_further() {
        let none = Given::default();
        // As once: its start had gone out, so it says it would be guessing.
        let (out, changed) = streamed(&none, &["Tunde's number ", "is 0712 ", "345 678. ", "Call him now."]);
        assert_eq!(out, format!("Tunde's number {GUESSING}Call him now."));
        assert!(changed);
        let (out, _) = streamed(&none, &["0712 345 678. ", "That's his."]);
        assert_eq!(out, "That's his.");
        // A time or a year waits for the end of its sentence, and goes.
        let (out, changed) = streamed(&none, &["It's 12:", "16 pm. ", "Built in 1876."]);
        assert_eq!((out.as_str(), changed), ("It's 12:16 pm. Built in 1876.", false));
    }

    #[test]
    fn a_sentence_goes_out_as_written_until_a_digit_comes() {
        let mut guard = NoMadeUpNumber::new(Given::default());
        assert_eq!(guard.push("Tunde's number "), "Tunde's number ");
        assert_eq!(guard.push("is 07"), "");
        assert_eq!(guard.push("12 345 678."), "");
        assert_eq!(guard.finish().as_deref(), Some(GUESSING));
    }
}
