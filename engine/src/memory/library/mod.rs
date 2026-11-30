//! The Library (LIBRARY.md): documents someone brings for Fren to read and teach. A file added is copied beside the
//! memory, read into pages and parts, and kept; its parts get vectors when Fren is quiet, and a scan's pages are read
//! into words then too.

#[cfg(test)]
mod evals;
pub mod files;
pub mod scans;
pub mod shelf;

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail, ensure};
use base64::Engine;
use clap::Subcommand;
use jiff::Timestamp;
use jiff::tz::TimeZone;
use ukoo_core::library::{self, Kind, Page, pdf};
use ukoo_core::text;
use ukoo_protocol::{Folder, Heading as ShownHeading, Hit, Mark as ShownMark, Part as ShownPart, Shelved, ToClient};

use crate::memory::recall;
use crate::memory::store::Store;
use crate::memory::vault;
use crate::mind::ollama::Client;
use shelf::{Book, Heading, Kept, Mark, New};

#[derive(Subcommand)]
pub enum Command {
    /// What Fren's readers get off a file, page by page and part by part; nothing is kept
    Pages { file: PathBuf },
    /// Add a PDF or Word file to the Library
    Add { file: PathBuf },
    /// The documents in the Library, the latest opened first
    List,
    /// Take a document (b3) off the shelf, with its notes and talks
    Forget { book: String },
}

// How much of a part `pages` prints.
const SHOWN: usize = 72;
// A title is the first page's first big heading when it's this short; the file's name otherwise.
const TITLE_WORDS: usize = 12;
// The contents keep headings down to this level, and at most this many.
const CONTENTS_LEVEL: u8 = 3;
const MOST_CONTENTS: usize = 500;
// A page's picture is drawn this many pixels wide: twice the reader's width, for sharp text on a Retina screen.
pub const PICTURE_WIDTH: u32 = 1040;
// Scans are drawn this wide to be read: enough for small print. A line read less surely than SURE is marked unsure.
const SCAN_WIDTH: u32 = 1700;
const SURE: f32 = 0.8;
// Parts embedded in one request.
pub const EMBED_BATCH: usize = 32;

/// `ukoo library`.
pub async fn command(ollama: &Client, embedder: &str, db: &Path, command: Command) -> Result<()> {
    match command {
        Command::Pages { file } => print_pages(&file),
        Command::Add { file } => {
            let store = vault::open(db)?;
            let _held = crate::talk::chat::lock(db).context("drop the file on the Ukoo window instead")?;
            let added = add(&store, &file, Timestamp::now().as_second())?;
            println!("Added \"{}\" as b{}: {}.", added.title, added.book, counted(added.pages, "page"));
            if added.word {
                println!("{WORD_PAGES}");
            }
            if added.scans > 0 {
                println!("{} are scans: Fren reads them into words when it's next quiet.", counted(added.scans, "page"));
            }
            let mut embedded = 0;
            loop {
                let done = embed_some(&store, ollama, embedder, EMBED_BATCH).await?;
                if done == 0 {
                    break;
                }
                embedded += done;
            }
            println!("Ready to search: {}.", counted(embedded, "part"));
            Ok(())
        }
        Command::List => {
            let store = vault::open(db)?;
            let books = store.books()?;
            if books.is_empty() {
                println!("The Library is empty: `ukoo library add <file>` adds a PDF or Word file.");
            }
            for book in books {
                println!("  b{:<4} {}  {} · {}", book.id, book.title, caption(&book), book.folder.as_deref().unwrap_or("no folder"));
            }
            Ok(())
        }
        Command::Forget { book } => {
            let store = vault::open(db)?;
            let _held = crate::talk::chat::lock(db)?;
            let id: i64 = book.strip_prefix(['b', 'B']).unwrap_or(&book).parse().with_context(|| format!("expected b3, not {book}"))?;
            let title = store.book(id)?.map(|book| book.title).with_context(|| format!("there's no b{id}"))?;
            let left = left_in(&store, id)?;
            print!(
                "Take \"{title}\" off the shelf{}? It can't be undone. [y/N] ",
                if left.is_empty() { String::new() } else { format!(", with {left}") }
            );
            std::io::Write::flush(&mut std::io::stdout())?;
            let mut answer = String::new();
            std::io::stdin().read_line(&mut answer)?;
            if !matches!(answer.trim().to_lowercase().as_str(), "y" | "yes") {
                println!("Left it on the shelf.");
                return Ok(());
            }
            remove(&store, id)?;
            println!("Took \"{title}\" off the shelf.");
            Ok(())
        }
    }
}

