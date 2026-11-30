#[cfg(not(windows))]
use std::ffi::CString;
use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::str::FromStr;

use anyhow::{Context, Result, anyhow, bail, ensure};
use jiff::Zoned;
use ukoo_core::keeping::Keep;
use ukoo_core::{contract, keeping};
use zeroize::Zeroizing;

use crate::memory::aloud;
use crate::memory::recall::{self, MOST, Request};
use crate::memory::speech;
use crate::memory::store::{MemoryId, Store};
use crate::memory::transfer::{self, Summary};
use crate::memory::upkeep;
use crate::memory::vault::{self, Keychain, Keys};
use crate::memory::when::Asked;
use crate::mind::ollama::Client;
use crate::talk::chat;
use crate::talk::chatty::OWNER_NAME;
use crate::talk::screen::{clock, speaker_label};

#[derive(clap::Subcommand)]
pub enum Command {
    /// Conversations and facts, newest first
    List {
        /// How many of each to show
        #[arg(long, default_value_t = 20)]
        limit: usize,
    },
    /// One conversation in full (c12), or one fact (f3)
    Show { id: MemoryId },
    /// What recall would bring back for a question, with the scores
    Search { question: String },
    /// Delete a conversation (c12) with the facts and plans from it, a fact (f3) with the versions it replaced, a plan
    /// (p3), a document (d1), or everything, for good
    Forget {
        what: Forgettable,
        /// Forget everything without asking first
        #[arg(long)]
        yes: bool,
    },
    /// What Fren holds you to: the plans it caught or was asked for, the latest first, and where each stands
    Plans {
        /// How many to show
        #[arg(long, default_value_t = 20)]
        limit: usize,
    },
    /// Write every memory's vectors again with the embedder (`--embedder`), after changing it. Stop Fren first
    Reembed,
    /// The name Fren calls you by to get your attention; with no name, shows it
    Name { name: Option<String> },
    /// What Fren keeps in mind about you in every conversation, written from its facts after each summary
    Profile,
    /// Keeping what's said to Fren as sound, so it can learn your voice later: on, off, month or my-voice for what
    /// stays after a month, forget to delete it all, or copy it unsealed into a folder; with nothing, how much is kept
    Speech {
        change: Option<SpeechChange>,
        /// The new folder `copy` writes to
        folder: Option<PathBuf>,
    },
    /// Write the whole memory to one file, by default fren-<date>.ukoo here, locked with a passphrase, read from the input
    /// when that isn't a terminal. Stop Fren first
    Export {
        file: Option<PathBuf>,
        /// Without a passphrase: anyone with the file can read everything in it
        #[arg(long)]
        plain: bool,
    },
    /// Fill an empty memory, on a new Mac or after `forget everything`, from an export. Stop Fren first
    Import { file: PathBuf },
}

#[derive(Clone, clap::ValueEnum)]
pub enum SpeechChange {
    On,
    Off,
    /// A conversation's sound goes a month after it started
    Month,
    /// After a month only your own lines stay, to learn your voice from; everyone else's go
    MyVoice,
    /// Delete all of it
    Forget,
    /// Write it unsealed into a new folder, each turn's words beside it, for training tools; delete
    /// that folder after
    Copy,
}

/// What `forget` deletes: one memory, one plan, or everything.
#[derive(Clone, Copy)]
pub enum Forgettable {
    One(MemoryId),
    Plan(i64),
    Doc(i64),
    Everything,
}

impl FromStr for Forgettable {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> Result<Self> {
        if s.eq_ignore_ascii_case("everything") {
            return Ok(Forgettable::Everything);
        }
        if let Some(Ok(plan)) = s.strip_prefix(['p', 'P']).map(str::parse) {
            return Ok(Forgettable::Plan(plan));
        }
        if let Some(Ok(doc)) = s.strip_prefix(['d', 'D']).map(str::parse) {
            return Ok(Forgettable::Doc(doc));
        }
        s.parse().map(Forgettable::One).map_err(|_| anyhow!("expected an id like c12, f3, p2 or d1, or everything, not {s}"))
    }
}

