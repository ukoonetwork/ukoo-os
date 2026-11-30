//! How close a reader's words are to a document's own, in order (LIBRARY.md, section 1): words missing, added or
//! changed, counted as the fewest edits that turn one into the other.

/// A text's words as they're compared: lower case, without the marks around them, curly apostrophes straight.
pub fn words(text: &str) -> Vec<String> {
    text.split_whitespace()
        .map(|word| word.replace('\u{2019}', "'").to_lowercase())
        .map(|word| word.trim_matches(|c: char| !c.is_alphanumeric()).to_string())
        .filter(|word| !word.is_empty())
        .collect()
}

/// A run of words the reader got wrong, with what the document had there.
#[derive(Debug, Clone, PartialEq)]
pub struct Miss {
    pub had: String,
    pub read: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Compared {
    pub words: usize,
    pub wrong: usize,
    pub misses: Vec<Miss>,
}

impl Compared {
    /// The share of the document's words read right, 1 when nothing was wrong.
    pub fn right(&self) -> f64 {
        if self.words == 0 { if self.wrong == 0 { 1.0 } else { 0.0 } } else { 1.0 - self.wrong as f64 / self.words as f64 }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Step {
    Same,
    Changed,
    Missing,
    Added,
}

/// The fewest words missing, added or changed between `had` and `read`, and the runs where they are.
pub fn compare(had: &[String], read: &[String]) -> Compared {
    let (n, m) = (had.len(), read.len());
    let width = m + 1;
    let mut cost = vec![0u32; (n + 1) * width];
    for (j, first) in cost[..width].iter_mut().enumerate() {
        *first = j as u32;
    }
    for i in 1..=n {
        cost[i * width] = i as u32;
        for j in 1..=m {
            let change = cost[(i - 1) * width + j - 1] + u32::from(had[i - 1] != read[j - 1]);
            cost[i * width + j] = change.min(cost[(i - 1) * width + j] + 1).min(cost[i * width + j - 1] + 1);
        }
    }
    let (mut i, mut j) = (n, m);
    let mut steps = Vec::new();
    while i > 0 || j > 0 {
        let here = cost[i * width + j];
        if i > 0 && j > 0 && had[i - 1] == read[j - 1] && here == cost[(i - 1) * width + j - 1] {
            steps.push(Step::Same);
            (i, j) = (i - 1, j - 1);
        } else if i > 0 && j > 0 && here == cost[(i - 1) * width + j - 1] + 1 {
            steps.push(Step::Changed);
            (i, j) = (i - 1, j - 1);
        } else if i > 0 && here == cost[(i - 1) * width + j] + 1 {
            steps.push(Step::Missing);
            i -= 1;
        } else {
            steps.push(Step::Added);
            j -= 1;
        }
    }
    steps.reverse();
    let mut misses = Vec::new();
    let (mut at_had, mut at_read) = (0, 0);
    let mut open: Option<(Vec<&str>, Vec<&str>)> = None;
    for step in steps {
        if step == Step::Same {
            if let Some((was, got)) = open.take() {
                misses.push(Miss { had: was.join(" "), read: got.join(" ") });
            }
            at_had += 1;
            at_read += 1;
            continue;
        }
        let (was, got) = open.get_or_insert_with(Default::default);
        if matches!(step, Step::Changed | Step::Missing) {
            was.push(&had[at_had]);
            at_had += 1;
        }
        if matches!(step, Step::Changed | Step::Added) {
            got.push(&read[at_read]);
            at_read += 1;
        }
    }
    if let Some((was, got)) = open {
        misses.push(Miss { had: was.join(" "), read: got.join(" ") });
    }
    Compared { words: n, wrong: cost[n * width + m] as usize, misses }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_are_compared_without_case_or_marks() {
        assert_eq!(words("“Price” elasticity — it’s 2.5%, (roughly)."), ["price", "elasticity", "it's", "2.5", "roughly"]);
    }

    #[test]
    fn the_same_words_are_all_right() {
        let had = words("When the price rises, people buy less.");
        let compared = compare(&had, &words("when the PRICE rises people buy less"));
        assert_eq!((compared.wrong, compared.right()), (0, 1.0));
        assert!(compared.misses.is_empty());
    }

    #[test]
    fn missing_added_and_changed_words_are_counted_where_they_are() {
        let had = words("one two three four five six");
        let compared = compare(&had, &words("one too three five six seven"));
        assert_eq!(compared.wrong, 3);
        assert_eq!(
            compared.misses,
            [
                Miss { had: "two".into(), read: "too".into() },
                Miss { had: "four".into(), read: String::new() },
                Miss { had: String::new(), read: "seven".into() },
            ]
        );
        assert!((compared.right() - 0.5).abs() < 1e-9);
    }

    #[test]
    fn words_out_of_order_count_as_wrong() {
        let compared = compare(&words("left column then right column"), &words("right column left column then"));
        assert!(compared.wrong >= 2);
    }

    #[test]
    fn nothing_to_read_is_right_only_when_nothing_was_read() {
        assert_eq!(compare(&[], &[]).right(), 1.0);
        assert_eq!(compare(&[], &words("a page number")).right(), 0.0);
    }
}