/// What taking a document off the shelf takes with it: "3 notes, 1 highlight and 5 talks", or nothing.
pub fn left_in(store: &Store, book: i64) -> Result<String> {
    let marks = store.marks(book, &[shelf::NOTE, shelf::HIGHLIGHT, shelf::TALK])?;
    let kinds: Vec<String> = [(shelf::NOTE, "note"), (shelf::HIGHLIGHT, "highlight"), (shelf::TALK, "talk")]
        .into_iter()
        .map(|(kind, name)| (marks.iter().filter(|mark| mark.kind == kind).count(), name))
        .filter(|(n, _)| *n > 0)
        .map(|(n, name)| counted(n, name))
        .collect();
    Ok(match kinds.as_slice() {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    })
}

fn print_pages(file: &Path) -> Result<()> {
    let pages = files::pages(file)?;
    for (number, page) in pages.iter().enumerate() {
        let scan = if page.scan { " · a scan, for text recognition" } else { "" };
        println!("Page {} of {} · {}{scan}", number + 1, pages.len(), page.heading.as_deref().unwrap_or("no heading"));
        for (number, part) in library::parts(&page.blocks).iter().enumerate() {
            let kind = if part.kind == Kind::Figure { "figure" } else { "text" };
            let words = part.words.split_whitespace().collect::<Vec<_>>();
            println!("  {:>2} {kind:<6} {:>3} words  {}", number + 1, words.len(), text::cut(&words.join(" "), SHOWN));
        }
    }
    Ok(())
}

fn counted(n: usize, what: &str) -> String {
    if n == 1 { format!("1 {what}") } else { format!("{n} {what}s") }
}

/// Said once when a Word file is added, since its pages are cut by Fren.
pub const WORD_PAGES: &str = "A Word file has no pages of its own, so these won't match a printed copy.";

/// A document just put on the shelf, or given back its file.
#[derive(Debug)]
pub struct Added {
    pub book: i64,
    pub title: String,
    pub pages: usize,
    pub scans: usize,
    pub word: bool,
    /// The file of a document already on the shelf, whose copy didn't come with an import of the memory.
    pub restored: bool,
}

/// Adds the file at `path`: read first, so a file the Library can't take is refused before anything is kept, then
/// copied beside the memory and shelved with its parts.
pub fn add(store: &Store, path: &Path, at: i64) -> Result<Added> {
    let folder = store.library().context("this memory isn't kept in a folder, so it has nowhere to keep files")?;
    let pages = files::pages(path)?;
    ensure!(!pages.is_empty(), "{} has no pages", path.display());
    let kind = path.extension().and_then(|kind| kind.to_str()).unwrap_or_default().to_lowercase();
    let scans: Vec<usize> = pages.iter().enumerate().filter(|(_, page)| page.scan).map(|(i, _)| i + 1).collect();
    let format = match kind.as_str() {
        "docx" => "word",
        _ if scans.len() * 2 > pages.len() => "scan",
        _ => "pdf",
    };
    let title = (kind == "pdf").then(|| files::pdf_title(path)).flatten().unwrap_or_else(|| title_of(path, &pages));
    std::fs::create_dir_all(&folder).with_context(|| format!("making {}", folder.display()))?;
    // An import keeps a document's words and marks but not its file: the same file added again goes back to it.
    let without_file = store
        .books()?
        .into_iter()
        .find(|book| book.title == title && book.format == format && book.pages == pages.len() && !folder.join(&book.file).exists());
    if let Some(book) = without_file {
        std::fs::copy(path, folder.join(&book.file)).with_context(|| format!("copying {} into the Library", path.display()))?;
        return Ok(Added { book: book.id, title, pages: pages.len(), scans: scans.len(), word: format == "word", restored: true });
    }
    let file = copy_name(&folder, path, &kind, at);
    std::fs::copy(path, folder.join(&file)).with_context(|| format!("copying {} into the Library", path.display()))?;
    let new = New {
        title: &title,
        format,
        file: &file,
        pages: pages.len(),
        unread: &scans,
        contents: &contents(&pages),
        parts: &kept(&pages),
        at,
    };
    let book = store.shelve(&new).inspect_err(|_| {
        std::fs::remove_file(folder.join(&file)).ok();
    })?;
    Ok(Added { book, title, pages: pages.len(), scans: scans.len(), word: format == "word", restored: false })
}

