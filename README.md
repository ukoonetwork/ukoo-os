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
| `models/` | Downloaded model files. Not in git. |

The Rust crates (`engine`, `core`, `protocol`, `bench`) are one Cargo workspace: from here, `cargo build --release` builds them all into `target/`, and `./check.sh` checks their layout and lints and tests them all.

## Names

How Ukoo OS is named, versioned and released, where it runs and the devices it runs on, is in [RELEASES.md](RELEASES.md). In short:
- Ukoo OS is the only OS. `fiti` is the release name now, Gate 0 is tagged `fiti-v0.1`, and `kodjo` comes next.
- Devices are named by series, generation and variant. The Mind lives at home, on a PC or home server, and drives them: today's table rover ships first (T1 proposed), and C1, a rover that talks on its own, is a later bet.
- The assistant is Fren, the voice of Ukoo OS, called with "Hey Fren" (RELEASES.md). Its memory is `~/.ukoo/memory/memory.sqlite`, outside git, and updating Ukoo OS never touches it.
- The website lives in its own repo, `ukoo-website`.
