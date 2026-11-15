# ukoo-os

Ukoo OS: the AI OS, one codebase for every device it runs on and every body it drives.

| Folder | What it is |
|---|---|
| `engine/` | The brain, in Rust: the `ukoo` binary, with long-term memory, voice, the face page, the simulator link and the Guardian. |
| `core/` | Fren's decisions with no I/O: what the Mind reads (the contract), the skills it may choose, and how its words come out, shared by the engine and bench. |
| `protocol/` | The messages between the engine and its clients, a crate of its own so any client can share it. |
| `sim/` | The virtual camp: ROS 2, Gazebo and Nav2 in Docker, where the rover drives. |
| `bench/` | The Day-0 benchmarks that chose the models and the skill contract. |
| `learn/` | Trains Fren's keyword detector, in Python. |
| `models/` | Downloaded model files. Not in git. `~/.ukoo/models` links here on a Mac that builds Ukoo OS. |

The Rust crates (`engine`, `core`, `protocol`, `bench`) are one Cargo workspace: from here, `cargo build --release` builds them all into `target/`, and `./check.sh` checks their layout and lints and tests them all.

## Installing on a new Mac

On a Mac with an Apple chip and macOS 14 or later, in Terminal.app, from the unpacked bundle:

```bash
sh ukoo-os-fiti-<version>-mac-arm64/install.sh
```

It puts the program in `~/.ukoo`, adds `~/.ukoo/bin` to the PATH in `~/.zprofile`, and runs `ukoo setup`. That lists every download it still needs with its size and source, asks once, then gets and checks each one: the voice models, Ollama and its three models, the training tools for "Hey Fren", Kokoro's examples (made on the Mac) and ffmpeg when there's none. Then `ukoo talk` starts, and with an empty memory Fren begins its first conversation. `ukoo setup` run again gets only what's missing or changed, and says so when everything is there. The design, every download with its fingerprint and licence, and what's left before a bundle goes to anyone else are in [INSTALL.md](INSTALL.md); the licences are in [NOTICES.md](NOTICES.md).

- `./pack.sh` makes the bundle here: `target/bundle/ukoo-os-fiti-<version>-mac-arm64.tar.gz`, with the program, sherpa-onnx's two libraries, the training script and the installer. The build goes through `heavy.sh`.
- Everything lives in `~/.ukoo`: `bin/`, `lib/`, `models/`, `learn/` and the memory, `memory/`. To remove Ukoo OS but keep the memory, delete the first four and the PATH line in `~/.zprofile`; `ukoo memory forget everything` deletes the memory.
- On a Mac that builds Ukoo OS, `~/.ukoo/models` and `~/.ukoo/learn` are links to this folder's `models/` and `learn/`, so the program, the tests and `ukoo setup` find what's here: `ln -s "$PWD/models" ~/.ukoo/models` and `ln -s "$PWD/learn" ~/.ukoo/learn`, once.

## Names

How Ukoo OS is named, versioned and released, where it runs and the devices it runs on, is in [RELEASES.md](RELEASES.md). In short:
- Ukoo OS is the only OS. `fiti` is the release name now, Gate 0 is tagged `fiti-v0.1`, and `kodjo` comes next.
- Devices are named by series, generation and variant. The Mind lives at home, on a PC or home server, and drives them: today's table rover ships first (T1 proposed), and C1, a rover that talks on its own, is a later bet.
- The assistant is Fren, the voice of Ukoo OS, called with "Hey Fren" (RELEASES.md). Its memory is `~/.ukoo/memory/memory.sqlite`, outside git, and updating Ukoo OS never touches it.
- The website lives in its own repo, `ukoo-website`.
