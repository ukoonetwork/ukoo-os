//! The Library in a conversation: the document open, a page fetched to read or a part
//! explained, what the face page asks of it, a question answered from it, and a quiz or cards made from its pages.
//! Whose turn it is stays with `Turns`; the words that ask are caught in `ukoo_core::library::asks`.

use std::sync::{Arc, Mutex};

use anyhow::Result;
use jiff::Timestamp;
use serde_json::{Value, json};
use tokio::task::JoinHandle;
use ukoo_core::library::asks::{self, Filing, Leave, Move, Study as Asked, Summed};
use ukoo_core::library::teach::{self, How, Unit};
use ukoo_core::library::{Kind, pdf};
use ukoo_protocol::{Card, Cite, FromClient, Missed, Mode, Shows, ToClient};

use crate::memory::library;
use crate::memory::library::shelf::{self, Book, Kept, Leaving, Mark, Place};
use crate::memory::store::{Speaker, Store};
use crate::mind::llama::{ChatOpts, Client};
use crate::setup::plan::{Part, With};
use crate::talk::aloud::{BookAt, Leaf, OnPage, Opened, Reader, Saved, Source, Text, Unread};
use crate::talk::chat::{Parts, Seen};
use crate::talk::reply::say_line;
use crate::talk::screen::Screen;

// A spoken explanation is at most five sentences.
const EXPLAIN_TOKENS: i32 = 320;
const ITEM_TOKENS: i32 = 300;
const SUMMARY_TOKENS: i32 = 700;
// A summary's ask fits the Mind's 4,096-token context: up to 10,000 characters of pages (about 2,500 tokens), or 1,800
// words of notes on them, with room for the answer.
const MOST_SUMMED: usize = 10_000;
const MOST_NOTES: usize = 1_800;
// At about 10 s an ask, the most chunks summed up for one ask: some 60 pages, a few minutes.
const MOST_CHUNKS: usize = 20;
// A web page is cut into parts this long, at its lines, to go into chunks like a document's pages.
const PART_CHARS: usize = 2_000;
// A quiz has this many questions and cards this many cards.
const QUESTIONS: usize = 5;
const CARDS: usize = 8;
// How many parts go under a question asked with a document open.
const UNDER_A_QUESTION: usize = 3;
const NO_BOOK: &str = "That document isn't in the Library any more.";
const UNREAD: &str = "I haven't read that page's words yet: it's a scan, and I read those when it's quiet.";
const NO_MORE_WORDS: &str = "There are no more words in it.";
const ADD_HOW: &str = "Pick it with Add a file in the Library, or drop it on my window.";

/// The setting that has a reading or a lesson go on to the next page without asking first; off, Fren asks at each
/// page's end.
pub const TURNS_PAGES: &str = "teach_turns_pages";

pub fn turns_pages(store: &Store) -> Result<bool> {
    Ok(store.setting(TURNS_PAGES)?.as_deref() == Some("on"))
}

/// The document open in the Library, as the conversation holds it.
pub(crate) struct Desk {
    pub(super) book: i64,
    pub(super) title: String,
    pub(super) page: usize,
    pub(super) mode: Mode,
    pub(super) part: Option<usize>,
    /// Opened on the face page, so it stays open until the page leaves it; one opened by voice closes with its
    /// conversation.
    pub(super) on_page: bool,
    /// Teaching: the part just explained, and the explanation, which the next part's call is given.
    pub(super) last: Option<(usize, String)>,
    /// What Fren last said about it, an explanation or an answer, for "keep that as a note": its part, and its words.
    pub(super) said: Option<(Option<usize>, String)>,
    /// Whether the line being answered asks something, and the parts that went with it, so the answer can say which it
    /// came from.
    pub(super) question: bool,
    pub(super) asked: Vec<teach::Found>,
    /// Teaching: the next part's explanation, written while this one is said.
    ahead: Option<(Leaf, JoinHandle<Result<String>>)>,
    pub(super) study: Option<Studying>,
}

impl Desk {
    fn new(book: &Book, on_page: bool) -> Self {
        Self {
            book: book.id,
            title: book.title.clone(),
            page: book.place.page.clamp(1, book.pages.max(1)),
            mode: book.place.mode,
            part: book.place.part,
            on_page,
            last: None,
            said: None,
            question: false,
            asked: Vec::new(),
            ahead: None,
            study: None,
        }
    }

    /// Stops writing ahead: anything said or typed takes the Mind first.
    pub(super) fn stop_ahead(&mut self) {
        if let Some((_, writing)) = self.ahead.take() {
            writing.abort();
        }
    }
}

/// Where each piece of a page read aloud sits on it, for the face page to light: the document, its page, and each piece's
/// part and end.
pub(crate) struct Lit {
    pub(crate) book: i64,
    pub(crate) page: usize,
    pub(crate) ends: Vec<(usize, usize)>,
}

pub(crate) type Lighting = Arc<Mutex<Option<Lit>>>;

/// The place on the page of piece `piece` of what's lit, as the page is told it.
pub(crate) fn lit_at(lighting: &Lighting, piece: usize, ms: u64) -> Option<ToClient> {
    let lit = lighting.lock().unwrap();
    let lit = lit.as_ref()?;
    let (part, upto) = *lit.ends.get(piece)?;
    Some(ToClient::At { book: lit.book, page: lit.page, part, mode: Mode::Read, upto: Some(upto), ms: Some(ms) })
}

/// A reading of a Library page stopped at piece `place`: the part it stopped in is kept as the document's place, and the
/// desk's, so a note goes on that part and the document goes on from it another day.
pub(super) fn stopped_at(parts: Parts<'_>, seen: &mut Seen, place: usize) {
    let lit = parts.screen.lighting.lock().unwrap();
    let Some((book, page, part)) = lit.as_ref().and_then(|lit| Some((lit.book, lit.page, lit.ends.get(place)?.0))) else { return };
    drop(lit);
    if let Some(desk) = seen.desk.as_mut().filter(|desk| desk.book == book && desk.page == page) {
        desk.part = Some(part);
    }
    parts.store.leave_at(book, Place { page, part: Some(part), mode: Mode::Read }, Timestamp::now().as_second()).ok();
}

/// Where `leaf` is now, for a move that means "here": the part the desk is at on that page, when it's the same page.
pub(super) fn here(seen: &Seen, leaf: Leaf) -> Leaf {
    let part = seen.desk.as_ref().filter(|desk| desk.book == leaf.book && desk.page == leaf.page).and_then(|desk| desk.part);
    Leaf { part: part.or(leaf.part), ..leaf }
}

fn link(book: i64, page: usize) -> String {
    format!("library:{book}/{page}")
}

/// The document and page a reading kept from another day was at, when it was a Library document's.
pub(super) fn saved_leaf(store: &Store, saved: &Saved) -> Option<Leaf> {
    let (book, page) = saved.link.strip_prefix("library:")?.split_once('/')?;
    let (book, page): (i64, usize) = (book.parse().ok()?, page.parse().ok()?);
    let place = store.book(book).ok().flatten().map(|book| book.place);
    let mode = place.map_or(Mode::Read, |place| place.mode);
    // A lesson goes on at the part it was at; part 1 would teach the page's earlier parts again.
    let part = place.filter(|place| place.page == page).and_then(|place| place.part);
    Some(Leaf { book, page, part, mode, how: How::Plain })
}

/// Opens `book` on the face page at `page`, or where it was left: the document, then the page. `on_page` when the page
/// opened it; otherwise the page is told Fren did, so its reader shows it.
fn open(parts: Parts<'_>, seen: &mut Seen, book: &Book, page: Option<usize>, on_page: bool) -> Result<()> {
    seen.page = None;
    let page = page.unwrap_or(book.place.page).clamp(1, book.pages.max(1));
    let desk = desk_for(seen, book, on_page);
    if desk.page != page {
        desk.part = None;
    }
    desk.page = page;
    let place = Place { page, ..book.place };
    parts.store.leave_at(book.id, place, Timestamp::now().as_second())?;
    let book = Book { place, ..book.clone() };
    parts.screen.to_page(library::book_shown(parts.store, &book)?);
    parts.screen.to_page(library::page_shown(parts.store, &book, page)?);
    if !on_page {
        parts.screen.to_page(ToClient::OpenBook { book: book.id });
    }
    Ok(())
}

