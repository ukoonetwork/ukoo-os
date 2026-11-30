//! A PDF page's runs of text, as its reader gives them with their places, turned into paragraphs, headings and pictures
//! (LIBRARY.md, section 3). Places are in points, 72 to the inch, from the page's top left.

use std::collections::HashMap;

use super::{Area, Block};

/// A run of text on one line, in the order the file gives them.
#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    pub words: String,
    pub left: f32,
    pub right: f32,
    pub top: f32,
    pub bottom: f32,
    /// Its letters' size.
    pub size: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Place {
    pub left: f32,
    pub right: f32,
    pub top: f32,
    pub bottom: f32,
}

impl Place {
    fn area(&self) -> f32 {
        (self.right - self.left).max(0.0) * (self.bottom - self.top).max(0.0)
    }
}

/// What a PDF's reader gets off one page.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Sheet {
    pub width: f32,
    pub height: f32,
    pub lines: Vec<Line>,
    pub pictures: Vec<Place>,
}

// How far into a page its running head reaches: a textbook's body starts about 7% down.
const HEAD: f32 = 0.06;
// How far up its running foot reaches: a book can set it higher up from the edge than its head sits down from it.
const FOOT: f32 = 0.09;
// A line in the margin of this many pages is a running head, though it change with each chapter; fewer pages than `FEW`
// can't tell.
const REPEATS: usize = 3;
const FEW: usize = 4;
// A picture smaller than this share of its page is a rule or an icon.
const SMALL_PICTURE: f32 = 0.03;
// A page is a scan when one picture covers this much of it and it has fewer words than `SCAN_WORDS`.
const SCAN_PICTURE: f32 = 0.7;
const SCAN_WORDS: usize = 20;
// A heading's letters are at least this much bigger than the body's, and it runs no longer than `HEADING_WORDS`.
const HEADING: f32 = 1.15;
const SECTION: f32 = 1.3;
const CHAPTER: f32 = 1.6;
const HEADING_WORDS: usize = 20;
// The labels books set over a box of their own, in capitals: only these, since a line of capitals is as often a heading
// or a running head ("CHAPTER ONE", "20 FLASH BOYS" in Flash Boys).
const LABELS: &[&str] =
    &["note", "notes", "tip", "tips", "warning", "caution", "important", "remember", "hint", "key point", "key points", "definition"];
// Letters this many sizes apart on one line are in different columns.
const GUTTER: f32 = 3.0;
// The marks left where a word was broken at a line's end: PDFium's own, typesetters' hyphen (Chrome's) and the soft one.
// A plain hyphen there was typed, as in "well-known", and stays.
const BROKEN: [char; 3] = ['\u{2}', '\u{2010}', '\u{ad}'];

impl Sheet {
    fn words(&self) -> usize {
        self.lines.iter().map(|line| line.words.split_whitespace().count()).sum()
    }

    fn area(&self) -> f32 {
        self.width * self.height
    }

    /// Whether the page is a photograph of a page, whose words need text recognition.
    pub fn is_scan(&self) -> bool {
        self.words() < SCAN_WORDS && self.pictures.iter().any(|picture| picture.area() >= SCAN_PICTURE * self.area())
    }

    /// Where `place` sits as shares of the page.
    fn share(&self, place: &Place) -> Area {
        let (width, height) = (self.width.max(1.0), self.height.max(1.0));
        [place.left / width, place.top / height, (place.right - place.left) / width, (place.bottom - place.top) / height]
    }

    fn in_margin(&self, line: &Line) -> bool {
        line.bottom <= self.height * HEAD || line.top >= self.height * (1.0 - FOOT)
    }
}

/// The size of the letters most of a document's words are set in.
pub fn body_size(sheets: &[Sheet]) -> f32 {
    let mut words: HashMap<i32, usize> = HashMap::new();
    for line in sheets.iter().flat_map(|sheet| &sheet.lines) {
        *words.entry(halves(line.size)).or_default() += line.words.split_whitespace().count();
    }
    words.into_iter().max_by_key(|&(size, count)| (count, size)).map_or(0.0, |(size, _)| size as f32 / 2.0)
}

