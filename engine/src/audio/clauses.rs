//! How a reply is cut into clauses for Fren's voice, and its words made ready for Kokoro: text only, no sound.

/// The words without the marks Markdown adds, which Kokoro would otherwise read out.
pub(crate) fn speakable(clause: &str) -> String {
    let words: String = clause.chars().map(|c| if matches!(c, '*' | '#' | '`' | '_' | '|' | '>' | '[' | ']') { ' ' } else { c }).collect();
    let words = words.trim_start().trim_start_matches(['-', '•']).trim();
    words.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Kokoro reads English through espeak-ng, which says "Ukoo" as YOO-koo; "Oo-koh" is the nearest it gets to oo-KOH.
pub(crate) fn for_kokoro(clause: &str) -> String {
    clause.replace("Ukoo", "Oo-koh")
}

/// The words on either side of each em dash, said with a bip between them: Kokoro stumbles on the dash itself.
pub(crate) fn at_dashes(clause: &str) -> Vec<&str> {
    clause.split('\u{2014}').map(str::trim).filter(|words| !words.is_empty()).collect()
}

/// Cuts a streamed reply into clauses for the voice, so speech starts before the whole reply is written.
#[derive(Default)]
pub struct Clauses {
    text: String,
    /// Whether the first clause has gone. Until it has, a clause can end sooner, so the first sound comes sooner.
    started: bool,
}

impl Clauses {
    /// Adds a piece of the reply and returns the clauses it finished.
    pub fn push(&mut self, piece: &str) -> Vec<String> {
        self.text.push_str(piece);
        let mut done = Vec::new();
        while let Some(end) = clause_end(&self.text, !self.started) {
            let clause: String = self.text.drain(..end).collect();
            if !clause.trim().is_empty() {
                done.push(clause.trim().to_string());
                self.started = true;
            }
        }
        done
    }

    /// Whatever is left once the reply is complete.
    pub fn finish(&mut self) -> Option<String> {
        let rest = std::mem::take(&mut self.text);
        let rest = rest.trim();
        (!rest.is_empty()).then(|| rest.to_string())
    }
}

// Words the first clause can end before, the way a person pauses: "I can't see my surroundings | because…", "Rice and
// beef | is a solid combo.". Fren speaks once the first clause is voiced, so a long one keeps it waiting.
const BREAKS: &[&str] = &[
    "and", "but", "because", "so", "which", "when", "while", "if", "since", "though", "although", "or", "who", "who's", "whose", "with",
    "for", "about", "to", "that", "like", "is", "are", "was", "were", "of", "in", "on", "at",
];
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
        assert_eq!(clauses.push("I will go to the red tent and wait. "), ["I will go", "to the red tent and wait."]);
        let mut clauses = Clauses::default();
        assert_eq!(clauses.push("Sure, I can do that. "), ["Sure,", "I can do that."]);
        let mut clauses = Clauses::default();
        assert_eq!(clauses.push("1. Boil the water. "), ["1. Boil the water."], "a list's number isn't a sentence");
        let mut clauses = Clauses::default();
        assert_eq!(
            clauses.push("That's the sign of someone who's doing something hard. "),
            ["That's the sign", "of someone who's doing something hard.",]
        );
    }

    #[test]
    fn a_long_first_sentence_breaks_where_a_person_would_pause() {
        let first = |reply: &str| Clauses::default().push(reply).first().cloned().unwrap_or_default();
        assert_eq!(first("Rice and beef is a solid combo. "), "Rice and beef");
        assert_eq!(first("Massage therapy is a great way to help people relax. "), "Massage therapy is a great way");
        assert_eq!(first("Uku Network sounds like it's aiming high. "), "Uku Network sounds");
        assert_eq!(first("The mind of the machine is just the start. "), "The mind of the machine", "two words is too few");
        assert_eq!(first("That's just how it is. Nothing to do. "), "That's just how it is.", "the sentence's own end stays");
        assert_eq!(first("Visa responses can be a rollercoaster. "), "Visa responses can be a rollercoaster.");
        let mut clauses = Clauses::default();
        assert!(clauses.push("Taxing big corporations i").is_empty(), "\"i\" might not be \"is\"");
        assert_eq!(clauses.push("s a solid move, "), ["Taxing big corporations"]);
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