/// The desk for `book`: the one open when it's this document, or a new one. `on_page` when the face page opened it, so it
/// stays open past its conversation.
fn desk_for<'a>(seen: &'a mut Seen, book: &Book, on_page: bool) -> &'a mut Desk {
    if seen.desk.as_ref().is_none_or(|desk| desk.book != book.id) {
        close(seen);
        seen.desk = Some(Desk::new(book, false));
    }
    let desk = seen.desk.as_mut().expect("just set");
    desk.on_page |= on_page;
    desk
}

/// Closes the document open, if one is: questions go with no document's parts after this. The document it was.
fn close(seen: &mut Seen) -> Option<i64> {
    let mut desk = seen.desk.take()?;
    desk.stop_ahead();
    Some(desk.book)
}

/// Closes the document open without the page asking, as when told to or when one opened by voice ends with its talk, and
/// tells the page, whose reader leaves it.
pub(super) fn put_away(screen: &Screen, seen: &mut Seen) {
    if let Some(book) = close(seen) {
        screen.to_page(ToClient::CloseBook { book });
    }
}

/// Whether a scanned page was read too badly to read out or teach from: most of its parts have lines the reading wasn't
/// sure of.
fn read_badly(kept: &[Kept]) -> bool {
    let text: Vec<&Kept> = kept.iter().filter(|part| part.kind == Kind::Text).collect();
    !text.is_empty() && text.iter().filter(|part| part.unsure).count() * 2 > text.len()
}

/// The page to read or the part to teach, ready to say: the page is shown open there, and while a part is explained the
/// next is written. A page with no words is passed over for the next one with any; a scanned page not yet read stops
/// there; one read badly is named, not read out.
pub(super) async fn fetch(parts: Parts<'_>, seen: &mut Seen, leaf: Leaf, resume: Option<&Saved>) -> Result<(Reader, Opened), Unread> {
    let store = parts.store;
    let book = store.book(leaf.book).ok().flatten().ok_or(Unread::Failed(NO_BOOK))?;
    let (page, kept) = page_from(store, &book, leaf.page)?;
    let leaf = if page == leaf.page { leaf } else { Leaf { page, part: None, ..leaf } };
    let last_part = kept.last().map_or(1, |part| part.part);
    let part = match leaf.mode {
        // The first part from the one asked for: a page's number left out leaves a gap (`page_from`).
        Mode::Teach => kept.iter().map(|part| part.part).find(|part| *part >= leaf.part.unwrap_or(1)).or(Some(last_part)),
        Mode::Read => leaf.part.filter(|part| *part <= last_part),
    };
    let leaf = Leaf { page, part, ..leaf };
    let place = Place { page, part: leaf.part, mode: leaf.mode };
    let at = Timestamp::now().as_second();
    store.leave_at(book.id, place, at).ok();
    let shown_book = Book { place, ..book.clone() };
    let same_book = seen.desk.as_ref().is_some_and(|desk| desk.book == book.id);
    let page_changed = seen.desk.as_ref().is_some_and(|desk| desk.page != page) || !same_book;
    let desk = desk_for(seen, &shown_book, false);
    if !same_book {
        parts.screen.to_page(library::book_shown(store, &shown_book).map_err(|_| Unread::Failed(NO_BOOK))?);
    }
    (desk.page, desk.mode, desk.part) = (page, leaf.mode, leaf.part);
    if (page_changed || leaf.mode == Mode::Read)
        && let Ok(shown) = library::page_shown(store, &shown_book, page)
    {
        parts.screen.to_page(shown);
    }
    // The page's own Read opens the document first, so this reading opened it from words, as one picked back up does.
    if !same_book {
        parts.screen.to_page(ToClient::OpenBook { book: book.id });
    }
    let title = format!("{}, page {page}", book.title);
    if read_badly(&kept) {
        desk.stop_ahead();
        *parts.screen.lighting.lock().unwrap() = None;
        let said = format!("I couldn't read page {page} well, so I won't read it out: its picture is on your screen.");
        let opened = Opened { title: title.clone(), book: Some(BookAt { leaf, pages: book.pages, parts: 0, turns_pages: false }) };
        return Ok((Reader::new(spoken(parts, &link(book.id, page), &title, &said), 0, None), opened));
    }
    let turns_pages = turns_pages(store).unwrap_or(false);
    let on = OnPage { book: book.title.clone(), page, pages: book.pages, heading: book.heading_on(page).map(str::to_string), taught: None };
    let opened = Opened { title: title.clone(), book: Some(BookAt { leaf, pages: book.pages, parts: last_part, turns_pages }) };
    match leaf.mode {
        Mode::Read => {
            desk.stop_ahead();
            // A figure isn't read out: Fren points at it, with its caption, as teaching does.
            let words: Vec<(usize, String)> = kept
                .iter()
                .map(|part| match part.kind {
                    Kind::Text => (part.part, part.words.clone()),
                    Kind::Figure => (part.part, figure(&part.words)),
                })
                .collect();
            let (text, ends) = Text::of_parts(&link(book.id, page), &title, &words);
            let from = leaf.part.and_then(|start| ends.iter().position(|(part, _)| *part >= start)).unwrap_or(0);
            *parts.screen.lighting.lock().unwrap() = Some(Lit { book: book.id, page, ends });
            let place = resume.and_then(|saved| saved.place_in(&text)).unwrap_or(from);
            let lead = (place == 0).then(|| format!("Page {page}."));
            desk.last = None;
            Ok((Reader::new(text, place, lead.as_deref()).on_page(on), opened))
        }
        Mode::Teach => {
            *parts.screen.lighting.lock().unwrap() = None;
            let number = leaf.part.unwrap_or(1);
            let part = kept.iter().find(|part| part.part == number).or(kept.first()).expect("a page with parts");
            let heading = book.heading_on(page).unwrap_or_default();
            // The part just explained, asked for again as it was: the same words, with no new call and nothing kept
            // twice (one explanation said three times, each written and kept afresh).
            let again = (leaf.how == How::Plain && !page_changed)
                .then(|| desk.last.clone())
                .flatten()
                .filter(|(was, _)| *was == part.part)
                .map(|(_, said)| said);
            let said = match (&again, part.kind) {
                (Some(said), _) => said.clone(),
                (None, Kind::Figure) => figure(&part.words),
                (None, Kind::Text) => {
                    let before = desk.last.as_ref().filter(|(was, _)| *was + 1 == number).map(|(_, said)| said.clone()).unwrap_or_default();
                    let ahead = desk.ahead.take().filter(|(written, _)| *written == leaf);
                    let asking = Asking { title: &book.title, page, heading, words: &part.words, before: &before, how: leaf.how };
                    explain(parts, &asking, ahead).await
                }
            };
            parts.screen.to_page(ToClient::At { book: book.id, page, part: part.part, mode: Mode::Teach, upto: None, ms: None });
            let text = spoken(parts, &link(book.id, page), &title, &said);
            if again.is_none() {
                keep_said(store, &said, at);
            }
            let desk = seen.desk.as_mut().expect("opened above");
            desk.last = Some((part.part, said.clone()));
            desk.said = Some((Some(part.part), said.clone()));
            if let Some(next) =
                kept.iter().find(|later| later.part > part.part && later.kind == Kind::Text).filter(|_| desk.ahead.is_none())
            {
                let next_leaf = Leaf { part: Some(next.part), how: How::Plain, ..leaf };
                let messages = teach::teach(&book.title, page, heading, &next.words, &said, How::Plain);
                desk.ahead = Some((next_leaf, write(parts, messages, EXPLAIN_TOKENS, teach::say_schema())));
            }
            let taught =
                kept.iter().filter(|earlier| earlier.part <= part.part && earlier.kind == Kind::Text).map(|earlier| earlier.words.as_str());
            let on = OnPage { taught: Some(taught.collect::<Vec<_>>().join(" ")), ..on };
            Ok((Reader::new(text, 0, None).on_page(on), opened))
        }
    }
}

