use std::collections::HashMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use rusqlite::types::{FromSql, FromSqlError, FromSqlResult, ToSql, ToSqlOutput, ValueRef};
use rusqlite::{Connection, ErrorCode, OptionalExtension, Row, TransactionBehavior, params};

use crate::memory::aloud;
use crate::memory::plans;
use crate::memory::vault::{self, Files, MemoryKey, Sealer};

/// Seconds of silence that end a conversation.
pub const CONVERSATION_GAP: i64 = 15 * 60;
/// A conversation that begins less than this after the one before went quiet gets its last turns as history.
pub const CARRY_OVER: i64 = 2 * 60 * 60;
/// The setting that names the model that wrote the memory's vectors: another model's can't be compared with them.
pub const EMBEDDER: &str = "embedder";
/// What Fren keeps in mind about the person it talks with most, as a JSON list of lines written from the facts.
pub const PROFILE: &str = "profile";
/// When the profile was written, in Unix seconds.
pub const PROFILE_AT: &str = "profile_at";

/// A file at version n has had the first n steps; each runs once, in order.
const MIGRATIONS: [fn(&Connection) -> rusqlite::Result<()>; 6] = [to_v1, to_v2, to_v3, to_v4, plans::to_v5, to_v6];
const SCHEMA_VERSION: i64 = MIGRATIONS.len() as i64;

// Times are Unix seconds; vectors are little-endian f32s. A conversation is 'full' while it keeps its
// transcript, 'summary' once the size cap has cut it down. This is version 1 as the first memories were written.
const V1: &str = "
CREATE TABLE IF NOT EXISTS conversations (
    id INTEGER PRIMARY KEY,
    started_at INTEGER NOT NULL,
    ended_at INTEGER,
    form TEXT NOT NULL DEFAULT 'full' CHECK (form IN ('full', 'summary')),
    summary TEXT,
    gist TEXT,
    last_used_at INTEGER,
    use_count INTEGER NOT NULL DEFAULT 0,
    embedding BLOB
);
CREATE TABLE IF NOT EXISTS turns (
    id INTEGER PRIMARY KEY,
    conversation_id INTEGER NOT NULL REFERENCES conversations (id) ON DELETE CASCADE,
    at INTEGER NOT NULL,
    speaker TEXT NOT NULL CHECK (speaker IN ('person', 'ukoo')),
    text TEXT NOT NULL,
    actions TEXT
);
CREATE INDEX IF NOT EXISTS turns_in_conversation ON turns (conversation_id, at);
CREATE TABLE IF NOT EXISTS facts (
    id INTEGER PRIMARY KEY,
    kind TEXT NOT NULL CHECK (kind IN ('fact', 'preference')),
    text TEXT NOT NULL,
    evidence TEXT NOT NULL,
    conversation_id INTEGER REFERENCES conversations (id) ON DELETE SET NULL,
    created_at INTEGER NOT NULL,
    last_used_at INTEGER,
    use_count INTEGER NOT NULL DEFAULT 0,
    replaced_by INTEGER REFERENCES facts (id) ON DELETE SET NULL,
    embedding BLOB
);
";

fn to_v1(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(V1)
}

/// When chatty mode last raised each fact. Settings arrived a week earlier without a version, so a file at 1 may lack them.
fn to_v2(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS settings (name TEXT PRIMARY KEY, value TEXT NOT NULL);
         ALTER TABLE facts ADD COLUMN raised_at INTEGER;",
    )
}

/// Each turn's mood, and which embedder wrote the vectors.
fn to_v3(conn: &Connection) -> rusqlite::Result<()> {
    // An earlier build added it to files it left at version 2.
    if !has_column(conn, "turns", "mood")? {
        conn.execute_batch("ALTER TABLE turns ADD COLUMN mood TEXT")?;
    }
    // embeddinggemma is the only embedder Fren has written vectors with.
    conn.execute(
        "INSERT OR IGNORE INTO settings (name, value) SELECT ?1, 'embeddinggemma'
         WHERE EXISTS (SELECT 1 FROM conversations WHERE embedding IS NOT NULL)
            OR EXISTS (SELECT 1 FROM facts WHERE embedding IS NOT NULL)",
        [EMBEDDER],
    )?;
    // Facts of a conversation forgotten before forgetting took its facts too.
    conn.execute("DELETE FROM facts WHERE conversation_id IS NULL", [])?;
    Ok(())
}

/// When a rule told for the day ends, in Unix seconds; none for one kept for good.
fn to_v4(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch("ALTER TABLE facts ADD COLUMN ends_at INTEGER")
}

/// Lines in a voice that isn't the owner's, which no fact is filed from.
fn to_v6(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch("ALTER TABLE turns ADD COLUMN guest INTEGER NOT NULL DEFAULT 0")
}

fn has_column(conn: &Connection, table: &str, column: &str) -> rusqlite::Result<bool> {
    conn.query_row("SELECT COUNT(*) > 0 FROM pragma_table_info(?1) WHERE name = ?2", [table, column], |r| r.get(0))
}

fn user_version(conn: &Connection) -> rusqlite::Result<i64> {
    conn.query_row("PRAGMA user_version", [], |r| r.get(0))
}

/// Brings the file to SCHEMA_VERSION, taking the write lock first so two ukoos opening it at once can't both migrate.
fn migrate(conn: &mut Connection) -> Result<()> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let version = user_version(&tx)?;
    if version > SCHEMA_VERSION {
        bail!("this memory file was written by a newer ukoo (schema {version}); update ukoo-engine");
    }
    let done = usize::try_from(version).with_context(|| format!("the memory file says it's at schema {version}"))?;
    for step in &MIGRATIONS[done..] {
        step(&tx)?;
    }
    tx.pragma_update(None, "user_version", SCHEMA_VERSION)?;
    tx.commit()?;
    Ok(())
}

const CONVERSATION: &str = "
SELECT c.id, c.started_at, c.ended_at, c.form, c.summary, c.gist, c.last_used_at, c.use_count,
       COALESCE(MAX(t.at), c.started_at), COUNT(t.id)
FROM conversations c LEFT JOIN turns t ON t.conversation_id = c.id";

pub struct Store {
    conn: Connection,
    /// The folder the memory file is in; none for a memory that's never written down.
    dir: Option<PathBuf>,
    /// Seals the files kept beside an encrypted memory.
    sealer: Option<Sealer>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Speaker {
    Person,
    Ukoo,
}

impl Speaker {
    fn as_str(self) -> &'static str {
        match self {
            Speaker::Person => "person",
            Speaker::Ukoo => "ukoo",
        }
    }
}

impl ToSql for Speaker {
    fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
        Ok(self.as_str().into())
    }
}

impl FromSql for Speaker {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        match value.as_str()? {
            "person" => Ok(Speaker::Person),
            "ukoo" => Ok(Speaker::Ukoo),
            other => Err(FromSqlError::Other(format!("unknown speaker {other:?}").into())),
        }
    }
}

