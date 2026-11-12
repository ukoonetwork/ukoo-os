mod audio;
mod body;
#[cfg(test)]
mod evals;
#[cfg(test)]
mod latency;
mod memory;
mod mind;
mod protocol;
mod talk;

use std::path::PathBuf;

use anyhow::Result;
use clap::{Parser, Subcommand};

use crate::memory::{recall, vault};
use crate::mind::ollama::Client;

/// Ukoo OS, the robot brain.
#[derive(Parser)]
#[command(name = "ukoo", version)]
struct Cli {
    /// Memory file
    #[arg(long, global = true, default_value_os_t = default_db())]
    db: PathBuf,

    /// Where Ollama listens
    #[arg(long, global = true, default_value = "http://localhost:11434")]
    ollama: String,

    /// Embedding model for memory search
    #[arg(long, global = true, default_value = "embeddinggemma")]
    embedder: String,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Talk by typing, here or on the face page
    Chat(talk::chat::Args),
    /// Talk by voice: Pebble speaks its replies, and the face page shows the conversation
    Talk(talk::chat::Args),
    /// See, search or forget what it remembers
    #[command(subcommand)]
    Memory(memory::cli::Command),
    /// Let Pebble look through the camera when asked about what's around (on, off), or say which it is
    Sight { change: Option<body::eyes::Change> },
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    let db = cli.db;
    let ollama = Client::new(&cli.ollama)?;
    // Memory commands open it themselves: forgetting everything has to work on a memory that can't be opened.
    if let Command::Memory(command) = cli.command {
        return memory::cli::run(&ollama, &cli.embedder, &db, command).await;
    }
    let store = vault::open(&db)?;
    if matches!(cli.command, Command::Chat(_) | Command::Talk(_)) {
        let unsearchable = recall::ready(&store, &ollama, &cli.embedder).await?;
        if unsearchable > 0 {
            eprintln!("{unsearchable} memories can't be searched: their vectors don't fit their words as they're cut now. `ukoo memory reembed` writes them again.");
        }
    }
    match cli.command {
        Command::Chat(args) => talk::chat::run(&store, &ollama, &cli.embedder, &db, args, false).await,
        Command::Talk(args) => talk::chat::run(&store, &ollama, &cli.embedder, &db, args, true).await,
        Command::Memory(_) => unreachable!("memory commands returned above"),
        Command::Sight { change } => body::eyes::command(&store, &ollama, change).await,
    }
}

/// Named after the robot rather than the release, so an update of Ukoo OS keeps what it remembers.
pub(crate) fn default_db() -> PathBuf {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    home.join(".ukoo").join(mind::NAME.to_lowercase()).join("memory.sqlite")
}