/// Most a file sent from the face page may be.
pub const MOST_UPLOAD: usize = 200 * 1024 * 1024;

/// Adds a file the face page sent as `name`: written under that name in a folder of its own beside the copies, so it's
/// read and named as a dropped file is, and gone again once it's added or refused.
pub fn add_bytes(store: &Store, name: &str, bytes: &[u8], at: i64) -> Result<Added> {
    // Only the name's last part: a name from the page never writes outside the folder.
    let name =
        Path::new(name).file_name().and_then(|name| name.to_str()).filter(|name| !name.starts_with('.')).context("a file with no name")?;
    let incoming = store.library().context("this memory isn't kept in a folder, so it has nowhere to keep files")?.join(".incoming");
    std::fs::create_dir_all(&incoming).with_context(|| format!("making {}", incoming.display()))?;
    let path = incoming.join(name);
    std::fs::write(&path, bytes).with_context(|| format!("writing {}", path.display()))?;
    let added = add(store, &path, at);
    std::fs::remove_file(&path).ok();
    added
}

/// The first page's first big heading when it's short enough to be a title; the file's name otherwise.
fn title_of(path: &Path, pages: &[Page]) -> String {
    let heading = pages[0]
        .blocks
        .iter()
        .find(|block| block.heading.is_some_and(|level| level <= 2))
        .map(|block| block.words.trim().to_string())
        .filter(|words| !words.is_empty() && words.split_whitespace().count() <= TITLE_WORDS);
    heading.unwrap_or_else(|| {
        let stem = path.file_stem().and_then(|stem| stem.to_str()).unwrap_or("Untitled");
        let words = stem.replace(['_', '-'], " ").split_whitespace().collect::<Vec<_>>().join(" ");
        let mut letters = words.chars();
        letters.next().map_or_else(|| "Untitled".to_string(), |first| first.to_uppercase().chain(letters).collect())
    })
}

/// A name for the copy no other file has: when it was added and the file's own name, safe for any system.
fn copy_name(folder: &Path, path: &Path, kind: &str, at: i64) -> String {
    let stem: String = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("file")
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .take(60)
        .collect();
    (0..)
        .map(|n| if n == 0 { format!("{at}-{stem}.{kind}") } else { format!("{at}-{stem}-{n}.{kind}") })
        .find(|name| !folder.join(name).exists())
        .expect("some name is free")
}

fn contents(pages: &[Page]) -> Vec<Heading> {
    let mut contents: Vec<Heading> = Vec::new();
    for (number, page) in pages.iter().enumerate() {
        for block in &page.blocks {
            let Some(level) = block.heading.filter(|level| *level <= CONTENTS_LEVEL) else { continue };
            let title = block.words.trim();
            if title.is_empty() || contents.last().is_some_and(|last| last.title == title) {
                continue;
            }
            contents.push(Heading { title: title.to_string(), page: number + 1, level });
        }
    }
    contents.truncate(MOST_CONTENTS);
    contents
}

fn kept(pages: &[Page]) -> Vec<Kept> {
    pages
        .iter()
        .enumerate()
        .flat_map(|(number, page)| {
            library::parts(&page.blocks).into_iter().enumerate().map(move |(part, cut)| Kept {
                page: number + 1,
                part: part + 1,
                kind: cut.kind,
                words: cut.words,
                area: cut.area,
                unsure: cut.unsure,
            })
        })
        .collect()
}

/// The PDFs on the shelf whose words came off their pages, not off a scan: each document's number, its copy and title.
pub fn shelved_pdfs(store: &Store) -> Result<Vec<(i64, PathBuf, String)>> {
    Ok(store
        .books()?
        .into_iter()
        .filter(|book| book.format == "pdf")
        .filter_map(|book| Some((book.id, file_of(store, &book).ok()?, book.title)))
        .collect())
}

