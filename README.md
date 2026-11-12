# ukoo-os

Ukoo OS: the AI OS, one codebase for every device it runs on and every body it drives.

| Folder | What it is |
|---|---|
| `engine/` | The brain, in Rust. Today: `ukoo chat` with long-term memory. Next: voice, the simulator link and the Guardian. |
| `sim/` | The virtual camp: ROS 2, Gazebo and Nav2 in Docker, where the rover drives. |
| `bench/` | The Day-0 benchmarks that chose the models and the skill contract. |
| `models/` | Downloaded model files. Not in git. |

## Names

How Ukoo OS is named, versioned and released, where it runs and the devices it runs on, is in [RELEASES.md](RELEASES.md). In short:
- Ukoo OS is the only OS. `fiti` is the release name now, Gate 0 is tagged `fiti-v0.1`, and `kodjo` comes next.
- Devices are named by series, generation and variant. The Mind lives at home, on a PC or home server, and drives them: today's table rover ships first (T1 proposed), and C1, a rover that talks on its own, is a later bet.
- The assistant is Pebble (proposed). Its memory is `~/.ukoo/pebble/memory.sqlite`, outside git, and updating Ukoo OS never touches it.
- The website lives in its own repo, `ukoo-website`.