#[derive(Debug)]
pub struct Turn {
    pub at: i64,
    pub speaker: Speaker,
    pub text: String,
    /// The skills Ukoo chose, as JSON.
    pub actions: Option<String>,
    /// Said in a voice that isn't the owner's: no fact is filed from it.
    pub guest: bool,
}

#[derive(Debug)]
pub struct Conversation {
    pub id: i64,
    pub started_at: i64,
    pub ended_at: Option<i64>,
    pub form: String,
    pub summary: Option<String>,
    pub gist: Option<String>,
    pub last_used_at: Option<i64>,
    pub use_count: i64,
    pub last_turn_at: i64,
    pub turns: i64,
}

#[derive(Debug)]
pub struct Fact {
    pub id: i64,
    pub kind: String,
    pub text: String,
    pub evidence: String,
    pub created_at: i64,
    pub replaced_by: Option<i64>,
    /// The conversation it was learned in.
    pub conversation: Option<i64>,
    /// When a rule told for the day ends.
    pub ends_at: Option<i64>,
}

/// A fact or preference still on: its id, its text and vector, and when a rule for the day ends.
pub type Current = (i64, String, Vec<f32>, Option<i64>);

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MemoryId {
    Conversation(i64),
    Fact(i64),
}

/// Something recall can bring back: a conversation or a fact.
#[derive(Debug)]
pub struct Memory {
    pub id: MemoryId,
    /// A conversation's gist, or the fact.
    pub text: String,
    pub summary: Option<String>,
    /// When the conversation began, or when the fact was learned.
    pub from: i64,
    pub to: i64,
    pub vector: Vec<f32>,
    pub last_used_at: Option<i64>,
    pub use_count: i64,
}

impl Store {
    /// Opens a memory file, plain or encrypted, with its key from the keychain when it's encrypted; a new file starts
    /// plain. Fren itself opens its memory through `vault::open`, which keeps it encrypted.
    pub fn open(path: &Path) -> Result<Self> {
        Self::open_with(path, vault::stored_key(path)?.as_ref())
    }