/// A PDF's parts as the reader reads them now, for a document read before a change to it.
pub fn read_again(path: &Path) -> Result<Vec<Kept>> {
    Ok(kept(&files::pages(path)?))
}

/// What reading a document again changes, kept where its pages cut into the same parts: (page, part, new words). A page
/// cut differently keeps its old words, so marks and places on it still point where they did.
pub fn changed_words(kept: &[Kept], fresh: &[Kept]) -> Vec<(usize, usize, String)> {
    let page = |parts: &[Kept], n: usize| -> Vec<Kept> { parts.iter().filter(|part| part.page == n).cloned().collect() };
    let pages = fresh.iter().map(|part| part.page).max().unwrap_or(0);
    (1..=pages)
        .flat_map(|n| {
            let (was, now) = (page(kept, n), page(fresh, n));
            let same_cut = was.len() == now.len() && was.iter().zip(&now).all(|(was, now)| was.kind == now.kind);
            was.into_iter()
                .zip(now)
                .filter(move |(was, now)| same_cut && was.words != now.words)
                .map(|(_, now)| (now.page, now.part, now.words))
                .collect::<Vec<_>>()
        })
        .collect()
}

pub fn remove(store: &Store, book: i64) -> Result<bool> {
    let Some(file) = store.remove_book(book)? else { return Ok(false) };
    if let Some(folder) = store.library() {
        std::fs::remove_file(folder.join(file)).ok();
    }
    Ok(true)
}

/// Where a document's copy is.
pub fn file_of(store: &Store, book: &Book) -> Result<PathBuf> {
    Ok(store.library().context("this memory keeps no files")?.join(&book.file))
}

/// How far along a document is, for the shelf.
pub fn caption(book: &Book) -> String {
    if !book.unread.is_empty() {
        return format!("Reading the scan, page {} of {}", book.pages - book.unread.len() + 1, book.pages);
    }
    match (book.opened_at, book.place.page) {
        (None, _) => "Not started".to_string(),
        (Some(_), page) if page >= book.pages && book.pages > 1 => "Finished".to_string(),
        (Some(_), page) => format!("Page {page} of {}", book.pages),
    }
}

fn day(at: i64) -> String {
    Timestamp::from_second(at).map_or_else(|_| String::new(), |at| at.to_zoned(TimeZone::system()).strftime("%-d %b").to_string())
}

/// The colour of a folder, one of five, the same for its name every time.
fn colour(name: &str) -> u8 {
    1 + (name.to_lowercase().bytes().fold(0u32, |sum, byte| sum.wrapping_mul(31).wrapping_add(u32::from(byte))) % 5) as u8
}

/// The shelf, for the page.
pub fn shelf(store: &Store) -> Result<ToClient> {
    let books = store.books()?;
    let mut folders: Vec<String> = books.iter().filter_map(|book| book.folder.clone()).collect();
    folders.sort_by_key(|folder| folder.to_lowercase());
    folders.dedup_by_key(|folder| folder.to_lowercase());
    let mut tags: Vec<String> = books.iter().flat_map(|book| book.tags.clone()).collect();
    tags.sort();
    tags.dedup();
    let shelved = books
        .iter()
        .map(|book| {
            let (notes, talks) = store.mark_counts(book.id)?;
            Ok(Shelved {
                book: book.id,
                title: book.title.clone(),
                format: book.format.clone(),
                pages: book.pages,
                page: book.place.page,
                folder: book.folder.clone(),
                tags: book.tags.clone(),
                notes,
                talks,
                caption: caption(book),
                read_pages: book.pages - book.unread.len(),
                opened: book.opened_at,
                heading: book.heading_on(book.place.page).map(str::to_string),
            })
        })
        .collect::<Result<_>>()?;
    let folders = folders.into_iter().map(|name| Folder { colour: colour(&name), name }).collect();
    Ok(ToClient::Library { books: shelved, folders, tags })
}

