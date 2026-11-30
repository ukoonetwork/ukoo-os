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
mod setup;
mod talk;
#[cfg(windows)]
mod windows;

use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::Result;
use clap::{Parser, Subcommand};

use crate::memory::{recall, vault};
use crate::mind::ollama::Client;
use crate::talk::How;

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
    #[arg(long, global = true, default_value = EMBEDDER)]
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
    /// Talk by voice in the Ukoo app: the face page on a free port, behind a token made at each start
    ///
    /// The first line printed is the page's address. Like `ukoo talk`, it stops when its input closes, so the app that
    /// starts it holds its input open.
    Serve {
        /// The face page's port; any free one when left out
        #[arg(long, default_value_t = 0)]
        port: u16,
        #[command(flatten)]
        args: talk::chat::Args,
    },
    /// See, search or forget what it remembers
    #[command(subcommand)]
    Memory(memory::cli::Command),
    /// Let Fren look through the camera when asked about what's around (on, off), or say which it is
    Sight { change: Option<body::eyes::Change> },
    /// Pick Fren's voice for the next `ukoo talk` and hear it, or list the voices
    Voice { voice: Option<audio::voices::Voice> },
    /// Pick how Fren talks from the next `ukoo talk` or `ukoo chat`: default, or nigerian (on trial); or list them
    Culture {
        #[arg(value_parser = mind::culture::parse)]
        culture: Option<ukoo_core::culture::Culture>,
    },
    /// Which web search lookups ask first (exa or brave), or say which it is and which have keys
    Web { first: Option<body::web::Service> },
    /// The news Fren follows for you and what it read; follow or drop a topic, or read now
    Research {
        #[command(subcommand)]
        change: Option<memory::research::Command>,
    },
    /// The plans and reports Fren keeps, newest first; or one of them (d3) as Markdown
    Docs { doc: Option<String> },
    /// The Library: the documents in it; or add a PDF or Word file, forget one, or see what its readers get off a file
    Library {
        #[command(subcommand)]
        command: Option<memory::library::Command>,
    },
    /// Download and check what Fren needs on this Mac, or say that it's all here
    Setup(setup::Args),
    /// Take Ukoo off this computer: what setup downloaded and the Minds it pulled into Ollama, keeping the memory unless
    /// --everything
    Uninstall(setup::uninstall::Args),
}

/// The model that writes memory's vectors.
pub(crate) const EMBEDDER: &str = "embeddinggemma";

fn main() -> Result<()> {
    let launch = Instant::now();
    let cli = Cli::parse();
    let runtime = tokio::runtime::Runtime::new()?;
    let done = runtime.block_on(run(cli, launch));
    // A second for tasks to stop, not for ever: the thread reading typed lines ends only on Enter, so an error hid and ukoo hung.
    runtime.shutdown_timeout(Duration::from_secs(1));
    done
}

async fn run(cli: Cli, launch: Instant) -> Result<()> {
    let db = cli.db;
    let ollama = Client::new(&cli.ollama)?;
    // Windows has no Ollama app keeping the Mind's server running, so Fren starts the one setup installed.
    #[cfg(windows)]
    if !matches!(cli.command, Command::Setup(_) | Command::Uninstall(_)) {
        setup::serve_ollama(&ollama).await?;
    }
    // Memory commands open it themselves: forgetting everything has to work on a memory that can't be opened.
    if let Command::Memory(command) = cli.command {
        return memory::cli::run(&ollama, &cli.embedder, &db, command).await;
    }
    // The Library's commands open the memory themselves, and trying its readers on a file opens none.
    if let Command::Library { command } = cli.command {
        return memory::library::command(&ollama, &cli.embedder, &db, command.unwrap_or(memory::library::Command::List)).await;
    }
    // Setup needs no memory: it runs before there is one.
    if let Command::Setup(args) = cli.command {
        return setup::run(&ollama, args).await;
    }
    // Uninstall opens no memory: it deletes it, or leaves it as it is.
    if let Command::Uninstall(args) = cli.command {
        return setup::uninstall::run(&ollama, &db, args).await;
    }
    let store = vault::open(&db)?;
    if matches!(cli.command, Command::Chat(_) | Command::Talk(_) | Command::Serve { .. }) {
        let unsearchable = recall::ready(&store, &ollama, &cli.embedder).await?;
        if unsearchable > 0 {
            eprintln!(
                "{unsearchable} memories can't be searched: their vectors don't fit their words as they're cut now. `ukoo memory reembed` writes them again."
            );
        }
    }
    match cli.command {
        Command::Chat(args) => talk::chat::run(&store, &ollama, &cli.embedder, &db, args, How::Chat, launch).await,
        Command::Talk(args) => talk::chat::run(&store, &ollama, &cli.embedder, &db, args, How::Talk, launch).await,
        Command::Serve { port, args } => talk::chat::run(&store, &ollama, &cli.embedder, &db, args, How::Serve { port }, launch).await,
        Command::Memory(_) | Command::Library { .. } | Command::Setup(_) | Command::Uninstall(_) => {
            unreachable!("memory, library, setup and uninstall returned above")
        }
        Command::Sight { change } => body::eyes::command(&store, &ollama, change).await,
        Command::Voice { voice } => audio::voices::command(&store, voice).await,
        Command::Culture { culture } => mind::culture::command(&store, culture),
        Command::Web { first } => body::web::command(&store, first),
        Command::Research { change } => memory::research::command(&store, &ollama, change).await,
        Command::Docs { doc } => memory::docs::command(&store, doc),
    }
}

/// Where Ukoo OS lives on this computer: the program, its libraries, models, training tools and memory (INSTALL.md).
#[cfg(not(windows))]
pub(crate) fn ukoo_folder() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default().join(".ukoo")
}

/// On Windows, the person's own AppData, which only they and the system can read.
#[cfg(windows)]
pub(crate) fn ukoo_folder() -> PathBuf {
    std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_default().join("Ukoo")
}

/// Named after no one, so neither an update of Ukoo OS nor a new name moves what it remembers (RELEASES.md).
pub(crate) fn memory_folder() -> PathBuf {
    ukoo_folder().join("memory")
}

/// The voice models `ukoo setup` downloads; a link to `ukoo-os/models` on a computer that builds Ukoo OS.
pub(crate) fn models_folder() -> PathBuf {
    ukoo_folder().join("models")
}

/// The keyword detector's training tools and Kokoro's examples; a link to `ukoo-os/learn` where Ukoo OS is built.
pub(crate) fn learn_folder() -> PathBuf {
    ukoo_folder().join("learn")
}

pub(crate) fn default_db() -> PathBuf {
    memory_folder().join("memory.sqlite")
}
