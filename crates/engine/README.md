# ukoo-engine

The `ukoo` program: Fren's conversation by voice or typing, its encrypted memory, its face page, setup, and the link to a robot body through the Guardian, which checks every move.

```bash
cargo build --release                                       # from the repository: every crate, into target/
./target/release/ukoo chat                                  # talk by typing; /new ends the conversation, /mind changes the Mind, /quit leaves
./target/release/ukoo talk                                  # talk by voice too; the face opens at http://127.0.0.1:7700 with a token, in the Ukoo app when it's on this Mac
./target/release/ukoo serve                                 # talk by voice for the Ukoo app: no terminal, the face on a free port behind a token
./target/release/ukoo memory list                           # conversations and facts, newest first
./target/release/ukoo memory show c3                        # one conversation in full
./target/release/ukoo memory search "when is the demo?"     # what recall would bring back, with scores
./target/release/ukoo memory forget c3                      # delete it for good, with the facts and plans from it
./target/release/ukoo memory plans                          # what Fren holds you to: each plan, its time and where it stands
./target/release/ukoo memory forget p2                      # drop one plan
./target/release/ukoo memory forget everything              # the memory, its sound, keyword files and key, once you type its name
./target/release/ukoo memory export                         # the whole memory as one file, locked with a passphrase (stop Fren first)
./target/release/ukoo memory import fren.ukoo             # fill an empty memory from an export (stop Fren first)
./target/release/ukoo memory reembed                        # write every memory's vectors again, after changing --embedder (stop Fren first)
./target/release/ukoo memory name Sam                       # what Fren calls you when it wants your attention
./target/release/ukoo memory speech on                      # keep what's said to Fren as sound, to learn voices later
./target/release/ukoo memory speech copy ~/train            # write it unsealed, with its words, for training; delete the folder after
./target/release/ukoo sight on                              # let Fren look through the camera when asked (off until then)
./target/release/ukoo voice man                             # Fren's voice from the next talk: robot (the default), woman or man
./target/release/ukoo research                              # the news Fren follows for you, and what it read
./target/release/ukoo research follow vertical farming      # follow a topic's news; `drop` stops one
./target/release/ukoo research now                          # read every topic now instead of in a quiet spell
./target/release/ukoo library add notes.pdf                 # put a PDF or Word file in the Library, with Fren stopped; `ukoo library` lists them, `forget b3` takes one off
./target/release/ukoo library pages notes.pdf               # what the Library's readers get off a file, page by page; nothing is kept
./target/release/ukoo chat --photo room.jpg                 # try sight on a photo instead of the camera
./target/release/ukoo talk --line-every 5                   # try chatty mode: keep going after 5 s of quiet, calling at any hour
./target/release/ukoo talk --meet                           # the first conversation again, on a memory that has had it
./target/release/ukoo setup                                 # get and check what Fren needs on this Mac; again, only what's missing
./target/release/ukoo setup --serve                         # the same on the face page, as the Ukoo app runs it: the page's address first
UKOO_HOME=~/ukoo-second ./target/release/ukoo talk          # a Ukoo with a folder and memory of its own, in ~/ukoo-second/.ukoo
UKOO_TRACE=1 ./target/release/ukoo talk                     # also show speech that never became a turn, and why, and write a line a turn to ~/.ukoo/memory/evals/sessions
```

Speech Fren hears but doesn't take as a turn gets a line on standard error, which the Ukoo app keeps in `~/.ukoo/logs`: when, the rule that dropped it, how long it lasted, how like a voice it knows, and how long Fren had been quiet, never the words. Falling asleep, waking and the microphone losing sound get a line too. Each start writes a `computer:` line: Ukoo's version, the system, the processor's threads and the memory, nothing that names the person or the computer. Settings → Export logs zips the folder into Downloads for someone to send, with the home folder's path written as `~`.

It needs Ollama with UFren (`ufren:0.3-4b`) and `embeddinggemma`, `qwen3-vl:2b-instruct` for sight, and the voice models; `ukoo setup` gets them all. From the repository, `cargo install --path crates/engine` puts `ukoo` on your PATH.

## Where things are

| Folder | What it holds |
|---|---|
| `src/talk/` | The conversation: turn-taking as a state machine (`turns.rs`), replies, notes for the Mind, reminders, plans, reports, the Library's reading and teaching |
| `src/mind/` | The Mind: Ollama's client, choosing a Mind, and the line that stops heavy jobs stacking up |
| `src/audio/` | Hearing (Parakeet), the voice (Kokoro), the words it listens for, and echo cancelling |
| `src/memory/` | The encrypted memory (SQLCipher), its search, upkeep, export, import and forgetting |
| `src/body/` | The face page and its socket, the camera, web lookups, and the rover with the Guardian |
| `src/setup/` | `ukoo setup`: every download pinned, sized and checked by SHA-256 |
| `evals/` | Lines and places the tests and evals read |

Decisions with no I/O live in `ukoo-core`; the messages to clients in `ukoo-protocol`. Unit tests run with `cargo test`; the live evals (`#[ignore]`) need Ollama and the models: `cargo test --release -- --ignored <eval>`.
