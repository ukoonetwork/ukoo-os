# Ukoo OS

A voice assistant that runs on your own computer. Say "Hey Fren" and talk: Fren hears you, thinks and answers on the computer itself, and remembers what you tell it in an encrypted memory there. It goes online only to look something up, to download its models, or, as the app from the releases page, to look for a newer version of itself.

**Status:** early, and used by very few people so far. It runs on Macs with Apple silicon; a Windows build is in progress. It's for adults. Fren is an AI, not a person, and not a crisis service: if you or someone else is in danger, call your local emergency number.

## What Fren does

- **Talks by voice**, a robot's, a woman's or a man's, with its questions going up at the end, or by typing on its face page, and keeps a conversation going the way a friend would.
- **Remembers** what you tell it, and who's talking when others join in.
- **Keeps reminders and plans**, and writes short reports.
- **Looks things up**: Wikipedia, or with a key of your own, Exa's or Brave's web search and their news, which research mode needs to follow topics.
- **Reads documents** (PDF and Word) aloud in its Library, teaches them part by part and quizzes you on them.
- **Sees**, when you switch the camera on in Settings: a photo when the talk needs one, shown to you, never kept.

## What stays on your computer

- The memory is one encrypted file (SQLCipher), its key in the system keychain. `ukoo memory` exports, imports and forgets it.
- The sound of what's said is kept only if you switch that on, and then it's everyone's in the room. It goes after 30 days, except the talks Fren learns your voice from, which stay until you delete them.
- What Fren remembers about you answers only your voice or your typing. Anyone else in the room gets the general Fren, and nothing they say is kept as yours; Settings can turn this off.
- What leaves it: the words of a lookup, to the service that answers it; map tiles from OpenStreetMap; the downloads `ukoo setup` lists before fetching them; and, in the app from the releases page, a daily look there for a newer version, which goes in when you restart it. Fren looks things up only when asked, unless you switch on looking things up without asking in Settings. Fren puts up a map or a picture only when you ask to see one. There's no telemetry.

## Looking things up

Without a key, a lookup reads the opening of Wikipedia's best page. With a key for [Exa](https://exa.ai) or [Brave Search](https://brave.com/search/api/), lookups read the web, what's new reads the last week's news, and research mode can follow topics. Put the key in the Mac's keychain, with `-a brave` for Brave's:

```bash
security add-generic-password -s "Ukoo OS web search" -a web -w
```

On Windows it goes in the Credential Manager as a generic credential named `Ukoo OS web search:web` (or `:brave`). `ukoo web` says which keys it finds and which search goes first.

## What it needs

- A Mac with Apple silicon, macOS 14 or later (the Ukoo app needs 15), and 16 GB of memory.
- About 8 GB of disk for the models.
- Rust from [rustup](https://rustup.rs): `rust-toolchain.toml` pins the version, and rustup installs it on the first build.

## Build and run

```bash
git clone https://github.com/ukoonetwork/ukoo-os.git
cd ukoo-os
cargo xtask fetch
cargo build --release
./target/release/ukoo setup
./target/release/ukoo talk
```

- `cargo xtask fetch` gets sherpa-onnx's libraries, which the engine links, and checks their fingerprint. On Linux it prints the `SHERPA_ONNX_LIB_DIR` line to export.
- `ukoo setup` lists every download it needs, with its size, source and licence, asks once, then fetches and checks each one: the voice and hearing models, llama.cpp's server, the Mind and memory search. The Ukoo app runs the same setup in its window, where it also takes your name, a voice and a check of the microphone while the downloads come. Each model runs in a `llama-server` of its own, which Fren starts when it's first needed, on this computer's own address behind a key made at each start, and stops to free its memory.
- `ukoo talk` starts Fren and opens its face page. With an empty memory, Fren starts by getting to know you.
- `cargo install --path crates/engine` puts `ukoo` on your PATH; `cargo xtask pack` makes the Ukoo app and its DMG on a Mac (it needs the Tauri CLI); `cargo xtask release <tag>` drafts a release on [the releases page](https://github.com/ukoonetwork/ukoo-os/releases), which the app from there updates from.

### More than one Ukoo on a Mac

Ukoo keeps everything, its memory too, in `~/.ukoo`. `--home <folder>` gives a Ukoo a folder of its own, `<folder>/.ukoo`, so it starts as a new person's would and never touches the first:

```bash
open -n -a Ukoo --args --home ~/ukoo-second
```

`ukoo` reads the same as `UKOO_HOME=~/ukoo-second ukoo talk`. Each home has its own memory, its own key in the keychain, its own logs and its own downloads; to share the voice models instead of fetching them again, link its `models` folder to the first one's before its first start (`mkdir -p ~/ukoo-second/.ukoo && ln -s ~/.ukoo/models ~/ukoo-second/.ukoo/models`). The Minds are in `models` too, so a linked home shares them. Opened again on a home whose Ukoo is running, Ukoo brings that one's window up.

Every change passes these, as CI runs them:

```bash
cargo fmt --check
cargo clippy --release --all-targets -- -D warnings
cargo test --release
```

On a Mac, the app too: `cargo clippy --release -p ukoo-app --all-targets -- -D warnings` and `cargo test --release -p ukoo-app`. The live evals (`#[ignore]`) need the models `ukoo setup` fetches: `cargo test --release -- --ignored <eval>`. One that compares other Minds needs each as a GGUF in `~/.ukoo/models/minds`, named like `qwen3-14b.gguf` for `qwen3:14b`.

## What's here

| Folder | What it is |
|---|---|
| `crates/engine/` | The `ukoo` program: conversation, memory, voice, the face page, setup, and the Guardian that checks every move a robot body makes, which the simulator's rover needs built in with `cargo build --release --features robot`. [Its README](crates/engine/README.md) lists the commands. |
| `crates/core/` | Fren's decisions, with no I/O: what the Mind reads, the skills it may choose, and how its words come out. |
| `crates/protocol/` | The messages between the engine and its clients, a crate of its own so any client can use it. |
| `crates/app/` | Ukoo for Mac, on Tauri: a window on the face page and a menu-bar icon. |
| `crates/xtask/` | `cargo xtask fetch`, `cargo xtask pack` and `cargo xtask release`. |

Fren is the assistant's name and voice; UFren is the small model it thinks with by default; releases are tagged by version, such as v0.0.1.

## How Ukoo is built

Ukoo OS is designed and directed by its founder, who decides what it should do, how Fren should behave, and what ships. Most of the code, tests and documentation were written by AI coding assistants (Claude, in Claude Code) working to the founder's plans. Every change meets the same bar whoever writes it: rustfmt, clippy with no warnings and the unit tests, and a change to how Fren talks runs the live evals before and after. The founder reads the plans and the results and decides what lands.

## Contributing, security, licence

- [CONTRIBUTING.md](CONTRIBUTING.md): how to propose a change, and the sign-off each commit carries.
- [SECURITY.md](SECURITY.md): how to report a vulnerability privately.
- Ukoo OS is under the GNU Affero General Public License v3.0 or later ([LICENSE](LICENSE)). [NOTICES.md](NOTICES.md) lists the work of others it uses, under their licences.

## The Ukoo name and logo

The licences cover the code, not the names Ukoo, Ukoo OS, Fren and UFren or the giraffe-head logo. You may say your work is based on Ukoo OS or works with it, talk about the project by name, and pass on unchanged builds. Please ask first before calling a changed build Ukoo or Fren or putting the logo on it, using the names or the logo so it looks as if Ukoo endorses you or in your own product, company or domain name, or selling hosting or devices under the Ukoo name: hello@ukoo.network.
