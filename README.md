# ukoo-os

Ukoo OS: the AI OS, one codebase for every device it runs on and every body it drives.

| Folder | What it is |
|---|---|
| `engine/` | The brain, in Rust: the `ukoo` binary, with long-term memory, voice, the face page, the simulator link and the Guardian. |
| `app/` | Ukoo for Mac, in Rust on Tauri: a window on the face page, a menu-bar icon, and `ukoo serve` kept running beside them (SHIP-MAC.md). Mac only so far. |
| `core/` | Fren's decisions with no I/O: what the Mind reads (the contract), the skills it may choose, and how its words come out, shared by the engine and bench. |
| `protocol/` | The messages between the engine and its clients, a crate of its own so any client can share it. |
| `sim/` | The virtual camp: ROS 2, Gazebo and Nav2 in Docker, where the rover drives. |
| `bench/` | The Day-0 benchmarks that chose the models and the skill contract. |
| `learn/` | Trains Fren's keyword detector, in Python. |
| `models/` | Downloaded model files. Not in git. `~/.ukoo/models` links here on a Mac that builds Ukoo OS. |

The Rust crates (`engine`, `core`, `protocol`, `bench`, `app`) are one Cargo workspace: from here, `cargo build --release` builds all but the app into `target/`, and `./check.sh` checks their layout and lints and tests them all, the app only on a Mac.

## The Ukoo app

`./pack.sh app` makes `target/app/release/bundle/macos/Ukoo.app` and its DMG: the engine inside as `Contents/MacOS/ukoo`, its two libraries in `Contents/Frameworks`, signed ad hoc until the Developer ID comes. It needs the Tauri CLI (`cargo tauri`). Opened, it starts `ukoo serve` on the memory in `~/.ukoo/memory` and shows its face page; arguments after `--args` go to `ukoo serve` (`open -a target/app/release/bundle/macos/Ukoo.app --args --db <a copy of a memory>`). Fren's output goes to `~/.ukoo/logs/`, kept a week. With the app on this Mac, `ukoo talk` shows its face page in the app instead of the browser. A PDF or Word file dropped on its window, or picked with Add a file in the Library, goes into Fren's Library (engine/README.md, "The Library").

## Installing on a new Mac

On a Mac with an Apple chip and macOS 14 or later, in Terminal.app, from the unpacked bundle:

```bash
sh ukoo-os-fiti-<version>-mac-arm64/install.sh
```

It puts the program in `~/.ukoo`, adds `~/.ukoo/bin` to the PATH in `~/.zprofile`, and runs `ukoo setup`. That lists every download it still needs with its size and source, asks once, then gets and checks each one: the voice models, Ollama and its three models, the training tools for "Hey Fren", Kokoro's examples (made on the Mac), what the Library reads documents with (PDFium and two text-recognition models) and ffmpeg when there's none. Then `ukoo talk` starts, and with an empty memory Fren begins its first conversation. `ukoo setup` run again gets only what's missing or changed, and says so when everything is there. The design, every download with its fingerprint and licence, and what's left before a bundle goes to anyone else are in [INSTALL.md](INSTALL.md); the licences are in [NOTICES.md](NOTICES.md).

- `./pack.sh` makes the bundle here: `target/bundle/ukoo-os-fiti-<version>-mac-arm64.tar.gz`, with the program, sherpa-onnx's two libraries, the training script and the installer. The build goes through `heavy.sh`.
- Everything lives in `~/.ukoo`: `bin/`, `lib/`, `models/`, `learn/` and the memory, `memory/`. `ukoo uninstall` removes all of it but the memory, and the Minds setup pulled into Ollama, after listing them and asking; `--everything` takes the memory and its keys too. It says when the PATH line in `~/.zprofile` can go. In the app, Settings' Uninstall does the same and removes the app (INSTALL.md, "Uninstalling").
- On a Mac that builds Ukoo OS, `~/.ukoo/models` and `~/.ukoo/learn` are links to this folder's `models/` and `learn/`, so the program, the tests and `ukoo setup` find what's here: `ln -s "$PWD/models" ~/.ukoo/models` and `ln -s "$PWD/learn" ~/.ukoo/learn`, once.

## Names

How Ukoo OS is named, versioned and released, where it runs and the devices it runs on, is in [RELEASES.md](RELEASES.md). In short:
- Ukoo OS is the only OS. `fiti` is the release name now, Gate 0 is tagged `fiti-v0.1`, and `kodjo` comes next.
- Devices are named by series, generation and variant. The Mind lives at home, on a PC or home server, and drives them: today's table rover ships first (T1 proposed), and C1, a rover that talks on its own, is a later bet.
- The assistant is Fren, the voice of Ukoo OS, called with "Hey Fren" (RELEASES.md). Its memory is `~/.ukoo/memory/memory.sqlite`, outside git, and updating Ukoo OS never touches it.
- The website lives in its own repo, `ukoo-website`.
