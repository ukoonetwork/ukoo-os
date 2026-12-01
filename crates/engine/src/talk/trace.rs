//! With UKOO_TRACE set, one line of JSON per turn in `evals/sessions/<started>.jsonl` beside the memory: how long each
//! part took, which Mind answered, which memories were recalled (by id, never their text), which skills were chosen and
//! which slips the engine caught and put right (by kind: "unkept_showing", "denied").
//! The memory seals every file it keeps and this one isn't, so it's developer data like the eval results, off unless
//! asked for.

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use jiff::Timestamp;
use serde_json::Value;

pub struct Trace {
    file: Option<(PathBuf, Mutex<File>)>,
}

impl Trace {
    /// A new session's file beside the memory at `db`, when `on`.
    pub fn start(db: &Path, on: bool) -> Trace {
        let open = || -> std::io::Result<(PathBuf, Mutex<File>)> {
            let dir = db.parent().unwrap_or(Path::new(".")).join("evals/sessions");
            fs::create_dir_all(&dir)?;
            let path = dir.join(format!("{}.jsonl", Timestamp::now().as_second()));
            let file = OpenOptions::new().create(true).append(true).open(&path)?;
            Ok((path, Mutex::new(file)))
        };
        Trace { file: on.then(open).and_then(Result::ok) }
    }

    pub fn path(&self) -> Option<&Path> {
        self.file.as_ref().map(|(path, _)| path.as_path())
    }

    /// Adds a turn's line; a trace that can't be written never stops a conversation.
    pub fn turn(&self, line: &Value) {
        if let Some((_, file)) = &self.file {
            writeln!(file.lock().unwrap(), "{line}").ok();
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn writes_a_line_a_turn_only_when_on() {
        let folder = std::env::temp_dir().join(format!("ukoo-trace-{}", std::process::id()));
        let db = folder.join("memory.sqlite");
        assert!(Trace::start(&db, false).path().is_none());
        let trace = Trace::start(&db, true);
        trace.turn(&json!({ "recall_ms": 12, "recalled": ["f1"] }));
        trace.turn(&json!({ "recall_ms": 9, "recalled": [] }));
        let written = fs::read_to_string(trace.path().unwrap()).unwrap();
        assert_eq!(written.lines().collect::<Vec<_>>(), [r#"{"recall_ms":12,"recalled":["f1"]}"#, r#"{"recall_ms":9,"recalled":[]}"#]);
        assert!(trace.path().unwrap().starts_with(folder.join("evals/sessions")));
        fs::remove_dir_all(folder).unwrap();
    }
}