/// The first page from `page` with something to read or teach, and its parts. A part that's only the page's number
/// isn't one: an older reader kept some, and reading a document again leaves a page cut differently as it was.
fn page_from(store: &Store, book: &Book, page: usize) -> Result<(usize, Vec<Kept>), Unread> {
    let readable = |page: usize| -> Result<Vec<Kept>, Unread> {
        let mut parts = store.book_page(book.id, page).map_err(|_| Unread::Failed(NO_BOOK))?;
        parts.retain(|part| part.kind != Kind::Text || !pdf::folio(&part.words));
        Ok(parts)
    };
    let mut page = page.clamp(1, book.pages.max(1));
    let mut kept = readable(page)?;
    while kept.is_empty() && !book.unread.contains(&page) && page < book.pages {
        page += 1;
        kept = readable(page)?;
    }
    if kept.is_empty() {
        return Err(Unread::Failed(if book.unread.contains(&page) { UNREAD } else { NO_MORE_WORDS }));
    }
    Ok((page, kept))
}

/// What Fren says at a figure: it points at it, with its caption, since it hasn't looked at the picture.
fn figure(caption: &str) -> String {
    if caption.trim().is_empty() {
        "There's a figure here: it's on the page.".to_string()
    } else {
        format!("There's a figure here: {caption}")
    }
}

/// Fren's own words about a page, shown on the face page as a line of its own and lit as they're said.
fn spoken(parts: Parts<'_>, link: &str, title: &str, said: &str) -> Text {
    parts.screen.ukoo();
    parts.screen.piece(said);
    parts.screen.end_reply();
    let reply = parts.screen.replies.load(std::sync::atomic::Ordering::SeqCst);
    Text::spoken(link, title, said, reply)
}

/// Fren's lesson is part of the conversation's transcript, which memory keeps whole.
fn keep_said(store: &Store, said: &str, at: i64) {
    let conversation = match store.open_conversation() {
        Ok(Some(open)) => Some(open.id),
        _ => store.start_conversation(at).ok(),
    };
    if let Some(conversation) = conversation {
        store.add_turn(conversation, at, Speaker::Ukoo, said, None).ok();
    }
}

/// Asks the Mind in the background; its reply's text.
fn write(parts: Parts<'_>, messages: Vec<ukoo_core::Message>, tokens: i32, schema: Value) -> JoinHandle<Result<String>> {
    let (llama, model, opts): (Client, String, ChatOpts) =
        (parts.llama.clone(), parts.mind.contract.model.clone(), parts.mind.opts(tokens, schema));
    tokio::spawn(async move { Ok(llama.chat(&model, &messages, &opts, |_| {}).await?.text) })
}

/// What a part's explanation is asked from: where it is, its words, what Fren said before it, and how.
struct Asking<'a> {
    title: &'a str,
    page: usize,
    heading: &'a str,
    words: &'a str,
    before: &'a str,
    how: How,
}

/// A part's explanation: written ahead when it was, else now, and asked for once more if a check drops it. Twice dropped,
/// Fren reads the part's own words instead.
async fn explain(parts: Parts<'_>, asking: &Asking<'_>, ahead: Option<(Leaf, JoinHandle<Result<String>>)>) -> String {
    let Asking { title, page, heading, words, before, how } = *asking;
    let mut tries: Vec<JoinHandle<Result<String>>> = ahead.map(|(_, writing)| writing).into_iter().collect();
    for attempt in 0..2 {
        let writing = match tries.pop() {
            Some(writing) if attempt == 0 => writing,
            _ => write(parts, teach::teach(title, page, heading, words, before, how), EXPLAIN_TOKENS, teach::say_schema()),
        };
        match writing.await {
            Ok(Ok(written)) => match teach::checked(&written, words, how) {
                Ok(said) if how == How::Example => return format!("{said} That example is mine, not the page's."),
                Ok(said) => return said,
                Err(why) => parts.screen.note(&format!("An explanation was dropped: {why:?}")),
            },
            Ok(Err(e)) => parts.screen.note(&format!("Couldn't write an explanation: {e:#}")),
            Err(_) => {}
        }
    }
    format!("Here's what the page says. {words}")
}

/// A summary of what was asked for: the web page read aloud last, unless they name the open document's pages, or else
/// the document's pages.
async fn summarise(parts: Parts<'_>, seen: &Seen, summed: Summed) -> Result<String> {
    if let Some(page) = seen.page.as_ref().filter(|_| seen.desk.is_none() || !matches!(summed, Summed::Pages(..))) {
        let chunks = teach::chunked(&teach::parts_of(&page.words, PART_CHARS), MOST_SUMMED, MOST_CHUNKS);
        if chunks.len() > 1 {
            say_line(parts, "That's a long page, so give me a minute to go through it.", false);
        }
        let size = teach::summary_size(teach::pages_long(&page.words));
        let said = sum_all(parts, &page.title, Unit::Part, &chunks, &size).await;
        return Ok(said.unwrap_or_else(|| "I couldn't sum up that page just now.".to_string()));
    }
    let Some(desk) = seen.desk.as_ref() else { return Ok("Open a document first.".to_string()) };
    let Some(book) = parts.store.book(desk.book)? else { return Ok(NO_BOOK.to_string()) };
    let last = book.pages.max(1);
    let (from, to) = match summed {
        Summed::Here => (desk.page, desk.page),
        Summed::Whole => (1, last),
        Summed::Pages(from, to) => (from.clamp(1, last), to.clamp(1, last)),
    };
    let kept = parts.store.book_pages(book.id, from, to)?;
    let pages: Vec<(usize, String)> = (from..=to)
        .map(|page| {
            let words: Vec<&str> =
                kept.iter().filter(|part| part.page == page && part.kind == Kind::Text).map(|part| part.words.as_str()).collect();
            (page, words.join("\n"))
        })
        .collect();
    let chunks = teach::chunked(&pages, MOST_SUMMED, MOST_CHUNKS);
    let Some(upto) = chunks.last().map(|chunk| chunk.to) else {
        return Ok(format!("There are no words on {} to sum up.", Unit::Page.named(from, to)));
    };
    if chunks.len() > 1 {
        say_line(parts, &format!("That's {}, so give me a minute to go through it.", Unit::Page.named(from, upto)), false);
    }
    let said = sum_all(parts, &book.title, Unit::Page, &chunks, &teach::summary_size(upto - from + 1)).await;
    Ok(match said {
        Some(said) if upto < to => format!(
            "That's more than I can take in at once, so here's {}. {said} Ask me to sum up {} for the rest.",
            Unit::Page.named(from, upto),
            Unit::Page.named(upto + 1, to)
        ),
        Some(said) => said,
        None => format!("I couldn't sum up {} just now.", Unit::Page.named(from, upto)),
    })
}

/// A summary of `chunks`, in order. One is summed up at once; more are summed up one at a time into notes, and the
/// notes summed up again until they fit one ask.
async fn sum_all(parts: Parts<'_>, title: &str, unit: Unit, chunks: &[teach::Chunk], size: &teach::Size) -> Option<String> {
    let all: String = chunks.iter().map(|chunk| chunk.words.as_str()).collect::<Vec<_>>().join("\n");
    let (first, last) = (chunks.first()?.from, chunks.last()?.to);
    if let [only] = chunks {
        return sum_up(parts, title, unit, only, false, size, &all).await;
    }
    let note = teach::summary_size(1);
    let mut notes = Vec::new();
    for chunk in chunks {
        if let Some(words) = sum_up(parts, title, unit, chunk, false, &note, &all).await {
            notes.push(teach::Chunk { words, ..chunk.clone() });
        }
    }
    while notes.len() > 1 && notes.iter().map(|note| note.words.split_whitespace().count()).sum::<usize>() > MOST_NOTES {
        let mut fewer = Vec::new();
        for run in teach::batched(&notes, MOST_NOTES) {
            let together = teach::Chunk { from: run[0].from, to: run[run.len() - 1].to, words: teach::notes_text(&run, unit) };
            if let Some(words) = sum_up(parts, title, unit, &together, true, &note, &all).await {
                fewer.push(teach::Chunk { words, ..together });
            }
        }
        notes = fewer;
    }
    if notes.is_empty() {
        return None;
    }
    let together = teach::Chunk { from: first, to: last, words: teach::notes_text(&notes, unit) };
    sum_up(parts, title, unit, &together, true, size, &all).await
}

