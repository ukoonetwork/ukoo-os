//! Whether two pieces of text say the same thing, for memories and for what Fren has already said, and the phrases that
//! ask something of it, found in what's said.

use std::collections::HashSet;

// Words that say nothing about what a memory is about, left out when two are compared.
const FILLER: &[&str] = &[
    "person",
    "fren",
    // Its former name, in older memories.
    "pebble",
    "they",
    "their",
    "them",
    "this",
    "that",
    "with",
    "from",
    "about",
    "also",
    "have",
    "been",
    "were",
    "what",
    "when",
    "which",
    "said",
    "talked",
    "mentioned",
    "discussed",
];
// Short words that say nothing about what a memory is about, beside FILLER, for pieces too short for `same`.
const SMALL: &[&str] = &[
    "the", "and", "for", "are", "was", "has", "had", "not", "but", "you", "she", "him", "her", "his", "its", "our", "who", "how", "why",
    "did", "got", "too", "can", "all", "any", "now", "told", "noted", "asked",
];

/// The sounds people make while they look for the next word: a line ending on one isn't finished, and one said alone
/// isn't a turn.
pub const HESITATIONS: &[&str] = &["uh", "um", "uhm", "er", "erm", "ehm", "öhm"];

/// Whether two pieces say the same: at least three words in common, most of the shorter one's. A fact and the summary
/// sentence it came from are seldom word for word ("likes beans, chapati…", "listed … beans, chapati…").
pub fn same(a: &str, b: &str) -> bool {
    let words = |text: &str| -> HashSet<String> {
        text.split(|c: char| !c.is_alphanumeric() && c != '\'')
            .map(str::to_lowercase)
            .filter(|word| word.len() >= 4 && !FILLER.contains(&word.as_str()))
            .collect()
    };
    let (a, b) = (words(a), words(b));
    let shared = a.intersection(&b).count();
    shared >= 3 && shared * 2 >= a.len().min(b.len())
}

/// Whether every word that says what `piece` is about is already in `given`. A short fact and the summary sentence it
/// came from ("The zip on the red tent is broken") share too few long words for `same`, and filled both of a message's
/// places.
pub fn adds_nothing(piece: &str, given: &str) -> bool {
    let words = |text: &str| -> HashSet<String> {
        text.split(|c: char| !c.is_alphanumeric() && c != '\'')
            .map(str::to_lowercase)
            .filter(|word| {
                (word.len() >= 3 || word.chars().any(|c| c.is_ascii_digit()))
                    && !FILLER.contains(&word.as_str())
                    && !SMALL.contains(&word.as_str())
            })
            .collect()
    };
    let piece = words(piece);
    !piece.is_empty() && piece.is_subset(&words(given))
}

/// Whether a fact is Fren's own words rather than theirs: more of its words only Fren told than they told. A question
/// tells nothing: asked "What's the capital of Australia?", the Mind kept Fren's "The capital of Australia is Canberra.".
pub fn its_own(fact: &str, theirs: &[impl AsRef<str>], its: &[impl AsRef<str>]) -> bool {
    let said: HashSet<String> = theirs.iter().flat_map(|line| stems(line.as_ref())).collect();
    let only_its: HashSet<String> = telling(its).difference(&said).cloned().collect();
    let fact = stems(fact);
    fact.intersection(&only_its).count() > fact.intersection(&telling(theirs)).count()
}

/// Whether `reply` puts right something `said` told, for `fact`: the fact has a word of the reply's that `said` lacks.
pub fn puts_right(fact: &str, reply: &str, said: &str) -> bool {
    let fact = stems(fact);
    stems(reply).difference(&stems(said)).any(|word| fact.contains(word))
}

/// The stems of the sentences in `lines` that tell, not ask: a word Fren only asked about can be part of their answer.
fn telling(lines: &[impl AsRef<str>]) -> HashSet<String> {
    lines
        .iter()
        .flat_map(|line| line.as_ref().split_inclusive(['.', '!', '?']))
        .filter(|sentence| !sentence.trim_end().ends_with('?'))
        .flat_map(stems)
        .collect()
}

