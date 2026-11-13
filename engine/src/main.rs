mod audio;
mod body;
#[cfg(test)]
mod evals;
#[cfg(test)]
mod friends;
#[cfg(test)]
mod latency;
mod memory;
mod mind;
#[cfg(test)]
mod record;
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
    /// Talk by voice: Fren speaks its replies, and the face page shows the conversation
    Talk(talk::chat::Args),
    /// See, search or forget what it remembers
    #[command(subcommand)]
    Memory(memory::cli::Command),
    /// Let Fren look through the camera when asked about what's around (on, off), or say which it is
    Sight { change: Option<body::eyes::Change> },
    /// Pick Fren's voice for the next `ukoo talk` and hear it, or list the voices
    Voice { voice: Option<audio::voices::Voice> },
    /// The news Fren follows for you and what it read; follow or drop a topic, or read now
    Research {
        #[command(subcommand)]
        change: Option<memory::research::Command>,
    },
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
            eprintln!(
                "{unsearchable} memories can't be searched: their vectors don't fit their words as they're cut now. `ukoo memory reembed` writes them again."
            );
        }
    }
    match cli.command {
        Command::Chat(args) => talk::chat::run(&store, &ollama, &cli.embedder, &db, args, false).await,
        Command::Talk(args) => talk::chat::run(&store, &ollama, &cli.embedder, &db, args, true).await,
        Command::Memory(_) => unreachable!("memory commands returned above"),
        Command::Sight { change } => body::eyes::command(&store, &ollama, change).await,
        Command::Voice { voice } => audio::voices::command(&store, voice).await,
        Command::Research { change } => memory::research::command(&store, &ollama, change).await,
    }
}

/// Named after no one, so neither an update of Ukoo OS nor a new name moves what it remembers (RELEASES.md).
pub(crate) fn memory_folder() -> PathBuf {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    home.join(".ukoo").join("memory")
}

pub(crate) fn default_db() -> PathBuf {
    memory_folder().join("memory.sqlite")
}
