//! Letters as text: Fren spelling a word or saying a letter when asked, its voice saying spelled letters one at a time,
//! and a word spelled to it, put back together.

use crate::text;

// Run together, Kokoro's letters came back from Fren's own hearing as one word ("J-U-M-B-O" as "JUMBO", "A-M-A-R-A"
// as "CHINO"); each letter its own sentence came back whole, and a pair as "double O", where "O. O." came back as one O.
const DOUBLE: &str = "double";

/// A word with a dash between its letters, as Fren writes a spelling: "jumbo" is "J-U-M-B-O".
pub fn spelled(word: &str) -> String {
    word.chars().filter(|c| c.is_alphanumeric()).map(|c| c.to_uppercase().to_string()).collect::<Vec<_>>().join("-")
}

/// A clause as Fren's voice says it, each run of spelled letters a letter at a time and two in a row as "double":
/// "Spelled J-U-M-B-O." becomes "Spelled J. U. M. B. O.", and "U-K-O-O" becomes "U. K. double O.".
pub fn for_voice(clause: &str) -> String {
    let tokens: Vec<&str> = clause.split_whitespace().collect();
    let mut out: Vec<String> = Vec::new();
    let mut i = 0;
    while i < tokens.len() {
        if let Some(letters) = dashed(tokens[i]) {
            out.push(said_apart(&letters));
            i += 1;
            continue;
        }
        let run = tokens[i..].iter().take_while(|token| letter(token).is_some()).count();
        let letters: Vec<char> = tokens[i..i + run].iter().filter_map(|token| letter(token)).collect();
        // "I, I, I…" is a stammer, not a spelling.
        if run >= 3 && letters.iter().any(|c| !matches!(c.to_ascii_uppercase(), 'I' | 'A')) {
            out.push(said_apart(&letters));
            i += run;
            continue;
        }
        out.push(tokens[i].to_string());
        i += 1;
    }
    out.join(" ")
}

/// The letters of a token that is only letters with dashes between: "J-U-M-B-O," but not "T-shirt" or "COVID-19".
fn dashed(token: &str) -> Option<Vec<char>> {
    let core = token.trim_matches(|c: char| !c.is_alphanumeric());
    let parts: Vec<&str> = core.split('-').collect();
    let single = |part: &&str| part.chars().count() == 1 && part.chars().all(|c| c.is_alphabetic());
    (parts.len() >= 2 && parts.iter().all(single)).then(|| parts.iter().filter_map(|part| part.chars().next()).collect())
}

/// The letter a token is, when it's a lone letter with nothing but punctuation around it: "J," or "O.".
fn letter(token: &str) -> Option<char> {
    let core = token.trim_matches(|c: char| !c.is_alphanumeric());
    let mut chars = core.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) if c.is_alphabetic() => Some(c),
        _ => None,
    }
}

/// Letters as Fren's voice says them: each its own sentence, and a pair as "double O".
fn said_apart(letters: &[char]) -> String {
    let upper: Vec<String> = letters.iter().map(|c| c.to_uppercase().to_string()).collect();
    let mut said = Vec::new();
    let mut i = 0;
    while i < upper.len() {
        if i + 1 < upper.len() && upper[i] == upper[i + 1] {
            said.push(format!("{DOUBLE} {}.", upper[i]));
            i += 2;
        } else {
            said.push(format!("{}.", upper[i]));
            i += 1;
        }
    }
    said.join(" ")
}

/// A word spelled to Fren, put back together.
#[derive(Debug, PartialEq)]
pub struct Spelled {
    /// The word with a capital first: spelled words are mostly names.
    pub word: String,
    /// How many words of what was said aren't the spelling or the words around one ("it's spelled", "no").
    pub besides: usize,
}

// Said around a spelling and nothing more: "No, it's spelled Z, U, R, I."
const AROUND: &[&str] = &[
    "no", "nope", "it's", "its", "it", "is", "spelled", "spelt", "spell", "spelling", "that's", "thats", "that", "the", "word", "name",
    "my", "like", "this", "so", "with", "a", "an", "as", "you", "say", "i", "said", "meant", "mean", "not", "okay", "ok", "right",
];
const CUES: &[&str] = &["spelled", "spelt", "spell", "spelling", "spells"];