/// The words that say what `text` is about, as stems.
fn stems(text: &str) -> HashSet<String> {
    let text = text.to_lowercase().replace('\u{2019}', "'");
    text.split(|c: char| !c.is_alphanumeric() && c != '\'')
        .map(|word| word.trim_matches('\'').trim_end_matches("'s"))
        .filter(|word| (word.len() >= 3 || word.chars().any(|c| c.is_ascii_digit())) && !FILLER.contains(word) && !SMALL.contains(word))
        .map(stem)
        .collect()
}

/// A word without the endings of its forms, roughly: "calls", "called" and "calling" are all "call", and "21st" is "21".
fn stem(word: &str) -> String {
    let ordinal = ["st", "nd", "rd", "th"].iter().find_map(|ending| word.strip_suffix(ending));
    if let Some(number) = ordinal.filter(|number| !number.is_empty() && number.chars().all(|c| c.is_ascii_digit())) {
        return number.to_string();
    }
    let mut stem = match (word.strip_suffix("ies"), word.strip_suffix('s')) {
        (Some(rest), _) if rest.len() >= 2 => format!("{rest}y"),
        (_, Some(rest)) if rest.len() >= 3 && !rest.ends_with('s') => rest.to_string(),
        _ => word.to_string(),
    };
    if let Some(rest) = ["ing", "ed"].iter().find_map(|ending| stem.strip_suffix(ending)).filter(|rest| rest.len() >= 3) {
        stem = rest.to_string();
    }
    if stem.len() > 3 && stem.ends_with('e') {
        stem.pop();
    }
    stem
}

/// A word as said: as written, in lower case, and whether a comma, a full stop or the like came straight after it.
pub struct Word {
    pub text: String,
    pub lower: String,
    pub ends_clause: bool,
    /// A full stop, a question mark, an exclamation mark or a semicolon came straight after it: not a comma or a colon.
    pub ends_sentence: bool,
}

/// What's said as words, without the punctuation around each.
pub fn words(text: &str) -> Vec<Word> {
    text.split_whitespace()
        .filter_map(|chunk| {
            let word = chunk.trim_matches(|c: char| !c.is_alphanumeric());
            let end = chunk.trim_end_matches(['"', '\'', ')', '\u{201d}']);
            let ends_sentence = end.ends_with(['.', ';', '!', '?']);
            let ends_clause = ends_sentence || end.ends_with([',', ':']);
            (!word.is_empty()).then(|| Word {
                text: word.to_string(),
                lower: word.to_lowercase().replace('\u{2019}', "'"),
                ends_clause,
                ends_sentence,
            })
        })
        .collect()
}

/// The words in lower case with a space before and after each, for finding a phrase as whole words.
fn spaced(words: &[Word]) -> String {
    format!(" {} ", words.iter().map(|word| word.lower.as_str()).collect::<Vec<_>>().join(" "))
}

/// A phrase as written, and as speech recognition also writes it: "there's" and "what's" spelled out, or without the
/// apostrophe.
fn forms(phrase: &str) -> Vec<String> {
    let mut forms = vec![phrase.to_string()];
    for form in
        [phrase.replace("there's", "there is").replace("what's", "what is"), phrase.replace("there's", "theres").replace("what's", "whats")]
    {
        if !forms.contains(&form) {
            forms.push(form);
        }
    }
    forms
}

/// Whether the words hold one of `phrases`, in any of its forms, as whole words.
pub fn holds_any(words: &[Word], phrases: &[&str]) -> bool {
    let spaced = spaced(words);
    phrases.iter().flat_map(|phrase| forms(phrase)).any(|phrase| spaced.contains(&format!(" {phrase} ")))
}

