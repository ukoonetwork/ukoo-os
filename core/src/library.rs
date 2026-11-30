//! The Library's decisions that need no file or model (LIBRARY.md): a Word file's XML read into its paragraphs, those cut
//! into pages, and a page cut into the parts Fren reads or teaches in one go.

pub mod asks;
pub mod pdf;
pub mod score;
pub mod teach;

use roxmltree::{Document, Node};

/// A Word file has no pages of its own, so one of Fren's ends before the paragraph that would take it past this.
pub const PAGE_WORDS: usize = 350;
/// A section this long gets a page to itself, and a shorter one shares its page with the next.
const SECTION_WORDS: usize = 80;
/// A part is paragraphs joined up to about this many words.
pub const PART_WORDS: usize = 120;
// A paragraph past this is cut at its sentences, so one wall of text isn't one part.
const LONG_PARAGRAPH: usize = PART_WORDS * 3 / 2;

const WORD: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const COMPATIBILITY: &str = "http://schemas.openxmlformats.org/markup-compatibility/2006";

/// A paragraph of a document, as its file gives it.
#[derive(Debug, Clone, PartialEq)]
pub struct Block {
    /// A heading's level, 1 the highest; none for body text.
    pub heading: Option<u8>,
    pub words: String,
    /// Whether the paragraph holds a picture.
    pub picture: bool,
    /// Where it sits on its page, when the file says.
    pub area: Option<Area>,
    /// Text recognition wasn't sure of it.
    pub unsure: bool,
}

/// Where something sits on its page: left, top, width and height as shares of the page.
pub type Area = [f32; 4];

impl Block {
    pub fn text(words: &str) -> Self {
        Self { heading: None, words: words.to_string(), picture: false, area: None, unsure: false }
    }

    pub fn heading(level: u8, words: &str) -> Self {
        Self { heading: Some(level), ..Self::text(words) }
    }

    pub fn picture(words: &str) -> Self {
        Self { picture: true, ..Self::text(words) }
    }

    pub fn at(self, area: Area) -> Self {
        Self { area: Some(area), ..self }
    }

    fn count(&self) -> usize {
        self.words.split_whitespace().count()
    }
}

/// A page: a PDF's own, or one cut from a Word file.
#[derive(Debug, Clone, PartialEq)]
pub struct Page {
    /// The heading the page's first words come under.
    pub heading: Option<String>,
    pub blocks: Vec<Block>,
    /// A photograph of a page: its words must come from text recognition.
    pub scan: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Text,
    /// A picture with its caption: shown, and never read out as if it were text.
    Figure,
}

/// A piece of a page that is read or explained in one go.
#[derive(Debug, Clone, PartialEq)]
pub struct Part {
    pub kind: Kind,
    pub words: String,
    pub area: Option<Area>,
    pub unsure: bool,
}

/// The smallest area holding both.
fn union(a: Option<Area>, b: Option<Area>) -> Option<Area> {
    match (a, b) {
        (Some([al, at, aw, ah]), Some([bl, bt, bw, bh])) => {
            let (left, top) = (al.min(bl), at.min(bt));
            Some([left, top, (al + aw).max(bl + bw) - left, (at + ah).max(bt + bh) - top])
        }
        (one, other) => one.or(other),
    }
}

// A note a converter leaves at a title's end: "AI Engineering (for True Epub)".
const CONVERTED: &[&str] = &["epub", "pdf", "mobi", "kindle", "ebook", "e-book", "retail", "converted", "scan"];
// Titles a file is given when it has none of its own.
const NO_TITLE: &[&str] = &["untitled", "document", "title", "unknown", "book", "presentation"];
const TITLE_MOST: usize = 120;

/// A title a file keeps for itself, fit to put on the shelf; none when it's empty, a file's name, a word processor's
/// placeholder or too long to be a title.
pub fn stored_title(stored: &str) -> Option<String> {
    let mut title = stored.split_whitespace().collect::<Vec<_>>().join(" ");
    if title.ends_with(')')
        && let Some(open) = title.rfind('(')
        && CONVERTED.iter().any(|note| title[open..].to_lowercase().contains(note))
    {
        title = title[..open].trim_end().to_string();
    }
    let lower = title.to_lowercase();
    let file = [".pdf", ".doc", ".docx", ".epub"].iter().any(|kind| lower.ends_with(kind)) || lower.starts_with("microsoft word -");
    let fits = title.chars().count() >= 2 && title.chars().count() <= TITLE_MOST && title.chars().any(char::is_alphabetic);
    (fits && !file && !NO_TITLE.contains(&lower.as_str())).then_some(title)
}

