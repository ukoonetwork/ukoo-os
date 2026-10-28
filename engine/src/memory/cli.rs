use anyhow::{Result, bail};
use jiff::Zoned;

use crate::chat::{clock, speaker_label};
use crate::memory::recall::{self, MOST};
use crate::memory::store::{MemoryId, Store};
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
}

pub async fn run(store: &Store, ollama: &Client, embedder: &str, command: Command) -> Result<()> {
    match command {
        Command::List { limit } => list(store, limit),
        Command::Show { id } => show(store, id),
        Command::Search { question } => search(store, ollama, embedder, &question).await,
        Command::Forget { id } => forget(store, id),
    }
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