/// Each command opens the memory itself: forgetting everything has to work on one that can't be opened.
pub async fn run(ollama: &Client, embedder: &str, db: &Path, command: Command) -> Result<()> {
    let open = || vault::open(db);
    match command {
        Command::List { limit } => list(&open()?, limit),
        Command::Show { id } => show(&open()?, id),
        Command::Search { question } => search(&open()?, ollama, embedder, &question).await,
        Command::Forget { what: Forgettable::One(id), .. } => forget(&open()?, id),
        Command::Forget { what: Forgettable::Plan(id), .. } => {
            ensure!(open()?.forget_plan(id)?, "there's no p{id}");
            println!("Forgot p{id}.");
            Ok(())
        }
        Command::Forget { what: Forgettable::Doc(id), .. } => {
            ensure!(open()?.forget_doc(id)?, "there's no d{id}");
            println!("Forgot d{id}.");
            Ok(())
        }
        Command::Plans { limit } => plans(&open()?, limit),
        Command::Forget { what: Forgettable::Everything, yes } => forget_everything(db, yes),
        Command::Reembed => reembed(&open()?, ollama, embedder, db).await,
        Command::Name { name } => call_me(&open()?, name),
        Command::Profile => {
            let lines = upkeep::profile(&open()?)?;
            if lines.is_empty() {
                println!("Nothing yet: it's written from Fren's facts once a conversation is summarized.");
            }
            lines.iter().for_each(|line| println!("- {line}"));
            Ok(())
        }
        Command::Speech { change, folder } => keep_speech(&open()?, change, folder),
        Command::Export { file, plain } => export(db, file, plain),
        Command::Import { file } => import(db, &file),
    }
}

fn keep_speech(store: &Store, change: Option<SpeechChange>, folder: Option<PathBuf>) -> Result<()> {
    ensure!(folder.is_none() || matches!(change, Some(SpeechChange::Copy)), "only `copy` takes a folder");
    match change {
        Some(SpeechChange::On) => {
            speech::switch(store, true)?;
            println!("Anyone talking to Fren is kept too; `month` or `my-voice` picks what stays after {} days.", keeping::KEEP_DAYS);
        }
        Some(SpeechChange::Off) => speech::switch(store, false)?,
        Some(SpeechChange::Month) => speech::keep_for(store, Keep::Month)?,
        Some(SpeechChange::MyVoice) => speech::keep_for(store, Keep::MyVoice)?,
        Some(SpeechChange::Forget) => {
            speech::forget_all(store)?;
            println!("Deleted.");
        }
        Some(SpeechChange::Copy) => {
            let folder = folder.context("copy needs a folder: `ukoo memory speech copy <folder>`")?;
            let turns = speech::copy(store, &folder)?;
            println!("Wrote {turns} turns, each with its words, unsealed, to {}. Delete it once training is done.", folder.display());
            return Ok(());
        }
        None => {}
    }
    let (turns, labelled, seconds, bytes) = speech::kept(store)?;
    let state = if speech::is_on(store)? { "on" } else { "off" };
    let place = store.speech().map_or(String::new(), |dir| format!(", in {}", dir.display()));
    let after = match speech::keeps(store)? {
        Keep::Month => "it goes, unless Fren learns your voice from it",
        Keep::MyVoice => "your own lines stay and everyone else's go, once Fren knows your voice",
    };
    println!("After {} days: {after}.", keeping::KEEP_DAYS);
    println!(
        "Keeping speech: {state}. {turns} turns ({labelled} labelled), {:.1} minutes, {:.1} MB{place}",
        seconds / 60.0,
        bytes as f64 / 1e6
    );
    Ok(())
}

fn list(store: &Store, limit: usize) -> Result<()> {
    let (conversations, facts) = store.counts()?;
    println!("Conversations ({conversations})");
    for c in store.conversations(limit)? {
        let what = match (&c.gist, c.ended_at) {
            (Some(gist), _) if gist.is_empty() => "(nothing worth keeping)".to_string(),
            (Some(gist), _) => gist.clone(),
            (None, None) => "(still going)".to_string(),
            (None, Some(_)) => "(not summarized yet)".to_string(),
        };
        let span = format!("{}–{}", clock(c.started_at), clock(c.last_turn_at).rsplit(' ').next().unwrap_or(""));
        println!("  {:<5} {span:<24} {:>3} turns  {what}", MemoryId::Conversation(c.id).to_string(), c.turns);
    }
    println!("Facts ({facts})");
    for f in store.facts(limit)? {
        let replaced = f.replaced_by.map_or(String::new(), |by| format!(" (replaced by f{by})"));
        let ends = f.ends_at.map_or(String::new(), |end| format!(" (for the day, until {})", clock(end)));
        println!("  {:<5} {:<10} {}{ends}{replaced}", MemoryId::Fact(f.id).to_string(), f.kind, f.text);
    }
    Ok(())
}