/// The word spelled in `said`, if there's one: a run of three letters or more ("A A M A R A", "U, K, double O"), letters
/// with dashes ("Z-U-R-I"), or after "spelled" a word in capitals or two letters or more ("It's spelled ZURI").
pub fn heard(said: &str) -> Option<Spelled> {
    let tokens: Vec<&str> = said.split_whitespace().collect();
    let lower: Vec<String> = tokens.iter().map(|token| text::words(token).first().map_or(String::new(), |w| w.lower.clone())).collect();
    let cued = |at: usize| at > 0 && CUES.contains(&lower[at - 1].as_str());
    let mut i = 0;
    while i < tokens.len() {
        // Two letters with a dash are as often a term ("A-B testing") as a spelling.
        if let Some(letters) = dashed(tokens[i]).filter(|letters| letters.len() >= 3 || cued(i)) {
            return Some(spelling(&letters, &lower, i, i + 1));
        }
        let (letters, end) = run(&tokens, i);
        if letters.len() >= 3 || (letters.len() >= 2 && cued(i)) {
            return Some(spelling(&letters, &lower, i, end));
        }
        let core = tokens[i].trim_matches(|c: char| !c.is_alphanumeric());
        let capitals = core.chars().count() >= 2 && core.chars().all(|c| c.is_ascii_uppercase());
        if capitals && cued(i) {
            return Some(spelling(&core.chars().collect::<Vec<_>>(), &lower, i, i + 1));
        }
        i += 1;
    }
    None
}

/// The letters spelled from `at`, with "double O" as two O's, and where they end.
fn run(tokens: &[&str], at: usize) -> (Vec<char>, usize) {
    let mut letters = Vec::new();
    let mut i = at;
    while i < tokens.len() {
        let doubled = tokens[i].trim_matches(|c: char| !c.is_alphanumeric()).eq_ignore_ascii_case(DOUBLE);
        match (doubled, tokens.get(i + 1).and_then(|next| letter(next)), letter(tokens[i])) {
            (true, Some(c), _) => {
                letters.extend([c, c]);
                i += 2;
            }
            (false, _, Some(c)) => {
                letters.push(c);
                i += 1;
            }
            _ => break,
        }
    }
    (letters, i)
}

fn spelling(letters: &[char], lower: &[String], from: usize, to: usize) -> Spelled {
    let lowered: String = letters.iter().flat_map(|c| c.to_lowercase()).collect();
    let mut chars = lowered.chars();
    let word = chars.next().map(|first| first.to_uppercase().chain(chars).collect()).unwrap_or_default();
    let besides = lower
        .iter()
        .enumerate()
        .filter(|(i, word)| (*i < from || *i >= to) && !word.is_empty() && !AROUND.contains(&word.as_str()))
        .count();
    Spelled { word, besides }
}

/// What they asked Fren to say or spell, word for word.
#[derive(Debug, PartialEq)]
pub enum Asked {
    /// "Say A", "Repeat after me: good morning", "Pronounce Nairobi".
    Say(String),
    /// "Spell jumbo", "How do you spell Nairobi?".
    Spell(String),
}

// "Say what?", "Say it again" and "Say something" ask for something else.
const NOT_TO_SAY: &[&str] = &[
    "what",
    "that",
    "this",
    "it",
    "again",
    "something",
    "anything",
    "more",
    "less",
    "sorry",
    "so",
    "when",
    "who",
    "how",
    "why",
    "where",
    "which",
    "if",
    "you",
    "me",
    "something's",
    "nothing",
];
pub(crate) const LEADS: &[&str] = &["can", "could", "would", "will", "you", "please", "now", "just", "and", "ok", "okay", "fren"];

/// What `said` asks Fren to say or spell, when it asks only that: a letter, a word or two, or anything after "repeat
/// after me". Left to the Mind, "Say A" got "A is the first letter of the alphabet.".
pub fn asked(said: &str) -> Option<Asked> {
    let words = text::words(said);
    let lower: Vec<&str> = words.iter().map(|w| w.lower.as_str()).collect();
    if let Some(at) = lower.windows(3).position(|w| w == ["repeat", "after", "me"]) {
        let rest: Vec<&str> = words[at + 3..].iter().map(|w| w.text.as_str()).collect();
        return (!rest.is_empty() && rest.len() <= 12 && only_leads(&lower[..at])).then(|| Asked::Say(rest.join(" ")));
    }
    let first = lower.iter().position(|word| !LEADS.contains(word))?;
    let (verb, rest) = (lower[first], &words[first + 1..]);
    let mut rest: Vec<&str> = rest.iter().map(|w| w.text.as_str()).collect();
    let spell = match (verb, lower.get(first + 1..first + 3)) {
        ("spell", _) => true,
        ("how", Some(["do", "you"])) if lower.get(first + 3) == Some(&"spell") => {
            rest.drain(..3);
            true
        }
        ("say" | "pronounce", _) => false,
        _ => return None,
    };
    if rest.len() >= 2 && ["the letter", "the word", "the name"].contains(&rest[..2].join(" ").to_lowercase().as_str()) {
        rest.drain(..2);
    }
    let one = match rest.as_slice() {
        [word] => (*word).to_string(),
        [a, b] if verb == "pronounce" || spell => format!("{a} {b}"),
        _ => return None,
    };
    if NOT_TO_SAY.contains(&one.to_lowercase().as_str()) || one.chars().any(|c| c.is_ascii_digit()) {
        return None;
    }
    Some(if spell { Asked::Spell(one) } else { Asked::Say(one) })
}

fn only_leads(words: &[&str]) -> bool {
    words.iter().all(|word| LEADS.contains(word))
}