/// One ask for a summary of `chunk`, pages or notes on them, asked once more if the check drops it. Its numbers are
/// checked against `pages`, the words of every page summed up.
async fn sum_up(
    parts: Parts<'_>,
    title: &str,
    unit: Unit,
    chunk: &teach::Chunk,
    of_notes: bool,
    size: &teach::Size,
    pages: &str,
) -> Option<String> {
    for _ in 0..2 {
        let messages = teach::summary(title, unit, (chunk.from, chunk.to), &chunk.words, of_notes, size);
        match write(parts, messages, SUMMARY_TOKENS, teach::say_schema()).await {
            Ok(Ok(written)) => match teach::checked_summary(&written, pages, size.most) {
                Ok(said) => return Some(said),
                Err(why) => parts.screen.note(&format!("A summary was dropped: {why:?}")),
            },
            Ok(Err(e)) => parts.screen.note(&format!("Couldn't write a summary: {e:#}")),
            Err(_) => {}
        }
    }
    None
}

/// What the face page asks of the Library; an event when it starts a reading. `reading` is the document being read aloud
/// or taught, if one is.
pub(super) async fn from_page(parts: Parts<'_>, seen: &mut Seen, message: FromClient, reading: Option<i64>) -> Result<Option<Source>> {
    let Parts { store, screen, .. } = parts;
    let at = Timestamp::now().as_second();
    match message {
        FromClient::Library => screen.to_page(library::shelf(store)?),
        FromClient::Add { path } => {
            reader_for(parts, &path).await;
            added(parts, &path, library::add(store, std::path::Path::new(&path), at))?
        }
        FromClient::OpenBook { book, page } => match store.book(book)? {
            Some(book) => open(parts, seen, &book, page, true)?,
            None => screen.note(NO_BOOK),
        },
        FromClient::Read { book, mode, page, part } => {
            let Some(found) = store.book(book)? else {
                screen.note(NO_BOOK);
                return Ok(None);
            };
            desk_for(seen, &found, true);
            // Going on where it was left goes on from the part it was left in, read or taught.
            let resumes = page.is_none_or(|page| page == found.place.page);
            let part = part.or(found.place.part.filter(|_| resumes)).or((mode == Mode::Teach).then_some(1));
            let page = page.unwrap_or(found.place.page);
            return Ok(Some(Source::Book(Leaf { book, page, part, mode, how: How::Plain })));
        }
        // Left on the page: closed, unless Fren is reading it out, which goes on and closes with the conversation.
        FromClient::CloseBook { book } if seen.desk.as_ref().is_some_and(|desk| desk.book == book) => match reading {
            Some(read) if read == book => seen.desk.as_mut().expect("just checked").on_page = false,
            _ => {
                close(seen);
            }
        },
        FromClient::Hear { mark } => {
            if let Some(talk) = store.mark(mark)?.filter(|mark| mark.kind == shelf::TALK) {
                say_line(parts, talk.body["answer"].as_str().unwrap_or_default(), false);
            }
        }
        FromClient::Mark { book, page, part, kind, from, to, text } => {
            let body = match (kind.as_str(), text) {
                (shelf::NOTE, Some(text)) if !text.trim().is_empty() => json!({ "text": text.trim() }),
                (shelf::HIGHLIGHT, _) => {
                    let words = part.and_then(|part| store.book_page(book, page).ok()?.into_iter().find(|kept| kept.part == part));
                    let words = words.map(|kept| between(&kept.words, from, to)).unwrap_or_default();
                    json!({ "text": words, "from": from, "to": to })
                }
                _ => return Ok(None),
            };
            store.add_mark(&Leaving { book, page, part, kind: &kind, body: &body, conversation: None, at })?;
            refresh(store, screen, book, page)?;
        }
        FromClient::Unmark { mark } => {
            if let Some(gone) = store.remove_mark(mark)? {
                refresh(store, screen, gone.book, gone.page)?;
            }
        }
        FromClient::File { book, folder, tags } => {
            store.file_book(book, folder.as_deref(), &tags)?;
            screen.to_page(library::shelf(store)?);
        }
        FromClient::RenameBook { book, title } => {
            // The open document's view carries its title too; sending another's would open it on the page.
            if store.rename_book(book, &title)?
                && seen.desk.as_ref().is_some_and(|desk| desk.book == book)
                && let Some(found) = store.book(book)?
            {
                screen.to_page(library::book_shown(store, &found)?);
            }
            screen.to_page(library::shelf(store)?);
        }
        FromClient::RemoveBook { book } => {
            if library::remove(store, book)? {
                if seen.desk.as_ref().is_some_and(|desk| desk.book == book) {
                    close(seen);
                }
                screen.note(&format!("Took b{book} off the shelf."));
            }
            screen.to_page(library::shelf(store)?);
        }
        FromClient::Study { book, kind, from, to } => {
            if let Some(found) = store.book(book)? {
                desk_for(seen, &found, true);
                let asked = if kind == "cards" { Asked::Cards } else { Asked::Quiz { from, to } };
                let line = start_study(parts, seen, asked).await?;
                say_line(parts, &line, false);
            }
        }
        FromClient::Answer { item, choice } => {
            if let Some(line) = answer(parts, seen, item, choice).await? {
                say_line(parts, &line, false);
            }
        }
        FromClient::Find { text, book } => {
            let near = seen.desk.as_ref().map(|desk| (desk.book, desk.page));
            let found = library::search(store, parts.llama, parts.embedder, &text, book, near, 20).await?;
            screen.to_page(library::found_shown(&text, &found));
        }
        _ => {}
    }
    Ok(None)
}

/// A file the face page sent, put in the Library as a dropped one is.
pub(super) async fn uploaded(parts: Parts<'_>, name: &str, bytes: &[u8]) -> Result<()> {
    reader_for(parts, name).await;
    added(parts, name, library::add_bytes(parts.store, name, bytes, Timestamp::now().as_second()))
}

/// A first PDF brings the Library's readers, 14 MB, rather than every first run, whether it's named by its path or sent
/// from the window.
async fn reader_for(parts: Parts<'_>, file: &str) {
    if is_pdf(file) && crate::setup::missing(Part::Library) {
        parts.screen.note("Getting the Library's PDF reader first (14 MB)…");
        if let Err(e) = crate::setup::get_parts(With::LIBRARY, true).await {
            parts.screen.note(&format!("Couldn't get the PDF reader: {e:#}"));
        }
    }
}

fn is_pdf(file: &str) -> bool {
    std::path::Path::new(file).extension().is_some_and(|kind| kind.eq_ignore_ascii_case("pdf"))
}

/// Says what adding `file` came to, and shows the shelf.
fn added(parts: Parts<'_>, file: &str, result: Result<library::Added>) -> Result<()> {
    match result {
        Ok(added) if added.restored => {
            parts.screen.note(&format!("Put the file back for \"{}\": b{}.", added.title, added.book));
            say_line(parts, &format!("I've put the file back for \"{}\": its pages show again.", added.title), false);
        }
        Ok(added) => {
            let more = if added.scans > 0 {
                format!(" {} are scans, which I'll read when it's quiet.", added.scans)
            } else if added.word {
                format!(" {}", library::WORD_PAGES)
            } else {
                String::new()
            };
            parts.screen.note(&format!("Added \"{}\" to the Library: b{}.", added.title, added.book));
            say_line(parts, &format!("I've added \"{}\". It has {} {}.{more}", added.title, added.pages, pages(added.pages)), false);
        }
        Err(e) => {
            parts.screen.note(&format!("Couldn't add {file}: {e:#}"));
            say_line(parts, &format!("I couldn't add that file: {}.", first_clause(&format!("{e:#}"))), false);
        }
    }
    parts.screen.to_page(library::shelf(parts.store)?);
    Ok(())
}

fn pages(n: usize) -> &'static str {
    if n == 1 { "page" } else { "pages" }
}

fn first_clause(error: &str) -> String {
    error.split(':').next_back().unwrap_or(error).trim().trim_end_matches('.').to_string()
}

/// Characters `from` to `to` of `words`, or all of them.
fn between(words: &str, from: Option<usize>, to: Option<usize>) -> String {
    let (from, to) = (from.unwrap_or(0), to.unwrap_or(usize::MAX));
    words.chars().skip(from).take(to.saturating_sub(from)).collect::<String>().trim().to_string()
}