/// What a mark shows: its words and when it was left.
fn shown_mark(mark: &Mark, with_page: bool) -> ShownMark {
    let text = match mark.kind.as_str() {
        shelf::TALK => mark.body["asked"].as_str(),
        shelf::QUIZ => mark.body["question"].as_str(),
        shelf::CARD => mark.body["term"].as_str(),
        _ => mark.body["text"].as_str(),
    };
    let caption = match mark.kind.as_str() {
        shelf::TALK => format!("{} · {}", day(mark.made_at), mark.body["answer"].as_str().unwrap_or_default()),
        // Kept items of a quiz or cards, by the pages they were made for, so the notebook offers them again.
        shelf::QUIZ | shelf::CARD => match (mark.body["pages"][0].as_u64(), mark.body["pages"][1].as_u64()) {
            (Some(from), Some(to)) => format!("Pages {from} to {to}"),
            _ => format!("Page {}", mark.page),
        },
        _ => day(mark.made_at),
    };
    ShownMark {
        mark: mark.id,
        page: with_page.then_some(mark.page),
        part: mark.part,
        kind: mark.kind.clone(),
        text: text.unwrap_or_default().to_string(),
        caption,
    }
}

const SHOWN_MARKS: &[&str] = &[shelf::NOTE, shelf::HIGHLIGHT, shelf::TALK];

/// A document, for the reader and the notebook: its marks, and the quiz questions and cards kept from it.
pub fn book_shown(store: &Store, book: &Book) -> Result<ToClient> {
    let kinds = [SHOWN_MARKS, &[shelf::QUIZ, shelf::CARD]].concat();
    let marks = store.marks(book.id, &kinds)?.iter().map(|mark| shown_mark(mark, true)).collect();
    let contents = book
        .contents
        .iter()
        .map(|heading| ShownHeading { title: heading.title.clone(), page: heading.page, level: heading.level })
        .collect();
    Ok(ToClient::Book {
        book: book.id,
        title: book.title.clone(),
        format: book.format.clone(),
        pages: book.pages,
        page: book.place.page,
        contents,
        marks,
    })
}

/// A page of a document, with its picture when it has one.
pub fn page_shown(store: &Store, book: &Book, page: usize) -> Result<ToClient> {
    let parts = store
        .book_page(book.id, page)?
        .into_iter()
        .map(|part| ShownPart {
            part: part.part,
            kind: shelf::kind_name(part.kind).to_string(),
            text: part.words,
            place: part.area,
            unsure: part.unsure,
        })
        .collect();
    let marks = store.marks(book.id, SHOWN_MARKS)?.iter().filter(|mark| mark.page == page).map(|mark| shown_mark(mark, false)).collect();
    let picture = match book.format.as_str() {
        "word" => None,
        _ => match files::picture(&file_of(store, book)?, page - 1, PICTURE_WIDTH).and_then(|picture| files::png(&picture)) {
            Ok(png) => Some(format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(png))),
            Err(_) => None,
        },
    };
    Ok(ToClient::Page { book: book.id, page, heading: book.heading_on(page).unwrap_or_default().to_string(), picture, parts, marks })
}

/// Gives up to `most` parts their vectors; how many.
pub async fn embed_some(store: &Store, ollama: &Client, embedder: &str, most: usize) -> Result<usize> {
    let waiting = store.unembedded(most)?;
    if waiting.is_empty() {
        return Ok(0);
    }
    let inputs: Vec<String> = waiting.iter().map(|(_, _, _, words)| recall::as_document(embedder, words)).collect();
    let vectors = ollama.embed(embedder, &inputs).await?;
    if vectors.len() != waiting.len() {
        bail!("asked for {} vectors and got {}", waiting.len(), vectors.len());
    }
    for ((book, page, part, _), vector) in waiting.iter().zip(vectors) {
        store.set_part_vector(*book, *page, *part, &recall::unit(vector))?;
    }
    Ok(waiting.len())
}

/// Scanned page `page`, from 1, of the PDF at `path`, drawn to be read.
pub fn scan_picture(path: &Path, page: usize) -> Result<files::Picture> {
    files::picture(path, page - 1, SCAN_WIDTH)
}

/// The words of scanned page `page`, read off its picture by text recognition and cut into parts.
pub fn read_scan(picture: &files::Picture, page: usize) -> Result<Vec<Kept>> {
    let read = scans::lines(picture)?;
    let sheet = scan_sheet(&read, picture.width as f32, picture.height as f32);
    let body = pdf::body_size(std::slice::from_ref(&sheet));
    Ok(scan_parts(&read, &sheet, body, &[])
        .into_iter()
        .enumerate()
        .map(|(part, cut)| Kept { page, part: part + 1, kind: cut.kind, words: cut.words, area: cut.area, unsure: cut.unsure })
        .collect())
}

