//! Advice from what others found (contract v2.42): asked what to do about a problem, a small Mind says what anyone
//! would, so the engine looks the general question up first and the Mind answers from that. The Mind writes the search
//! in a call of its own, and the engine checks it: nothing about them goes online. Asking and fetching are the engine's.

use serde_json::Value;

use crate::Message;
use crate::lookup::{Found, Outcome};
use crate::text;

// Asking what to do, whether or not it ends on a "?".
const ASKS: &[&str] = &[
    "i don't know how",
    "i dont know how",
    "i do not know how",
    "i don't know what to",
    "i dont know what to",
    "i do not know what to",
    "i'm not sure how",
    "im not sure how",
    "i'm not sure what to",
    "im not sure what to",
    "i need to know how",
    "i want to know how",
    "i need advice",
    "how do i",
    "how can i",
    "how should i",
    "how am i going to",
    "what should i",
    "what do i do",
    "what would you do",
    "what's the best way",
    "what is the best way",
    "any advice",
    "any ideas",
];
// Words inside an ask that leave it one: "I just don't know how", "how do I even".
const INSIDE: &[&str] = &["just", "really", "even", "still", "honestly", "actually"];
// About Fren itself, which no page answers: "How do I change your voice?"
const ITS_OWN: &[&str] = &["you", "your", "yourself", "fren"];
// The ask that names Fren and is still about them.
const TO_IT: &str = "what would you do";

/// Whether the words ask what to do about something of theirs, in any sentence of them.
pub fn asked(said: &str) -> bool {
    let words: Vec<String> = text::words(said).into_iter().map(|word| word.lower).filter(|word| !INSIDE.contains(&word.as_str())).collect();
    let plain = format!(" {} ", words.join(" "));
    let Some(ask) = ASKS.iter().find(|ask| plain.contains(&format!(" {ask} "))) else { return false };
    *ask == TO_IT || !words.iter().any(|word| ITS_OWN.contains(&word.as_str()))
}

/// What the Mind reads to write the search, with the talk so far after it. Asked for the lookup and the answer in one
/// reply, the 4B left the search empty, and the engine looked up their own words.
pub const SEARCH: &str = "Someone is asking a friend for advice. Write the web search that would find what people who solved \
this problem did: the general question behind what they ask now, in six to ten words. What was said earlier only tells \
you what they mean; if they've moved on to something else, search for that. Leave out anything about the person: no \
names, no project names, no places they named. Reply with JSON: {\"search\": \"...\"}";

// As much of the talk as says what "it" is: with more, the search stayed on what they'd talked about before.
const TALK_CHARS: usize = 600;

/// The talk the search is written from: the lines of `history` as spoken, without the notes under them, then theirs.
pub fn talk(history: &[Message], said: &str) -> String {
    talk_within(history, said, TALK_CHARS)
}

/// The talk as `talk` gives it, with up to `most` characters of what came before.
pub fn talk_within(history: &[Message], said: &str, most: usize) -> String {
    let spoken = |message: &Message| match message.role {
        "user" => message.content.lines().next().map(|line| format!("They: {line}")),
        "assistant" => serde_json::from_str::<Value>(&message.content).ok()?.get("say")?.as_str().map(|say| format!("Friend: {say}")),
        _ => None,
    };
    let earlier = history.iter().filter_map(spoken).collect::<Vec<_>>().join("\n");
    let start = earlier.len().saturating_sub(most);
    let earlier = &earlier[earlier.ceil_char_boundary(start)..];
    if earlier.is_empty() { format!("They ask now: {said}") } else { format!("Earlier:\n{earlier}\n\nThey ask now: {said}") }
}

// A search this short names no problem, and one this long is their words again.
const FEWEST_WORDS: usize = 3;
const MOST_WORDS: usize = 20;
// Whom a search is about when it's about them.
const THEIRS: &[&str] = &["i", "i'm", "i've", "me", "my", "mine", "we", "our", "us"];