/// The page and the document's marks shown again after one changed; the picture stays as the page has it.
fn refresh(store: &Store, screen: &Screen, book: i64, page: usize) -> Result<()> {
    if let Some(found) = store.book(book)? {
        screen.to_page(library::book_shown(store, &found)?);
        if let ToClient::Page { book, page, heading, parts, marks, .. } =
            library::page_shown(store, &Book { format: "word".into(), ..found }, page)?
        {
            screen.to_page(ToClient::Page { book, page, heading, picture: None, parts, marks });
        }
    }
    Ok(())
}

/// What their words ask of the Library, answered by the engine: the line Fren says, and a document to read or teach.
pub(super) struct Answered {
    pub(super) line: String,
    pub(super) read: Option<Source>,
}

/// Two or more documents whose titles fit a name as well: Fren asked which, and the next line answers.
pub(crate) struct Choosing {
    books: Vec<(i64, String)>,
    mode: Option<Mode>,
}

/// Their words, when they ask something of the Library: which of the documents it asked about, a quiz or card answered,
/// adding a file, closing the open document, a move, a note, a highlight, a quiz, a folder or a tag for it, or a
/// document opened by name.
pub(super) async fn asked(parts: Parts<'_>, seen: &mut Seen, said: &str) -> Result<Option<Answered>> {
    let store = parts.store;
    let at = Timestamp::now().as_second();
    let line = |line: String| Ok(Some(Answered { line, read: None }));
    // Asked which document they meant, the next line answers it, or the question lapses.
    if let Some(choosing) = seen.choosing.take() {
        let titles: Vec<String> = choosing.books.iter().map(|(_, title)| title.clone()).collect();
        let named: Vec<&str> = titles.iter().map(String::as_str).collect();
        if let Some(i) = asks::choice(said, &titles).or_else(|| asks::best(said, &named))
            && let Some(found) = store.book(choosing.books[i].0)?
        {
            return Ok(Some(opened_by_name(parts, seen, &found, choosing.mode)?));
        }
    }
    if let Some((item, drill)) =
        seen.desk.as_ref().and_then(|desk| desk.study.as_ref()).and_then(|study| Some((study.waiting?, study.drill)))
        && let Some(mark) = store.mark(item)?
    {
        let picked = match drill {
            Drill::Quiz => asks::choice(said, &strings(&mark.body["options"])),
            Drill::Cards => asks::knew(said).map(usize::from),
        };
        if let Some(choice) = picked {
            return match answer(parts, seen, item, choice).await? {
                Some(said) => line(said),
                None => Ok(None),
            };
        }
    }
    if (seen.desk.is_some() || seen.page.is_some())
        && let Some(summed) = asks::summarises(said)
    {
        return line(summarise(parts, seen, summed).await?);
    }
    if asks::adds_a_file(said) {
        return line(ADD_HOW.to_string());
    }
    if let Some(desk) = seen.desk.as_ref() {
        let (book, page, part, mode) = (desk.book, desk.page, desk.part, desk.mode);
        if asks::closes(said) {
            let title = desk.title.clone();
            put_away(parts.screen, seen);
            return line(format!("Closed \"{title}\"."));
        }
        // Read or taught right now, a move is the floor's (`Turns`); with the document only open, it starts one here.
        if let Some(moved) = asks::moves(said) {
            let Some(found) = store.book(book)? else { return Ok(None) };
            return Ok(Some(match moved_to(moved, desk, found.pages) {
                Ok(leaf) => {
                    let doing = if leaf.mode == Mode::Teach { "Teaching" } else { "Reading" };
                    Answered { line: format!("{doing} \"{}\", page {}.", found.title, leaf.page), read: Some(Source::Book(leaf)) }
                }
                Err(why) => Answered { line: why, read: None },
            }));
        }
        if let Some(leave) = asks::leaves(said) {
            let leaving = |part: Option<usize>, kind: &'static str, body: Value| -> Result<()> {
                store.add_mark(&Leaving { book, page, part, kind, body: &body, conversation: None, at })?;
                refresh(store, parts.screen, book, page)
            };
            return match leave {
                Leave::Note(text) => {
                    leaving(part, shelf::NOTE, json!({ "text": text }))?;
                    line("Noted.".to_string())
                }
                Leave::KeepLast => match desk.said.clone().or_else(|| last_said(seen).map(|words| (part, words))) {
                    Some((kept_part, words)) => {
                        leaving(kept_part.or(part), shelf::NOTE, json!({ "text": words }))?;
                        line("Kept that as a note.".to_string())
                    }
                    None => line("There's nothing of mine to keep yet.".to_string()),
                },
                // Taught, the words just said are Fren's, so the part being taught is what's marked.
                Leave::Highlight => {
                    let taught = part
                        .filter(|_| mode == Mode::Teach)
                        .and_then(|n| store.book_page(book, page).ok()?.into_iter().find(|kept| kept.part == n));
                    let marked = match taught {
                        Some(kept) => Some((Some(kept.part), kept.words)),
                        None => seen
                            .aloud
                            .as_ref()
                            .map(|riding| last_sentence(riding.read()))
                            .filter(|words| !words.is_empty())
                            .map(|words| (part.or_else(|| part_holding(store, book, page, &words)), words)),
                    };
                    match marked {
                        Some((part, words)) => {
                            leaving(part, shelf::HIGHLIGHT, json!({ "text": words }))?;
                            line("Highlighted.".to_string())
                        }
                        None => line("I haven't read anything out to highlight yet.".to_string()),
                    }
                }
            };
        }
        if let Some(study) = asks::studies(said) {
            return line(start_study(parts, seen, study).await?);
        }
        if let Some(filing) = asks::files(said) {
            let Some(found) = store.book(book)? else { return Ok(None) };
            let (folder, tags, line_said) = match filing {
                Filing::Folder(folder) => (Some(folder.clone()), found.tags.clone(), format!("Put it in {folder}.")),
                Filing::Tag(tag) => {
                    let mut tags = found.tags.clone();
                    tags.push(tag.clone());
                    (found.folder.clone(), tags, format!("Tagged it {tag}."))
                }
            };
            store.file_book(book, folder.as_deref(), &tags)?;
            parts.screen.to_page(library::shelf(store)?);
            return line(line_said);
        }
    }
    let Some(opening) = asks::opens(said) else { return Ok(None) };
    let books = store.books()?;
    let titles: Vec<&str> = books.iter().map(|book| book.title.as_str()).collect();
    let mut fits = asks::fitting(&opening.named, &titles);
    if fits.is_empty() && asks::means_newest(&opening.named) {
        if books.is_empty() {
            return line(format!("The Library's empty. {ADD_HOW}"));
        }
        fits = asks::added_with_newest(&books.iter().map(|book| book.added_at).collect::<Vec<_>>());
    }
    match fits.as_slice() {
        [] => Ok(None),
        [one] => Ok(Some(opened_by_name(parts, seen, &books[*one], opening.mode)?)),
        several => {
            let named: Vec<String> = several.iter().map(|i| format!("\"{}\"", books[*i].title)).collect();
            seen.choosing =
                Some(Choosing { books: several.iter().map(|i| (books[*i].id, books[*i].title.clone())).collect(), mode: opening.mode });
            line(format!("Which one: {}?", or_list(&named)))
        }
    }
}

/// Where a move takes the document open when nothing is being read: the page and part to read or teach, or the line
/// saying why it can't.
fn moved_to(moved: Move, desk: &Desk, pages: usize) -> Result<Leaf, String> {
    let (book, page, part, mode) = (desk.book, desk.page, desk.part, desk.mode);
    let turned = |to: usize| Leaf { book, page: to, part: (mode == Mode::Teach).then_some(1), mode, how: How::Plain };
    let teaching = |how: How| Leaf { book, page, part: Some(part.unwrap_or(1)), mode: Mode::Teach, how };
    Ok(match moved {
        Move::Next if page >= pages => return Err("That's the last page.".to_string()),
        Move::Next => turned(page + 1),
        Move::Back if page <= 1 => return Err("This is the first page.".to_string()),
        Move::Back => turned(page - 1),
        Move::To(to) if (1..=pages).contains(&to) => turned(to),
        Move::To(_) => return Err(format!("It has {pages} pages.")),
        Move::Again => Leaf { book, page, part, mode, how: How::Plain },
        Move::Switch(Mode::Teach) => teaching(How::Plain),
        Move::Switch(Mode::Read) => Leaf { book, page, part, mode: Mode::Read, how: How::Plain },
        Move::Simpler => teaching(How::Simpler),
        Move::Deeper => teaching(How::Deeper),
        Move::Example => teaching(How::Example),
    })
}

