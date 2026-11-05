use std::path::Path;

use anyhow::{Result, bail};
use jiff::Zoned;

use crate::chat::{self, clock, speaker_label};
use crate::chatty::OWNER_NAME;
use crate::memory::recall::{self, MOST};
use crate::memory::{labels, speech};
use crate::mind::{self, Abilities, Body, Mind};
use crate::memory::store::{MemoryId, Store};
use crate::memory::upkeep;
use crate::memory::when::Asked;
use crate::ollama::Client;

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
    /// Delete a conversation (c12) or a fact (f3) for good
    Forget { id: MemoryId },
    /// The name Pebble calls you by to get your attention; with no name, shows it
    Name { name: Option<String> },
    /// What Pebble keeps in mind about you in every conversation, written from its facts after each summary
    Profile,
    /// Keeping what's said to Pebble as sound, so it can learn your voice later: on, off, or forget to delete it all;
    /// with nothing, how much is kept
    Speech { change: Option<SpeechChange> },
}

#[derive(Clone, clap::ValueEnum)]
pub enum SpeechChange {
    On,
    Off,
    /// Delete all of it
    Forget,
    /// Label what's kept: a bigger Whisper hears it again and the Mind settles differences. It needs the memory and the
    /// Mac's room that Pebble holds, so stop Pebble first
    Label,
}

pub async fn run(store: &Store, ollama: &Client, embedder: &str, db: &Path, command: Command) -> Result<()> {
    match command {
        Command::List { limit } => list(store, limit),
        Command::Show { id } => show(store, id),
        Command::Search { question } => search(store, ollama, embedder, &question).await,
        Command::Forget { id } => forget(store, id),
        Command::Name { name } => call_me(store, name),
        Command::Profile => {
            let lines = upkeep::profile(store)?;
            if lines.is_empty() {
                println!("Nothing yet: it's written from Pebble's facts once a conversation is summarized.");
            }
            lines.iter().for_each(|line| println!("- {line}"));
            Ok(())
        }
        Command::Speech { change } => keep_speech(store, ollama, db, change).await,
    }
}

async fn keep_speech(store: &Store, ollama: &Client, db: &Path, change: Option<SpeechChange>) -> Result<()> {
    match change {
        Some(SpeechChange::On) => {
            speech::switch(store, true)?;
            println!("Pebble can't tell voices apart yet, so anyone talking to it is kept too.");
        }
        Some(SpeechChange::Off) => speech::switch(store, false)?,
        Some(SpeechChange::Forget) => {
            speech::forget_all(store)?;
            println!("Deleted.");
        }
        Some(SpeechChange::Label) => {
            let _held = chat::lock(db)?;
            let mind = Mind::new(ollama, mind::MODEL, Body::Nothing, Abilities::default()).await?;
            println!("Labelling, one turn at a time…");
            let (labelled, changed) = labels::label_kept(store, ollama, &mind, Path::new(chat::MODELS)).await?;
            println!("Labelled {labelled} turns; in {changed} the label differs from what Pebble heard.");
        }
        None => {}
    }
    let (turns, labelled, seconds, bytes) = speech::kept(store)?;
    let state = if speech::is_on(store)? { "on" } else { "off" };
    let place = store.speech().map_or(String::new(), |dir| format!(", in {}", dir.display()));
    println!("Keeping speech: {state}. {turns} turns ({labelled} labelled), {:.1} minutes, {:.1} MB{place}", seconds / 60.0, bytes as f64 / 1e6);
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
        println!("  {:<5} {:<10} {}{replaced}", MemoryId::Fact(f.id).to_string(), f.kind, f.text);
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
            if let Some(by) = f.replaced_by {
                println!("Replaced by f{by}");
            }
        }
    }
    Ok(())
}

async fn search(store: &Store, ollama: &Client, embedder: &str, question: &str) -> Result<()> {
    let now = Zoned::now();
    let recall = recall::recall(store, ollama, embedder, question, &now, None).await?;
    match recall.asked {
        Some(Asked::Days { first, last }) if first == last => println!("Time words: {}", recall::label(first, now.date())),
        Some(Asked::Days { first, last }) => {
            println!("Time words: {} to {}", first.strftime("%a %-d %b"), last.strftime("%a %-d %b"))
        }
        Some(Asked::LastTime) => println!("Time words: the last conversation"),
        None => println!("Time words: none"),
    }
    println!("Searched {} memories in {} ms", recall.scored.len(), recall.took.as_millis());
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
            println!("Pebble will call you {}.", name.trim());
        }
        None => match store.setting(OWNER_NAME)? {
            Some(name) => println!("Pebble calls you {name}."),
            None => println!("Pebble doesn't have a name for you yet."),
        },
    }
    Ok(())
}

fn forget(store: &Store, id: MemoryId) -> Result<()> {
    let turns = match id {
        MemoryId::Conversation(n) => store.conversation(n)?.map_or(0, |c| c.turns),
        MemoryId::Fact(_) => 0,
    };
    if !store.forget(id)? {
        bail!("there's no {id}");
    }
    match id {
        MemoryId::Conversation(_) => println!("Forgot {id} and its {turns} turns."),
        MemoryId::Fact(_) => println!("Forgot {id}."),
    }
    Ok(())
}
