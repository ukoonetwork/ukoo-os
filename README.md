# ukoo-os

Ukoo OS: the brain software for Ukoo robots, one codebase for every robot.

| Folder | What it is |
|---|---|
| `engine/` | The brain, in Rust. Today: `ukoo chat` with long-term memory. Next: voice, the simulator link and the Guardian. |
| `sim/` | The virtual camp: ROS 2, Gazebo and Nav2 in Docker, where the rover drives. |
| `bench/` | The Day-0 benchmarks that chose the models and the skill contract. |
| `models/` | Downloaded model files. Not in git. |

## Names

- **Ukoo OS** is the software.
- **A release** is a tested snapshot of it, marked with a git tag, never a copied folder. A new name marks a big step and the number counts updates within it: `fiti-01` is the build that passes Gate 0, then `koja-01`, `koja-02`.
- **Fixing an old release:** start a branch from its tag (`git switch -c fiti fiti-01`), fix and test there, tag the result `fiti-02`, and copy the fix onto `main` with `git cherry-pick` so later releases have it too.
- **A robot** has its own name, and its memory is named after it: Pebble's is `~/.ukoo/pebble/memory.sqlite`, on the robot and outside git. Updating Ukoo OS never touches it.
- The website lives in its own repo, `ukoo-website`.