/// The words after the earliest of `phrases` (the longest of those starting there), up to the end of the clause, a word
/// in `ends`, or `most` words. None when no phrase is there; empty when the phrase ends its clause: "Look it up."
pub fn after(words: &[Word], phrases: &[&str], ends: &[&str], most: usize) -> Option<String> {
    let (_, next) = phrase_at(words, phrases)?;
    Some(topic_from(words, next, ends, most))
}

/// Like `after`, for a phrase said as a request: at the start of what's said or of a clause, or straight after one of
/// `leads` ("can you", "please", "help me"). "Find out when the bus comes" asks; "I'll find out tomorrow" doesn't.
pub fn asked_after(words: &[Word], phrases: &[&str], leads: &[&str], ends: &[&str], most: usize) -> Option<String> {
    let (first, next) = phrase_at(words, phrases)?;
    let asks = first == 0 || words[first - 1].ends_clause || leads.iter().any(|lead| led_by(&words[..first], lead));
    asks.then(|| topic_from(words, next, ends, most))
}

/// Whether the words end with `lead`, a word or a few: "help me".
fn led_by(before: &[Word], lead: &str) -> bool {
    let lead: Vec<&str> = lead.split(' ').collect();
    before.len() >= lead.len() && before[before.len() - lead.len()..].iter().zip(&lead).all(|(word, lead)| word.lower == *lead)
}

/// Where the earliest of `phrases` is in the words, the longest of those starting there ("stop following the news on",
/// not "stop following"): the index of its first word, and of the word after it.
fn phrase_at(words: &[Word], phrases: &[&str]) -> Option<(usize, usize)> {
    let spaced = spaced(words);
    let (at, phrase) = phrases
        .iter()
        .flat_map(|phrase| forms(phrase))
        .filter_map(|phrase| spaced.find(&format!(" {phrase} ")).map(|at| (at, phrase)))
        .min_by_key(|(at, phrase)| (*at, std::cmp::Reverse(phrase.len())))?;
    // The spaced text holds one space before each word, so counting them gives where the phrase starts and ends.
    let first = spaced[..at + 1].matches(' ').count() - 1;
    let next = spaced[..at + 1 + phrase.len()].matches(' ').count();
    Some((first, next))
}

/// The words from `next` up to the end of the clause, a word in `ends`, or `most` words: none when the phrase before
/// them ended its clause.
fn topic_from(words: &[Word], next: usize, ends: &[&str], most: usize) -> String {
    if words[next - 1].ends_clause {
        return String::new();
    }
    let mut topic: Vec<&str> = Vec::new();
    for word in &words[next.min(words.len())..] {
        if ends.contains(&word.lower.as_str()) || topic.len() == most {
            break;
        }
        topic.push(&word.text);
        if word.ends_clause {
            break;
        }
    }
    topic.join(" ")
}

