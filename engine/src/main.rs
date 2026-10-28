mod chat;
mod ears;
mod memory;
mod mind;
mod mouth;
mod ollama;
mod page;
mod rover;
mod skills;

use std::path::PathBuf;

use anyhow::Result;
use clap::{Parser, Subcommand};

use crate::memory::store::Store;
use crate::ollama::Client;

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
    Chat(chat::Args),
    /// Talk by voice: Pebble speaks its replies, and the face page shows the conversation
    Talk(chat::Args),
    /// See, search or forget what it remembers
    #[command(subcommand)]
    Memory(memory::cli::Command),
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    let db = cli.db;
    let store = Store::open(&db)?;
    let ollama = Client::new(&cli.ollama)?;
    match cli.command {
        Command::Chat(args) => chat::run(&store, &ollama, &cli.embedder, &db, args, false).await,
        Command::Talk(args) => chat::run(&store, &ollama, &cli.embedder, &db, args, true).await,
        Command::Memory(command) => memory::cli::run(&store, &ollama, &cli.embedder, command).await,
    }
}

/// Named after the robot rather than the release, so an update of Ukoo OS keeps what it remembers.
fn default_db() -> PathBuf {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    home.join(".ukoo").join(mind::NAME.to_lowercase()).join("memory.sqlite")
}
