//! The Library in memory (LIBRARY.md, section 11): three tables, made on first use so a memory without them opens in any
//! build, and encrypted, exported and wiped with the rest. Its copies of the files are beside the memory.

use anyhow::Result;
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use ukoo_core::library::{Area, Kind};
use ukoo_protocol::Mode;

use crate::memory::store::Store;

const TABLES: &str = "
CREATE TABLE IF NOT EXISTS library (
    id INTEGER PRIMARY KEY,
    title TEXT NOT NULL,
    format TEXT NOT NULL,
    file TEXT NOT NULL,
    pages INTEGER NOT NULL,
    unread TEXT NOT NULL DEFAULT '[]',
    place TEXT NOT NULL DEFAULT '{}',
    folder TEXT,
    tags TEXT NOT NULL DEFAULT '[]',
    contents TEXT NOT NULL DEFAULT '[]',
    added_at INTEGER NOT NULL,
    opened_at INTEGER
);
CREATE TABLE IF NOT EXISTS library_parts (
    book INTEGER NOT NULL REFERENCES library (id) ON DELETE CASCADE,
    page INTEGER NOT NULL,
    part INTEGER NOT NULL,
    kind TEXT NOT NULL,
    words TEXT NOT NULL,
    place TEXT,
    unsure INTEGER NOT NULL DEFAULT 0,
    vector BLOB,
    PRIMARY KEY (book, page, part)
);
CREATE TABLE IF NOT EXISTS library_marks (
    id INTEGER PRIMARY KEY,
    book INTEGER NOT NULL REFERENCES library (id) ON DELETE CASCADE,
    page INTEGER NOT NULL,
    part INTEGER,
    kind TEXT NOT NULL,
    body TEXT NOT NULL,
    conversation_id INTEGER REFERENCES conversations (id) ON DELETE CASCADE,
    made_at INTEGER NOT NULL
);";

pub const NOTE: &str = "note";
pub const HIGHLIGHT: &str = "highlight";
pub const TALK: &str = "talk";
pub const QUIZ: &str = "quiz";
pub const CARD: &str = "card";

/// Where a document was left: its page, from 1, the part, from 1, and how it was being gone through.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Place {
    pub page: usize,
    #[serde(default)]
    pub part: Option<usize>,
    pub mode: Mode,
}

impl Default for Place {
    fn default() -> Self {
        Self { page: 1, part: None, mode: Mode::Read }
    }
}

/// A heading in a document's contents.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Heading {
    pub title: String,
    pub page: usize,
    pub level: u8,
}

/// A document on the shelf.
#[derive(Debug, Clone, PartialEq)]
pub struct Book {
    pub id: i64,
    pub title: String,
    /// "pdf", "word" or "scan".
    pub format: String,
    /// Its copy's name in the Library's folder.
    pub file: String,
    pub pages: usize,
    /// A scan's pages not yet read into words.
    pub unread: Vec<usize>,
    pub place: Place,
    pub folder: Option<String>,
    pub tags: Vec<String>,
    pub contents: Vec<Heading>,
    pub added_at: i64,
    pub opened_at: Option<i64>,
}

impl Book {
    /// The heading in force on `page`, if any.
    pub fn heading_on(&self, page: usize) -> Option<&str> {
        self.contents.iter().rev().find(|heading| heading.page <= page).map(|heading| heading.title.as_str())
    }
}

/// A part of a page as kept.
#[derive(Debug, Clone, PartialEq)]
pub struct Kept {
    pub page: usize,
    pub part: usize,
    pub kind: Kind,
    pub words: String,
    pub area: Option<Area>,
    pub unsure: bool,
}

/// A new document's rows.
pub struct New<'a> {
    pub title: &'a str,
    pub format: &'a str,
    pub file: &'a str,
    pub pages: usize,
    pub unread: &'a [usize],
    pub contents: &'a [Heading],
    pub parts: &'a [Kept],
    pub at: i64,
}

/// A mark to leave: on page `page` of `book`, and its part when it's on one.
pub struct Leaving<'a> {
    pub book: i64,
    pub page: usize,
    pub part: Option<usize>,
    pub kind: &'a str,
    pub body: &'a Value,
    /// The conversation a talk was in.
    pub conversation: Option<i64>,
    pub at: i64,
}