/// What Fren says for what was asked: the words, or the spelling then the word. "J-U-M-B-O. Jumbo."
pub fn reply(asked: &Asked) -> String {
    match asked {
        Asked::Say(words) => sentence(words),
        Asked::Spell(word) => format!("{}. {}", spelled(word), sentence(word)),
    }
}

/// Words as a sentence of their own: a capital first, a full stop last unless they end in a mark already.
fn sentence(words: &str) -> String {
    let mut chars = words.trim().chars();
    let Some(first) = chars.next() else { return String::new() };
    let said: String = first.to_uppercase().chain(chars).collect();
    if said.ends_with(['.', '!', '?']) { said } else { format!("{said}.") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_word_is_spelled_with_dashes() {
        assert_eq!(spelled("jumbo"), "J-U-M-B-O");
        assert_eq!(spelled("Zuri"), "Z-U-R-I");
    }

    #[test]
    fn the_voice_says_spelled_letters_one_at_a_time() {
        assert_eq!(for_voice("Jumbo is spelled J-U-M-B-O."), "Jumbo is spelled J. U. M. B. O.");
        assert_eq!(for_voice("J, U, M, B, O."), "J. U. M. B. O.");
        assert_eq!(for_voice("U-K-O-O"), "U. K. double O.");
        assert_eq!(for_voice("B-O-O-K-K-E-E-P-E-R"), "B. double O. double K. double E. P. E. R.");
        assert_eq!(for_voice("Q. A. D. I."), "Q. A. D. I.");
    }

    #[test]
    fn the_voice_leaves_words_that_only_look_like_letters() {
        for clause in ["I need a T-shirt.", "Plan A, B and C.", "COVID-19 is over.", "An X-ray, then.", "I am a person."] {
            assert_eq!(for_voice(clause), clause);
        }
    }

    #[test]
    fn a_spelling_heard_or_typed_is_put_back_together() {
        let word = |said: &str| heard(said).map(|spelled| spelled.word);
        assert_eq!(word("A A M A R A").as_deref(), Some("Aamara"), "as Fren's hearing wrote the owner spelling Amara");
        assert_eq!(word("No, it's spelled Z, U, R, I.").as_deref(), Some("Zuri"));
        assert_eq!(word("It's U K double O").as_deref(), Some("Ukoo"));
        assert_eq!(word("J-U-M-B-O").as_deref(), Some("Jumbo"));
        assert_eq!(word("It's spelled ZURI.").as_deref(), Some("Zuri"));
        assert_eq!(word("spelled R U N").as_deref(), Some("Run"));
    }

    #[test]
    fn letters_in_everyday_talk_arent_a_spelling() {
        for said in
            ["I like A and B.", "We met in the USA.", "Plan A, B and C.", "I need a T-shirt.", "Is it ZURI?", "A B", "We did A-B testing."]
        {
            assert_eq!(heard(said), None, "{said}");
        }
    }

    #[test]
    fn a_spelling_says_how_much_else_was_said() {
        assert_eq!(heard("No, it's spelled Z, U, R, I.").unwrap().besides, 0);
        assert_eq!(heard("My company is Z U R I and we move money").unwrap().besides, 5);
    }

    #[test]
    fn asked_to_say_or_spell_it_does_just_that() {
        assert_eq!(asked("Say A"), Some(Asked::Say("A".into())));
        assert_eq!(asked("Repeat after me. B"), Some(Asked::Say("B".into())));
        assert_eq!(asked("Repeat after me: good morning, everyone"), Some(Asked::Say("good morning everyone".into())));
        assert_eq!(asked("Can you say the letter Q?"), Some(Asked::Say("Q".into())));
        assert_eq!(asked("Pronounce Nairobi."), Some(Asked::Say("Nairobi".into())));
        assert_eq!(asked("Spell jumbo."), Some(Asked::Spell("jumbo".into())));
        assert_eq!(asked("How do you spell Nairobi?"), Some(Asked::Spell("Nairobi".into())));
        assert_eq!(asked("Fren, spell the word giraffe."), Some(Asked::Spell("giraffe".into())));
    }

    #[test]
    fn other_asks_with_say_or_spell_go_to_the_mind() {
        for said in [
            "Say something funny.",
            "Say hi to my mum for me.",
            "Say what?",
            "Say it again.",
            "Spell it out for me.",
            "That spells trouble.",
            "I'd say no.",
            "Say 20.",
            "What did you say?",
        ] {
            assert_eq!(asked(said), None, "{said}");
        }
    }

    #[test]
    fn the_reply_is_the_words_or_the_spelling_then_the_word() {
        assert_eq!(reply(&Asked::Say("A".into())), "A.");
        assert_eq!(reply(&Asked::Say("good morning everyone".into())), "Good morning everyone.");
        assert_eq!(reply(&Asked::Spell("jumbo".into())), "J-U-M-B-O. Jumbo.");
    }
}