fn plans(store: &Store, limit: usize) -> Result<()> {
    let plans = store.plans(limit)?;
    if plans.is_empty() {
        println!("None yet. \"Remind me to … at 6\", or \"I'll … at 6\" said to Fren, makes one.");
    }
    for plan in plans {
        let when = format!("{}{}", if plan.deadline { "by " } else { "" }, clock(plan.due_at));
        let how = if plan.asked { "asked" } else { "in passing" };
        println!("  p{:<4} {when:<20} {:<8} {how:<10} {}", plan.id, plan.state, plan.said);
    }
    Ok(())
}

fn show(store: &Store, id: MemoryId) -> Result<()> {
    match id {
        MemoryId::Conversation(n) => {
            let Some(c) = store.conversation(n)? else {
                bail!("there's no {id}");
            };
            let state = if c.ended_at.is_some() { "finished" } else { "still going" };
            let used = c.last_used_at.map_or("never recalled".to_string(), |at| {
                format!("recalled {} time{}, last at {}", c.use_count, if c.use_count == 1 { "" } else { "s" }, clock(at))
            });
            println!("{id} · {} · {} turns · {state} · kept {} · {used}", clock(c.started_at), c.turns, c.form);
            if let Some(gist) = &c.gist {
                println!("Gist: {gist}");
            }
            if let Some(summary) = &c.summary {
                println!("Summary: {summary}");
            }
            println!();
            for turn in store.turns(n)? {
                let who = speaker_label(turn.speaker);
                let skills = turn.actions.map_or(String::new(), |a| format!("  {a}"));
                println!("{} {who} › {}{skills}", clock(turn.at), turn.text);
            }
        }
        MemoryId::Fact(n) => {
            let Some(f) = store.fact(n)? else {
                bail!("there's no {id}");
            };
            println!("{id} · {} · learned {}", f.kind, clock(f.created_at));
            println!("{}", f.text);
            println!("Evidence: \"{}\"", f.evidence);
            if let Some(end) = f.ends_at {
                println!("For the day, until {}", clock(end));
            }
            if let Some(by) = f.replaced_by {
                println!("Replaced by f{by}");
            }
        }
    }
    Ok(())
}

async fn search(store: &Store, ollama: &Client, embedder: &str, question: &str) -> Result<()> {
    let now = Zoned::now();
    let recall = recall::recall(store, ollama, embedder, &Request::new(question), &now).await?;
    match recall.asked {
        Some(Asked::Days { first, last }) if first == last => println!("Time words: {}", recall::label(first, now.date())),
        Some(Asked::Days { first, last }) => {
            println!("Time words: {} to {}", first.strftime("%a %-d %b"), last.strftime("%a %-d %b"))
        }
        Some(Asked::LastTime) => println!("Time words: the last conversation"),
        None => println!("Time words: none"),
    }
    println!("Searched {} memories in {} ms", recall.scored.len(), recall.took.as_millis());
    if recall.unsearchable > 0 {
        println!("{} more can't be searched until `ukoo memory reembed` writes their vectors again.", recall.unsearchable);
    }
    println!();
    println!("  score  match  {:<7}  {:<5}  memory", "time", "id");
    for s in recall.scored.iter().take(10) {
        let mark = if s.picked { "→" } else { " " };
        let time = if s.in_time { "lifted" } else { "" };
        println!("{mark} {:.3}  {:.3}  {time:<7}  {:<5}  {}", s.score, s.similarity, s.id.to_string(), s.shown);
    }
    println!();
    if recall.lines.is_empty() {
        println!("Recalled: nothing");
    } else {
        println!("Recalled ({} of at most {MOST}): {}", recall.lines.len(), recall.lines.join(" | "));
    }
    Ok(())
}

fn call_me(store: &Store, name: Option<String>) -> Result<()> {
    match name {
        Some(name) => {
            store.set_setting(OWNER_NAME, name.trim())?;
            println!("Fren will call you {}.", name.trim());
        }
        None => match store.setting(OWNER_NAME)? {
            Some(name) => println!("Fren calls you {name}."),
            None => println!("Fren doesn't have a name for you yet."),
        },
    }
    Ok(())
}

fn forget(store: &Store, id: MemoryId) -> Result<()> {
    let (turns, learned_in, reading) = match id {
        MemoryId::Conversation(n) => (store.conversation(n)?.map_or(0, |c| c.turns), None, aloud::saved(store)?.is_some()),
        MemoryId::Fact(n) => (0, store.fact(n)?.and_then(|f| f.conversation), false),
    };
    let profiled = store.setting(upkeep::PROFILE)?.is_some();
    let Some(facts) = store.forget(id)? else {
        bail!("there's no {id}");
    };
    println!("{}", forgot(id, turns, facts));
    if profiled && store.setting(upkeep::PROFILE)?.is_none() {
        println!("What Fren keeps in mind about you went too; it's written again from what's left when Fren next starts.");
    }
    if reading {
        println!("The reading Fren had paused went too: any forgotten conversation takes it.");
    }
    if let Some(c) = learned_in
        && store.conversation(c)?.is_some()
    {
        println!("It was learned in c{c}, whose transcript still holds the words: `ukoo memory forget c{c}` forgets those too.");
    }
    Ok(())
}