// Sizes a hair apart are one size.
fn halves(size: f32) -> i32 {
    (size * 2.0).round() as i32
}

/// A margin line without its numbers, so "Elasticity 112" and "Elasticity 113" are the same running head.
fn head(words: &str) -> String {
    words.chars().filter(|c| !c.is_ascii_digit()).collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

/// Whether the words are a page's number: alone, or beside a running title by a bar ("2 | Chapter 1", "Preface | xix"),
/// which a title that changes every section or two keeps from repeating.
pub fn folio(words: &str) -> bool {
    let number = |word: &str| {
        let word = word.trim();
        !word.is_empty() && (word.chars().all(|c| c.is_ascii_digit()) || word.chars().all(|c| "ivxlcdm".contains(c.to_ascii_lowercase())))
    };
    number(words) || words.split_once(" | ").is_some_and(|(left, right)| number(left) || number(right))
}

/// The running heads and feet of a document: what sits in the margin of several of its pages.
pub fn running(sheets: &[Sheet]) -> Vec<String> {
    if sheets.len() < FEW {
        return Vec::new();
    }
    let mut pages: HashMap<String, usize> = HashMap::new();
    for sheet in sheets {
        let mut heads: Vec<String> = sheet.lines.iter().filter(|line| sheet.in_margin(line)).map(|line| head(&line.words)).collect();
        heads.sort();
        heads.dedup();
        for head in heads.into_iter().filter(|head| !head.is_empty()) {
            *pages.entry(head).or_default() += 1;
        }
    }
    let mut running: Vec<String> = pages.into_iter().filter(|&(_, count)| count >= REPEATS).map(|(head, _)| head).collect();
    running.sort();
    running
}

struct Paragraph {
    lines: Vec<Line>,
    /// The box label it opens with, as it's read: "NOTE" on a line of its own is "Note:".
    label: Option<String>,
}

/// A box's label set on a line of its own, "NOTE", "TIP" or "WARNING", as it's read: "Note:". No bigger than the body's
/// letters, or it's a heading.
fn label(line: &Line, body: f32) -> Option<String> {
    let words = line.words.trim().trim_end_matches(':');
    let caps = words.chars().any(char::is_alphabetic) && words.chars().all(|c| c.is_uppercase() || c == ' ');
    let fits = caps && LABELS.contains(&words.to_lowercase().as_str()) && line.size < body * HEADING;
    fits.then(|| {
        let lower = words.to_lowercase();
        let mut letters = lower.chars();
        letters.next().map(|first| format!("{}{}:", first.to_uppercase(), letters.as_str())).unwrap_or_default()
    })
}

impl Paragraph {
    fn left(&self) -> f32 {
        self.lines.iter().map(|line| line.left).fold(f32::MAX, f32::min)
    }

    /// Whether `line` carries the paragraph on: the same letters, right under its last line, and not set in; or, wherever
    /// it is, the rest of a word the paragraph broke off, as at a column's foot.
    fn goes_on(&self, line: &Line) -> bool {
        let Some(last) = self.lines.last() else { return false };
        if last.words.trim_end().ends_with(BROKEN) && line.words.trim_start().starts_with(char::is_lowercase) {
            return true;
        }
        let height = (last.bottom - last.top).max(1.0);
        let same_size = halves(line.size) == halves(last.size);
        let under = line.top >= last.top && line.top - last.bottom < height * 0.7;
        let set_in = self.lines.len() > 1 && line.left > self.left() + line.size;
        same_size && under && !set_in
    }

    fn words(&self) -> String {
        let mut words = String::new();
        for (i, line) in self.lines.iter().enumerate() {
            let next = match &self.label {
                Some(label) if i == 0 => label.as_str(),
                _ => line.words.trim(),
            };
            let joined = ends_in_hyphen(&words) && next.starts_with(char::is_alphanumeric);
            if words.ends_with(BROKEN) {
                words.pop();
            } else if !words.is_empty() && !joined {
                words.push(' ');
            }
            words.push_str(next);
        }
        words.chars().filter(|c| !c.is_control()).collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ")
    }

    fn place(&self) -> Place {
        let fold = |pick: fn(&Line) -> f32, keep: fn(f32, f32) -> f32, start: f32| self.lines.iter().map(pick).fold(start, keep);
        Place {
            left: fold(|line| line.left, f32::min, f32::MAX),
            right: fold(|line| line.right, f32::max, f32::MIN),
            top: fold(|line| line.top, f32::min, f32::MAX),
            bottom: fold(|line| line.bottom, f32::max, f32::MIN),
        }
    }

    fn block(&self, body: f32) -> Block {
        let words = self.words();
        let size = self.lines.first().map_or(body, |line| line.size);
        let short = words.split_whitespace().count() <= HEADING_WORDS;
        let heading = match size / body.max(1.0) {
            bigger if !short || bigger < HEADING => None,
            bigger if bigger >= CHAPTER => Some(1),
            bigger if bigger >= SECTION => Some(2),
            _ => Some(3),
        };
        Block { heading, words, ..Block::text("") }
    }
}

/// One letter of a page as its reader gives it. `place` is none for a space the reader put in itself.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Glyph {
    pub letter: char,
    pub place: Option<Place>,
    pub size: f32,
}