/// A scanned page's lines as a PDF page's are given, so the PDF reader's rules cut it: a word broken at a line's end,
/// with the next line going on in lower case, is marked as a typesetter marks one, to be put back together.
pub fn scan_sheet(read: &[scans::ScanLine], width: f32, height: f32) -> pdf::Sheet {
    let lines = read
        .iter()
        .enumerate()
        .map(|(i, line)| {
            let goes_on = read.get(i + 1).is_some_and(|next| next.words.starts_with(char::is_lowercase));
            let mut words = line.words.clone();
            if goes_on && words.ends_with('-') && words.chars().rev().nth(1).is_some_and(char::is_alphabetic) {
                words.pop();
                words.push('\u{2010}');
            }
            pdf::Line { words, left: line.left, right: line.right, top: line.top, bottom: line.bottom, size: line.bottom - line.top }
        })
        .collect();
    pdf::Sheet { width, height, lines, pictures: Vec::new() }
}

/// A scanned page's parts, its running heads left out: each marked when the reading wasn't sure of a line in it.
pub fn scan_parts(read: &[scans::ScanLine], sheet: &pdf::Sheet, body: f32, running: &[String]) -> Vec<library::Part> {
    let unsure: Vec<&str> = read.iter().filter(|line| line.sure < SURE).map(|line| line.words.as_str()).collect();
    let blocks: Vec<library::Block> = pdf::blocks(sheet, body, running)
        .into_iter()
        .map(|block| library::Block { unsure: unsure.iter().any(|words| block.words.contains(words)), ..block })
        .collect();
    library::parts(&blocks)
}

/// A part found for a question or a search, and how well it fits.
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    pub book: i64,
    pub page: usize,
    pub part: usize,
    pub words: String,
    pub score: f32,
}

// Parts fitting less than this aren't found; one holding the words as written is lifted by `HOLDS`, and one on the page
// open now by `NEAR`, so "what does that mean?" stays on the page.
const FITS: f32 = 0.35;
const HOLDS: f32 = 0.15;
const NEAR: f32 = 0.08;

/// The parts that best fit `asked`, of one document or all, best first: by meaning where parts have vectors, by the
/// words as written where they don't yet.
pub async fn search(
    store: &Store,
    ollama: &Client,
    embedder: &str,
    asked: &str,
    book: Option<i64>,
    near: Option<(i64, usize)>,
    most: usize,
) -> Result<Vec<Found>> {
    let searchable = store.searchable(book)?;
    let holding = store.parts_holding(asked.trim(), book, 50)?;
    let mut found: Vec<Found> = Vec::new();
    if !searchable.is_empty() {
        let query = ollama.embed(embedder, &[recall::as_query(embedder, asked)]).await?.pop().context("no vector for the question")?;
        let query = recall::unit(query);
        for part in searchable {
            let mut score: f32 = part.vector.iter().zip(&query).map(|(a, b)| a * b).sum();
            if near == Some((part.book, part.page)) {
                score += NEAR;
            }
            if holding.iter().any(|(b, p, n, _)| (*b, *p, *n) == (part.book, part.page, part.part)) {
                score += HOLDS;
            }
            found.push(Found { book: part.book, page: part.page, part: part.part, words: part.words, score });
        }
    }
    for (b, p, n, words) in holding {
        if !found.iter().any(|f| (f.book, f.page, f.part) == (b, p, n)) {
            found.push(Found { book: b, page: p, part: n, words, score: FITS + HOLDS });
        }
    }
    found.retain(|found| found.score >= FITS);
    found.sort_by(|a, b| b.score.total_cmp(&a.score));
    found.truncate(most);
    Ok(found)
}

/// What a search found, for the page.
pub fn found_shown(text: &str, found: &[Found]) -> ToClient {
    let hits = found
        .iter()
        .map(|found| Hit { book: found.book, page: found.page, part: found.part, words: text::cut(&found.words, 240) })
        .collect();
    ToClient::Found { text: text.to_string(), hits }
}