/// Opens a document asked for by name: read or taught from where it was left, or only opened. The line, and the reading.
fn opened_by_name(parts: Parts<'_>, seen: &mut Seen, found: &Book, mode: Option<Mode>) -> Result<Answered> {
    open(parts, seen, found, None, false)?;
    Ok(match mode {
        None => Answered { line: format!("It's open at page {}.", found.place.page), read: None },
        Some(mode) => {
            let part = found.place.part.or((mode == Mode::Teach).then_some(1));
            let leaf = Leaf { book: found.id, page: found.place.page, part, mode, how: How::Plain };
            let doing = if mode == Mode::Teach { "Let's go through" } else { "Reading" };
            Answered { line: format!("{doing} \"{}\" from page {}.", found.title, found.place.page), read: Some(Source::Book(leaf)) }
        }
    })
}

/// "A or B", "A, B or C".
fn or_list(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} or {last}", rest.join(", ")),
    }
}

/// The last sentence of what was just read, for "highlight that".
fn last_sentence(read: &str) -> String {
    let mut sentences: Vec<&str> = read.trim().split_inclusive(['.', '!', '?']).map(str::trim).filter(|s| !s.is_empty()).collect();
    sentences.pop().unwrap_or_default().to_string()
}

/// Fren's last reply in the conversation, to keep as a note.
fn last_said(seen: &Seen) -> Option<String> {
    let last = ukoo_core::manners::said_last(&seen.messages);
    (!last.trim().is_empty()).then_some(last)
}

/// The part of a page whose words hold `words`.
fn part_holding(store: &Store, book: i64, page: usize, words: &str) -> Option<usize> {
    let start: String = words.chars().take(40).collect();
    store.book_page(book, page).ok()?.into_iter().find(|kept| kept.words.contains(start.trim())).map(|kept| kept.part)
}

/// The note under a question asked with a document open: the parts that may answer it. They're kept, so the answer can
/// say which it came from. Only a question, or a request, goes with them: "yeah, that makes sense" isn't asked of it.
pub(super) async fn note(parts: Parts<'_>, seen: &mut Seen, said: &str) -> Result<Option<String>> {
    let Some(desk) = seen.desk.as_mut() else { return Ok(None) };
    desk.asked.clear();
    desk.question = said.split_whitespace().count() >= 2 && asks::question(said);
    if !desk.question {
        return Ok(None);
    }
    let found =
        library::search(parts.store, parts.llama, parts.embedder, said, Some(desk.book), Some((desk.book, desk.page)), UNDER_A_QUESTION)
            .await?;
    if found.is_empty() {
        return Ok(None);
    }
    desk.asked = found.iter().map(|found| teach::Found { page: found.page, part: found.part, words: found.words.clone() }).collect();
    Ok(Some(teach::document_note(&desk.title, &desk.asked)))
}

/// After the reply to a question asked with a document open: the pages it came from, or "Not from your document" when
/// none of the parts that went with it backs it, shown on the page; and the talk, kept on the page it was asked on.
pub(super) fn answered(parts: Parts<'_>, seen: &mut Seen, conversation: i64, said: &str, answer: &str) -> Result<()> {
    let Some(desk) = seen.desk.as_mut().filter(|desk| desk.question) else { return Ok(()) };
    desk.question = false;
    let asked = std::mem::take(&mut desk.asked);
    let cites: Vec<Cite> = teach::cites(answer, &asked).into_iter().map(|i| Cite { page: asked[i].page, part: asked[i].part }).collect();
    parts.screen.to_page(ToClient::FromPage { book: desk.book, cites: cites.clone() });
    let body = json!({ "asked": said, "answer": answer, "cites": cites.iter().map(|cite| [cite.page, cite.part]).collect::<Vec<_>>() });
    parts.store.add_mark(&Leaving {
        book: desk.book,
        page: desk.page,
        part: desk.part,
        kind: shelf::TALK,
        body: &body,
        conversation: Some(conversation),
        at: Timestamp::now().as_second(),
    })?;
    desk.said = Some((desk.part, answer.to_string()));
    let (book, page) = (desk.book, desk.page);
    refresh(parts.store, parts.screen, book, page)
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Drill {
    Quiz,
    Cards,
}

/// A quiz or cards under way.
pub(crate) struct Studying {
    drill: Drill,
    /// Items kept from an earlier sitting on these pages, taken again first: the same quiz can be taken again.
    ready: Vec<i64>,
    /// The parts new items are made from, in turn: twice as many as it needs, since the checks drop some.
    from: Vec<Kept>,
    /// How many items it has.
    most: usize,
    /// Items given so far, by mark; the one shown last waits for its answer.
    items: Vec<i64>,
    waiting: Option<i64>,
    right: usize,
    /// Cards to go over once more, and those gone over again already, which don't come round a third time.
    again: Vec<i64>,
    repeated: Vec<i64>,
    pages: (usize, usize),
}

fn strings(value: &Value) -> Vec<String> {
    value.as_array().into_iter().flatten().filter_map(|item| item.as_str().map(String::from)).collect()
}

impl Studying {
    fn of(&self) -> usize {
        self.most.min(self.items.len() + self.ready.len() + self.from.len())
    }
}

/// Starts a quiz or cards on the open document's pages: those named, or the ones gone through, and no others. Items kept
/// from those pages before are given again; new ones are made only to make up the number. The first line to say.
async fn start_study(parts: Parts<'_>, seen: &mut Seen, asked: Asked) -> Result<String> {
    let store = parts.store;
    let Some(desk) = seen.desk.as_mut() else { return Ok("Open a document first.".to_string()) };
    let Some(book) = store.book(desk.book)? else { return Ok(NO_BOOK.to_string()) };
    let (drill, (from, to), most) = match asked {
        Asked::Quiz { from, to } => (Drill::Quiz, (from.unwrap_or(1), to.unwrap_or(book.place.page.max(desk.page))), QUESTIONS),
        Asked::Cards => (Drill::Cards, (1, book.place.page.max(desk.page)), CARDS),
    };
    let (from, to) = (from.clamp(1, book.pages), to.clamp(1, book.pages));
    let kept: Vec<Mark> = store.marks(book.id, &[kind_of(drill)])?.into_iter().filter(|mark| (from..=to).contains(&mark.page)).collect();
    let ready: Vec<i64> = kept.iter().take(most).map(|mark| mark.id).collect();
    let made_from: Vec<(usize, Option<usize>)> = kept.iter().map(|mark| (mark.page, mark.part)).collect();
    let long: Vec<Kept> = store
        .book_pages(book.id, from, to)?
        .into_iter()
        .filter(|part| part.kind == Kind::Text && teach::studyable(&part.words) && !made_from.contains(&(part.page, Some(part.part))))
        .collect();
    if ready.is_empty() && long.is_empty() {
        return Ok(format!("Those pages haven't enough words for {}.", if drill == Drill::Quiz { "a quiz" } else { "cards" }));
    }
    // Twice as many parts as it needs: the checks drop about a quarter of the questions (quizzes_from_the_page).
    // Every other one first, so the questions spread over all the pages, and the rest after, in case some are dropped.
    let tried = (2 * most.saturating_sub(ready.len())).min(long.len());
    let spread: Vec<Kept> = (0..tried).map(|i| long[i * long.len() / tried].clone()).collect();
    let picked: Vec<Kept> = spread.iter().step_by(2).chain(spread.iter().skip(1).step_by(2)).cloned().collect();
    desk.study = Some(Studying {
        drill,
        ready,
        from: picked,
        most,
        items: Vec::new(),
        waiting: None,
        right: 0,
        again: Vec::new(),
        repeated: Vec::new(),
        pages: (from, to),
    });
    next_item(parts, seen).await
}

/// Gives the next quiz question or card, kept or made, and returns its line; or says how it went once there are no more.
async fn next_item(parts: Parts<'_>, seen: &mut Seen) -> Result<String> {
    let store = parts.store;
    let Some(desk) = seen.desk.as_mut() else { return Ok(String::new()) };
    let book = desk.book;
    let Some(study) = desk.study.as_mut() else { return Ok(String::new()) };
    while study.items.len() < study.of() {
        let item = if study.ready.is_empty() {
            let part = study.from.remove(0);
            let Some(mut body) = make_item(parts, study.drill, &part).await else { continue };
            body["pages"] = json!([study.pages.0, study.pages.1]);
            store.add_mark(&Leaving {
                book,
                page: part.page,
                part: Some(part.part),
                kind: kind_of(study.drill),
                body: &body,
                conversation: None,
                at: Timestamp::now().as_second(),
            })?
        } else {
            study.ready.remove(0)
        };
        study.items.push(item);
        study.waiting = Some(item);
        return show_item(parts, study, book, item);
    }
    if !study.again.is_empty() {
        let item = study.again.remove(0);
        study.repeated.push(item);
        study.waiting = Some(item);
        return show_item(parts, study, book, item);
    }
    let done = match study.drill {
        Drill::Quiz => format!("That's the quiz: {} of {} right.", study.right, study.items.len()),
        Drill::Cards => format!("That's all {} cards.", study.items.len()),
    };
    let studied = studied(store, book, study)?;
    desk.study = None;
    parts.screen.to_page(studied);
    parts.screen.to_page(ToClient::Hide);
    Ok(done)
}

/// How a quiz or cards went, for the page's end of it: right or known the first time, and what's worth going over again.
fn studied(store: &Store, book: i64, study: &Studying) -> Result<ToClient> {
    let mut missed = Vec::new();
    for &item in &study.items {
        let Some(mark) = store.mark(item)? else { continue };
        let (gone_wrong, text) = match study.drill {
            Drill::Quiz => (mark.body["answered"] != mark.body["right"], &mark.body["question"]),
            // A card comes round twice at most, so one still not known came round again and was marked again.
            Drill::Cards => (study.repeated.contains(&item) && mark.body["known"] == json!(false), &mark.body["term"]),
        };
        if gone_wrong {
            missed.push(Missed { item, text: text.as_str().unwrap_or_default().to_string(), page: mark.page });
        }
    }
    let (kind, right) = match study.drill {
        Drill::Quiz => ("quiz", study.right),
        Drill::Cards => ("cards", study.items.len() - study.repeated.len()),
    };
    Ok(ToClient::Studied { book, kind: kind.to_string(), pages: [study.pages.0, study.pages.1], right, of: study.items.len(), missed })
}

fn kind_of(drill: Drill) -> &'static str {
    match drill {
        Drill::Quiz => shelf::QUIZ,
        Drill::Cards => shelf::CARD,
    }
}