/// The paragraphs of a Word file, from its `word/document.xml`.
///
/// A heading is told by its style's name (Title, Heading1…) or its outline level; a style of another name that only
/// looks like a heading stays body text.
pub fn word_blocks(xml: &str) -> Result<Vec<Block>, String> {
    let document = Document::parse(xml).map_err(|e| e.to_string())?;
    let blocks = document
        .descendants()
        .filter(|node| is(node, "p") && !in_fallback(node))
        .map(|paragraph| Block {
            heading: heading_of(&paragraph),
            picture: holds_picture(&paragraph),
            ..Block::text(&words_of(&paragraph))
        })
        .filter(|block| block.picture || !block.words.is_empty())
        .collect();
    Ok(blocks)
}

fn is(node: &Node, name: &str) -> bool {
    node.is_element() && node.tag_name().name() == name && node.tag_name().namespace() == Some(WORD)
}

// A text box is written twice, once for old readers: only the first is read.
fn in_fallback(node: &Node) -> bool {
    node.ancestors().any(|above| above.tag_name().name() == "Fallback" && above.tag_name().namespace() == Some(COMPATIBILITY))
}

fn paragraph_of<'a, 'input>(node: &Node<'a, 'input>) -> Option<Node<'a, 'input>> {
    node.ancestors().skip(1).find(|above| is(above, "p"))
}