/// The first `most` bytes of `text`, cut where a character starts.
pub fn cut(text: &str, most: usize) -> String {
    let mut end = most.min(text.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_string()
}

/// Whether `said` holds one of `phrases` as whole words, whatever the case and punctuation: "the time", not "overtime".
pub fn says_any(said: &str, phrases: &[&str]) -> bool {
    let words: Vec<String> = said
        .to_lowercase()
        .replace('\u{2019}', "'")
        .split(|c: char| !(c.is_alphanumeric() || c == '\''))
        .filter(|word| !word.is_empty())
        .map(str::to_string)
        .collect();
    let lower = format!(" {} ", words.join(" "));
    phrases.iter().any(|phrase| lower.contains(&format!(" {phrase} ")))
}

// Said around an ask, whoever catches it: "anyways, let's carry on".
const AROUND_ASKS: &[&str] = &["let's", "lets", "anyway", "anyways"];
// What a reading ask is about, said after it: "continue reading the book".
const ASKED_ABOUT: &[&[&str]] = &[
    &["the", "book"],
    &["this", "book"],
    &["my", "book"],
    &["the", "lesson"],
    &["this", "lesson"],
    &["the", "document"],
    &["this", "document"],
];

/// An ask as it may have been said, in the forms a catcher matches its phrases against: lower case, without the words
/// around it that don't change it (`beside`). The whole line; what follows a word or two said to call someone ("Frank,
/// continue", its name misheard); the last sentence ("…, anyways. Let's continue reading the book."); a phrase said
/// twice said once ("go on, go on"); "continued" as the "continue" it was; and without what it's about at its end.
pub fn ask_forms(said: &str, beside: &[&str]) -> Vec<String> {
    let all = words(said);
    let lower = |words: &[Word]| -> Vec<String> { words.iter().map(|word| word.lower.clone()).collect() };
    let last = said.trim().trim_end_matches(['.', '!', '?']).rsplit(['.', '!', '?']).next().unwrap_or_default();
    let mut spans = vec![lower(&all), lower(&words(last))];
    if let Some(called) = all.iter().take(2).position(|word| word.ends_clause)
        && called + 1 < all.len()
    {
        spans.push(lower(&all[called + 1..]));
    }
    let mut forms: Vec<String> = Vec::new();
    for form in spans.into_iter().flat_map(|span| ask_form(span, beside)) {
        if !forms.contains(&form) {
            forms.push(form);
        }
    }
    forms
}

/// A span of words as an ask: whole, and without what it's about at its end when it ends on that.
fn ask_form(span: Vec<String>, beside: &[&str]) -> Vec<String> {
    let around = |word: &String| beside.contains(&word.as_str()) || AROUND_ASKS.contains(&word.as_str());
    let trimmed = |mut words: Vec<String>| {
        while words.first().is_some_and(around) {
            words.remove(0);
        }
        while words.last().is_some_and(around) {
            words.pop();
        }
        words
    };
    let mut words = trimmed(span);
    let half = words.len() / 2;
    if half > 0 && words.len() % 2 == 0 && words[..half] == words[half..] {
        words.truncate(half);
    }
    if let Some(first) = words.first_mut().filter(|first| *first == "continued") {
        *first = "continue".to_string();
    }
    let ends_on =
        |about: &[&str]| words.len() > about.len() && words[words.len() - about.len()..].iter().zip(about).all(|(word, own)| word == own);
    let mut forms = vec![words.clone()];
    if let Some(about) = ASKED_ABOUT.iter().find(|about| ends_on(about)) {
        forms.push(trimmed(words[..words.len() - about.len()].to_vec()));
    }
    forms.into_iter().filter(|form| !form.is_empty()).map(|form| form.join(" ")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fact_and_its_summary_sentence_are_the_same() {
        assert!(same(
            "The person likes beans, chapati, rice, and beef",
            "The person listed their preferences as beans, chapati, rice, and beef"
        ));
        assert!(same(
            "The person works at Surrey and is dealing with a client's inquiries about APIs",
            "The person talked about feeling overwhelmed with work at Surrey and a client's inquiries about APIs"
        ));
        assert!(!same(
            "The person also mentioned receiving a visa response and considering attending DevCon in India",
            "Told jokes, explained a Sherlock Holmes story, and discussed visa and DevCon plans"
        ));
        assert!(!same(
            "Amara is working on the mind and brain for the drones",
            "Amara has been building a solar water pump since February"
        ));
    }

    #[test]
    fn a_piece_with_nothing_new_adds_nothing() {
        assert!(adds_nothing("They told Fren the zip on the red tent is broken.", "The zip on the red tent is broken"));
        assert!(!adds_nothing("The blue tent is broken", "The red tent is broken"));
        assert!(!adds_nothing("The demo moved to 13 November", "The demo moved to 12 November"));
        assert!(!adds_nothing("Baraka loves pilau but hates rice", "Baraka loves pilau"));
    }

    #[test]
    fn a_fact_from_its_answer_is_its_own() {
        let asked = ["How much notice do we need to give to end the Kibo Foods agreement?"];
        let answered = ["Typically, you need at least 30 days' notice to terminate a commercial agreement like this. That gives Wanjiku \
                         time to process the final invoices and make sure everything is in order."];
        assert!(its_own("Typically, you need at least 30 days' notice to terminate a commercial agreement like this.", &asked, &answered));
        assert!(its_own("The Kibo Foods agreement needs 30 days' notice to end.", &asked, &answered), "their words around its answer");
        assert!(its_own("The capital of Australia is Canberra.", &["What's the capital of Australia?"], &["Canberra, not Sydney."]));
        let gift = ["Should I bring a gift to Amina's wedding on Saturday?"];
        assert!(!its_own("Amina's wedding is on Saturday.", &gift, &["Yes, a small gift is a kind touch."]), "what their question tells");
    }

    #[test]
    fn a_fact_they_told_stays_theirs_beside_its_words() {
        let told = ["My mum calls every Sunday evening from Kisumu.", "She turns seventy in March."];
        let said = [
            "That's lovely, a weekly call with your mother keeps you close even from far away.",
            "Seventy in March! You could plan a surprise for her.",
        ];
        assert!(!its_own("Person's mother calls every Sunday evening from Kisumu.", &told, &said));
        assert!(!its_own("Person's mother turns seventy in March.", &told, &said), "with its word for her");
        assert!(its_own("The person could plan a surprise for their mother.", &told, &said));
        let sleep = ["I've been sleeping badly since I started night shifts at the hospital."];
        let advice = ["Night shifts are hard on sleep. Blackout curtains help most people."];
        assert!(!its_own("Person has been sleeping badly since starting night shifts at the hospital.", &sleep, &advice));
        assert!(its_own("Blackout curtains help most people sleep.", &sleep, &advice));
        let answered = ["I'm off to the market later.", "Mama Rehema's, the one by the bus stop."];
        let asked = ["Nice. Which stall do you buy your vegetables from?", "Mama Rehema's by the bus stop, got it."];
        assert!(!its_own("The person buys vegetables from Mama Rehema's stall by the bus stop.", &answered, &asked), "what it asked");
    }

    #[test]
    fn a_reply_puts_right_what_its_words_add() {
        let (said, reply) = ("Zawadi turns five on 20 November.", "No, it's the 21st.");
        assert!(puts_right("Zawadi's birthday is on the 21st of November.", reply, said));
        assert!(!puts_right("Zawadi turns five on 20 November.", reply, said), "nothing of the reply's");
        assert!(!puts_right("Zawadi turns five on 20 November.", "Zawadi turns five, yes.", said), "nothing the reply adds");
    }

    #[test]
    fn a_words_forms_are_one_stem() {
        assert_eq!(["calls", "called", "calling", "call"].map(stem), ["call"; 4]);
        assert_eq!(["invoices", "invoice"].map(stem), ["invoic"; 2]);
        assert_eq!(["deliveries", "delivery"].map(stem), ["delivery"; 2]);
        assert_eq!(["need", "bus", "process", "red"].map(stem), ["need", "bus", "process", "red"], "no ending to take off");
        assert_eq!(["21st", "21", "2nd", "path"].map(stem), ["21", "21", "2", "path"]);
    }

    #[test]
    fn an_ask_is_read_as_it_was_said() {
        let beside = &["fren", "friend", "yeah", "please", "okay"];
        let forms = |said: &str| ask_forms(said, beside);
        assert!(forms("Frank, continue.").contains(&"continue".to_string()), "called by a name misheard");
        assert!(forms("Friend continued reading.").contains(&"continue reading".to_string()));
        assert!(forms("Go on, go on.").contains(&"go on".to_string()));
        assert!(forms("Yeah, continue reading the book.").contains(&"continue reading".to_string()));
        let last = forms("There's a lot of things wrong with Dolingo, anyways. Anyways, let's continue reading the book.");
        assert!(last.contains(&"continue reading".to_string()), "{last:?}");
        assert_eq!(forms("okay please"), Vec::<String>::new());
        assert_eq!(forms("Read me the book."), ["read me the book", "read me"], "whole, and without what it's about");
    }
}