/// Asks the Mind for a question or a card on `part`, twice at most; none when both are dropped.
async fn make_item(parts: Parts<'_>, drill: Drill, part: &Kept) -> Option<Value> {
    for _ in 0..2 {
        let (messages, schema) = match drill {
            Drill::Quiz => (teach::quiz(part.page, &part.words), teach::quiz_schema()),
            Drill::Cards => (teach::card(part.page, &part.words), teach::card_schema()),
        };
        let Ok(Ok(written)) = write(parts, messages, ITEM_TOKENS, schema).await else { continue };
        let checked = match drill {
            Drill::Quiz => teach::checked_question(&written, &part.words).map(|question| serde_json::to_value(question).ok()),
            Drill::Cards => teach::checked_card(&written, &part.words).map(|card| serde_json::to_value(card).ok()),
        };
        match checked {
            Ok(body) => return body,
            Err(why) => parts.screen.note(&format!("A {} was dropped: {why:?}", if drill == Drill::Quiz { "question" } else { "card" })),
        }
    }
    None
}

const LETTERS: [&str; 3] = ["A", "B", "C"];

/// Puts an item on the face page and says it.
fn show_item(parts: Parts<'_>, study: &Studying, book: i64, item: i64) -> Result<String> {
    let Some(mark) = parts.store.mark(item)? else { return Ok(String::new()) };
    let n = study.items.iter().position(|kept| *kept == item).map_or(study.items.len(), |at| at + 1);
    let (shows, title, caption, line) = match study.drill {
        Drill::Quiz => {
            let options = strings(&mark.body["options"]);
            let question = mark.body["question"].as_str().unwrap_or_default().to_string();
            let said: Vec<String> = options.iter().zip(LETTERS).map(|(option, letter)| format!("{letter}: {option}.")).collect();
            let line = format!("Question {n} of {}. {question} {}", study.of(), said.join(" "));
            let shows = Shows::Quiz { book, item, question, options, n, of: study.of(), right: None, page: None, part: None };
            (shows, "Quiz", format!("Pages {} to {}", study.pages.0, study.pages.1), line)
        }
        Drill::Cards => {
            let front = mark.body["term"].as_str().unwrap_or_default().to_string();
            let back = mark.body["meaning"].as_str().unwrap_or_default().to_string();
            let line = format!("Card {n} of {}: {front}.", study.of());
            (Shows::Flashcard { book, item, front, back, n, of: study.of(), page: mark.page }, "Cards", String::new(), line)
        }
    };
    parts.screen.show(Card { shows, title: title.to_string(), caption, source: None, link: None });
    Ok(line)
}

/// An answer to the item waiting: marked by code, shown, and the next item made. The line to say; none when it wasn't the
/// item waiting.
async fn answer(parts: Parts<'_>, seen: &mut Seen, item: i64, choice: usize) -> Result<Option<String>> {
    let store = parts.store;
    let Some(study) = seen.desk.as_mut().and_then(|desk| desk.study.as_mut()).filter(|study| study.waiting == Some(item)) else {
        return Ok(None);
    };
    let Some(mut mark) = store.mark(item)? else { return Ok(None) };
    study.waiting = None;
    let said = match study.drill {
        Drill::Quiz => {
            let right = mark.body["right"].as_u64().unwrap_or(0) as usize;
            let options = strings(&mark.body["options"]);
            mark.body["answered"] = json!(choice);
            store.set_mark_body(item, &mark.body)?;
            let book = seen.desk.as_ref().map_or(0, |desk| desk.book);
            let question = mark.body["question"].as_str().unwrap_or_default().to_string();
            let study = seen.desk.as_mut().and_then(|desk| desk.study.as_mut()).expect("still under way");
            let n = study.items.iter().position(|kept| *kept == item).map_or(1, |at| at + 1);
            let shows = Shows::Quiz {
                book,
                item,
                question,
                options: options.clone(),
                n,
                of: study.of(),
                right: Some(right),
                page: Some(mark.page),
                part: mark.part,
            };
            parts.screen.show(Card {
                shows,
                title: "Quiz".to_string(),
                caption: format!("Pages {} to {}", study.pages.0, study.pages.1),
                source: None,
                link: None,
            });
            if choice == right {
                study.right += 1;
                format!("Right. It's on page {}.", mark.page)
            } else {
                let letter = LETTERS.get(right).copied().unwrap_or("A");
                format!("Not quite: it's {letter}, {}. Page {} has it.", options.get(right).map_or("", String::as_str), mark.page)
            }
        }
        Drill::Cards => {
            let knew = choice == 1;
            mark.body["known"] = json!(knew);
            store.set_mark_body(item, &mark.body)?;
            if !knew && !study.again.contains(&item) && !study.repeated.contains(&item) {
                study.again.push(item);
            }
            format!("{}.", mark.body["meaning"].as_str().unwrap_or_default().trim_end_matches('.'))
        }
    };
    let next = next_item(parts, seen).await?;
    Ok(Some(format!("{said} {next}").trim().to_string()))
}

/// One piece of the Library's quiet-time work: a batch of parts given their vectors, or else a scanned page read into
/// words. A note when there's something to tell.
pub(super) async fn tidy(store: &Store, llama: &Client, embedder: &str) -> Result<Option<String>> {
    if library::embed_some(store, llama, embedder, library::EMBED_BATCH).await? > 0 {
        return Ok(None);
    }
    read_a_scan(store).await
}