/// The paragraph's own words: a text box inside it is a paragraph of its own.
fn words_of(paragraph: &Node) -> String {
    let mut words = String::new();
    for node in paragraph.descendants().filter(|node| paragraph_of(node).as_ref() == Some(paragraph) && !in_fallback(node)) {
        if is(&node, "t") {
            words.push_str(node.text().unwrap_or_default());
        } else if is(&node, "tab") || is(&node, "br") || is(&node, "cr") {
            words.push(' ');
        }
    }
    words.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn holds_picture(paragraph: &Node) -> bool {
    paragraph.descendants().any(|node| (is(&node, "drawing") || is(&node, "pict")) && paragraph_of(&node).as_ref() == Some(paragraph))
}

fn heading_of(paragraph: &Node) -> Option<u8> {
    let properties = paragraph.children().find(|node| is(node, "pPr"))?;
    let value = |name: &str| properties.children().find(|node| is(node, name)).and_then(|node| node.attribute((WORD, "val")));
    if let Some(level) = value("outlineLvl").and_then(|level| level.parse::<u8>().ok()).filter(|level| *level < 9) {
        return Some(level + 1);
    }
    let style = value("pStyle")?.to_lowercase();
    if style == "title" {
        return Some(1);
    }
    style.strip_prefix("heading").and_then(|level| level.trim().parse().ok()).filter(|level| (1..=9).contains(level))
}

/// A Word file's paragraphs cut into pages: at a chapter's or section's heading once the page has a section's worth of
/// words, and before the paragraph that would take it past `PAGE_WORDS`. A heading is never left at a page's foot.
pub fn pages(blocks: &[Block]) -> Vec<Page> {
    let mut pages: Vec<Page> = Vec::new();
    let mut page = Page { heading: None, blocks: Vec::new(), scan: false };
    let mut count = 0;
    let mut heading: Option<String> = None;
    for block in blocks {
        let new_section = block.heading.is_some_and(|level| level <= 2) && count >= SECTION_WORDS;
        let too_long = count > 0 && count + block.count() > PAGE_WORDS;
        if new_section || too_long {
            let mut carried = Vec::new();
            while page.blocks.last().is_some_and(|last| last.heading.is_some()) {
                carried.extend(page.blocks.pop());
            }
            carried.reverse();
            // A page of headings alone has nothing above them to end: it goes on.
            if page.blocks.is_empty() {
                page.blocks = carried;
            } else {
                let next = carried.first().map(|first| first.words.clone()).or_else(|| heading.clone());
                count = carried.iter().map(Block::count).sum();
                pages.push(std::mem::replace(&mut page, Page { heading: next, blocks: carried, scan: false }));
            }
        }
        if block.heading.is_some() {
            heading = Some(block.words.clone());
            if page.blocks.is_empty() {
                page.heading = heading.clone();
            }
        }
        count += block.count();
        page.blocks.push(block.clone());
    }
    if !page.blocks.is_empty() {
        pages.push(page);
    }
    pages
}

/// A PDF's pages from what its reader got off each: its own pages, each under the heading in force where it starts.
pub fn pdf_pages(sheets: &[pdf::Sheet]) -> Vec<Page> {
    let body = pdf::body_size(sheets);
    let running = pdf::running(sheets);
    let mut heading: Option<String> = None;
    let mut pages = Vec::new();
    for sheet in sheets {
        let blocks = pdf::blocks(sheet, body, &running);
        let starts_with_heading = blocks.first().is_some_and(|first| first.heading.is_some());
        let first = blocks.iter().find(|block| block.heading.is_some()).map(|block| block.words.clone());
        let above = if starts_with_heading { first.clone() } else { heading.clone().or_else(|| first.clone()) };
        heading = blocks.iter().rev().find(|block| block.heading.is_some()).map(|block| block.words.clone()).or(heading);
        pages.push(Page { heading: above, blocks, scan: sheet.is_scan() });
    }
    pages
}

/// A page cut into its parts: paragraphs joined up to about `PART_WORDS`, a long paragraph cut at its sentences, and
/// each picture a part of its own with its caption.
pub fn parts(blocks: &[Block]) -> Vec<Part> {
    let mut parts = Vec::new();
    let mut joined: Vec<&Block> = Vec::new();
    let mut blocks = blocks.iter().peekable();
    while let Some(block) = blocks.next() {
        if block.picture {
            flush(&mut parts, &mut joined);
            let caption = if block.words.is_empty() { blocks.next_if(|next| is_caption(next)) } else { None };
            let words = caption.map_or(&block.words, |caption| &caption.words).to_string();
            let area = union(block.area, caption.and_then(|caption| caption.area));
            parts.push(Part { kind: Kind::Figure, words, area, unsure: block.unsure });
            continue;
        }
        let count: usize = joined.iter().map(|joined| joined.count()).sum();
        if count > 0 && count + block.count() > PART_WORDS {
            flush(&mut parts, &mut joined);
        }
        if block.count() > LONG_PARAGRAPH {
            flush(&mut parts, &mut joined);
            let (area, unsure) = (block.area, block.unsure);
            parts.extend(by_sentences(&block.words).into_iter().map(|words| Part { kind: Kind::Text, words, area, unsure }));
            continue;
        }
        joined.push(block);
    }
    flush(&mut parts, &mut joined);
    parts
}

fn flush(parts: &mut Vec<Part>, joined: &mut Vec<&Block>) {
    if !joined.is_empty() {
        let words = joined.iter().map(|block| block.words.as_str()).collect::<Vec<_>>().join("\n\n");
        let area = joined.iter().fold(None, |area, block| union(area, block.area));
        parts.push(Part { kind: Kind::Text, words, area, unsure: joined.iter().any(|block| block.unsure) });
        joined.clear();
    }
}

// Words a caption starts with, before its number.
const CAPTIONED: &[&str] = &["figure", "fig.", "fig", "table", "chart", "diagram", "plate", "image"];

/// Whether a paragraph under a picture is its caption: "Figure 4.2 …", "Fig. 3: …".
fn is_caption(block: &Block) -> bool {
    let mut words = block.words.split_whitespace();
    let (Some(first), Some(second)) = (words.next(), words.next()) else { return false };
    block.heading.is_none()
        && !block.picture
        && CAPTIONED.contains(&first.to_lowercase().as_str())
        && second.starts_with(|c: char| c.is_ascii_digit())
}

/// A long paragraph as runs of whole sentences, each up to about `PART_WORDS`.
fn by_sentences(paragraph: &str) -> Vec<String> {
    let mut runs = Vec::new();
    let mut run: Vec<&str> = Vec::new();
    let mut sentence = 0;
    for word in paragraph.split_whitespace() {
        run.push(word);
        if word.ends_with(['.', '!', '?']) {
            sentence = run.len();
        }
        if run.len() >= PART_WORDS && sentence > 0 {
            let rest = run.split_off(sentence);
            runs.push(run.join(" "));
            run = rest;
            sentence = 0;
        }
    }
    if !run.is_empty() {
        runs.push(run.join(" "));
    }
    runs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_files_own_title_is_kept_without_a_converters_note() {
        assert_eq!(stored_title("AI Engineering (for True Epub)").as_deref(), Some("AI Engineering"));
        assert_eq!(stored_title(" Flash Boys. A Wall Street Revolt ").as_deref(), Some("Flash Boys. A Wall Street Revolt"));
        assert_eq!(stored_title("Microeconomics (2nd edition)").as_deref(), Some("Microeconomics (2nd edition)"));
        for none in ["", "Untitled", "lecture4.pdf", "Microsoft Word - notes.docx", "1234", "x"] {
            assert_eq!(stored_title(none), None, "{none}");
        }
    }

    fn docx(body: &str) -> String {
        format!(
            r#"<?xml version="1.0"?><w:document xmlns:w="{WORD}" xmlns:mc="{COMPATIBILITY}"
               xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing"><w:body>{body}</w:body></w:document>"#
        )
    }

    fn sentences(count: usize, words_each: usize) -> String {
        (0..count).map(|i| format!("{} s{i}.", vec!["word"; words_each - 1].join(" "))).collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn a_word_files_paragraphs_come_out_with_their_headings() {
        let xml = docx(
            r#"<w:p><w:pPr><w:pStyle w:val="Title"/></w:pPr><w:r><w:t>Demand and supply</w:t></w:r></w:p>
               <w:p><w:pPr><w:pStyle w:val="Heading2"/></w:pPr><w:r><w:t>Elasticity</w:t></w:r></w:p>
               <w:p><w:r><w:t xml:space="preserve">When the price </w:t></w:r><w:r><w:t>rises,</w:t><w:tab/><w:t>people buy less.</w:t></w:r></w:p>
               <w:p><w:pPr><w:outlineLvl w:val="2"/></w:pPr><w:r><w:t>What changes it</w:t></w:r></w:p>
               <w:p></w:p>"#,
        );
        assert_eq!(
            word_blocks(&xml).unwrap(),
            [
                Block::heading(1, "Demand and supply"),
                Block::heading(2, "Elasticity"),
                Block::text("When the price rises, people buy less."),
                Block::heading(3, "What changes it"),
            ]
        );
    }

    #[test]
    fn a_tables_cells_are_paragraphs() {
        let xml = docx(
            "<w:tbl><w:tr><w:tc><w:p><w:r><w:t>Bread</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>0.4</w:t></w:r></w:p></w:tc></w:tr></w:tbl>",
        );
        assert_eq!(word_blocks(&xml).unwrap(), [Block::text("Bread"), Block::text("0.4")]);
    }

    #[test]
    fn a_picture_is_marked_and_a_text_box_is_read_once() {
        let xml = docx(
            r#"<w:p><w:r><w:drawing><wp:inline/></w:drawing></w:r></w:p>
               <w:p><w:r><w:t>Outside</w:t></w:r><w:r><mc:AlternateContent>
                 <mc:Choice><w:drawing><w:txbxContent><w:p><w:r><w:t>In the box</w:t></w:r></w:p></w:txbxContent></w:drawing></mc:Choice>
                 <mc:Fallback><w:pict><w:txbxContent><w:p><w:r><w:t>In the box</w:t></w:r></w:p></w:txbxContent></w:pict></mc:Fallback>
               </mc:AlternateContent></w:r></w:p>"#,
        );
        assert_eq!(word_blocks(&xml).unwrap(), [Block::picture(""), Block::picture("Outside"), Block::text("In the box")]);
    }

    #[test]
    fn what_isnt_xml_is_refused() {
        assert!(word_blocks("not a document").is_err());
    }

    #[test]
    fn a_page_ends_before_the_paragraph_that_would_make_it_too_long() {
        let blocks = [Block::text(&sentences(20, 10)), Block::text(&sentences(10, 10)), Block::text(&sentences(10, 10))];
        let pages = pages(&blocks);
        assert_eq!(pages.iter().map(|page| page.blocks.len()).collect::<Vec<_>>(), [2, 1]);
        assert!(pages.iter().all(|page| page.heading.is_none()));
    }

    #[test]
    fn a_section_starts_a_page_once_the_page_has_enough() {
        let blocks = [
            Block::heading(1, "Demand"),
            Block::text(&sentences(9, 10)),
            Block::heading(2, "Supply"),
            Block::text(&sentences(2, 10)),
            Block::heading(2, "Elasticity"),
            Block::heading(3, "Of demand"),
            Block::text(&sentences(9, 10)),
        ];
        let pages = pages(&blocks);
        assert_eq!(pages.iter().map(|page| page.heading.as_deref()).collect::<Vec<_>>(), [Some("Demand"), Some("Supply")]);
        // "Supply" is too short to end its page, so "Elasticity" shares it.
        assert_eq!(pages[1].blocks.len(), 5);
    }

    #[test]
    fn a_heading_is_never_left_at_a_pages_foot() {
        let blocks = [Block::text(&sentences(30, 10)), Block::heading(3, "Worked problems"), Block::text(&sentences(10, 10))];
        let pages = pages(&blocks);
        assert_eq!(pages[0].blocks.len(), 1);
        assert_eq!(pages[1].heading.as_deref(), Some("Worked problems"));
        assert_eq!(pages[1].blocks[0], Block::heading(3, "Worked problems"));
    }

    #[test]
    fn a_page_that_runs_on_keeps_its_sections_heading() {
        let blocks = [Block::heading(1, "Demand"), Block::text(&sentences(30, 10)), Block::text(&sentences(30, 10))];
        let pages = pages(&blocks);
        assert_eq!(pages.len(), 2);
        assert_eq!(pages[1].heading.as_deref(), Some("Demand"));
    }

    #[test]
    fn a_pdfs_pages_are_its_own_and_carry_the_heading_in_force() {
        let line = |words: &str, top: f32, size: f32| pdf::Line {
            words: words.to_string(),
            left: 72.0,
            right: 400.0,
            top,
            bottom: top + size,
            size,
        };
        let sheet = |lines: Vec<pdf::Line>| pdf::Sheet { width: 600.0, height: 800.0, lines, pictures: Vec::new() };
        let body = "many words of body text to set the size of the body";
        let sheets = [
            sheet(vec![line("Demand", 100.0, 20.0), line(body, 140.0, 10.0)]),
            sheet(vec![line(body, 100.0, 10.0), line("Supply", 140.0, 20.0), line(body, 180.0, 10.0)]),
            sheet(vec![line(body, 100.0, 10.0)]),
            sheet(Vec::new()),
        ];
        let pages = pdf_pages(&sheets);
        assert_eq!(
            pages.iter().map(|page| page.heading.as_deref()).collect::<Vec<_>>(),
            [Some("Demand"), Some("Demand"), Some("Supply"), Some("Supply")]
        );
        assert_eq!(pages.iter().map(|page| page.blocks.len()).collect::<Vec<_>>(), [2, 3, 1, 0]);
    }

    #[test]
    fn a_part_sits_where_its_paragraphs_do() {
        let blocks = [Block::text("One.").at([0.1, 0.1, 0.5, 0.1]), Block::text("Two.").at([0.2, 0.25, 0.6, 0.05]), Block::picture("")];
        let parts = parts(&blocks);
        let [left, top, width, height] = parts[0].area.unwrap();
        assert!((left - 0.1).abs() < 1e-6 && (top - 0.1).abs() < 1e-6 && (width - 0.7).abs() < 1e-6 && (height - 0.2).abs() < 1e-6);
        assert_eq!(parts[1].area, None, "the picture's place wasn't given");
    }

    #[test]
    fn no_paragraphs_make_no_pages() {
        assert!(pages(&[]).is_empty());
        assert!(parts(&[]).is_empty());
    }

    #[test]
    fn short_paragraphs_are_joined_into_a_part() {
        let blocks = [
            Block::heading(2, "Elasticity"),
            Block::text(&sentences(5, 10)),
            Block::text(&sentences(5, 10)),
            Block::text(&sentences(5, 10)),
        ];
        let parts = parts(&blocks);
        assert_eq!(parts.len(), 2);
        assert!(parts[0].words.starts_with("Elasticity\n\n"));
        assert_eq!(parts[0].words.split_whitespace().count(), 101);
        assert!(parts.iter().all(|part| part.kind == Kind::Text));
    }

    #[test]
    fn a_long_paragraph_is_cut_at_its_sentences() {
        let parts = parts(&[Block::text(&sentences(25, 10))]);
        assert_eq!(parts.iter().map(|part| part.words.split_whitespace().count()).collect::<Vec<_>>(), [120, 120, 10]);
        assert!(parts.iter().all(|part| part.words.ends_with('.')));
    }

    #[test]
    fn a_picture_is_a_part_of_its_own_with_its_caption() {
        let blocks = [
            Block::text("Three things decide it."),
            Block::picture(""),
            Block::text("Figure 4.2 A steep curve and a flat one."),
            Block::text("Figure 4.2 shows the two cases."),
            Block::picture(""),
            Block::text("The second is time."),
        ];
        let parts = parts(&blocks);
        assert_eq!(
            parts.iter().map(|part| (part.kind, part.words.as_str())).collect::<Vec<_>>(),
            [
                (Kind::Text, "Three things decide it."),
                (Kind::Figure, "Figure 4.2 A steep curve and a flat one."),
                (Kind::Text, "Figure 4.2 shows the two cases."),
                (Kind::Figure, ""),
                (Kind::Text, "The second is time."),
            ]
        );
    }
}