/// What a forget took, from its conversation's `turns` and the `facts` that went: "Forgot c12, its 14 turns and the 2 facts
/// learned from it."
pub(crate) fn forgot(id: MemoryId, turns: i64, facts: usize) -> String {
    match (id, facts) {
        (MemoryId::Conversation(_), 0) => format!("Forgot {id} and its {turns} turns."),
        (MemoryId::Conversation(_), 1) => format!("Forgot {id}, its {turns} turns and the fact learned from it."),
        (MemoryId::Conversation(_), n) => format!("Forgot {id}, its {turns} turns and the {n} facts learned from it."),
        (MemoryId::Fact(_), 0 | 1) => format!("Forgot {id}."),
        (MemoryId::Fact(_), 2) => format!("Forgot {id} and the older version it replaced."),
        (MemoryId::Fact(_), n) => format!("Forgot {id} and the {} older versions it replaced.", n - 1),
    }
}

async fn reembed(store: &Store, ollama: &Client, embedder: &str, db: &Path) -> Result<()> {
    let _held = chat::lock(db)?;
    ollama.capabilities(embedder).await?;
    println!("Writing every memory's vectors again with {embedder}…");
    let written = upkeep::reembed(store, ollama, embedder).await?;
    println!("Wrote the vectors of {written} memories; {embedder} is this memory's embedder now.");
    Ok(())
}

/// Unless `yes`, says what goes and asks first: Settings' Forget everything has asked already.
fn forget_everything(db: &Path, yes: bool) -> Result<()> {
    let Some(folder) = db.parent().filter(|folder| folder.exists()) else {
        println!("There's no memory at {}.", db.display());
        return Ok(());
    };
    let _held = chat::lock(db)?;
    let own = db == crate::default_db();
    if !yes {
        println!("This deletes, for good:");
        for line in everything(db, folder, own) {
            println!("  - {line}");
        }
        println!("Export it first (`ukoo memory export`) if you might want it back.");
        let name = contract::NAME.to_lowercase();
        if !confirmed(&format!("Type {name} to forget everything: "), &name)? {
            println!("Nothing was forgotten.");
            return Ok(());
        }
    }
    let keychain = Keychain::new();
    vault::forget_everything(db, own.then_some(&keychain as &dyn Keys))?;
    println!("Forgot everything.");
    if !own {
        println!("The key stays in the keychain: it belongs to {}'s own memory, and this one was named with --db.", contract::NAME);
    }
    if folder.join("evals").exists() {
        println!("evals/ is developer data, and stays.");
    }
    Ok(())
}

/// What forgetting everything deletes, to show before asking.
pub(crate) fn everything(db: &Path, folder: &Path, own: bool) -> Vec<String> {
    let mut lines = Vec::new();
    match db.exists().then(|| Store::open(db)) {
        Some(Ok(store)) => {
            let (conversations, facts) = store.counts().unwrap_or_default();
            lines.push(format!("{} and {}, with the profile and settings", counted(conversations, "conversation"), counted(facts, "fact")));
            if let Ok((turns, _, seconds, _)) = speech::kept(&store)
                && turns > 0
            {
                lines.push(format!("{:.1} minutes of kept speech, in {}", seconds / 60.0, counted(turns as i64, "turn")));
            }
        }
        Some(Err(_)) => lines.push("the memory file, which can't be opened".to_string()),
        None => {}
    }
    let keywords = transfer::keyword_files(folder).map_or(0, |files| files.len());
    if keywords > 0 {
        lines.push(format!("the keyword recordings and the detector trained on them ({})", counted(keywords as i64, "file")));
    }
    if own {
        lines.push("the key in the keychain, which leaves any copy of the memory unreadable".to_string());
    }
    lines
}

fn export(db: &Path, file: Option<PathBuf>, plain: bool) -> Result<()> {
    let store = vault::open(db)?;
    let _held = chat::lock(db)?;
    let to = file.unwrap_or_else(|| PathBuf::from(format!("{}-{}.ukoo", contract::NAME.to_lowercase(), Zoned::now().strftime("%Y-%m-%d"))));
    let passphrase = if plain {
        println!("No passphrase: anyone with {} can read everything in it.", to.display());
        None
    } else {
        Some(new_passphrase()?)
    };
    let summary = transfer::export(&store, &to, passphrase.as_ref().map(|p| p.as_str()))?;
    println!("Exported {} to {}.", described(&summary), to.display());
    if passphrase.is_some() {
        println!("Keep the passphrase: without it the file can't be opened.");
    }
    Ok(())
}