/// Something left in a document.
#[derive(Debug, Clone, PartialEq)]
pub struct Mark {
    pub id: i64,
    pub book: i64,
    pub page: usize,
    pub part: Option<usize>,
    pub kind: String,
    pub body: Value,
    pub made_at: i64,
}

fn kind_of(kind: &str) -> Kind {
    if kind == "figure" { Kind::Figure } else { Kind::Text }
}

pub fn kind_name(kind: Kind) -> &'static str {
    match kind {
        Kind::Text => "text",
        Kind::Figure => "figure",
    }
}

fn list<T: for<'de> Deserialize<'de>>(json: &str) -> Vec<T> {
    serde_json::from_str(json).unwrap_or_default()
}

const BOOK: &str = "SELECT id, title, format, file, pages, unread, place, folder, tags, contents, added_at, opened_at FROM library";

fn book_row(row: &Row) -> rusqlite::Result<Book> {
    Ok(Book {
        id: row.get(0)?,
        title: row.get(1)?,
        format: row.get(2)?,
        file: row.get(3)?,
        pages: row.get::<_, i64>(4)? as usize,
        unread: list(&row.get::<_, String>(5)?),
        place: serde_json::from_str(&row.get::<_, String>(6)?).unwrap_or_default(),
        folder: row.get(7)?,
        tags: list(&row.get::<_, String>(8)?),
        contents: list(&row.get::<_, String>(9)?),
        added_at: row.get(10)?,
        opened_at: row.get(11)?,
    })
}

fn kept_row(row: &Row) -> rusqlite::Result<Kept> {
    Ok(Kept {
        page: row.get::<_, i64>(0)? as usize,
        part: row.get::<_, i64>(1)? as usize,
        kind: kind_of(&row.get::<_, String>(2)?),
        words: row.get(3)?,
        area: row.get::<_, Option<String>>(4)?.and_then(|area| serde_json::from_str(&area).ok()),
        unsure: row.get(5)?,
    })
}

fn mark_row(row: &Row) -> rusqlite::Result<Mark> {
    Ok(Mark {
        id: row.get(0)?,
        book: row.get(1)?,
        page: row.get::<_, i64>(2)? as usize,
        part: row.get::<_, Option<i64>>(3)?.map(|part| part as usize),
        kind: row.get(4)?,
        body: serde_json::from_str(&row.get::<_, String>(5)?).unwrap_or_default(),
        made_at: row.get(6)?,
    })
}

fn to_blob(vector: &[f32]) -> Vec<u8> {
    vector.iter().flat_map(|x| x.to_le_bytes()).collect()
}

fn from_blob(bytes: &[u8]) -> Vec<f32> {
    bytes.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect()
}

/// A part with its vector, for search.
pub struct Searched {
    pub book: i64,
    pub page: usize,
    pub part: usize,
    pub words: String,
    pub vector: Vec<f32>,
}

impl Store {
    fn library_tables(&self) -> rusqlite::Result<&Connection> {
        let conn = self.conn();
        conn.execute_batch(TABLES)?;
        Ok(conn)
    }