/// Whether the Library has quiet-time work waiting: parts without vectors, or scanned pages to read once the text
/// recognition models are here.
pub(super) fn work_waiting(store: &Store) -> bool {
    store.unembedded(1).is_ok_and(|waiting| !waiting.is_empty())
        || (library::scans::ready() && store.next_scan().is_ok_and(|next| next.is_some()))
}

/// Reads the shelf's PDFs again if the reader changed since they were read, at Fren's start, so a document opened first
/// thing already has its own title and words. A note of what changed, if anything.
pub(super) async fn read_again_once(store: &Store) -> Result<Option<String>> {
    if store.setting(READER_KEY)?.as_deref() == Some(READER) {
        return Ok(None);
    }
    read_again(store).await
}

// The reader the shelf's PDFs were last read with. In 3, a running foot set higher up the page, and a page's number
// beside a running title, are left out. In 2, a document takes the title it keeps for itself, not its
// first big heading ("MICHAEL LEWIS" for Flash Boys), and a box's label opens the paragraph after it ("Note: …") instead
// of ending the one before.
const READER_KEY: &str = "library.reader";
const READER: &str = "3";

/// Reads the shelf's PDFs again with the reader as it is now, once after it changes: their own titles, and the words of
/// each part that read differently where a page cuts into the same parts. A note of what changed, if anything did.
async fn read_again(store: &Store) -> Result<Option<String>> {
    let shelved = library::shelved_pdfs(store)?;
    let read: Vec<(i64, String, Option<String>, Vec<Kept>)> = tokio::task::spawn_blocking(move || {
        shelved
            .into_iter()
            .map(|(book, file, title)| {
                let own = library::files::pdf_title(&file).filter(|own| *own != title);
                (book, title, own, library::read_again(&file).unwrap_or_default())
            })
            .collect()
    })
    .await?;
    let mut changed = Vec::new();
    for (book, title, own, fresh) in read {
        let Some(found) = store.book(book)? else { continue };
        let words = library::changed_words(&store.book_pages(book, 1, found.pages)?, &fresh);
        for (page, part, now) in &words {
            store.set_part_words(book, *page, *part, now)?;
        }
        if let Some(own) = &own {
            store.retitle_book(book, own)?;
            changed.push(format!("\"{title}\" is now \"{own}\""));
        }
        if !words.is_empty() {
            changed.push(format!(
                "{} {} of \"{}\" read again",
                words.len(),
                if words.len() == 1 { "part" } else { "parts" },
                own.unwrap_or(title)
            ));
        }
    }
    store.set_setting(READER_KEY, READER)?;
    Ok((!changed.is_empty()).then(|| format!("The Library's reader improved: {}.", changed.join("; "))))
}

/// Reads the next scanned page waiting into words, off the voice's thread: a note to show when it's done. A page that
/// can't be drawn, its file gone after an import or broken, won't draw on another try either, so it's kept with no
/// words and the scans after it go on.
pub(super) async fn read_a_scan(store: &Store) -> Result<Option<String>> {
    let Some((book, page)) = store.next_scan()? else { return Ok(None) };
    let file = library::file_of(store, &book)?;
    let picture = match tokio::task::spawn_blocking(move || library::scan_picture(&file, page)).await? {
        Ok(picture) => picture,
        Err(e) => {
            store.scanned(book.id, page, &[])?;
            return Ok(Some(format!("Couldn't read page {page} of \"{}\": {e:#}", book.title)));
        }
    };
    let parts = tokio::task::spawn_blocking(move || library::read_scan(&picture, page)).await??;
    let words: usize = parts.iter().map(|part| part.words.split_whitespace().count()).sum();
    store.scanned(book.id, page, &parts)?;
    let left = book.unread.len() - 1;
    Ok(Some(if left == 0 {
        format!("Read all of \"{}\": its scanned pages are words now.", book.title)
    } else {
        format!("Read page {page} of \"{}\" ({words} words); {left} to go.", book.title)
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pdf_by_path_or_sent_from_the_window_brings_the_reader() {
        for pdf in ["/Users/amara/Reading/Notes.pdf", "Chapter 3.PDF", "notes.final.pdf"] {
            assert!(is_pdf(pdf), "{pdf}");
        }
        for other in ["Essay.docx", "pdf", "scan.pdf.zip", ""] {
            assert!(!is_pdf(other), "{other}");
        }
    }

    use crate::memory::library::shelf::New;

    fn studying(drill: Drill, items: Vec<i64>, right: usize, repeated: Vec<i64>) -> Studying {
        Studying {
            drill,
            ready: Vec::new(),
            from: Vec::new(),
            most: items.len(),
            items,
            waiting: None,
            right,
            again: Vec::new(),
            repeated,
            pages: (1, 2),
        }
    }

    fn kept(store: &Store, book: i64, page: usize, kind: &str, body: Value) -> i64 {
        store.add_mark(&Leaving { book, page, part: Some(1), kind, body: &body, conversation: None, at: 100 }).unwrap()
    }

    fn shelved(store: &Store) -> i64 {
        let parts = [Kept { page: 1, part: 1, kind: Kind::Text, words: "Demand falls as price rises.".into(), area: None, unsure: false }];
        let new = New { title: "Economics 101", format: "pdf", file: "a.pdf", pages: 2, unread: &[], contents: &[], parts: &parts, at: 90 };
        store.shelve(&new).unwrap()
    }

    #[test]
    fn the_end_of_a_quiz_says_how_it_went_and_what_to_read_again() {
        let store = Store::in_memory().unwrap();
        let book = shelved(&store);
        let question = |text: &str, answered: usize| json!({ "question": text, "options": ["Elastic", "Inelastic", "Fixed"], "right": 0, "answered": answered });
        let right = kept(&store, book, 1, shelf::QUIZ, question("What does elasticity above one mean?", 0));
        let wrong = kept(&store, book, 2, shelf::QUIZ, question("Which costs stay the same?", 2));
        let ToClient::Studied { kind, right: first, of, missed, .. } =
            studied(&store, book, &studying(Drill::Quiz, vec![right, wrong], 1, Vec::new())).unwrap()
        else {
            unreachable!()
        };
        assert_eq!((kind.as_str(), first, of), ("quiz", 1, 2));
        assert_eq!(missed, [Missed { item: wrong, text: "Which costs stay the same?".into(), page: 2 }]);
    }

    #[test]
    fn the_end_of_cards_names_only_those_still_not_known_the_second_time() {
        let store = Store::in_memory().unwrap();
        let book = shelved(&store);
        let card = |term: &str, known: bool| json!({ "term": term, "meaning": "…", "known": known });
        let known = kept(&store, book, 1, shelf::CARD, card("Demand", true));
        let learned = kept(&store, book, 1, shelf::CARD, card("Supply", true));
        let still = kept(&store, book, 2, shelf::CARD, card("Elasticity", false));
        let study = studying(Drill::Cards, vec![known, learned, still], 0, vec![learned, still]);
        let ToClient::Studied { kind, right, of, missed, .. } = studied(&store, book, &study).unwrap() else { unreachable!() };
        assert_eq!((kind.as_str(), right, of), ("cards", 1, 3), "known the first time: only the card that never came round again");
        assert_eq!(missed, [Missed { item: still, text: "Elasticity".into(), page: 2 }]);
    }

    /// UKOO_DB=<a copy of a memory, its library folder beside it> cargo test --release -- --ignored
    /// reads_the_shelf_again_after_the_reader_changed --nocapture: what reading the shelf's PDFs again would change.
    #[tokio::test]
    #[ignore]
    async fn reads_the_shelf_again_after_the_reader_changed() {
        let db = std::env::var("UKOO_DB").expect("UKOO_DB=<a memory copy>");
        let store = crate::memory::vault::open(std::path::Path::new(&db)).unwrap();
        store.remove_setting(READER_KEY).unwrap();
        println!("{}", read_again(&store).await.unwrap().unwrap_or_else(|| "Nothing changed.".into()));
        for book in store.books().unwrap() {
            println!("b{} {}", book.id, book.title);
        }
    }
}