fn import(db: &Path, file: &Path) -> Result<()> {
    // On a new Mac this makes the key, and the empty memory the export fills.
    drop(vault::open(db)?);
    let _held = chat::lock(db)?;
    let passphrase = if transfer::is_plain(file)? { None } else { Some(passphrase("Passphrase for the export: ")?) };
    let summary = transfer::import(db, file, passphrase.as_ref().map(|p| p.as_str()), vault::stored_key(db)?.as_ref())?;
    println!("Imported {} from {}.", described(&summary), file.display());
    Ok(())
}

fn described(summary: &Summary) -> String {
    let Summary { conversations, facts, speech, keyword_files } = *summary;
    let speech = format!("{} of kept speech", counted(speech as i64, "turn"));
    let parts = [counted(conversations, "conversation"), counted(facts, "fact"), speech, counted(keyword_files as i64, "keyword file")];
    format!("{}, {}, {} and {}", parts[0], parts[1], parts[2], parts[3])
}

/// "1 fact", "2 facts".
fn counted(n: i64, thing: &str) -> String {
    format!("{n} {thing}{}", if n == 1 { "" } else { "s" })
}

/// Asks for `word` to be typed, before something that can't be undone.
pub(crate) fn confirmed(prompt: &str, word: &str) -> Result<bool> {
    print!("{prompt}");
    std::io::stdout().flush()?;
    let mut answer = String::new();
    std::io::stdin().read_line(&mut answer)?;
    Ok(answer.trim().eq_ignore_ascii_case(word))
}

#[cfg(not(windows))]
// From macOS's <readpassphrase.h>, which the libc crate doesn't have. On Linux, libbsd has it with the same flags.
const RPP_ECHO_OFF: libc::c_int = 0x00;
#[cfg(not(windows))]
const RPP_STDIN: libc::c_int = 0x20;

#[cfg(not(windows))]
#[cfg_attr(target_os = "linux", link(name = "bsd"))]
unsafe extern "C" {
    fn readpassphrase(prompt: *const libc::c_char, buffer: *mut libc::c_char, size: libc::size_t, flags: libc::c_int) -> *mut libc::c_char;
}

/// Reads a passphrase without showing it as it's typed, or from the input when that isn't a terminal.
#[cfg(windows)]
fn passphrase(prompt: &str) -> Result<Zeroizing<String>> {
    print!("{prompt}");
    std::io::stdout().flush()?;
    let mut line = Zeroizing::new(String::new());
    {
        let _hidden = crate::windows::EchoOff::new();
        std::io::stdin().read_line(&mut line)?;
    }
    println!();
    ensure!(!line.is_empty(), "no passphrase was given");
    Ok(Zeroizing::new(line.trim_end_matches(['\r', '\n']).to_string()))
}

/// Reads a passphrase without showing it as it's typed, or from the input when that isn't a terminal.
#[cfg(not(windows))]
fn passphrase(prompt: &str) -> Result<Zeroizing<String>> {
    let prompt = CString::new(prompt)?;
    let mut buffer = Zeroizing::new(vec![0u8; 1024]);
    let flags = if std::io::stdin().is_terminal() { RPP_ECHO_OFF } else { RPP_STDIN };
    // SAFETY: the prompt ends in NUL, and readpassphrase writes at most `buffer.len()` bytes, its NUL included.
    let read = unsafe { readpassphrase(prompt.as_ptr(), buffer.as_mut_ptr().cast(), buffer.len(), flags) };
    ensure!(!read.is_null(), "no passphrase was given");
    let length = buffer.iter().position(|&byte| byte == 0).unwrap_or(buffer.len());
    Ok(Zeroizing::new(String::from_utf8(buffer[..length].to_vec()).context("the passphrase isn't text")?))
}

/// A new passphrase, typed twice; read once from the input when that isn't a terminal, as the Ukoo app sends it.
fn new_passphrase() -> Result<Zeroizing<String>> {
    let first = passphrase("Passphrase for the export, at least 12 characters (four random words are better): ")?;
    ensure!(first.chars().count() >= 12, "a passphrase needs at least 12 characters; four random words are better");
    if !std::io::stdin().is_terminal() {
        return Ok(first);
    }
    let again = passphrase("The passphrase again: ")?;
    ensure!(*first == *again, "the two passphrases weren't the same; nothing was exported");
    Ok(first)
}