/// The search the Mind wrote, if it can go online: of a search's length, not about them, and with none of the `names`
/// they've told Fren (people, their own, words taught) in it.
pub fn search(written: &str, names: &[String]) -> Option<String> {
    let query = written.trim().trim_matches(['"', '\u{201c}', '\u{201d}', '.', '?', '!']).trim();
    let words = text::words(query);
    let plain = format!(" {} ", words.iter().map(|word| word.lower.as_str()).collect::<Vec<_>>().join(" "));
    let named = names.iter().any(|name| {
        let name = text::words(name).into_iter().map(|word| word.lower).collect::<Vec<_>>().join(" ");
        !name.is_empty() && plain.contains(&format!(" {name} "))
    });
    // "US" written so is the country, as in a lookup the Mind chose.
    let theirs = words.iter().any(|word| THEIRS.contains(&word.lower.as_str()) && word.text != "US");
    ((FEWEST_WORDS..=MOST_WORDS).contains(&words.len()) && !named && !theirs).then(|| query.to_string())
}

/// What goes under their words when the search found something; none when it didn't, and Fren answers as it would have.
pub fn note(query: &str, outcome: &Outcome) -> Option<String> {
    let Outcome::Found(found) = outcome else { return None };
    Some(found_note(query, found))
}

fn found_note(query: &str, found: &Found) -> String {
    format!(
        "(They want your advice, so you just looked \"{query}\" up online. {} Tell them what you'd do in their place and why, \
         with one specific thing from what you found, and say where it's from. Don't say their problem back, and don't add \
         names, numbers or dates it doesn't give.)",
        found.lines()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asking_what_to_do_is_told_anywhere_in_what_they_say() {
        assert!(asked("People can crack the application and make it free forever. So, I don't know how I'm going to monetize it."));
        assert!(asked("I'm not facing any challenge. I just need to know how to monetize it. You're not even helping."));
        assert!(asked("My landlord wants to raise my rent by a third, what should I do?"));
        assert!(asked("I keep waking up at 3 am and I can't fall back asleep, any advice?"));
        assert!(asked("She wants to move and I don't. What would you do?"));
        assert!(!asked("How do I change your voice?"), "about Fren itself");
        assert!(!asked("I didn't know how to get home so we walked all the way from the market"));
        assert!(!asked("What's the capital of Kenya?") && !asked("Work was fine."));
    }

    #[test]
    fn a_search_goes_online_only_without_them_in_it() {
        let names = ["Tobi".to_string(), "Ukoo Network".to_string()];
        assert_eq!(
            search("\"how to get a child to do homework independently\"", &names).as_deref(),
            Some("how to get a child to do homework independently")
        );
        assert_eq!(search("how to get Tobi to do homework alone", &names), None, "a name they told");
        assert_eq!(search("how to monetize the ukoo network app", &names), None, "a name of two words, in any case");
        assert_eq!(search("how do I keep my app from being cracked", &names), None, "about them");
        assert!(search("how to sell software in the US without a company", &names).is_some(), "the country, not them");
        assert_eq!(search("monetization", &names), None, "too short to name a problem");
        assert_eq!(search(&"word ".repeat(21), &names), None);
        assert_eq!(search("", &names), None);
    }

    #[test]
    fn the_talk_ends_on_their_words_and_keeps_its_end_when_long() {
        let theirs = Message::user(crate::contract::message(
            "I'm shipping an offline app.",
            &["They live in Lagos.".to_string()],
            Some("(A note.)"),
        ));
        let before = [theirs, Message::assistant(r#"{"say": "Shipping is the hard part.", "do": []}"#.to_string())];
        assert_eq!(
            talk(&before, "How do I monetize it?"),
            "Earlier:\nThey: I'm shipping an offline app.\nFriend: Shipping is the hard part.\n\nThey ask now: How do I monetize it?"
        );
        let long = [Message::user("é".repeat(2_000))];
        let cut = talk(&long, "How do I sell it?");
        assert!(cut.len() <= TALK_CHARS + 60 && cut.ends_with("They ask now: How do I sell it?"));
        assert_eq!(talk(&[], "How do I sell it?"), "They ask now: How do I sell it?");
    }

    #[test]
    fn nothing_found_leaves_no_note() {
        assert_eq!(note("how to sell offline software", &Outcome::Nothing), None);
        assert_eq!(note("how to sell offline software", &Outcome::Failed), None);
        let note = note("how to sell offline software", &Outcome::Found(Found::default())).unwrap();
        assert!(note.starts_with("(They want your advice, so you just looked \"how to sell offline software\" up online."));
    }
}
