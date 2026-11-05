use std::fmt;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use rusqlite::{Connection, OptionalExtension, Row, params};

/// Seconds of silence that end a conversation.
pub const CONVERSATION_GAP: i64 = 15 * 60;
/// A conversation that begins less than this after the one before went quiet gets its last turns as history.
pub const CARRY_OVER: i64 = 2 * 60 * 60;
/// Past this, the least recently used conversations keep their summaries and lose their transcripts. An hour
/// of talk a day takes about 25 years to fill it.
pub const SIZE_CAP: u64 = 1 << 30;
const SCHEMA_VERSION: i64 = 2;

// Times are Unix seconds; vectors are little-endian f32s. A conversation is 'full' while it keeps its
// transcript, 'summary' once the size cap has cut it down.
const SCHEMA: &str = "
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
    embedding BLOB,
    raised_at INTEGER
);
CREATE TABLE IF NOT EXISTS settings (
    name TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
";

const CONVERSATION: &str = "
SELECT c.id, c.started_at, c.ended_at, c.form, c.summary, c.gist, c.last_used_at, c.use_count,
       COALESCE(MAX(t.at), c.started_at), COUNT(t.id)
FROM conversations c LEFT JOIN turns t ON t.conversation_id = c.id";

pub struct Store {
    conn: Connection,
    /// The folder the memory file is in; none for a memory that's never written down.
    dir: Option<PathBuf>,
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

#[derive(Debug)]
pub struct Turn {
    pub at: i64,
    pub speaker: Speaker,
    pub text: String,
    /// The skills Ukoo chose, as JSON.
    pub actions: Option<String>,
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
}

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
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
        }
        let conn = Connection::open(path).with_context(|| format!("opening {}", path.display()))?;
        // WAL lets `ukoo memory` read while a chat is writing.
        conn.query_row("PRAGMA journal_mode = WAL", [], |_| Ok(()))?;
        Self::setup(conn, path.parent().map(Path::to_path_buf))
    }

    #[cfg(test)]
    pub fn in_memory() -> Result<Self> {
        Self::setup(Connection::open_in_memory()?, None)
    }

    fn setup(conn: Connection, dir: Option<PathBuf>) -> Result<Self> {
        conn.busy_timeout(Duration::from_secs(5))?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if version > SCHEMA_VERSION {
            bail!("this memory file was written by a newer ukoo (schema {version}); update ukoo-engine");
        }
        conn.execute_batch(SCHEMA)?;
        let raised: i64 = conn.query_row("SELECT COUNT(*) FROM pragma_table_info('facts') WHERE name = 'raised_at'", [], |r| r.get(0))?;
        if raised == 0 {
            conn.execute_batch("ALTER TABLE facts ADD COLUMN raised_at INTEGER")?;
        }
        conn.pragma_update(None, "user_version", SCHEMA_VERSION)?;
        Ok(Self { conn, dir })
    }

    /// Where what people said is kept as sound, next to the memory file, when it's kept (see `speech`).
    pub fn speech(&self) -> Option<PathBuf> {
        self.dir.as_ref().map(|dir| dir.join("speech"))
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

    /// A setting kept across restarts, such as how fast Pebble speaks.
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

    /// What a person's turn says, and what Pebble last said before it in its conversation, if anything.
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
    pub fn add_turn(&self, conversation: i64, at: i64, speaker: Speaker, text: &str, actions: Option<&str>) -> Result<i64> {
        self.conn.execute(
            "INSERT INTO turns (conversation_id, at, speaker, text, actions) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![conversation, at, speaker.as_str(), text, actions],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    /// Rewrites the conversation's last turn, when it's Pebble's, to what was actually said of it; drops it when
    /// nothing was.
    pub fn cut_last_reply(&self, conversation: i64, said: Option<&str>) -> Result<()> {
        let last: Option<(i64, String)> = self
            .conn
            .query_row(
                "SELECT id, speaker FROM turns WHERE conversation_id = ?1 ORDER BY at DESC, id DESC LIMIT 1",
                params![conversation],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        if let Some((id, speaker)) = last
            && speaker == Speaker::Ukoo.as_str()
        {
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
        let lines: Vec<String> = statement.query_map([], |row| row.get(0))?.filter_map(|text| text.ok()).filter(|text: &String| text.split_whitespace().count() >= 3).take(n).collect();
        Ok(lines.into_iter().rev().collect())
    }

    pub fn turns(&self, conversation: i64) -> Result<Vec<Turn>> {
        self.query_turns(
            "SELECT at, speaker, text, actions FROM turns WHERE conversation_id = ?1 ORDER BY at, id",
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
            "SELECT at, speaker, text, actions FROM turns WHERE conversation_id = ?1 ORDER BY at DESC, id DESC LIMIT ?2",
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
            let speaker: String = row.get(1)?;
            Ok(Turn {
                at: row.get(0)?,
                speaker: if speaker == "ukoo" { Speaker::Ukoo } else { Speaker::Person },
                text: row.get(2)?,
                actions: row.get(3)?,
            })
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

    /// Recall and the system prompt use only the newest of a chain of updates.
    pub fn replace_fact(&self, old: i64, new: i64) -> Result<()> {
        self.conn.execute("UPDATE facts SET replaced_by = ?2 WHERE id = ?1", [old, new])?;
        Ok(())
    }

    /// Facts or preferences nothing has replaced, with their vectors.
    pub fn current_facts(&self, kind: &str) -> Result<Vec<(i64, String, Vec<f32>)>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, text, embedding FROM facts WHERE kind = ?1 AND replaced_by IS NULL AND embedding IS NOT NULL",
        )?;
        let rows = stmt.query_map([kind], |r| Ok((r.get(0)?, r.get(1)?, from_blob(&r.get::<_, Vec<u8>>(2)?))))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Current facts Pebble hasn't brought up since `since`, as (id, text, when learned), newest first.
    pub fn facts_to_raise(&self, since: i64) -> Result<Vec<(i64, String, i64)>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, text, created_at FROM facts
             WHERE kind = 'fact' AND replaced_by IS NULL AND (raised_at IS NULL OR raised_at < ?1)
             ORDER BY created_at DESC, id DESC",
        )?;
        let rows = stmt.query_map([since], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Pebble has just brought a fact up.
    pub fn mark_raised(&self, id: i64, at: i64) -> Result<()> {
        self.conn.execute("UPDATE facts SET raised_at = ?2 WHERE id = ?1", [id, at])?;
        Ok(())
    }

    /// The newest `limit` preferences nothing has replaced, oldest first.
    pub fn preferences(&self, limit: usize) -> Result<Vec<String>> {
        let mut stmt = self.conn.prepare(
            "SELECT text FROM (SELECT id, text FROM facts WHERE kind = 'preference' AND replaced_by IS NULL
                               ORDER BY id DESC LIMIT ?1)
             ORDER BY id",
        )?;
        let rows = stmt.query_map([limit as i64], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Bytes the file's contents take up: what it would shrink to after a VACUUM.
    pub fn used_bytes(&self) -> Result<u64> {
        let pragma = |name: &str| self.conn.query_row(&format!("PRAGMA {name}"), [], |r| r.get::<_, i64>(0));
        Ok(((pragma("page_count")? - pragma("freelist_count")?) * pragma("page_size")?) as u64)
    }

    /// Past `cap`, cuts transcripts down to their summaries, least recently used first, until a tenth of the cap
    /// is free again; returns how many it cut. Conversations still waiting for a summary keep theirs.
    pub fn keep_under(&self, cap: u64) -> Result<usize> {
        if self.used_bytes()? <= cap {
            return Ok(0);
        }
        let mut cut = 0;
        while self.used_bytes()? > cap / 10 * 9 {
            let next: Option<i64> = self
                .conn
                .query_row(
                    "SELECT id FROM conversations WHERE form = 'full' AND ended_at IS NOT NULL AND summary IS NOT NULL
                     ORDER BY COALESCE(last_used_at, ended_at), id LIMIT 1",
                    [],
                    |r| r.get(0),
                )
                .optional()?;
            let Some(id) = next else {
                break;
            };
            self.conn.execute("DELETE FROM turns WHERE conversation_id = ?1", [id])?;
            self.conn.execute("UPDATE conversations SET form = 'summary' WHERE id = ?1", [id])?;
            self.forget_speech(id)?;
            cut += 1;
        }
        self.conn.execute_batch("VACUUM")?;
        Ok(cut)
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
                MemoryId::Conversation(id) => {
                    ("UPDATE conversations SET last_used_at = ?2, use_count = use_count + 1 WHERE id = ?1", id)
                }
                MemoryId::Fact(id) => ("UPDATE facts SET last_used_at = ?2, use_count = use_count + 1 WHERE id = ?1", id),
            };
            self.conn.execute(sql, [id, now])?;
        }
        Ok(())
    }

    /// Newest first, replaced ones included.
    pub fn facts(&self, limit: usize) -> Result<Vec<Fact>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, kind, text, evidence, created_at, replaced_by FROM facts ORDER BY created_at DESC, id DESC LIMIT ?1",
        )?;
        let rows = stmt.query_map([limit as i64], |r| {
            Ok(Fact {
                id: r.get(0)?,
                kind: r.get(1)?,
                text: r.get(2)?,
                evidence: r.get(3)?,
                created_at: r.get(4)?,
                replaced_by: r.get(5)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn fact(&self, id: i64) -> Result<Option<Fact>> {
        Ok(self
            .conn
            .query_row(
                "SELECT id, kind, text, evidence, created_at, replaced_by FROM facts WHERE id = ?1",
                [id],
                |r| {
                    Ok(Fact {
                        id: r.get(0)?,
                        kind: r.get(1)?,
                        text: r.get(2)?,
                        evidence: r.get(3)?,
                        created_at: r.get(4)?,
                        replaced_by: r.get(5)?,
                    })
                },
            )
            .optional()?)
    }

    /// Deletes it for good; a conversation takes its turns and their sound with it. False if there was nothing to
    /// delete.
    pub fn forget(&self, id: MemoryId) -> Result<bool> {
        let deleted = match id {
            MemoryId::Conversation(id) => {
                self.forget_speech(id)?;
                self.conn.execute("DELETE FROM conversations WHERE id = ?1", [id])?
            }
            MemoryId::Fact(id) => self.conn.execute("DELETE FROM facts WHERE id = ?1", [id])?,
        };
        Ok(deleted > 0)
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

fn from_blob(bytes: &[u8]) -> Vec<f32> {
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

    #[test]
    fn opens_a_memory_from_before_raised_at() {
        let path = std::env::temp_dir().join(format!("ukoo-v1-{}.sqlite", std::process::id()));
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(&SCHEMA.replace(",\n    raised_at INTEGER", "")).unwrap();
        conn.pragma_update(None, "user_version", 1).unwrap();
        conn.execute(
            "INSERT INTO facts (kind, text, evidence, created_at) VALUES ('fact', 'Otieno takes milk.', 'takes milk', 5)",
            [],
        )
        .unwrap();
        drop(conn);

        let store = Store::open(&path).unwrap();
        assert_eq!(store.facts_to_raise(0).unwrap(), [(1, "Otieno takes milk.".to_string(), 5)]);
        drop(store);
        let store = Store::open(&path).unwrap();
        store.mark_raised(1, 100).unwrap();
        assert!(store.facts_to_raise(100).unwrap().is_empty());
        assert_eq!(store.facts_to_raise(101).unwrap().len(), 1);
        drop(store);
        for end in ["", "-wal", "-shm"] {
            std::fs::remove_file(format!("{}{end}", path.display())).ok();
        }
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
        let current: Vec<i64> = store.current_facts("fact").unwrap().into_iter().map(|(id, ..)| id).collect();
        assert_eq!(current, [new]);
        assert_eq!(store.preferences(10).unwrap(), ["Keep answers short."]);
        let recalled: Vec<MemoryId> = store.memories(None).unwrap().into_iter().map(|m| m.id).collect();
        assert_eq!(recalled, [MemoryId::Fact(new)]);
    }

    #[test]
    fn the_size_cap_cuts_the_least_used_transcripts_first() {
        let store = Store::in_memory().unwrap();
        let long = "word ".repeat(4_000);
        let ids: Vec<i64> = (0..3)
            .map(|i| {
                let id = store.start_conversation(i * 1_000).unwrap();
                talk(&store, id, i * 1_000, &[&long, &long]);
                store.end_conversation(id).unwrap();
                store.set_summary(id, "A summary.", "a gist", &[1.0]).unwrap();
                id
            })
            .collect();
        // The oldest conversation was recalled lately, so the next oldest goes first.
        store.mark_used(&[MemoryId::Conversation(ids[0])], 5_000).unwrap();
        let before = store.used_bytes().unwrap();
        assert_eq!(store.keep_under(before).unwrap(), 0);

        assert_eq!(store.keep_under(before / 6 * 5).unwrap(), 1);
        let form = |id| store.conversation(id).unwrap().unwrap().form;
        assert_eq!([form(ids[0]), form(ids[1]), form(ids[2])], ["full", "summary", "full"]);
        assert!(store.turns(ids[1]).unwrap().is_empty());
        assert!(store.used_bytes().unwrap() < before / 6 * 5);
        assert_eq!(store.conversation(ids[1]).unwrap().unwrap().summary.as_deref(), Some("A summary."));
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
        assert!(store.forget(MemoryId::Conversation(id)).unwrap());
        assert!(store.turns(id).unwrap().is_empty());
        assert!(!store.forget(MemoryId::Conversation(id)).unwrap());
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