/// A page's letters, in the file's order, gathered into its lines: a line ends at a line break, where the letters step
/// to another height or back to the left, and at the gutter between two columns.
pub fn lines(glyphs: &[Glyph]) -> Vec<Line> {
    let mut lines: Vec<Line> = Vec::new();
    let mut open = false;
    for glyph in glyphs {
        if glyph.letter == '\n' || glyph.letter == '\r' {
            open = false;
            continue;
        }
        let Some(place) = glyph.place.filter(|_| !glyph.letter.is_whitespace()) else {
            if let Some(line) = lines.last_mut().filter(|_| open) {
                line.words.push(' ');
            }
            continue;
        };
        let goes_on = |line: &Line| {
            let level = (place.bottom - line.bottom).abs() < 0.6 * line.size.max(1.0);
            level && place.left > line.right - 2.0 * line.size && place.left < line.right + GUTTER * line.size
        };
        match lines.last_mut().filter(|line| open && goes_on(line)) {
            Some(line) => {
                line.words.push(glyph.letter);
                line.left = line.left.min(place.left);
                line.right = line.right.max(place.right);
                line.top = line.top.min(place.top);
                line.bottom = line.bottom.max(place.bottom);
            }
            None => {
                let Place { left, right, top, bottom } = place;
                lines.push(Line { words: glyph.letter.to_string(), left, right, top, bottom, size: glyph.size });
                open = true;
            }
        }
    }
    for line in &mut lines {
        line.words = line.words.trim().to_string();
    }
    lines
}

/// Whether `words` end in a hyphen joined to a word, not a dash on its own.
fn ends_in_hyphen(words: &str) -> bool {
    let mut end = words.chars().rev();
    end.next() == Some('-') && end.next().is_some_and(char::is_alphanumeric)
}