/// A Word file named `name` in `dir`, for tests: a title and its paragraphs.
#[cfg(test)]
pub(crate) fn word_file(dir: &Path, name: &str, title: &str, paragraphs: &[&str]) -> PathBuf {
    use std::io::Write;
    let paragraphs: String = paragraphs.iter().map(|words| format!("<w:p><w:r><w:t>{words}</w:t></w:r></w:p>")).collect();
    let xml = format!(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
            <w:p><w:pPr><w:pStyle w:val="Title"/></w:pPr><w:r><w:t>{title}</w:t></w:r></w:p>{paragraphs}</w:body></w:document>"#
    );
    let path = dir.join(name);
    let mut archive = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
    archive.start_file("word/document.xml", zip::write::SimpleFileOptions::default()).unwrap();
    archive.write_all(xml.as_bytes()).unwrap();
    archive.finish().unwrap();
    path
}

#[cfg(test)]
mod tests {
    use super::*;

    fn memory(name: &str) -> (Store, PathBuf) {
        let dir = std::env::temp_dir().join(format!("ukoo-library-{name}-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).unwrap();
        (Store::open_with(&dir.join("memory.sqlite"), None).unwrap(), dir)
    }

    #[test]
    fn a_file_added_is_copied_shelved_and_shown() {
        let (store, dir) = memory("add");
        let added = add(
            &store,
            &word_file(&dir, "my essay_draft.docx", "Market failure", &["Markets fail when prices leave out costs."]),
            1_700_000_000,
        )
        .unwrap();
        assert_eq!((added.title.as_str(), added.pages, added.scans), ("Market failure", 1, 0));
        let book = store.book(added.book).unwrap().unwrap();
        assert_eq!(book.format, "word");
        assert!(file_of(&store, &book).unwrap().exists(), "the copy is beside the memory");
        assert_eq!(caption(&book), "Not started");
        let ToClient::Library { books, .. } = shelf(&store).unwrap() else { panic!("a shelf") };
        assert_eq!(books[0].title, "Market failure");
        let ToClient::Page { parts, picture, heading, .. } = page_shown(&store, &book, 1).unwrap() else { panic!("a page") };
        assert_eq!((picture, heading.as_str()), (None, "Market failure"));
        assert!(parts[0].text.contains("Markets fail"));
        assert!(remove(&store, added.book).unwrap());
        assert!(!file_of(&store, &book).unwrap().exists(), "the copy goes with it");
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn the_shelf_says_when_a_document_was_opened_and_the_section_its_page_is_in() {
        let (store, dir) = memory("opened");
        let added = add(&store, &word_file(&dir, "n.docx", "Market failure", &["Markets fail."]), 1_700_000_000).unwrap();
        let first = |store: &Store| {
            let ToClient::Library { mut books, .. } = shelf(store).unwrap() else { panic!("a shelf") };
            books.remove(0)
        };
        let never = first(&store);
        assert_eq!((never.opened, never.heading.as_deref()), (None, Some("Market failure")), "added, not opened");
        store.leave_at(added.book, shelf::Place::default(), 1_700_000_500).unwrap();
        assert_eq!(first(&store).opened, Some(1_700_000_500));
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn a_file_the_library_cant_take_leaves_nothing_behind() {
        let (store, dir) = memory("refuse");
        let sheet = dir.join("grades.xlsx");
        std::fs::write(&sheet, b"not really").unwrap();
        assert!(add(&store, &sheet, 1).unwrap_err().to_string().contains("PDF and Word"));
        assert!(store.books().unwrap().is_empty());
        assert!(!dir.join("library").exists() || std::fs::read_dir(dir.join("library")).unwrap().next().is_none());
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn the_same_file_added_again_gives_an_imported_document_its_file_back() {
        let (store, dir) = memory("restore");
        let file = word_file(&dir, "notes.docx", "Market failure", &["Markets fail when prices leave out costs."]);
        let first = add(&store, &file, 1_700_000_000).unwrap();
        let book = store.book(first.book).unwrap().unwrap();
        std::fs::remove_file(file_of(&store, &book).unwrap()).unwrap();
        let again = add(&store, &file, 1_700_000_500).unwrap();
        assert_eq!((again.book, again.restored), (first.book, true), "the same document, not a second one");
        assert_eq!(store.books().unwrap().len(), 1);
        assert!(file_of(&store, &book).unwrap().exists(), "its copy is back under its own name");
        let third = add(&store, &file, 1_700_001_000).unwrap();
        assert!(!third.restored && third.book != first.book, "with its copy there, the file is a document of its own");
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn a_file_sent_from_the_page_is_added_under_its_own_name_and_nowhere_else() {
        let (store, dir) = memory("bytes");
        let made = word_file(&dir, "made.docx", "Market failure", &["Markets fail when prices leave out costs."]);
        let bytes = std::fs::read(&made).unwrap();
        let added = add_bytes(&store, "../../lecture 4.docx", &bytes, 1_700_000_000).unwrap();
        assert_eq!(added.title, "Market failure");
        let book = store.book(added.book).unwrap().unwrap();
        assert!(book.file.ends_with("-lecture-4.docx"), "named for the file sent: {}", book.file);
        let incoming = store.library().unwrap().join(".incoming");
        assert!(std::fs::read_dir(&incoming).unwrap().next().is_none(), "nothing left where it arrived");
        assert!(!dir.parent().unwrap().join("lecture 4.docx").exists(), "a name from the page writes nowhere outside");
        assert!(add_bytes(&store, ".hidden.docx", &bytes, 1).is_err());
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn read_again_only_a_page_cut_the_same_takes_its_new_words() {
        let part = |page, part, words: &str| Kept { page, part, kind: Kind::Text, words: words.into(), area: None, unsure: false };
        let kept = [part(1, 1, "are decided by developers. NOTE"), part(1, 2, "Why tokens?"), part(2, 1, "Two kinds."), part(2, 2, "NOTE")];
        let fresh = [part(1, 1, "are decided by developers."), part(1, 2, "Note: Why tokens?"), part(2, 1, "Two kinds.")];
        assert_eq!(
            changed_words(&kept, &fresh),
            [(1, 1, "are decided by developers.".to_string()), (1, 2, "Note: Why tokens?".to_string())],
            "page 2 now cuts into fewer parts, so it keeps its words and its marks"
        );
    }

    #[test]
    fn what_goes_with_a_document_taken_off_the_shelf_is_counted() {
        let (store, dir) = memory("left");
        let added = add(&store, &word_file(&dir, "n.docx", "Market failure", &["Markets fail."]), 1).unwrap();
        assert_eq!(left_in(&store, added.book).unwrap(), "");
        for kind in [shelf::NOTE, shelf::NOTE, shelf::TALK] {
            let body = serde_json::json!({ "text": "x" });
            store
                .add_mark(&shelf::Leaving { book: added.book, page: 1, part: None, kind, body: &body, conversation: None, at: 1 })
                .unwrap();
        }
        assert_eq!(left_in(&store, added.book).unwrap(), "2 notes and 1 talk");
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn a_title_comes_from_the_first_big_heading_or_the_files_name() {
        let pages = [Page { heading: None, blocks: vec![library::Block::text("Just words.")], scan: false }];
        assert_eq!(title_of(Path::new("/a/week_4-notes.pdf"), &pages), "Week 4 notes");
        let titled = [Page { heading: None, blocks: vec![library::Block::heading(1, "Demand and supply")], scan: false }];
        assert_eq!(title_of(Path::new("/a/x.pdf"), &titled), "Demand and supply");
    }

    #[test]
    fn a_folder_keeps_its_colour() {
        assert_eq!(colour("Microeconomics"), colour("microeconomics"));
        assert!((1..=5).contains(&colour("Cell biology")));
    }

    #[test]
    fn the_caption_says_how_far_along_it_is() {
        let book = |unread: Vec<usize>, opened: Option<i64>, page: usize| Book {
            id: 1,
            title: String::new(),
            format: "pdf".into(),
            file: String::new(),
            pages: 48,
            unread,
            place: shelf::Place { page, ..shelf::Place::default() },
            folder: None,
            tags: Vec::new(),
            contents: Vec::new(),
            added_at: 0,
            opened_at: opened,
        };
        assert_eq!(caption(&book(vec![14, 15], None, 1)), "Reading the scan, page 47 of 48");
        assert_eq!(caption(&book(Vec::new(), Some(5), 12)), "Page 12 of 48");
        assert_eq!(caption(&book(Vec::new(), Some(5), 48)), "Finished");
    }
}