    /// Opens a memory file encrypted with `key`, or plain with none.
    pub fn open_with(path: &Path, key: Option<&MemoryKey>) -> Result<Self> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
        }
        let conn = Connection::open(path).with_context(|| format!("opening {}", path.display()))?;
        if let Some(key) = key {
            conn.pragma_update(None, "key", key.database().as_str())?;
        }
        // WAL lets `ukoo memory` read while a chat is writing. This first read is also where a wrong key shows.
        conn.query_row("PRAGMA journal_mode = WAL", [], |_| Ok(())).map_err(|e| match e.sqlite_error_code() {
            Some(ErrorCode::NotADatabase) if key.is_some() => anyhow!("{} doesn't open with this key", path.display()),
            _ => anyhow::Error::from(e).context(format!("opening {}", path.display())),
        })?;
        Self::setup(conn, path.parent().map(Path::to_path_buf), key.map(MemoryKey::sealer))
    }

    #[cfg(test)]
    pub fn in_memory() -> Result<Self> {
        Self::setup(Connection::open_in_memory()?, None, None)
    }

    fn setup(mut conn: Connection, dir: Option<PathBuf>, sealer: Option<Sealer>) -> Result<Self> {
        conn.busy_timeout(Duration::from_secs(5))?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        // Deleted rows are overwritten, so what's forgotten can't be read back out of the file.
        conn.pragma_update(None, "secure_delete", "ON")?;
        if user_version(&conn)? != SCHEMA_VERSION {
            migrate(&mut conn)?;
        }
        Ok(Self { conn, dir, sealer })
    }

    /// The files kept beside the memory, sealed when it's encrypted; none for a memory that's never written down.
    pub fn files(&self) -> Option<Files> {
        self.dir.clone().map(|dir| Files::new(dir, self.sealer.clone()))
    }

    /// For export and import, which attach another database to this one.
    pub(super) fn conn(&self) -> &Connection {
        &self.conn
    }

    /// Runs `write` as one transaction: all of it lands, or none of it does. Not for nesting.
    pub fn atomically<T>(&self, write: impl FnOnce() -> Result<T>) -> Result<T> {
        let tx = self.conn.unchecked_transaction()?;
        let done = write()?;
        tx.commit()?;
        Ok(done)
    }

    /// Where what people said is kept as sound, next to the memory file, when it's kept (see `speech`).
    pub fn speech(&self) -> Option<PathBuf> {
        self.dir.as_ref().map(|dir| dir.join("speech"))
    }

    /// Where the Library keeps its copies of the files added to it, next to the memory file.
    pub fn library(&self) -> Option<PathBuf> {
        self.dir.as_ref().map(|dir| dir.join("library"))
    }

    /// Where the sound of one conversation's turns is kept.
    pub fn speech_of(&self, conversation: i64) -> Option<PathBuf> {
        self.speech().map(|speech| speech.join(format!("c{conversation}")))
    }

    fn forget_speech(&self, conversation: i64) -> Result<()> {
        match self.speech_of(conversation).map(std::fs::remove_dir_all) {
            Some(Err(e)) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
            _ => Ok(()),
        }
    }

    /// Conversations, and facts nothing has replaced.
    pub fn counts(&self) -> Result<(i64, i64)> {
        let conversations = self.conn.query_row("SELECT COUNT(*) FROM conversations", [], |r| r.get(0))?;
        let facts = self.conn.query_row("SELECT COUNT(*) FROM facts WHERE replaced_by IS NULL", [], |r| r.get(0))?;
        Ok((conversations, facts))
    }

    /// A setting kept across restarts, such as how fast Fren speaks.
    pub fn setting(&self, name: &str) -> Result<Option<String>> {
        Ok(self.conn.query_row("SELECT value FROM settings WHERE name = ?1", [name], |r| r.get(0)).optional()?)
    }

    pub fn set_setting(&self, name: &str, value: &str) -> Result<()> {
        self.conn.execute(
            "INSERT INTO settings (name, value) VALUES (?1, ?2) ON CONFLICT (name) DO UPDATE SET value = excluded.value",
            params![name, value],
        )?;
        Ok(())
    }

    pub fn remove_setting(&self, name: &str) -> Result<()> {
        self.conn.execute("DELETE FROM settings WHERE name = ?1", [name])?;
        Ok(())
    }

    /// The conversation still going, if any.
    pub fn open_conversation(&self) -> Result<Option<Conversation>> {
        let sql = format!("{CONVERSATION} WHERE c.ended_at IS NULL GROUP BY c.id ORDER BY c.id DESC LIMIT 1");
        Ok(self.conn.query_row(&sql, [], conversation_row).optional()?)
    }

    pub fn conversation(&self, id: i64) -> Result<Option<Conversation>> {
        let sql = format!("{CONVERSATION} WHERE c.id = ?1 GROUP BY c.id");
        Ok(self.conn.query_row(&sql, [id], conversation_row).optional()?)
    }

    /// Newest first.
    pub fn conversations(&self, limit: usize) -> Result<Vec<Conversation>> {
        let sql = format!("{CONVERSATION} GROUP BY c.id ORDER BY c.started_at DESC, c.id DESC LIMIT ?1");
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map([limit as i64], conversation_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// When each conversation started, by its id.
    pub fn conversation_starts(&self) -> Result<HashMap<i64, i64>> {
        let mut stmt = self.conn.prepare("SELECT id, started_at FROM conversations")?;
        let rows = stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn start_conversation(&self, at: i64) -> Result<i64> {
        self.conn.execute("INSERT INTO conversations (started_at) VALUES (?1)", [at])?;
        Ok(self.conn.last_insert_rowid())
    }

    /// Ends it at its last turn: the silence after doesn't belong to it.
    pub fn end_conversation(&self, id: i64) -> Result<()> {
        self.conn.execute(
            "UPDATE conversations
             SET ended_at = COALESCE((SELECT MAX(at) FROM turns WHERE conversation_id = ?1), started_at)
             WHERE id = ?1 AND ended_at IS NULL",
            [id],
        )?;
        Ok(())
    }

    /// Ends the open conversation once nobody has spoken for CONVERSATION_GAP; returns which one it ended.
    pub fn end_if_silent(&self, now: i64) -> Result<Option<i64>> {
        match self.open_conversation()? {
            Some(c) if now - c.last_turn_at >= CONVERSATION_GAP => {
                self.end_conversation(c.id)?;
                Ok(Some(c.id))
            }
            _ => Ok(None),
        }
    }

    /// What a person's turn says, and what Fren last said before it in its conversation, if anything.
    pub fn with_before(&self, turn: i64) -> Result<Option<(String, String)>> {
        Ok(self
            .conn
            .query_row(
                "SELECT t.text, COALESCE((SELECT b.text FROM turns b WHERE b.conversation_id = t.conversation_id
                     AND b.speaker = 'ukoo' AND (b.at < t.at OR (b.at = t.at AND b.id < t.id))
                     ORDER BY b.at DESC, b.id DESC LIMIT 1), '')
                 FROM turns t WHERE t.id = ?1 AND t.speaker = 'person'",
                [turn],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?)
    }

    /// Returns the new turn's id.
    /// Forgets the person's line before `ask` in its conversation, what followed it, and `ask` itself; the person's
    /// turns that went, for their kept sound.
    pub fn forget_said_before(&self, conversation: i64, ask: i64) -> Result<Vec<i64>> {
        let before: Option<i64> = self
            .conn
            .query_row(
                "SELECT id FROM turns WHERE conversation_id = ?1 AND id < ?2 AND speaker = 'person' ORDER BY id DESC LIMIT 1",
                params![conversation, ask],
                |row| row.get(0),
            )
            .optional()?;
        let from = before.unwrap_or(ask);
        let mut statement = self.conn.prepare("SELECT id FROM turns WHERE conversation_id = ?1 AND id >= ?2 AND speaker = 'person'")?;
        let gone = statement.query_map(params![conversation, from], |row| row.get(0))?.collect::<rusqlite::Result<Vec<i64>>>()?;
        self.conn.execute("DELETE FROM turns WHERE conversation_id = ?1 AND id >= ?2", params![conversation, from])?;
        Ok(gone)
    }

    /// Marks a person's turn as said in a voice that isn't the owner's.
    pub fn mark_guest(&self, turn: i64) -> Result<()> {
        self.conn.execute("UPDATE turns SET guest = 1 WHERE id = ?1", [turn])?;
        Ok(())
    }

    pub fn add_turn(&self, conversation: i64, at: i64, speaker: Speaker, text: &str, actions: Option<&str>) -> Result<i64> {
        self.conn.execute(
            "INSERT INTO turns (conversation_id, at, speaker, text, actions) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![conversation, at, speaker, text, actions],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    /// Writes a turn's words again: a name in it put right.
    pub fn set_turn_text(&self, turn: i64, text: &str) -> Result<()> {
        self.conn.execute("UPDATE turns SET text = ?2 WHERE id = ?1", params![turn, text])?;
        Ok(())
    }

    /// Rewrites the conversation's last turn, when it's Fren's, to what was actually said of it; drops it when
    /// nothing was.
    pub fn cut_last_reply(&self, conversation: i64, said: Option<&str>) -> Result<()> {
        let last: Option<(i64, Speaker)> = self
            .conn
            .query_row(
                "SELECT id, speaker FROM turns WHERE conversation_id = ?1 ORDER BY at DESC, id DESC LIMIT 1",
                params![conversation],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        if let Some((id, Speaker::Ukoo)) = last {
            match said {
                Some(said) => self.conn.execute("UPDATE turns SET text = ?1 WHERE id = ?2", params![said, id])?,
                // What it did still happened. With a hushed "Goodnight" deleted, its "sleep" looked unanswered, and
                // the next "hi" got "Goodnight!" and sleep again.
                None => {
                    self.conn.execute("UPDATE turns SET text = '' WHERE id = ?1 AND actions IS NOT NULL", params![id])?;
                    self.conn.execute("DELETE FROM turns WHERE id = ?1 AND actions IS NULL", params![id])?
                }
            };
        }
        Ok(())
    }

    /// The person's last `n` lines of three words or more, oldest first: what the Mind's tests try it on.
    #[cfg(test)]
    pub fn last_said(&self, n: usize) -> Result<Vec<String>> {
        let mut statement = self.conn.prepare("SELECT text FROM turns WHERE speaker = 'person' ORDER BY id DESC")?;
        let lines: Vec<String> = statement
            .query_map([], |row| row.get(0))?
            .filter_map(|text| text.ok())
            .filter(|text: &String| text.split_whitespace().count() >= 3)
            .take(n)
            .collect();
        Ok(lines.into_iter().rev().collect())
    }

    pub fn turns(&self, conversation: i64) -> Result<Vec<Turn>> {
        self.query_turns(
            "SELECT at, speaker, text, actions, guest FROM turns WHERE conversation_id = ?1 ORDER BY at, id",
            params![conversation],
        )
    }

    /// The newest `most` turns of the conversation before this one, starting on the person's words, when this one
    /// began after a break: at least CONVERSATION_GAP, so not straight after /new, and under CARRY_OVER.
    pub fn carried_over(&self, conversation: i64, most: usize) -> Result<Vec<Turn>> {
        let before: Option<(i64, i64)> = self
            .conn
            .query_row(
                "SELECT b.id, c.started_at - b.ended_at FROM conversations c, conversations b
                 WHERE c.id = ?1 AND b.id < c.id AND b.ended_at IS NOT NULL ORDER BY b.id DESC LIMIT 1",
                [conversation],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let Some((before, gap)) = before else {
            return Ok(Vec::new());
        };
        if !(CONVERSATION_GAP..CARRY_OVER).contains(&gap) {
            return Ok(Vec::new());
        }
        let mut turns = self.query_turns(
            "SELECT at, speaker, text, actions, guest FROM turns WHERE conversation_id = ?1 ORDER BY at DESC, id DESC LIMIT ?2",
            params![before, most as i64],
        )?;
        turns.reverse();
        let replies = turns.iter().take_while(|t| t.speaker == Speaker::Ukoo).count();
        turns.drain(..replies);
        Ok(turns)
    }

    fn query_turns(&self, sql: &str, params: impl rusqlite::Params) -> Result<Vec<Turn>> {
        let mut stmt = self.conn.prepare(sql)?;
        let rows = stmt.query_map(params, |row| {
            Ok(Turn { at: row.get(0)?, speaker: row.get(1)?, text: row.get(2)?, actions: row.get(3)?, guest: row.get(4)? })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Finished conversations still waiting for a summary, oldest first.
    pub fn unsummarized(&self) -> Result<Vec<i64>> {
        let mut stmt = self.conn.prepare(
            "SELECT c.id FROM conversations c
             WHERE c.ended_at IS NOT NULL AND c.summary IS NULL
               AND EXISTS (SELECT 1 FROM turns t WHERE t.conversation_id = c.id)
             ORDER BY c.id",
        )?;
        let rows = stmt.query_map([], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// `vectors` holds one vector per piece recall searches, end to end; none keeps it out of recall.
    pub fn set_summary(&self, id: i64, summary: &str, gist: &str, vectors: &[f32]) -> Result<()> {
        self.conn.execute(
            "UPDATE conversations SET summary = ?2, gist = ?3, embedding = ?4 WHERE id = ?1",
            params![id, summary, gist, (!vectors.is_empty()).then(|| to_blob(vectors))],
        )?;
        Ok(())
    }

    /// Each memory with vectors, and what they were made from: a conversation's gist and summary, or a fact's words.
    pub fn embedded(&self) -> Result<Vec<(MemoryId, String, Option<String>)>> {
        let mut stmt = self.conn.prepare(
            "SELECT 'c', id, COALESCE(gist, ''), summary FROM conversations WHERE embedding IS NOT NULL
             UNION ALL SELECT 'f', id, text, NULL FROM facts WHERE embedding IS NOT NULL",
        )?;
        let rows = stmt.query_map([], |r| {
            let id = if r.get::<_, String>(0)? == "c" { MemoryId::Conversation(r.get(1)?) } else { MemoryId::Fact(r.get(1)?) };
            Ok((id, r.get(2)?, r.get(3)?))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn set_vectors(&self, id: MemoryId, vectors: &[f32]) -> Result<()> {
        let (sql, id) = match id {
            MemoryId::Conversation(id) => ("UPDATE conversations SET embedding = ?2 WHERE id = ?1", id),
            MemoryId::Fact(id) => ("UPDATE facts SET embedding = ?2 WHERE id = ?1", id),
        };
        self.conn.execute(sql, params![id, to_blob(vectors)])?;
        Ok(())
    }

    /// Everything recall can search, apart from the conversation `except`.
    pub fn memories(&self, except: Option<i64>) -> Result<Vec<Memory>> {
        let mut memories = Vec::new();
        let mut stmt = self.conn.prepare(
            "SELECT id, gist, summary, started_at, COALESCE(ended_at, started_at), embedding, last_used_at, use_count
             FROM conversations WHERE embedding IS NOT NULL AND gist IS NOT NULL AND id IS NOT ?1",
        )?;
        let rows = stmt.query_map([except], |row| {
            Ok(Memory {
                id: MemoryId::Conversation(row.get(0)?),
                text: row.get(1)?,
                summary: row.get(2)?,
                from: row.get(3)?,
                to: row.get(4)?,
                vector: from_blob(&row.get::<_, Vec<u8>>(5)?),
                last_used_at: row.get(6)?,
                use_count: row.get(7)?,
            })
        })?;
        for row in rows {
            memories.push(row?);
        }

        let mut stmt = self.conn.prepare(
            "SELECT id, text, created_at, embedding, last_used_at, use_count FROM facts
             WHERE kind = 'fact' AND replaced_by IS NULL AND embedding IS NOT NULL",
        )?;
        let rows = stmt.query_map([], |row| {
            let at: i64 = row.get(2)?;
            Ok(Memory {
                id: MemoryId::Fact(row.get(0)?),
                text: row.get(1)?,
                summary: None,
                from: at,
                to: at,
                vector: from_blob(&row.get::<_, Vec<u8>>(3)?),
                last_used_at: row.get(4)?,
                use_count: row.get(5)?,
            })
        })?;
        for row in rows {
            memories.push(row?);
        }
        Ok(memories)
    }

    pub fn add_fact(&self, kind: &str, text: &str, evidence: &str, conversation: i64, at: i64, vector: &[f32]) -> Result<i64> {
        self.conn.execute(
            "INSERT INTO facts (kind, text, evidence, conversation_id, created_at, embedding)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![kind, text, evidence, conversation, at, to_blob(vector)],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    /// A rule kept from Settings, said in no conversation.
    pub fn add_set_rule(&self, text: &str, at: i64, vector: &[f32]) -> Result<i64> {
        self.conn.execute(
            "INSERT INTO facts (kind, text, evidence, created_at, embedding) VALUES ('preference', ?1, 'Settings', ?2, ?3)",
            params![text, at, to_blob(vector)],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    /// Recall and the system prompt use only the newest of a chain of updates.
    /// Writes a fact's words again, keeping its vectors: a name spelled right changes too little to move them.
    pub fn set_fact_text(&self, id: i64, text: &str) -> Result<()> {
        self.conn.execute("UPDATE facts SET text = ?2 WHERE id = ?1", params![id, text])?;
        Ok(())
    }

    pub fn replace_fact(&self, old: i64, new: i64) -> Result<()> {
        self.conn.execute("UPDATE facts SET replaced_by = ?2 WHERE id = ?1", [old, new])?;
        Ok(())
    }

    /// A rule told for the day ends at `at`.
    pub fn end_at(&self, id: i64, at: i64) -> Result<()> {
        self.conn.execute("UPDATE facts SET ends_at = ?2 WHERE id = ?1", [id, at])?;
        Ok(())
    }

    /// Facts or preferences nothing has replaced and still on at `now`, with their vectors and when a rule for the day ends.
    pub fn current_facts(&self, kind: &str, now: i64) -> Result<Vec<Current>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, text, embedding, ends_at FROM facts
             WHERE kind = ?1 AND replaced_by IS NULL AND embedding IS NOT NULL AND (ends_at IS NULL OR ends_at > ?2)",
        )?;
        let rows = stmt.query_map(params![kind, now], |r| Ok((r.get(0)?, r.get(1)?, from_blob(&r.get::<_, Vec<u8>>(2)?), r.get(3)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The newest of what they said, and of the facts nothing has replaced, holding `name` (as a word or not).
    pub fn lines_naming(&self, name: &str) -> Result<Vec<String>> {
        let mut stmt = self.conn.prepare(
            "SELECT text FROM (
                 SELECT text, created_at AS at FROM facts WHERE kind = 'fact' AND replaced_by IS NULL AND instr(lower(text), lower(?1))
                 UNION ALL
                 SELECT text, at FROM turns WHERE speaker = 'person' AND instr(lower(text), lower(?1))
             ) ORDER BY at DESC LIMIT 200",
        )?;
        let rows = stmt.query_map([name], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Whether a rule told for the day is still on at `now`.
    pub fn rules_for_today(&self, now: i64) -> Result<bool> {
        let sql = "SELECT EXISTS (SELECT 1 FROM facts WHERE kind = 'preference' AND replaced_by IS NULL AND ends_at > ?1)";
        Ok(self.conn.query_row(sql, [now], |r| r.get(0))?)
    }

    /// When the lines that made rules during `conversation` were said.
    pub fn rules_told(&self, conversation: i64) -> Result<Vec<i64>> {
        let mut stmt = self.conn.prepare("SELECT created_at FROM facts WHERE kind = 'preference' AND conversation_id = ?1")?;
        let rows = stmt.query_map([conversation], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Current facts Fren hasn't brought up since `since`, as (id, text, when learned), newest first.
    pub fn facts_to_raise(&self, since: i64) -> Result<Vec<(i64, String, i64)>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, text, created_at FROM facts
             WHERE kind = 'fact' AND replaced_by IS NULL AND (raised_at IS NULL OR raised_at < ?1)
             ORDER BY created_at DESC, id DESC",
        )?;
        let rows = stmt.query_map([since], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Fren has just brought a fact up.
    pub fn mark_raised(&self, id: i64, at: i64) -> Result<()> {
        self.conn.execute("UPDATE facts SET raised_at = ?2 WHERE id = ?1", [id, at])?;
        Ok(())
    }

    /// The newest `limit` preferences nothing has replaced and still on now, oldest first.
    pub fn preferences(&self, limit: usize) -> Result<Vec<String>> {
        self.preferences_at(limit, jiff::Timestamp::now().as_second())
    }

    /// The preferences still on at `now`, as the system prompt lists them: a rule told for the day says so.
    pub fn preferences_at(&self, limit: usize, now: i64) -> Result<Vec<String>> {
        let mut stmt = self.conn.prepare(
            "SELECT text, ends_at, created_at FROM (SELECT id, text, ends_at, created_at FROM facts
                                        WHERE kind = 'preference' AND replaced_by IS NULL AND (ends_at IS NULL OR ends_at > ?2)
                                        ORDER BY id DESC LIMIT ?1)
             ORDER BY id",
        )?;
        let rows = stmt.query_map(params![limit as i64, now], |r| {
            let (text, ends, from): (String, Option<i64>, i64) = (r.get(0)?, r.get(1)?, r.get(2)?);
            let text = ukoo_core::contract::named_now(&text, from);
            Ok(if ends.is_some() { format!("Today: {text}") } else { text })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// When the most recent finished conversation, other than `except`, began and ended.
    pub fn last_conversation(&self, except: Option<i64>) -> Result<Option<(i64, i64)>> {
        Ok(self
            .conn
            .query_row(
                "SELECT started_at, ended_at FROM conversations
                 WHERE ended_at IS NOT NULL AND id IS NOT ?1 ORDER BY ended_at DESC LIMIT 1",
                [except],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?)
    }

    /// Resets the decay clock of each memory the Mind was given.
    pub fn mark_used(&self, ids: &[MemoryId], now: i64) -> Result<()> {
        for id in ids {
            let (sql, id) = match *id {
                MemoryId::Conversation(id) => ("UPDATE conversations SET last_used_at = ?2, use_count = use_count + 1 WHERE id = ?1", id),
                MemoryId::Fact(id) => ("UPDATE facts SET last_used_at = ?2, use_count = use_count + 1 WHERE id = ?1", id),
            };
            self.conn.execute(sql, [id, now])?;
        }
        Ok(())
    }

    /// Newest first, replaced ones included.
    pub fn facts(&self, limit: usize) -> Result<Vec<Fact>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, kind, text, evidence, created_at, replaced_by, conversation_id, ends_at FROM facts
             ORDER BY created_at DESC, id DESC LIMIT ?1",
        )?;
        let rows = stmt.query_map([limit as i64], |r| {
            Ok(Fact {
                id: r.get(0)?,
                kind: r.get(1)?,
                text: r.get(2)?,
                evidence: r.get(3)?,
                created_at: r.get(4)?,
                replaced_by: r.get(5)?,
                conversation: r.get(6)?,
                ends_at: r.get(7)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn fact(&self, id: i64) -> Result<Option<Fact>> {
        Ok(self
            .conn
            .query_row(
                "SELECT id, kind, text, evidence, created_at, replaced_by, conversation_id, ends_at FROM facts WHERE id = ?1",
                [id],
                |r| {
                    Ok(Fact {
                        id: r.get(0)?,
                        kind: r.get(1)?,
                        text: r.get(2)?,
                        evidence: r.get(3)?,
                        created_at: r.get(4)?,
                        replaced_by: r.get(5)?,
                        conversation: r.get(6)?,
                        ends_at: r.get(7)?,
                    })
                },
            )
            .optional()?)
    }

    /// Deletes it for good: a conversation with its turns, sound and facts, a fact with the versions it replaced, the
    /// profile when a fact it's written from goes (a rule isn't one), and the paused reading when any conversation goes.
    /// None if there was nothing to delete, otherwise how many facts went.
    pub fn forget(&self, id: MemoryId) -> Result<Option<usize>> {
        let (found, facts) = self.atomically(|| {
            // A chain of versions is all of one kind, so the fact's own kind stands for the versions it replaced.
            let profiled: i64 = match id {
                MemoryId::Conversation(id) => {
                    self.conn.query_row("SELECT COUNT(*) FROM facts WHERE kind = 'fact' AND conversation_id = ?1", [id], |r| r.get(0))?
                }
                MemoryId::Fact(id) => {
                    self.conn.query_row("SELECT COUNT(*) FROM facts WHERE kind = 'fact' AND id = ?1", [id], |r| r.get(0))?
                }
            };
            let (found, facts) = match id {
                MemoryId::Conversation(id) => {
                    // Its facts quote what was said in it; the schema's ON DELETE would only unlink them.
                    let facts = self.conn.execute("DELETE FROM facts WHERE conversation_id = ?1", [id])?;
                    self.forget_topics_of(id)?;
                    let found = self.conn.execute("DELETE FROM conversations WHERE id = ?1", [id])? > 0;
                    // Any forgetting takes a paused reading: it's often kept before its conversation starts.
                    if found {
                        aloud::forget(self)?;
                    }
                    (found, facts)
                }
                // The versions it replaced go with it: they say the same thing, older.
                MemoryId::Fact(id) => {
                    let facts = self.conn.execute(
                        "WITH RECURSIVE versions (id) AS (
                             SELECT id FROM facts WHERE id = ?1
                             UNION SELECT f.id FROM facts f JOIN versions v ON f.replaced_by = v.id)
                         DELETE FROM facts WHERE id IN (SELECT id FROM versions)",
                        [id],
                    )?;
                    (facts > 0, facts)
                }
            };
            if profiled > 0 {
                self.remove_setting(PROFILE)?;
                self.remove_setting(PROFILE_AT)?;
            }
            Ok((found, facts))
        })?;
        if !found {
            return Ok(None);
        }
        // secure_delete has zeroed the pages in the file; this takes their older copies out of the WAL.
        self.conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))?;
        if let MemoryId::Conversation(id) = id {
            self.forget_speech(id)?;
        }
        Ok(Some(facts))
    }
}

fn conversation_row(row: &Row) -> rusqlite::Result<Conversation> {
    Ok(Conversation {
        id: row.get(0)?,
        started_at: row.get(1)?,
        ended_at: row.get(2)?,
        form: row.get(3)?,
        summary: row.get(4)?,
        gist: row.get(5)?,
        last_used_at: row.get(6)?,
        use_count: row.get(7)?,
        last_turn_at: row.get(8)?,
        turns: row.get(9)?,
    })
}

fn to_blob(vector: &[f32]) -> Vec<u8> {
    vector.iter().flat_map(|x| x.to_le_bytes()).collect()
}

pub(super) fn from_blob(bytes: &[u8]) -> Vec<f32> {
    bytes.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect()
}

impl fmt::Display for MemoryId {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            MemoryId::Conversation(id) => write!(f, "c{id}"),
            MemoryId::Fact(id) => write!(f, "f{id}"),
        }
    }
}

impl FromStr for MemoryId {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> Result<Self> {
        let (kind, number) = s.split_at_checked(1).context("expected an id like c12 or f3")?;
        let Ok(number) = number.parse() else {
            bail!("expected an id like c12 or f3, not {s}");
        };
        match kind {
            "c" | "C" => Ok(MemoryId::Conversation(number)),
            "f" | "F" => Ok(MemoryId::Fact(number)),
            _ => bail!("expected an id like c12 or f3, not {s}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A memory file as a ukoo at schema `version` left it: one conversation, its turn and a fact from it.
    fn old_memory(name: &str, version: usize) -> PathBuf {
        let path = std::env::temp_dir().join(format!("ukoo-{name}-{}.sqlite", std::process::id()));
        remove(&path);
        let conn = Connection::open(&path).unwrap();
        for step in &MIGRATIONS[..version] {
            step(&conn).unwrap();
        }
        conn.pragma_update(None, "user_version", version as i64).unwrap();
        conn.execute_batch(
            "INSERT INTO conversations (id, started_at) VALUES (1, 0);
             INSERT INTO turns (conversation_id, at, speaker, text) VALUES (1, 1, 'person', 'Otieno takes milk.');
             INSERT INTO facts (kind, text, evidence, conversation_id, created_at)
             VALUES ('fact', 'Otieno takes milk.', 'takes milk', 1, 5);",
        )
        .unwrap();
        path
    }

    fn remove(path: &Path) {
        for end in ["", "-wal", "-shm"] {
            std::fs::remove_file(format!("{}{end}", path.display())).ok();
        }
    }

    #[test]
    fn brings_every_older_memory_up_to_date() {
        for version in 1..MIGRATIONS.len() {
            let path = old_memory(&format!("v{version}"), version);
            let store = Store::open(&path).unwrap();
            assert_eq!(user_version(&store.conn).unwrap(), SCHEMA_VERSION);
            assert_eq!(store.facts_to_raise(0).unwrap(), [(1, "Otieno takes milk.".to_string(), 5)], "from v{version}");
            store.mark_raised(1, 100).unwrap();
            assert!(store.facts_to_raise(100).unwrap().is_empty());
            store.set_setting("voice_speed", "0.8").unwrap();
            drop(store);
            remove(&path);
        }
    }

    #[test]
    fn takes_a_memory_left_at_two_with_its_mood_column() {
        let path = old_memory("moody", 2);
        Connection::open(&path).unwrap().execute_batch("ALTER TABLE turns ADD COLUMN mood TEXT").unwrap();
        drop(Store::open(&path).unwrap());
        remove(&path);
    }

    #[test]
    fn migrating_drops_the_facts_of_forgotten_conversations_and_names_the_embedder() {
        let path = old_memory("orphans", 2);
        Connection::open(&path)
            .unwrap()
            .execute_batch(
                "UPDATE facts SET embedding = x'0000803f';
                 INSERT INTO facts (kind, text, evidence, created_at) VALUES ('fact', 'Baraka is back.', 'he is back', 7);",
            )
            .unwrap();
        let store = Store::open(&path).unwrap();
        let left: Vec<String> = store.facts(10).unwrap().into_iter().map(|f| f.text).collect();
        assert_eq!(left, ["Otieno takes milk."]);
        assert_eq!(store.setting(EMBEDDER).unwrap().as_deref(), Some("embeddinggemma"));
        drop(store);
        remove(&path);
    }

    #[test]
    fn refuses_a_memory_from_a_newer_ukoo() {
        let path = old_memory("newer", MIGRATIONS.len());
        Connection::open(&path).unwrap().pragma_update(None, "user_version", SCHEMA_VERSION + 1).unwrap();
        assert!(Store::open(&path).is_err());
        remove(&path);
    }

    #[test]
    fn forgetting_leaves_no_trace_in_the_file() {
        let path = std::env::temp_dir().join(format!("ukoo-trace-{}.sqlite", std::process::id()));
        remove(&path);
        let store = Store::open(&path).unwrap();
        let id = store.start_conversation(0).unwrap();
        store.add_turn(id, 1, Speaker::Person, "My locker code is zebra-4471.", None).unwrap();
        store.add_fact("fact", "The locker code is zebra-4471.", "locker code is zebra-4471", id, 1, &[1.0]).unwrap();
        store.forget(MemoryId::Conversation(id)).unwrap();
        for end in ["", "-wal"] {
            let bytes = std::fs::read(format!("{}{end}", path.display())).unwrap_or_default();
            assert!(!bytes.windows(10).any(|w| w == b"zebra-4471"), "still in the memory{end} file");
        }
        drop(store);
        remove(&path);
    }

    #[test]
    fn a_failed_write_leaves_nothing_behind() {
        let store = Store::in_memory().unwrap();
        let id = store.start_conversation(0).unwrap();
        let failed: Result<()> = store.atomically(|| {
            store.set_summary(id, "A summary.", "a gist", &[1.0])?;
            bail!("the Mind went away")
        });
        assert!(failed.is_err());
        assert_eq!(store.conversation(id).unwrap().unwrap().summary, None);
    }

    #[test]
    fn forgetting_a_conversation_takes_its_facts() {
        let store = Store::in_memory().unwrap();
        let first = store.start_conversation(0).unwrap();
        let second = store.start_conversation(100).unwrap();
        let old = store.add_fact("fact", "Otieno takes no sugar.", "no sugar", first, 5, &[1.0]).unwrap();
        let new = store.add_fact("fact", "Otieno takes two sugars.", "two sugars now", second, 105, &[1.0]).unwrap();
        store.replace_fact(old, new).unwrap();
        store.set_setting(PROFILE, r#"["Otieno takes two sugars."]"#).unwrap();
        let empty = store.start_conversation(200).unwrap();
        assert_eq!(store.forget(MemoryId::Conversation(empty)).unwrap(), Some(0));
        assert!(store.setting(PROFILE).unwrap().is_some(), "nothing it was written from went");

        assert_eq!(store.forget(MemoryId::Conversation(second)).unwrap(), Some(1));
        let left: Vec<(i64, Option<i64>)> = store.facts(10).unwrap().into_iter().map(|f| (f.id, f.replaced_by)).collect();
        assert_eq!(left, [(old, None)], "what was said elsewhere stays, and is current again");
        assert_eq!(store.setting(PROFILE).unwrap(), None, "the profile written from it goes");
    }

    #[test]
    fn forgetting_a_rule_keeps_the_profile_written_from_facts() {
        let store = Store::in_memory().unwrap();
        let c = store.start_conversation(0).unwrap();
        let rule = store.add_fact("preference", "Fren keeps answers short.", "keep it short", c, 1, &[1.0]).unwrap();
        let fact = store.add_fact("fact", "Otieno takes milk.", "takes milk", c, 2, &[1.0]).unwrap();
        store.set_setting(PROFILE, r#"["Otieno takes milk."]"#).unwrap();
        store.set_setting(PROFILE_AT, "100").unwrap();
        assert_eq!(store.forget(MemoryId::Fact(rule)).unwrap(), Some(1));
        assert_eq!(store.setting(PROFILE_AT).unwrap().as_deref(), Some("100"), "the profile isn't written from rules");
        assert_eq!(store.forget(MemoryId::Fact(fact)).unwrap(), Some(1));
        assert_eq!((store.setting(PROFILE).unwrap(), store.setting(PROFILE_AT).unwrap()), (None, None));
    }

    #[test]
    fn forgetting_a_fact_takes_the_versions_it_replaced() {
        let chain = || {
            let store = Store::in_memory().unwrap();
            let c = store.start_conversation(0).unwrap();
            let ids: Vec<i64> = ["no sugar", "one sugar", "two sugars"]
                .iter()
                .enumerate()
                .map(|(i, sugar)| store.add_fact("fact", &format!("Otieno takes {sugar}."), sugar, c, i as i64, &[1.0]).unwrap())
                .collect();
            store.replace_fact(ids[0], ids[1]).unwrap();
            store.replace_fact(ids[1], ids[2]).unwrap();
            (store, ids)
        };
        let (store, ids) = chain();
        assert_eq!(store.forget(MemoryId::Fact(ids[2])).unwrap(), Some(3), "the newest takes all three");
        assert!(store.facts(10).unwrap().is_empty());
        let (store, ids) = chain();
        assert_eq!(store.forget(MemoryId::Fact(ids[1])).unwrap(), Some(2), "an older one takes only those before it");
        let left: Vec<(i64, Option<i64>)> = store.facts(10).unwrap().into_iter().map(|f| (f.id, f.replaced_by)).collect();
        assert_eq!(left, [(ids[2], None)]);
    }

    #[test]
    fn an_encrypted_memory_holds_no_plain_words() {
        let path = std::env::temp_dir().join(format!("ukoo-encrypted-{}.sqlite", std::process::id()));
        remove(&path);
        let key = MemoryKey::new();
        let store = Store::open_with(&path, Some(&key)).unwrap();
        let version: String = store.conn.query_row("PRAGMA cipher_version", [], |r| r.get(0)).unwrap();
        assert!(version.starts_with('4'), "SQLCipher {version}");
        let id = store.start_conversation(0).unwrap();
        store.add_turn(id, 1, Speaker::Person, "My locker code is zebra-4471.", None).unwrap();
        drop(store);
        let bytes = std::fs::read(&path).unwrap();
        assert!(!bytes.starts_with(b"SQLite format 3") && !bytes.windows(10).any(|w| w == b"zebra-4471"));
        assert_eq!(Store::open_with(&path, Some(&key)).unwrap().turns(id).unwrap()[0].text, "My locker code is zebra-4471.");
        assert!(Store::open_with(&path, Some(&MemoryKey::new())).is_err(), "another key");
        assert!(Store::open_with(&path, None).is_err(), "no key");
        remove(&path);
    }

    #[test]
    fn an_old_plain_memory_is_encrypted_then_brought_up_to_date() {
        let folder = vault::test_folder("old-plain");
        let path = folder.join("memory.sqlite");
        std::fs::rename(old_memory("old-plain", 1), &path).unwrap();
        let store = vault::open_with(&path, &vault::FakeKeys::default(), false).unwrap();
        assert_eq!(user_version(&store.conn).unwrap(), SCHEMA_VERSION);
        assert_eq!(store.facts_to_raise(0).unwrap(), [(1, "Otieno takes milk.".to_string(), 5)]);
        drop(store);
        assert_eq!(vault::encrypted(&path).unwrap(), Some(true));
        std::fs::remove_dir_all(folder).ok();
    }

    #[test]
    fn keeps_settings() {
        let store = Store::in_memory().unwrap();
        assert_eq!(store.setting("voice_speed").unwrap(), None);
        store.set_setting("voice_speed", "0.8").unwrap();
        store.set_setting("voice_speed", "0.7").unwrap();
        assert_eq!(store.setting("voice_speed").unwrap().as_deref(), Some("0.7"));
    }

    #[test]
    fn a_stop_cuts_the_last_reply_to_what_was_said() {
        let store = Store::in_memory().unwrap();
        let c = store.start_conversation(100).unwrap();
        store.add_turn(c, 100, Speaker::Person, "Explain qubits.", None).unwrap();
        store.add_turn(c, 101, Speaker::Ukoo, "Qubits are bits that can be both. And more.", None).unwrap();
        store.cut_last_reply(c, Some("Qubits are bits that can be both…")).unwrap();
        assert_eq!(store.turns(c).unwrap()[1].text, "Qubits are bits that can be both…");
        store.cut_last_reply(c, None).unwrap();
        assert_eq!(store.turns(c).unwrap().len(), 1);
        store.cut_last_reply(c, None).unwrap();
        assert_eq!(store.turns(c).unwrap().len(), 1, "the person's turn is never touched");
        store.add_turn(c, 102, Speaker::Ukoo, "Goodnight!", Some(r#"[{"skill":"sleep"}]"#)).unwrap();
        store.cut_last_reply(c, None).unwrap();
        let turns = store.turns(c).unwrap();
        assert_eq!((turns[1].text.as_str(), turns[1].actions.as_deref()), ("", Some(r#"[{"skill":"sleep"}]"#)), "what it did stays");
    }

    fn talk(store: &Store, conversation: i64, at: i64, lines: &[&str]) {
        for (i, text) in lines.iter().enumerate() {
            let speaker = if i % 2 == 0 { Speaker::Person } else { Speaker::Ukoo };
            store.add_turn(conversation, at + i as i64 * 10, speaker, text, None).unwrap();
        }
    }

    #[test]
    fn a_break_carries_the_last_turns_over() {
        let carried = |gap: i64| {
            let store = Store::in_memory().unwrap();
            let before = store.start_conversation(0).unwrap();
            talk(&store, before, 0, &["one", "two", "three", "four", "five"]);
            store.end_conversation(before).unwrap();
            let now = store.start_conversation(40 + gap).unwrap();
            store.carried_over(now, 4).unwrap().into_iter().map(|t| t.text).collect::<Vec<_>>()
        };
        assert!(carried(60).is_empty(), "straight after /new");
        assert_eq!(carried(CONVERSATION_GAP), ["three", "four", "five"]);
        assert_eq!(carried(CARRY_OVER - 1), ["three", "four", "five"]);
        assert!(carried(CARRY_OVER).is_empty());
    }

    #[test]
    fn a_conversation_ends_after_fifteen_minutes_of_silence() {
        let store = Store::in_memory().unwrap();
        let id = store.start_conversation(1000).unwrap();
        talk(&store, id, 1000, &["Hi.", "Hello!", "How are you?", "Well, thanks."]);

        let open = store.open_conversation().unwrap().unwrap();
        assert_eq!((open.id, open.last_turn_at, open.turns), (id, 1030, 4));

        assert_eq!(store.end_if_silent(1030 + CONVERSATION_GAP - 1).unwrap(), None);
        assert_eq!(store.end_if_silent(1030 + CONVERSATION_GAP).unwrap(), Some(id));
        assert!(store.open_conversation().unwrap().is_none());
        assert_eq!(store.conversation(id).unwrap().unwrap().ended_at, Some(1030));
    }

    #[test]
    fn keeps_turns_in_order() {
        let store = Store::in_memory().unwrap();
        let id = store.start_conversation(0).unwrap();
        talk(&store, id, 0, &["one", "two", "three"]);
        let turns = store.turns(id).unwrap();
        let texts: Vec<&str> = turns.iter().map(|t| t.text.as_str()).collect();
        assert_eq!(texts, ["one", "two", "three"]);
        assert_eq!(turns[1].speaker, Speaker::Ukoo);
    }

    #[test]
    fn summarized_conversations_become_searchable() {
        let store = Store::in_memory().unwrap();
        let first = store.start_conversation(0).unwrap();
        talk(&store, first, 0, &["Otieno takes his tea with milk.", "Noted."]);
        store.end_conversation(first).unwrap();
        let second = store.start_conversation(500).unwrap();
        talk(&store, second, 500, &["Hi again."]);

        assert_eq!(store.unsummarized().unwrap(), [first]);
        store.set_summary(first, "Otieno's tea came up.", "talked about Otieno's tea", &[0.6, 0.8]).unwrap();
        assert!(store.unsummarized().unwrap().is_empty());

        let memories = store.memories(Some(second)).unwrap();
        assert_eq!(memories.len(), 1);
        assert_eq!(memories[0].id, MemoryId::Conversation(first));
        assert_eq!(memories[0].vector, [0.6, 0.8]);
        assert_eq!((memories[0].from, memories[0].to), (0, 10));
        assert!(store.memories(Some(first)).unwrap().is_empty());
        assert_eq!(store.last_conversation(Some(second)).unwrap(), Some((0, 10)));
    }

    #[test]
    fn an_update_replaces_a_fact() {
        let store = Store::in_memory().unwrap();
        let id = store.start_conversation(0).unwrap();
        let old = store.add_fact("fact", "Otieno takes no sugar.", "no sugar", id, 5, &[1.0, 0.0]).unwrap();
        let new = store.add_fact("fact", "Otieno takes two sugars.", "two sugars now", id, 9, &[0.8, 0.6]).unwrap();
        store.add_fact("preference", "Keep answers short.", "keep it short", id, 9, &[0.0, 1.0]).unwrap();
        store.replace_fact(old, new).unwrap();
        let current: Vec<i64> = store.current_facts("fact", 10).unwrap().into_iter().map(|(id, ..)| id).collect();
        assert_eq!(current, [new]);
        assert_eq!(store.preferences(10).unwrap(), ["Keep answers short."]);
        let recalled: Vec<MemoryId> = store.memories(None).unwrap().into_iter().map(|m| m.id).collect();
        assert_eq!(recalled, [MemoryId::Fact(new)]);
    }

    #[test]
    fn a_rule_for_the_day_ends() {
        let store = Store::in_memory().unwrap();
        let id = store.start_conversation(0).unwrap();
        store.add_fact("preference", "Keep answers short.", "keep it short", id, 1, &[1.0, 0.0]).unwrap();
        let today = store.add_fact("preference", "No work talk.", "no work talk today", id, 2, &[0.0, 1.0]).unwrap();
        store.end_at(today, 100).unwrap();
        assert_eq!(store.preferences_at(10, 99).unwrap(), ["Keep answers short.", "Today: No work talk."]);
        assert!(store.rules_for_today(99).unwrap());
        assert_eq!(store.preferences_at(10, 100).unwrap(), ["Keep answers short."]);
        assert!(!store.rules_for_today(100).unwrap());
        assert_eq!(store.current_facts("preference", 100).unwrap().len(), 1, "an ended rule is nothing to compare with");
        assert_eq!(store.rules_told(id).unwrap(), [1, 2]);
        assert_eq!(store.fact(today).unwrap().unwrap().ends_at, Some(100));
    }

    #[test]
    fn using_a_memory_resets_its_clock() {
        let store = Store::in_memory().unwrap();
        let id = store.start_conversation(0).unwrap();
        store.mark_used(&[MemoryId::Conversation(id)], 99).unwrap();
        let c = store.conversation(id).unwrap().unwrap();
        assert_eq!((c.last_used_at, c.use_count), (Some(99), 1));
    }

    #[test]
    fn forgetting_a_conversation_takes_its_turns() {
        let store = Store::in_memory().unwrap();
        let id = store.start_conversation(0).unwrap();
        talk(&store, id, 0, &["Remember this.", "I will."]);
        assert_eq!(store.forget(MemoryId::Conversation(id)).unwrap(), Some(0));
        assert!(store.turns(id).unwrap().is_empty());
        assert_eq!(store.forget(MemoryId::Conversation(id)).unwrap(), None);
    }

    #[test]
    fn reads_memory_ids() {
        assert_eq!("c12".parse::<MemoryId>().unwrap(), MemoryId::Conversation(12));
        assert_eq!("f3".parse::<MemoryId>().unwrap(), MemoryId::Fact(3));
        assert_eq!(MemoryId::Conversation(12).to_string(), "c12");
        assert!("x1".parse::<MemoryId>().is_err());
        assert!("c".parse::<MemoryId>().is_err());
    }
}
