# Contributing

Thank you. For anything bigger than a fix, open an issue first so we agree the approach.

- Every change passes the checks in the README: `cargo fmt --check`, clippy with no warnings, and the unit tests. On a fresh clone, run `cargo xtask fetch` once first.
- Decisions go in plain functions with unit tests that run in milliseconds; the microphone, speaker, the Minds' servers, the network and the robot stay at the edges. When something must happen reliably, the engine decides and the Mind only words it.
- A prompt is code: changing what the Mind reads changes `crates/core/tests/contract.txt` and the contract's version, and runs the live evals that cover it, before and after. Say which you ran and what changed.
- No personal data in code, tests, evals or commit messages: invented names and lines only. Recordings, transcripts and memories never go in git.
- A new crate, model or dataset names its source, size and licence in the pull request, and its licence must work with the AGPL-3.0.
- AI tools are fine. You answer for what you submit: you've read it, you understand it, and you may contribute it.

## Sign-off (Developer Certificate of Origin)

Each commit carries a `Signed-off-by: Your Name <you@example.com>` line (`git commit -s`). It certifies the [Developer Certificate of Origin 1.1](https://developercertificate.org): that you wrote the change, or otherwise have the right to submit it under the project's licence.

Contributions come in under the AGPL-3.0-or-later, the licence of the whole repository.
