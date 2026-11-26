//! How a reply is cut into clauses for Fren's voice, and its words made ready for Kokoro: text only, no sound.

use ukoo_core::spelling;

/// The words without the marks Markdown adds, which Kokoro would otherwise read out.
pub(crate) fn speakable(clause: &str) -> String {
    let words: String = clause.chars().map(|c| if matches!(c, '*' | '#' | '`' | '_' | '|' | '>' | '[' | ']') { ' ' } else { c }).collect();
    let words = words.trim_start().trim_start_matches(['-', '•']).trim();
    words.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Kokoro reads English through espeak-ng, which says "Ukoo" as YOO-koo; "Oo-koh" is the nearest it gets to oo-KOH.
/// Spelled letters go one at a time (ukoo_core::spelling).
pub(crate) fn for_kokoro(clause: &str) -> String {
    spelling::for_voice(clause).replace("Ukoo", "Oo-koh")
}

/// The words on either side of each em dash, said with a bip between them: Kokoro stumbles on the dash itself.
pub(crate) fn at_dashes(clause: &str) -> Vec<&str> {
    clause.split('\u{2014}').map(str::trim).filter(|words| !words.is_empty()).collect()
}

/// The words on either side of each em dash, as `at_dashes(&speakable(clause))` gives them, each with where it ends on
/// the page for a clause that ends at `end`: at its own dash. All end at `end` when the written clause parts another way.
pub(crate) fn dash_ends(clause: &str, end: usize) -> Vec<usize> {
    let spoken = at_dashes(&speakable(clause)).len();
    let mut at = end.saturating_sub(clause.chars().count());
    let mut ends = Vec::new();
    for part in clause.split('\u{2014}') {
        if !speakable(part).is_empty() {
            ends.push((at + part.trim_end().chars().count()).min(end));
        }
        at += part.chars().count() + 1;
    }
    if ends.len() != spoken {
        return vec![end; spoken];
    }
    if let Some(last) = ends.last_mut() {
        *last = end;
    }
    ends
}

/// A clause for the voice, and where it ends in the words it was cut from, in characters (Unicode code points).
#[derive(Debug, PartialEq)]
pub struct Clause {
    pub words: String,
    pub end: usize,
}

/// Cuts a streamed reply into clauses for the voice, so speech starts before the whole reply is written.
#[derive(Default)]
pub struct Clauses {
    text: String,
    /// Whether the first clause has gone. Until it has, a clause can end sooner, so the first sound comes sooner.
    started: bool,
    /// Characters taken out of `text` so far, so each clause knows where it ends.
    taken: usize,
}

impl Clauses {
    /// Adds a piece of the reply and returns the clauses it finished.
    pub fn push(&mut self, piece: &str) -> Vec<String> {
        self.clauses(piece).into_iter().map(|clause| clause.words).collect()
    }

    /// The same, with where each ends.
    pub fn clauses(&mut self, piece: &str) -> Vec<Clause> {
        self.text.push_str(piece);
        let mut done = Vec::new();
        while let Some(end) = clause_end(&self.text, !self.started) {
            let clause: String = self.text.drain(..end).collect();
            let end = self.taken + clause.trim_end().chars().count();
            self.taken += clause.chars().count();
            if !clause.trim().is_empty() {
                done.push(Clause { words: clause.trim().to_string(), end });
                self.started = true;
            }
        }
        done
    }

    /// Whatever is left once the reply is complete.
    pub fn finish(&mut self) -> Option<String> {
        self.rest().map(|clause| clause.words)
    }

    /// The same, with where it ends.
    pub fn rest(&mut self) -> Option<Clause> {
        let rest = std::mem::take(&mut self.text);
        let end = self.taken + rest.trim_end().chars().count();
        self.taken += rest.chars().count();
        let rest = rest.trim();
        (!rest.is_empty()).then(|| Clause { words: rest.to_string(), end })
    }
}

/// Where a reply's words sit on the face page, in characters: the voice gets its words only, while the page also shows a
/// laugh's "(laughs)" or a sigh's "(sighs)" among them.
#[derive(Default)]
pub struct OnPage {
    words: usize,
    shown: usize,
    /// Text shown and not said as words: how many words came before it, and how long it is.
    unsaid: Vec<(usize, usize)>,
}

impl OnPage {
    /// Words shown on the page and given to the voice.
    pub fn words(&mut self, words: &str) {
        let length = words.chars().count();
        self.words += length;
        self.shown += length;
    }

    /// Text shown on the page that the voice doesn't say as words; returns where it ends there.
    pub fn unsaid(&mut self, text: &str) -> usize {
        let length = text.chars().count();
        self.unsaid.push((self.words, length));
        self.shown += length;
        self.shown
    }

    /// Where the words up to `end`, counted among the words alone, end on the page.
    pub fn at(&self, end: usize) -> usize {
        end + self.unsaid.iter().filter(|(before, _)| *before < end).map(|(_, length)| length).sum::<usize>()
    }

    /// Everything shown so far.
    pub fn all(&self) -> usize {
        self.shown
    }
}

// Words the first clause can end before, the way a person pauses: "I can't see my surroundings | because…". Fren
// speaks once the first clause is voiced, so a long one keeps it waiting; but Kokoro ends each clause as a sentence,
// so a cut before "of", "to" or "and" sounded like a stop ("A is the first letter | of the alphabet.").
const BREAKS: &[&str] = &["but", "because", "although", "though", "while", "since", "unless", "whereas"];
// Fewer words before a break and the first clause is barely a phrase.
const BEFORE_A_BREAK: usize = 3;

/// Where the first finished clause ends: at the space after a sentence's end, a colon or a semicolon, at a line
/// break, after a comma once there are a few words to say, or before a word that breaks the sentence. A lone "1." or
/// "Dr." waits for more, but the first clause can be one word ("Whoa!", "Amara,"), so the first sound comes sooner.
fn clause_end(text: &str, first: bool) -> Option<usize> {
    let mut previous = None;
    for (i, c) in text.char_indices() {
        if c == '\n' && !text[..i].trim().is_empty() {
            return Some(i + 1);
        }
        if c.is_whitespace() {
            let words = text[..i].split_whitespace().count();
            match previous {
                Some('!' | '?') if words >= if first { 1 } else { 2 } => return Some(i),
                Some('.' | ';' | ':') if words >= 2 => return Some(i),
                Some(',') if words >= if first { 1 } else { 6 } => return Some(i),
                _ => {}
            }
            let rest = text[i..].trim_start();
            // A word that ends its sentence is no break: "That's just how it | is." would leave the end on its own.
            if first
                && words >= BEFORE_A_BREAK
                && let Some(next) = rest.split_whitespace().next()
                && rest.len() > next.len()
                && next.ends_with(char::is_alphanumeric)
                && BREAKS.contains(&next.to_lowercase().as_str())
            {
                return Some(i);
            }
        }
        previous = Some(c);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speaks_each_clause_as_soon_as_it_ends() {
        let mut clauses = Clauses::default();
        assert_eq!(clauses.push("Hi! I'm Fr"), ["Hi!"]);
        assert_eq!(clauses.push("en. First, boil the water"), ["I'm Fren."]);
        assert!(clauses.push(" for 3.5 minutes").is_empty());
        assert_eq!(
            clauses.push(", then add the tea leaves and stir.\n1. Wash"),
            ["First, boil the water for 3.5 minutes,", "then add the tea leaves and stir.",]
        );
        assert_eq!(clauses.push(" the egusi. "), ["1. Wash the egusi."]);
        assert_eq!(clauses.finish(), None);
    }

    #[test]
    fn starts_talking_before_a_long_sentence_is_done() {
        let mut clauses = Clauses::default();
        assert!(clauses.push("I can't see my surroundings bec").is_empty(), "\"bec\" might not be \"because\"");
        assert_eq!(clauses.push("ause I don't have a camera. And so"), ["I can't see my surroundings", "because I don't have a camera.",]);
        let mut clauses = Clauses::default();
        assert_eq!(clauses.push("Sure, I can do that. "), ["Sure,", "I can do that."]);
        let mut clauses = Clauses::default();
        assert_eq!(clauses.push("1. Boil the water. "), ["1. Boil the water."], "a list's number isn't a sentence");
    }

    #[test]
    fn a_long_first_sentence_breaks_where_a_person_would_pause() {
        let first = |reply: &str| Clauses::default().push(reply).first().cloned().unwrap_or_default();
        assert_eq!(first("Quantum computers are still young though the progress is real. "), "Quantum computers are still young");
        assert_eq!(first("It works but not always. "), "It works but not always.", "two words is too few");
        assert_eq!(first("That's just how it is while it lasts. "), "That's just how it is");
        let mut clauses = Clauses::default();
        assert!(clauses.push("The plan sounds good bu").is_empty(), "\"bu\" might not be \"but\"");
        assert_eq!(clauses.push("t slow, "), ["The plan sounds good"]);
    }

    #[test]
    fn keeps_a_sentence_whole_at_its_small_words() {
        let first = |reply: &str| Clauses::default().push(reply).first().cloned().unwrap_or_default();
        for reply in [
            "A is the first letter of the alphabet. ",
            "Let me look that up. ",
            "A local model means the AI runs on your device. ",
            "A dog's loyalty and need for attention can mirror it. ",
            "Creating a report on nuclear fission is a great idea. ",
        ] {
            assert_eq!(first(reply), reply.trim());
        }
    }

    #[test]
    fn each_clause_knows_where_it_ends() {
        let mut clauses = Clauses::default();
        let ends = |clauses: Vec<Clause>| clauses.into_iter().map(|clause| (clause.words, clause.end)).collect::<Vec<_>>();
        assert_eq!(ends(clauses.clauses("Hi! I'm Fr")), [("Hi!".to_string(), 3)]);
        assert_eq!(
            ends(clauses.clauses("en. Café first,\nthen")),
            [("I'm Fren.".to_string(), 13), ("Café first,".to_string(), 25)],
            "\"é\" is one character"
        );
        assert!(clauses.clauses(" tea  ").is_empty());
        assert_eq!(clauses.rest(), Some(Clause { words: "then tea".into(), end: 34 }), "the spaces after it aren't its");
        let reply = "Hi! I'm Fren. Café first,\nthen tea  ";
        assert_eq!(reply.chars().take(34).collect::<String>(), "Hi! I'm Fren. Café first,\nthen tea");
    }

    #[test]
    fn a_laugh_shown_among_the_words_moves_the_rest_along() {
        let mut page = OnPage::default();
        page.words("Ha ");
        assert_eq!(page.unsaid("(laughs)"), 11, "it lights as the laugh plays");
        page.words(" that's good.");
        assert_eq!(page.at(2), 2, "\"Ha\" ends before it");
        assert_eq!(page.at(16), 24, "\"that's good.\" ends after it");
        assert_eq!(page.all(), 24);
    }

    #[test]
    fn each_part_between_dashes_ends_at_its_dash() {
        let clause = "with 'The Feynman Lectures'\u{2014}it's dense.";
        assert_eq!(dash_ends(clause, 60), [48, 60], "the clause starts at 21");
        assert_eq!(dash_ends("Physics \u{2014} or ML \u{2014} first?", 24), [7, 15, 24]);
        assert_eq!(dash_ends("I was going to\u{2014}", 15), [15], "nothing after it");
        assert_eq!(dash_ends("**\u{2014}** and so on", 15), [15]);
        assert_eq!(dash_ends("No dash here.", 13), [13]);
    }

    #[test]
    fn leaves_out_the_markdown() {
        assert_eq!(speakable("**Ingredients:**"), "Ingredients:");
        assert_eq!(speakable("- 1 cup of `egusi`"), "1 cup of egusi");
    }

    #[test]
    fn says_ukoo_as_oo_koh() {
        assert_eq!(for_kokoro("I run on Ukoo OS. Ukoo's robots."), "I run on Oo-koh OS. Oo-koh's robots.");
    }

    #[test]
    fn says_spelled_letters_one_at_a_time() {
        assert_eq!(for_kokoro("It's spelled U-K-O-O."), "It's spelled U. K. double O.");
    }

    #[test]
    fn parts_a_clause_at_its_dashes() {
        assert_eq!(
            at_dashes("with 'The Feynman Lectures on Physics'\u{2014}it's dense."),
            ["with 'The Feynman Lectures on Physics'", "it's dense."]
        );
        assert_eq!(at_dashes("Physics \u{2014} or ML \u{2014} first?"), ["Physics", "or ML", "first?"]);
        assert_eq!(at_dashes("I was going to\u{2014}"), ["I was going to"], "nothing after it, so no bip");
        assert_eq!(at_dashes("Hands-On, for 3\u{2013}5 hours."), ["Hands-On, for 3\u{2013}5 hours."], "hyphens and en dashes stay");
    }
}
