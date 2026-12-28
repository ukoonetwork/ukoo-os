# Ukoo OS

A voice assistant that runs on your own computer. Say "Hey Fren" and talk: Fren hears you, thinks and answers on the computer itself, and remembers what you tell it in an encrypted memory there. It goes online only to look something up, to download its models and, in the released app, to sign in, to check once a day for a new version and to say once a day that it was opened.

**Status:** early, and used by very few people so far. It runs on Macs with Apple silicon, and on Windows and Linux PCs, where it's newer and less tried. It's for adults. Fren is an AI, not a person, and not a crisis service: if you or someone else is in danger, call your local emergency number.

Fren on a Mac, in one take: a talk, a lesson from a document in its Library, then a search of its memory.

https://github.com/user-attachments/assets/9a9f335c-2d8e-478d-9aaf-6eaf6189edf5

## What Fren does

- **Talks by voice** (a robot's, a woman's or a man's) or by typing, and keeps a conversation going the way a friend would.
- **Remembers** what you tell it, and who's talking when others join in.
- **Keeps reminders and plans**, and writes short reports: ask it to research something, then add to the report, take parts out or undo a change by saying so.
- **Looks things up** on Wikipedia, or on the web and in the news with an Exa or Brave key of your own. With a key, research mode follows the news on topics you pick.
- **Reads documents** (PDF and Word) aloud in its Library, teaches them part by part and quizzes you on them.
- **Sees**, when you switch the camera on in Settings: a photo when the talk needs one, shown to you, never kept.

## Get Ukoo

Download the app for [Mac](https://ukoo.network/download/mac), [Windows](https://ukoo.network/download/windows) or Linux ([AppImage](https://ukoo.network/download/linux), [.deb](https://ukoo.network/download/linux-deb)), all from the [latest release](https://github.com/ukoonetwork/ukoo-os/releases/latest), or [build it yourself](#build-and-run). It needs a Mac with Apple silicon, macOS 15 or later and 8 GB of memory, or a 64-bit PC, Intel or AMD, with 8 GB and Windows 10 or 11, or a Linux as new as Ubuntu 22.04 or Debian 12; under 12 GB, Fren thinks with UFren's smaller 1.7B Mind. The models take about 8 GB of disk.

The app isn't notarized by Apple or signed for Windows yet, so each warns you the first time; on Linux, one line avoids it:

- **Mac:** drag Ukoo to Applications and open it from there. If your Mac says it can't check Ukoo, open System Settings > Privacy & Security and click Open Anyway. Or install it from Terminal, which skips that step: `curl -fsSL https://ukoo.network/install.sh | sh` downloads the latest release, checks it against its SHA-256 and puts it in Applications. Run it again to update.
- **Windows:** if you see "Windows protected your PC", click More info, then Run anyway. Or install it from PowerShell, which skips that warning: `irm https://ukoo.network/install.ps1 | iex` downloads the latest release, checks it against its SHA-256 and installs it for you. Run it again to update.
- **Linux:** `curl -fsSL https://ukoo.network/install.sh | sh` downloads the latest AppImage, checks it against its SHA-256 and puts it in `~/.local/share/ukoo` and your apps menu, with no admin password; Ukoo then updates itself. On Ubuntu, Debian or Mint you can install the .deb instead, with `sudo apt install ./Ukoo-linux.deb`; each update asks for your password. Where the desktop shows no tray icons, as on Fedora, closing the window quits Ukoo.

On its first start, the app sets itself up in its window: it takes your name, a voice and a check of the microphone while the downloads come.

## How it works

Fren listens for its name, turns what it hears into words, and thinks with a Mind: a language model on your computer, by default UFren, Ukoo's own small one, in two sizes: setup asks which, and suggests the 4B, or on a computer with under 12 GB of memory the 1.7B. It answers in its own voice and keeps what matters in its memory. One program, `ukoo`, does all of this. It runs the Mind and memory search each in a `llama-server` of its own, started when first needed, on localhost behind a key made fresh at each start, and stopped to free the memory. Fren's face is a page `ukoo` serves, where you can also type; the Ukoo app is a window on that page, with an icon in the menu bar, or the tray on Windows.

## What stays on your computer

- The memory is one encrypted file (SQLCipher), its key in the system's keychain, or the Credential Manager on Windows. On Linux, where a robot starts with nobody logged in, the key is a file in `~/.ukoo/keys` that only your user can read: it keeps the memory from the computer's other users, not from someone who takes its disk. `ukoo memory` exports, imports and forgets it.
- Recordings of what's said are kept only if you switch them on, and then they include everyone in the room. They go after 30 days, except the talks Fren learns your voice from, which stay until you delete them.
- What Fren remembers about you answers only your voice or your typing. Anyone else in the room gets the general Fren, and nothing they say is kept as yours; Settings can turn this off.
- What leaves it: the words of a lookup, to the service that answers it; map tiles from OpenStreetMap; and the downloads `ukoo setup` lists before fetching them. The app also signs you in with a code sent to your email, and says once a day that it was opened: a random id for the install, the app's version and the system, which ukoo.network keeps with the country and region its address comes from, never the address. Nothing you said or Fren remembers goes with either.
- Fren looks things up only when asked, unless you switch on *Look things up without asking* in Settings, and puts up a map or a picture only when you ask to see one.
- Once a day Ukoo also reads the Minds list, `minds.json` on the `minds` release, signed with the same key as updates: a new UFren on it is offered by Settings → Minds and the window, downloaded only when you ask, with no new release of the app. Settings → Fren → *Thinks with* lists every Mind on it, those not on this computer with their size, and picking one downloads it, then offers the switch. *Check for new updates daily* off stops both looks. `cargo xtask minds` signs and uploads the list.
- The released app looks at the latest release once a day. It downloads a new version only when you click Download, or by itself with *Auto update* on in Settings, and installs it when Ukoo restarts.

## Looking things up

Without a key, a lookup reads the opening of Wikipedia's best page. With a key for [Exa](https://exa.ai) or [Brave Search](https://brave.com/search/api/), lookups read the web, what's new reads the last week's news, and research mode can follow topics.

For Exa, paste your key in Settings, Memory and privacy, Web search: Ukoo tries it, keeps it, and searches with it from then on. Brave's key, or either one for the `ukoo` program, goes in from a terminal and works from Fren's next start. Put the key in the Mac's keychain, with `-a brave` for Brave's:

```bash
security add-generic-password -s "Ukoo OS web search" -a web -w
```

On Windows it goes in the Credential Manager as a generic credential named `Ukoo OS web search:web` (or `:brave`). On Linux it's a file only you can read, `~/.ukoo/keys/web` (or `brave`): run `(umask 077; mkdir -p ~/.ukoo/keys && cat > ~/.ukoo/keys/web)`, paste the key, then press Enter and Ctrl-D. `ukoo web` says which keys it finds and which search goes first.

## Build and run

To build it you need:

- Rust from [rustup](https://rustup.rs): `rust-toolchain.toml` pins the version, and rustup installs it on the first build.
- On a Mac, Xcode's command line tools: `xcode-select --install`. The `ukoo` program runs on macOS 14 too; the app needs 15.
- On Linux, the packages CI installs on Ubuntu: `build-essential pkg-config libssl-dev libasound2-dev libbsd-dev`.

### The `ukoo` program

```bash
git clone https://github.com/ukoonetwork/ukoo-os.git
cd ukoo-os
cargo xtask fetch
cargo build --release
./target/release/ukoo setup
./target/release/ukoo talk
```

- `cargo xtask fetch` gets sherpa-onnx's libraries, which the engine links, and checks their fingerprint. On Linux and Windows it prints the `SHERPA_ONNX_LIB_DIR` line to export before building.
- `ukoo setup` lists every download it needs, with its size, source and licence, asks once, then fetches and checks each one into `~/.ukoo`: the voice and hearing models, llama.cpp's server, the Mind and memory search.
- `ukoo talk` starts Fren and opens its face page. With an empty memory, Fren starts by getting to know you. `ukoo chat` talks by typing, in the terminal.
- For any voice to wake Fren before it knows yours, `ukoo` needs the detector the app carries, in `~/.ukoo/models/keywords`:

  ```bash
  curl -fL --create-dirs -o ~/.ukoo/models/keywords/any-voice.onnx https://github.com/ukoonetwork/ukoo-os/releases/download/windows-parts/any-voice.onnx
  ```

- `cargo install --path crates/engine` puts `ukoo` on your PATH. [The engine's README](crates/engine/README.md) lists every command.

### The Ukoo app, on a Mac

From the clone:

```bash
cargo install tauri-cli --version 2.12.6 --locked
curl -fL --create-dirs -o models/keywords/any-voice.onnx https://github.com/ukoonetwork/ukoo-os/releases/download/windows-parts/any-voice.onnx
cargo xtask pack
open target/app/release/bundle/macos/Ukoo.app
```

- `cargo xtask pack` fetches sherpa-onnx's libraries if they aren't there, builds the engine, packs it in the app with the libraries and the detector, whose fingerprint it checks, and prints where it left `Ukoo.app`; a DMG goes beside it, in `target/app/release/bundle`. The app is signed ad hoc, for this Mac.
- A build you open uses `~/.ukoo`, memory and all, like an installed Ukoo. `--home` gives it a folder of its own, `<folder>/.ukoo`, where it starts as a new person's would and never touches the first: `open -n target/app/release/bundle/macos/Ukoo.app --args --home ~/ukoo-try`. For `ukoo`, it's `UKOO_HOME=~/ukoo-try ukoo talk`.
- The app can't be used until someone signs in: it asks for an email, then the 6-digit code ukoo.network sends to it, and Fren stays muted until then; Settings → This Mac → Account signs out. The install's id and sign-in are kept in the app's config folder (`account.json`, readable only by your user). A debug build sends no daily beat; `UKOO_ACCOUNTS=<address>` points sign-in and the beat at another server, to try them.
- Each home has its own memory, key, logs and downloads. To share the models, Minds included, instead of fetching them again, link its `models` folder to the first one's before its first start: `mkdir -p ~/ukoo-try/.ukoo && ln -s ~/.ukoo/models ~/ukoo-try/.ukoo/models`.

### The app on Windows and Linux

- On Windows, CI builds the installer: [windows.yml](.github/workflows/windows.yml) shows each step, from the libraries to the installer.
- On Linux, `cargo xtask pack` makes the AppImage and the .deb, as [linux.yml](.github/workflows/linux.yml) does on Ubuntu 22.04: it needs the packages listed there, the Tauri CLI and the detector in `models/keywords`. `crates/app/linux/opens.sh` installs one in a container and opens it.
- On Linux, `ukoo` builds on Ubuntu 22.04 or later, on Intel and AMD or 64-bit ARM processors, as CI checks on Ubuntu 24.04 and, on ARM, 22.04. Fren runs with 8 GB of memory or more, on Ubuntu 22.04 or later on Intel and AMD and on 24.04 or later on ARM, since llama.cpp's ARM build needs it: on a Jetson Orin that's JetPack 7.2, on a Raspberry Pi 5 Raspberry Pi OS Trixie, though nothing has run on either yet. Export the `SHERPA_ONNX_LIB_DIR` line `cargo xtask fetch` prints before building. `ukoo setup` gets llama.cpp's Linux build, which on Intel and AMD runs the Mind on the graphics card through Vulkan, or on the processor without one, and on ARM on the processor, and the same models as on a Mac. `ukoo talk` doesn't open the face page there: it's at the address it prints.

## Checks

Every change passes these, as CI runs them:

```bash
cargo fmt --check
cargo clippy --release --all-targets -- -D warnings
cargo test --release
```

On a Mac, the app too: `cargo clippy --release -p ukoo-app --all-targets -- -D warnings` and `cargo test --release -p ukoo-app`. The live evals (`#[ignore]`) need the models `ukoo setup` fetches: `cargo test --release -- --ignored <eval>`. Some also need another Mind, as a GGUF in `~/.ukoo/models/minds` named like `qwen3-14b.gguf` for `qwen3:14b`; their `#[ignore]` note says which.

## What's here

| Folder | What it is |
|---|---|
| `crates/engine/` | The `ukoo` program: conversation, memory, voice, the face page, setup, and the Guardian, which checks every move a robot body makes. A body over rosbridge needs it built in: `cargo build --release --features robot`. [Its README](crates/engine/README.md) lists the commands. |
| `crates/core/` | Fren's decisions, with no I/O: what the Mind reads, the skills it may choose, and how its words come out. |
| `crates/protocol/` | The messages between the engine and its clients, a crate of its own so any client can use it. |
| `crates/app/` | The Ukoo app for Mac, Windows and Linux, on Tauri: a window on the face page, and an icon in the menu bar or the tray. |
| `crates/xtask/` | `cargo xtask fetch` and `cargo xtask pack`, and the maintainer's `cargo xtask release`, which drafts a release and signs its updates, and `cargo xtask minds`, which signs and uploads the Minds list. |

Releases are tagged by version, such as v0.0.1.

## How Ukoo is built

Ukoo OS is designed and directed by its founder, who decides what it should do, how Fren should behave, and what ships. Most of the code, tests and documentation were written by AI coding assistants (Claude, in Claude Code) working to the founder's plans. Every change meets the same bar whoever writes it: rustfmt, clippy with no warnings and the unit tests, and a change to how Fren talks runs the live evals before and after. The founder reads the plans and the results and decides what lands.

## Contributing, security, licence

- [CONTRIBUTING.md](CONTRIBUTING.md): how to propose a change, and the sign-off each commit carries.
- [SECURITY.md](SECURITY.md): how to report a vulnerability privately.
- Something wrong? [Open an issue](https://github.com/ukoonetwork/ukoo-os/issues). Settings > *Export logs* makes a zip of Ukoo's logs to attach, with nothing anyone said in it.
- Ukoo OS is under the GNU Affero General Public License v3.0 or later ([LICENSE](LICENSE)). [NOTICES.md](NOTICES.md) lists the work of others it uses, under their licences.

## The Ukoo name and logo

The licences cover the code, not the names Ukoo, Ukoo OS, Fren and UFren or the giraffe-head logo. You may say your work is based on Ukoo OS or works with it, talk about the project by name, and pass on unchanged builds. Please ask first before calling a changed build Ukoo or Fren or putting the logo on it, using the names or the logo so it looks as if Ukoo endorses you or in your own product, company or domain name, or selling hosting or devices under the Ukoo name: contact@ukoo.network.