/// A page's paragraphs in the file's order, with its headings told by their size and its pictures put where they sit.
/// `body` is the document's `body_size` and `running` its running heads, which are left out with the page's number.
pub fn blocks(sheet: &Sheet, body: f32, running: &[String]) -> Vec<Block> {
    let kept = sheet.lines.iter().filter(|line| {
        let head = head(&line.words);
        !line.words.trim().is_empty() && !(sheet.in_margin(line) && (head.is_empty() || running.contains(&head) || folio(&line.words)))
    });
    let mut paragraphs: Vec<Paragraph> = Vec::new();
    for line in kept.cloned() {
        // A box's label starts a paragraph of its own and the line after it joins it, wherever each sits: on 26 Nov a
        // "NOTE" right under a paragraph was read as its last word.
        let labelled = label(&line, body);
        let after_label = paragraphs.last().is_some_and(|paragraph| paragraph.label.is_some() && paragraph.lines.len() == 1);
        match paragraphs.last_mut().filter(|paragraph| labelled.is_none() && (after_label || paragraph.goes_on(&line))) {
            Some(paragraph) => paragraph.lines.push(line),
            None => paragraphs.push(Paragraph { lines: vec![line], label: labelled }),
        }
    }
    let mut blocks: Vec<(f32, Block)> = paragraphs
        .iter()
        // A label with nothing after it on the page labels nothing.
        .filter(|paragraph| paragraph.label.is_none() || paragraph.lines.len() > 1)
        .map(|paragraph| (paragraph.lines[0].top, paragraph.block(body).at(sheet.share(&paragraph.place()))))
        .filter(|(_, block)| !block.words.is_empty())
        .collect();
    for picture in sheet.pictures.iter().filter(|picture| picture.area() >= SMALL_PICTURE * sheet.area()) {
        let at = blocks.iter().position(|(top, _)| *top >= picture.top).unwrap_or(blocks.len());
        blocks.insert(at, (picture.top, Block::picture("").at(sheet.share(picture))));
    }
    blocks.into_iter().map(|(_, block)| block).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const BODY: f32 = 10.0;

    fn line(words: &str, left: f32, top: f32, size: f32) -> Line {
        Line { words: words.to_string(), left, right: left + words.len() as f32 * size * 0.5, top, bottom: top + size, size }
    }

    fn sheet(lines: Vec<Line>) -> Sheet {
        Sheet { width: 600.0, height: 800.0, lines, pictures: Vec::new() }
    }

    fn words(blocks: &[Block]) -> Vec<&str> {
        blocks.iter().map(|block| block.words.as_str()).collect()
    }

    #[test]
    fn a_box_label_opens_the_paragraph_after_it_and_never_ends_the_one_before() {
        // Page 36 of AI Engineering, 26 Nov: "NOTE" right under a paragraph was read as its last word.
        let sheet = sheet(vec![
            line("The tokenization method and vocabulary size", 72.0, 100.0, BODY),
            line("are decided by model developers.", 72.0, 112.0, BODY),
            line("NOTE", 72.0, 124.0, BODY),
            line("Why do language models use token as their unit?", 80.0, 140.0, 9.0),
            line("CHAPTER ONE", 72.0, 300.0, BODY),
            line("HIDDEN IN PLAIN SIGHT", 72.0, 312.0, BODY),
        ]);
        assert_eq!(
            words(&blocks(&sheet, BODY, &[])),
            [
                "The tokenization method and vocabulary size are decided by model developers.",
                "Note: Why do language models use token as their unit?",
                "CHAPTER ONE HIDDEN IN PLAIN SIGHT",
            ],
            "a line of capitals that isn't a box's label is left as it was"
        );
    }

    #[test]
    fn lines_under_each_other_are_one_paragraph_and_a_gap_starts_the_next() {
        let sheet = sheet(vec![
            line("When the price of a good rises,", 72.0, 100.0, BODY),
            line("people buy less of it.", 72.0, 112.0, BODY),
            line("What it does not tell us is how much.", 72.0, 136.0, BODY),
        ]);
        assert_eq!(
            words(&blocks(&sheet, BODY, &[])),
            ["When the price of a good rises, people buy less of it.", "What it does not tell us is how much."]
        );
    }

    #[test]
    fn a_word_broken_at_a_columns_foot_goes_on_at_the_next_columns_top() {
        let sheet = sheet(vec![line("the con\u{2010}", 72.0, 700.0, BODY), line("versation goes on.", 320.0, 100.0, BODY)]);
        assert_eq!(words(&blocks(&sheet, BODY, &[])), ["the conversation goes on."]);
    }

    #[test]
    fn a_line_set_in_starts_a_paragraph() {
        let sheet = sheet(vec![
            line("The first is how easily", 72.0, 100.0, BODY),
            line("something else can take its place.", 72.0, 112.0, BODY),
            line("The second is time.", 90.0, 124.0, BODY),
            line("Over a week little changes.", 72.0, 136.0, BODY),
        ]);
        assert_eq!(
            words(&blocks(&sheet, BODY, &[])),
            ["The first is how easily something else can take its place.", "The second is time. Over a week little changes."]
        );
    }

    #[test]
    fn a_word_broken_at_a_lines_end_is_put_back() {
        let sheet = sheet(vec![
            line("the price elas\u{2010}", 72.0, 100.0, BODY),
            line("ticity of demand is the percent\u{2}", 72.0, 112.0, BODY),
            line("age change, a well-", 72.0, 124.0, BODY),
            line("known measure, ukoo-", 72.0, 136.0, BODY),
            line("later.md and an aside -", 72.0, 148.0, BODY),
            line("so to speak", 72.0, 160.0, BODY),
        ]);
        assert_eq!(
            words(&blocks(&sheet, BODY, &[])),
            ["the price elasticity of demand is the percentage change, a well-known measure, ukoo-later.md and an aside - so to speak"]
        );
    }

    fn glyphs(words: &str, left: f32, bottom: f32) -> Vec<Glyph> {
        let place = |i: usize| Place { left: left + i as f32 * 5.0, right: left + i as f32 * 5.0 + 5.0, top: bottom - BODY, bottom };
        words.chars().enumerate().map(|(i, letter)| Glyph { letter, place: (letter != ' ').then(|| place(i)), size: BODY }).collect()
    }

    #[test]
    fn letters_are_gathered_into_lines() {
        let mut page = glyphs("Elastic demand", 72.0, 110.0);
        page.extend(glyphs("\r\n", 0.0, 0.0));
        page.extend(glyphs("responds strongly.", 72.0, 122.0));
        // No line break in the file: the step down and back is one.
        page.extend(glyphs("A new line", 72.0, 134.0));
        // A raised letter stays on its line.
        page.extend(glyphs("2", 122.0, 130.0));
        let lines = lines(&page);
        assert_eq!(
            lines.iter().map(|line| line.words.as_str()).collect::<Vec<_>>(),
            ["Elastic demand", "responds strongly.", "A new line2"]
        );
        assert_eq!((lines[0].left, lines[0].right, lines[0].top, lines[0].bottom), (72.0, 142.0, 100.0, 110.0));
    }

    #[test]
    fn two_columns_at_one_height_are_two_lines() {
        let mut page = glyphs("left column", 72.0, 110.0);
        page.extend(glyphs("right column", 320.0, 110.0));
        assert_eq!(lines(&page).len(), 2);
        assert!(lines(&[]).is_empty());
    }

    #[test]
    fn bigger_letters_make_a_heading() {
        let sheet = sheet(vec![
            line("4 Elasticity", 72.0, 100.0, 18.0),
            line("Price elasticity of demand", 72.0, 130.0, 14.0),
            line("What changes it", 72.0, 150.0, 12.0),
            line("Three things decide it.", 72.0, 170.0, BODY),
        ]);
        let blocks = blocks(&sheet, BODY, &[]);
        assert_eq!(blocks.iter().map(|block| block.heading).collect::<Vec<_>>(), [Some(1), Some(2), Some(3), None]);
    }

    #[test]
    fn a_second_column_starts_its_own_paragraph() {
        let sheet =
            sheet(vec![line("The left column ends here", 72.0, 700.0, BODY), line("and the right one starts.", 320.0, 100.0, BODY)]);
        assert_eq!(blocks(&sheet, BODY, &[]).len(), 2);
    }

    #[test]
    fn running_heads_and_page_numbers_are_left_out() {
        let page = |number: usize| {
            sheet(vec![
                line(&format!("Lecture 4: Demand and supply {number}"), 72.0, 30.0, 8.0),
                line(&format!("Page {number} says something of its own."), 72.0, 100.0, BODY),
                line(&number.to_string(), 300.0, 770.0, 8.0),
            ])
        };
        let sheets: Vec<Sheet> = (1..=4).map(page).collect();
        let running = running(&sheets);
        assert_eq!(running, ["lecture : demand and supply"]);
        assert_eq!(words(&blocks(&sheets[1], BODY, &running)), ["Page 2 says something of its own."]);
        // A chapter's head is on a few of a long book's pages, and a body line near the top isn't in the margin.
        let mut book: Vec<Sheet> = (1..=40).map(|number| sheet(vec![line(&format!("Page {number}."), 72.0, 58.0, BODY)])).collect();
        for chapter in &mut book[..3] {
            chapter.lines.push(line("Chapter 5 | Elasticity", 72.0, 25.0, 7.0));
        }
        assert_eq!(super::running(&book), ["chapter | elasticity"]);
        // Too few pages to tell a running head from a title: only the bare number goes.
        assert!(super::running(&sheets[..3]).is_empty());
        assert_eq!(blocks(&sheets[0], BODY, &[]).len(), 2);
    }

    #[test]
    fn a_foot_set_higher_up_and_a_page_number_by_a_title_are_left_out() {
        // Designing Data-Intensive Applications, 30 Nov: its feet sit higher up than a head's band reaches, and a short
        // section's title doesn't repeat, so a lesson taught "2 | Chapter 1: Trade-Offs…" as a part of its own.
        let body = "A page says something of its own.";
        let page = |foot: &str| sheet(vec![line(body, 72.0, 100.0, BODY), line(foot, 72.0, 738.0, 8.0)]);
        for foot in
            ["2 | Chapter 1: Trade-Offs in Data Systems Architecture", "Operational Versus Analytical Systems | 3", "Preface | xix", "xvii"]
        {
            assert_eq!(words(&blocks(&page(foot), BODY, &[])), [body], "{foot}");
        }
        // Beside a bar only a number makes a foot, and the body's last line is no foot.
        let kept = words(&blocks(&page("Chapter 5 | Elasticity"), BODY, &[])).join(" ");
        assert!(kept.contains("Chapter 5 | Elasticity"), "{kept}");
        let low = sheet(vec![line(body, 72.0, 700.0, BODY), line("12", 300.0, 770.0, 8.0)]);
        assert_eq!(words(&blocks(&low, BODY, &[])), [body]);
    }

    #[test]
    fn the_body_is_the_size_most_words_are_in() {
        let sheets =
            [sheet(vec![line("A Big Title", 72.0, 100.0, 24.0), line("many more words than the title has in it", 72.0, 140.0, 10.2)])];
        assert_eq!(body_size(&sheets), 10.0);
        assert_eq!(body_size(&[]), 0.0);
    }

    #[test]
    fn a_picture_sits_among_the_paragraphs_and_a_small_one_is_dropped() {
        let mut sheet = sheet(vec![line("Above the figure.", 72.0, 100.0, BODY), line("Figure 4.2 Two curves.", 72.0, 400.0, BODY)]);
        sheet.pictures =
            vec![Place { left: 72.0, right: 500.0, top: 130.0, bottom: 380.0 }, Place { left: 72.0, right: 90.0, top: 50.0, bottom: 60.0 }];
        let blocks = blocks(&sheet, BODY, &[]);
        assert_eq!(blocks.iter().map(|block| block.picture).collect::<Vec<_>>(), [false, true, false]);
    }

    #[test]
    fn a_page_that_is_one_picture_with_no_words_is_a_scan() {
        let mut page = sheet(Vec::new());
        page.pictures = vec![Place { left: 0.0, right: 600.0, top: 0.0, bottom: 800.0 }];
        assert!(page.is_scan());
        page.lines = vec![line(&vec!["word"; 30].join(" "), 72.0, 100.0, BODY)];
        assert!(!page.is_scan());
        assert!(!sheet(Vec::new()).is_scan());
    }
}