    /// Puts a document on the shelf with its parts; its number.
    pub fn shelve(&self, new: &New) -> Result<i64> {
        self.library_tables()?;
        self.atomically(|| {
            let conn = self.conn();
            conn.execute(
                "INSERT INTO library (title, format, file, pages, unread, contents, added_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    new.title,
                    new.format,
                    new.file,
                    new.pages as i64,
                    serde_json::to_string(new.unread)?,
                    serde_json::to_string(new.contents)?,
                    new.at
                ],
            )?;
            let book = conn.last_insert_rowid();
            self.keep_book_parts(book, new.parts)?;
            Ok(book)
        })
    }

    fn keep_book_parts(&self, book: i64, parts: &[Kept]) -> Result<()> {
        let mut insert = self.conn().prepare(
            "INSERT OR REPLACE INTO library_parts (book, page, part, kind, words, place, unsure) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        )?;
        for part in parts {
            let area = part.area.map(|area| serde_json::to_string(&area)).transpose()?;
            insert.execute(params![book, part.page as i64, part.part as i64, kind_name(part.kind), part.words, area, part.unsure])?;
        }
        Ok(())
    }

    /// The shelf, the latest opened or added first.
    pub fn books(&self) -> Result<Vec<Book>> {
        let conn = self.library_tables()?;
        let mut stmt = conn.prepare(&format!("{BOOK} ORDER BY COALESCE(opened_at, added_at) DESC, id DESC"))?;
        let books = stmt.query_map([], book_row)?.collect::<rusqlite::Result<_>>()?;
        Ok(books)
    }

    pub fn book(&self, id: i64) -> Result<Option<Book>> {
        Ok(self.library_tables()?.query_row(&format!("{BOOK} WHERE id = ?1"), [id], book_row).optional()?)
    }

    /// The parts of page `page` of a document, in order.
    pub fn book_page(&self, book: i64, page: usize) -> Result<Vec<Kept>> {
        let conn = self.library_tables()?;
        let mut stmt =
            conn.prepare("SELECT page, part, kind, words, place, unsure FROM library_parts WHERE book = ?1 AND page = ?2 ORDER BY part")?;
        let parts = stmt.query_map(params![book, page as i64], kept_row)?.collect::<rusqlite::Result<_>>()?;
        Ok(parts)
    }

    /// The parts of pages `from` to `to` of a document, in order.
    pub fn book_pages(&self, book: i64, from: usize, to: usize) -> Result<Vec<Kept>> {
        let conn = self.library_tables()?;
        let mut stmt = conn.prepare(
            "SELECT page, part, kind, words, place, unsure FROM library_parts WHERE book = ?1 AND page BETWEEN ?2 AND ?3
             ORDER BY page, part",
        )?;
        let parts = stmt.query_map(params![book, from as i64, to as i64], kept_row)?.collect::<rusqlite::Result<_>>()?;
        Ok(parts)
    }

    /// Where a document was left, and that it was opened at `at`.
    pub fn leave_at(&self, book: i64, place: Place, at: i64) -> Result<()> {
        self.library_tables()?
            .execute("UPDATE library SET place = ?2, opened_at = ?3 WHERE id = ?1", params![book, serde_json::to_string(&place)?, at])?;
        Ok(())
    }

    /// A document's title.
    pub fn retitle_book(&self, book: i64, title: &str) -> Result<()> {
        self.library_tables()?.execute("UPDATE library SET title = ?2 WHERE id = ?1", params![book, title])?;
        Ok(())
    }

    /// A document's folder, or none, and its tags.
    pub fn file_book(&self, book: i64, folder: Option<&str>, tags: &[String]) -> Result<bool> {
        let folder = folder.map(str::trim).filter(|folder| !folder.is_empty());
        let mut tags: Vec<String> = tags.iter().map(|tag| tag.trim().to_string()).filter(|tag| !tag.is_empty()).collect();
        tags.dedup();
        let changed = self
            .library_tables()?
            .execute("UPDATE library SET folder = ?2, tags = ?3 WHERE id = ?1", params![book, folder, serde_json::to_string(&tags)?])?;
        Ok(changed > 0)
    }

    /// A document's new title; a blank one changes nothing.
    pub fn rename_book(&self, book: i64, title: &str) -> Result<bool> {
        let title = title.trim();
        if title.is_empty() {
            return Ok(false);
        }
        Ok(self.library_tables()?.execute("UPDATE library SET title = ?2 WHERE id = ?1", params![book, title])? > 0)
    }

    /// Takes a document off the shelf with its parts and marks; the name of its copy, to delete, if it was there.
    pub fn remove_book(&self, book: i64) -> Result<Option<String>> {
        let Some(gone) = self.book(book)? else { return Ok(None) };
        self.library_tables()?.execute("DELETE FROM library WHERE id = ?1", [book])?;
        Ok(Some(gone.file))
    }

    /// The words of a scanned page, read at last: its parts replace none, and the page is read.
    pub fn scanned(&self, book: i64, page: usize, parts: &[Kept]) -> Result<()> {
        let Some(found) = self.book(book)? else { return Ok(()) };
        let unread: Vec<usize> = found.unread.into_iter().filter(|left| *left != page).collect();
        self.atomically(|| {
            self.conn().execute("DELETE FROM library_parts WHERE book = ?1 AND page = ?2", params![book, page as i64])?;
            self.keep_book_parts(book, parts)?;
            self.conn().execute("UPDATE library SET unread = ?2 WHERE id = ?1", params![book, serde_json::to_string(&unread)?])?;
            Ok(())
        })
    }

    /// The next scanned page waiting to be read into words: its document and page.
    pub fn next_scan(&self) -> Result<Option<(Book, usize)>> {
        Ok(self.books()?.into_iter().rev().find_map(|book| book.unread.first().copied().map(|page| (book, page))))
    }

    /// Up to `most` text parts with no vector yet, oldest documents first.
    pub fn unembedded(&self, most: usize) -> Result<Vec<(i64, usize, usize, String)>> {
        let conn = self.library_tables()?;
        let mut stmt = conn.prepare(
            "SELECT book, page, part, words FROM library_parts WHERE vector IS NULL AND kind = 'text' ORDER BY book, page, part
             LIMIT ?1",
        )?;
        let rows = stmt.query_map([most as i64], |row| {
            Ok((row.get(0)?, row.get::<_, i64>(1)? as usize, row.get::<_, i64>(2)? as usize, row.get(3)?))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// A part's words read again: its vector goes, to be made again for the new words.
    pub fn set_part_words(&self, book: i64, page: usize, part: usize, words: &str) -> Result<()> {
        self.library_tables()?.execute(
            "UPDATE library_parts SET words = ?4, vector = NULL WHERE book = ?1 AND page = ?2 AND part = ?3",
            params![book, page as i64, part as i64, words],
        )?;
        Ok(())
    }

    pub fn set_part_vector(&self, book: i64, page: usize, part: usize, vector: &[f32]) -> Result<()> {
        self.library_tables()?.execute(
            "UPDATE library_parts SET vector = ?4 WHERE book = ?1 AND page = ?2 AND part = ?3",
            params![book, page as i64, part as i64, to_blob(vector)],
        )?;
        Ok(())
    }

    /// Every part with a vector, of one document or all of them.
    pub fn searchable(&self, book: Option<i64>) -> Result<Vec<Searched>> {
        let conn = self.library_tables()?;
        let mut stmt = conn
            .prepare("SELECT book, page, part, words, vector FROM library_parts WHERE vector IS NOT NULL AND (?1 IS NULL OR book = ?1)")?;
        let rows = stmt.query_map([book], |row| {
            Ok(Searched {
                book: row.get(0)?,
                page: row.get::<_, i64>(1)? as usize,
                part: row.get::<_, i64>(2)? as usize,
                words: row.get(3)?,
                vector: from_blob(&row.get::<_, Vec<u8>>(4)?),
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Parts holding `text` as it's written, whatever its case, of one document or all: up to `most`.
    pub fn parts_holding(&self, text: &str, book: Option<i64>, most: usize) -> Result<Vec<(i64, usize, usize, String)>> {
        let conn = self.library_tables()?;
        let escaped = text.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_");
        let mut stmt = conn.prepare(
            "SELECT book, page, part, words FROM library_parts WHERE words LIKE ?1 ESCAPE '\\' AND (?2 IS NULL OR book = ?2)
             ORDER BY book, page, part LIMIT ?3",
        )?;
        let rows = stmt.query_map(params![format!("%{escaped}%"), book, most as i64], |row| {
            Ok((row.get(0)?, row.get::<_, i64>(1)? as usize, row.get::<_, i64>(2)? as usize, row.get(3)?))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Leaves a mark; its number. A talk's goes with its conversation when that's forgotten.
    pub fn add_mark(&self, mark: &Leaving) -> Result<i64> {
        self.library_tables()?.execute(
            "INSERT INTO library_marks (book, page, part, kind, body, conversation_id, made_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                mark.book,
                mark.page as i64,
                mark.part.map(|part| part as i64),
                mark.kind,
                mark.body.to_string(),
                mark.conversation,
                mark.at
            ],
        )?;
        Ok(self.conn().last_insert_rowid())
    }

    pub fn mark(&self, id: i64) -> Result<Option<Mark>> {
        Ok(self
            .library_tables()?
            .query_row("SELECT id, book, page, part, kind, body, made_at FROM library_marks WHERE id = ?1", [id], mark_row)
            .optional()?)
    }

    /// A document's marks of `kinds`, in page order.
    pub fn marks(&self, book: i64, kinds: &[&str]) -> Result<Vec<Mark>> {
        let conn = self.library_tables()?;
        let mut stmt =
            conn.prepare("SELECT id, book, page, part, kind, body, made_at FROM library_marks WHERE book = ?1 ORDER BY page, part, id")?;
        let marks: Vec<Mark> = stmt.query_map([book], mark_row)?.collect::<rusqlite::Result<_>>()?;
        Ok(marks.into_iter().filter(|mark| kinds.contains(&mark.kind.as_str())).collect())
    }

    pub fn set_mark_body(&self, id: i64, body: &Value) -> Result<()> {
        self.library_tables()?.execute("UPDATE library_marks SET body = ?2 WHERE id = ?1", params![id, body.to_string()])?;
        Ok(())
    }

    pub fn remove_mark(&self, id: i64) -> Result<Option<Mark>> {
        let gone = self.mark(id)?;
        self.library_tables()?.execute("DELETE FROM library_marks WHERE id = ?1", [id])?;
        Ok(gone)
    }

    /// How many notes and talks a document has.
    pub fn mark_counts(&self, book: i64) -> Result<(usize, usize)> {
        let count = |kind: &str| -> Result<usize> {
            Ok(self.library_tables()?.query_row(
                "SELECT COUNT(*) FROM library_marks WHERE book = ?1 AND kind = ?2",
                params![book, kind],
                |row| row.get::<_, i64>(0),
            )? as usize)
        };
        Ok((count(NOTE)? + count(HIGHLIGHT)?, count(TALK)?))
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn part(page: usize, part: usize, words: &str) -> Kept {
        Kept { page, part, kind: Kind::Text, words: words.into(), area: Some([0.1, 0.2, 0.3, 0.4]), unsure: false }
    }

    fn shelved(store: &Store, title: &str, at: i64) -> i64 {
        let parts = [part(1, 1, "Demand falls as price rises."), part(1, 2, "Elasticity measures it."), part(2, 1, "Supply rises.")];
        let contents = [Heading { title: "Demand".into(), page: 1, level: 1 }, Heading { title: "Supply".into(), page: 2, level: 1 }];
        let new = New { title, format: "pdf", file: "a.pdf", pages: 3, unread: &[3], contents: &contents, parts: &parts, at };
        store.shelve(&new).unwrap()
    }

    #[test]
    fn a_document_is_kept_with_its_parts_and_found_again() {
        let store = Store::in_memory().unwrap();
        let book = shelved(&store, "Lecture 4", 100);
        let found = store.book(book).unwrap().unwrap();
        assert_eq!((found.title.as_str(), found.pages, found.unread.as_slice()), ("Lecture 4", 3, &[3][..]));
        assert_eq!(found.heading_on(2), Some("Supply"));
        assert_eq!(found.place, Place::default());
        let page = store.book_page(book, 1).unwrap();
        assert_eq!(
            page.iter().map(|part| part.words.as_str()).collect::<Vec<_>>(),
            ["Demand falls as price rises.", "Elasticity measures it."]
        );
        assert_eq!(page[0].area, Some([0.1, 0.2, 0.3, 0.4]));
        assert_eq!(store.book_pages(book, 1, 2).unwrap().len(), 3);
    }

    #[test]
    fn the_shelf_puts_the_latest_opened_first() {
        let store = Store::in_memory().unwrap();
        let (old, new) = (shelved(&store, "Old", 100), shelved(&store, "New", 200));
        assert_eq!(store.books().unwrap().iter().map(|book| book.id).collect::<Vec<_>>(), [new, old]);
        store.leave_at(old, Place { page: 2, part: Some(1), mode: Mode::Teach }, 300).unwrap();
        assert_eq!(store.books().unwrap()[0].id, old);
        assert_eq!(store.book(old).unwrap().unwrap().place, Place { page: 2, part: Some(1), mode: Mode::Teach });
    }

    #[test]
    fn a_scanned_page_read_at_last_takes_its_words() {
        let store = Store::in_memory().unwrap();
        let book = shelved(&store, "Handout", 100);
        assert_eq!(store.next_scan().unwrap().map(|(book, page)| (book.id, page)), Some((book, 3)));
        store.scanned(book, 3, &[part(3, 1, "Mitosis has four stages.")]).unwrap();
        assert!(store.book(book).unwrap().unwrap().unread.is_empty());
        assert_eq!(store.book_page(book, 3).unwrap()[0].words, "Mitosis has four stages.");
        assert_eq!(store.next_scan().unwrap(), None);
    }

    #[test]
    fn parts_get_vectors_and_are_found_by_their_words() {
        let store = Store::in_memory().unwrap();
        let book = shelved(&store, "Lecture 4", 100);
        let waiting = store.unembedded(10).unwrap();
        assert_eq!(waiting.len(), 3);
        store.set_part_vector(book, 1, 2, &[0.5, 0.25]).unwrap();
        assert_eq!(store.unembedded(10).unwrap().len(), 2);
        let searchable = store.searchable(Some(book)).unwrap();
        assert_eq!((searchable.len(), searchable[0].vector.as_slice()), (1, &[0.5, 0.25][..]));
        assert_eq!(store.parts_holding("ELASTICITY", None, 5).unwrap(), [(book, 1, 2, "Elasticity measures it.".to_string())]);
        assert!(store.parts_holding("100%", None, 5).unwrap().is_empty(), "% is taken as itself");
    }

    #[test]
    fn marks_are_left_counted_and_taken_away() {
        let store = Store::in_memory().unwrap();
        let book = shelved(&store, "Lecture 4", 100);
        let note = store
            .add_mark(&Leaving {
                book,
                page: 2,
                part: Some(1),
                kind: NOTE,
                body: &json!({ "text": "learn it" }),
                conversation: None,
                at: 110,
            })
            .unwrap();
        store
            .add_mark(&Leaving {
                book,
                page: 1,
                part: Some(2),
                kind: HIGHLIGHT,
                body: &json!({ "text": "Elasticity measures it." }),
                conversation: None,
                at: 120,
            })
            .unwrap();
        let conversation = store.start_conversation(130).unwrap();
        store
            .add_mark(&Leaving {
                book,
                page: 1,
                part: None,
                kind: TALK,
                body: &json!({ "asked": "why?" }),
                conversation: Some(conversation),
                at: 130,
            })
            .unwrap();
        assert_eq!(store.mark_counts(book).unwrap(), (2, 1));
        let pages: Vec<usize> = store.marks(book, &[NOTE, HIGHLIGHT, TALK]).unwrap().iter().map(|mark| mark.page).collect();
        assert_eq!(pages, [1, 1, 2], "in page order");
        store.set_mark_body(note, &json!({ "text": "learn the formula" })).unwrap();
        assert_eq!(store.mark(note).unwrap().unwrap().body["text"], "learn the formula");
        assert_eq!(store.remove_mark(note).unwrap().map(|mark| mark.kind), Some(NOTE.to_string()));
        assert_eq!(store.mark_counts(book).unwrap(), (1, 1));
    }

    #[test]
    fn forgetting_a_conversation_takes_its_talks_and_leaves_notes() {
        let store = Store::in_memory().unwrap();
        let book = shelved(&store, "Lecture 4", 100);
        let conversation = store.start_conversation(130).unwrap();
        store
            .add_mark(&Leaving {
                book,
                page: 1,
                part: None,
                kind: TALK,
                body: &json!({ "asked": "why?" }),
                conversation: Some(conversation),
                at: 130,
            })
            .unwrap();
        store
            .add_mark(&Leaving { book, page: 1, part: None, kind: NOTE, body: &json!({ "text": "mine" }), conversation: None, at: 140 })
            .unwrap();
        store.forget(crate::memory::store::MemoryId::Conversation(conversation)).unwrap();
        assert_eq!(store.mark_counts(book).unwrap(), (1, 0));
    }

    #[test]
    fn filing_renaming_and_removing_a_document() {
        let store = Store::in_memory().unwrap();
        let book = shelved(&store, "Lecture 4", 100);
        assert!(store.file_book(book, Some(" Microeconomics "), &["exam in June".into(), " ".into()]).unwrap());
        assert!(store.rename_book(book, " Lecture 4b ").unwrap() && !store.rename_book(book, "  ").unwrap());
        let filed = store.book(book).unwrap().unwrap();
        assert_eq!(filed.title, "Lecture 4b");
        assert_eq!((filed.folder.as_deref(), filed.tags.as_slice()), (Some("Microeconomics"), &["exam in June".to_string()][..]));
        store
            .add_mark(&Leaving { book, page: 1, part: None, kind: NOTE, body: &json!({ "text": "x" }), conversation: None, at: 140 })
            .unwrap();
        assert_eq!(store.remove_book(book).unwrap(), Some("a.pdf".to_string()));
        assert_eq!(store.book(book).unwrap(), None);
        assert!(store.book_page(book, 1).unwrap().is_empty() && store.marks(book, &[NOTE]).unwrap().is_empty());
        assert_eq!(store.remove_book(book).unwrap(), None);
    }
}
