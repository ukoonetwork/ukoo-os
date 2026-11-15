//! What keeps live evals from filling the Mac (ENGINEERING.md, Testing). Before its first request, an eval's Ollama
//! client takes its turn in the line `heavy.sh` keeps and waits while another heavy job runs; before every request, it
//! waits until a Mind it has to load fits with room to spare, and when memory runs low it unloads its Minds and pauses.
//! The decisions are plain functions; `Guard` looks at the Mac, waits and unloads.

use std::collections::HashMap;
use std::io::Write;
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use std::sync::OnceLock;

use tokio::sync::{Mutex, Semaphore, SemaphorePermit};

use crate::mind::ollama::{Client, same, tagged};

/// Free memory, in percent, under which an eval unloads its Minds and pauses: where macOS calls the pressure critical.
pub const PAUSE_UNDER: u64 = 10;
/// Free memory, in percent, a Mind has to leave when it loads: where macOS calls the pressure normal again.
pub const ROOM: u64 = 20;
const LOOK_EVERY: Duration = Duration::from_secs(5);
const SAY_AGAIN_AFTER: Duration = Duration::from_secs(60);

/// A process, as `ps -axww -o pid=,ppid=,etime=,args=` lists it.
#[derive(Clone, Debug, PartialEq)]
pub struct Proc {
    pub pid: u32,
    pub ppid: u32,
    /// Seconds since it started.
    pub age: u64,
    pub args: String,
}

/// The processes in a listing from `ps`.
pub fn processes(listing: &str) -> Vec<Proc> {
    listing
        .lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            let pid = fields.next()?.parse().ok()?;
            let ppid = fields.next()?.parse().ok()?;
            let age = age(fields.next()?)?;
            Some(Proc { pid, ppid, age, args: fields.collect::<Vec<_>>().join(" ") })
        })
        .collect()
}

/// Seconds in `ps`'s elapsed time, "[[days-]hours:]minutes:seconds".
fn age(elapsed: &str) -> Option<u64> {
    let (days, clock) = match elapsed.split_once('-') {
        Some((days, clock)) => (days.parse::<u64>().ok()?, clock),
        None => (0, elapsed),
    };
    let seconds = clock.split(':').try_fold(0, |total, part| Some(total * 60 + part.parse::<u64>().ok()?))?;
    Some(days * 86_400 + seconds)
}

/// The heavy job a command line runs, if it runs one. Read from the program's own name, so a script whose words only
/// mention one (a shell waiting with `pgrep -f mlx_lm`) isn't one. Ollama's runners (`llama-server`, `ollama runner`)
/// aren't jobs: what they hold counts as memory, and one may be the eval's own Mind.
pub fn job(args: &str) -> Option<&'static str> {
    let mut words = args.split_whitespace();
    let program = words.next()?.rsplit('/').next()?;
    let rest: Vec<&str> = words.collect();
    match program {
        "rustc" | "clippy-driver" | "rustdoc" => Some("a build"),
        "ukoo" if rest.iter().any(|word| matches!(*word, "talk" | "chat")) => Some("Fren"),
        "ukoo-bench" => Some("bench"),
        "ollama" if rest.first() == Some(&"create") => Some("a model import"),
        _ if program.starts_with("ukoo") && rest.iter().any(|word| matches!(*word, "--ignored" | "--include-ignored")) => Some("an eval"),
        _ if program.to_lowercase().starts_with("python") && rest.iter().any(|word| word.contains("mlx_lm")) => Some("LoRA training"),
        _ => None,
    }
}

/// Another process's heavy job.
#[derive(Clone, Debug, PartialEq)]
pub struct Job {
    pub what: &'static str,
    pub pid: u32,
    pub args: String,
}

impl std::fmt::Display for Job {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut words = self.args.split_whitespace();
        let program = words.next().map_or("", |path| path.rsplit('/').next().unwrap_or(path));
        let command = std::iter::once(program).chain(words).collect::<Vec<_>>().join(" ");
        let command = match command.char_indices().nth(60) {
            Some((cut, _)) => format!("{}…", &command[..cut]),
            None => command,
        };
        write!(f, "{} ({command}, pid {})", self.what, self.pid)
    }
}

/// The heavy jobs of processes other than `me` and the ones that started it, leaving out the processes in `line`:
/// they take their turns there.
pub fn others(processes: &[Proc], me: u32, line: &[u32]) -> Vec<Job> {
    let mut mine = vec![me];
    while let Some(parent) = processes.iter().find(|p| Some(&p.pid) == mine.last()).map(|p| p.ppid) {
        if parent <= 1 || mine.contains(&parent) {
            break;
        }
        mine.push(parent);
    }
    processes
        .iter()
        .filter(|p| !mine.contains(&p.pid) && !line.contains(&p.pid))
        .filter_map(|p| Some(Job { what: job(&p.args)?, pid: p.pid, args: p.args.clone() }))
        .collect()
}

/// A place in the line heavy jobs take turns in, shared with `heavy.sh`: a file in `~/.ukoo/queue` named
/// `<microseconds>-<pid>`, holding what the job is.
#[derive(Clone, Debug, PartialEq)]
pub struct Ticket {
    /// When it was taken, in microseconds since 1970.
    pub at: u64,
    pub pid: u32,
    pub what: String,
}

impl Ticket {
    /// The ticket a file in the line stands for, from its name and what it holds.
    pub fn read(name: &str, what: &str) -> Option<Ticket> {
        let (at, pid) = name.split_once('-')?;
        Some(Ticket { at: at.parse().ok()?, pid: pid.parse().ok()?, what: what.trim().to_string() })
    }

    /// Whether it still holds its place at `now` (microseconds): its process lives and started before the ticket was
    /// taken, so a pid used again holds nobody's.
    pub fn holds(&self, processes: &[Proc], now: u64) -> bool {
        processes.iter().any(|p| p.pid == self.pid && p.age + 2 >= now.saturating_sub(self.at) / 1_000_000)
    }
}

impl std::fmt::Display for Ticket {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} (pid {})", self.what, self.pid)
    }
}

/// What an eval sees before a request.
#[derive(Debug, Default)]
pub struct Seen {
    /// Free memory in percent, as macOS counts it (`kern.memorystatus_level`, what `memory_pressure` prints).
    pub free: u64,
    /// The Mac's memory in bytes.
    pub total: u64,
    /// The Minds Ollama has loaded, with their sizes in bytes.
    pub loaded: Vec<(String, u64)>,
    /// Other processes' heavy jobs, looked for only before the eval starts.
    pub jobs: Vec<Job>,
    /// The tickets ahead of the eval's in the line, oldest first.
    pub ahead: Vec<Ticket>,
}

#[derive(Debug, PartialEq)]
pub enum Step {
    Go,
    /// Look again in a while; what it's waiting for.
    Wait(String),
    /// Unload these Minds, then look again; why.
    Pause(Vec<String>, String),
}

/// Whether an eval can ask `model` something now. `size` is what the Mind takes once loaded, in bytes; `mine` are the
/// Minds the eval has asked before. Once it has `started`, the line and other jobs no longer hold it back, only memory.
pub fn step(seen: &Seen, model: &str, size: u64, mine: &[String], started: bool) -> Step {
    if !started && !seen.ahead.is_empty() {
        let more = match seen.ahead.len() {
            1 => String::new(),
            n => format!(" and {} more", n - 1),
        };
        return Step::Wait(format!("its turn: {} in line, behind {}{more}", ordinal(seen.ahead.len() + 1), seen.ahead[0]));
    }
    if !started && !seen.jobs.is_empty() {
        let jobs: Vec<String> = seen.jobs.iter().map(ToString::to_string).collect();
        return Step::Wait(format!("{} to finish", jobs.join(" and ")));
    }
    let ours = |name: &str| same(name, model) || mine.iter().any(|m| same(name, m));
    let held: Vec<String> = seen.loaded.iter().filter(|(name, _)| ours(name)).map(|(name, _)| name.clone()).collect();
    if seen.free < PAUSE_UNDER && !held.is_empty() {
        return Step::Pause(held.clone(), format!("{}% is free, so it unloaded {}", seen.free, held.join(" and ")));
    }
    let need = percent(size, seen.total) + ROOM;
    if seen.loaded.iter().any(|(name, _)| same(name, model)) || seen.free >= need {
        return Step::Go;
    }
    let others: Vec<String> =
        seen.loaded.iter().filter(|(name, _)| !ours(name)).map(|(name, size)| format!("{name} ({})", gb(*size))).collect();
    let holding = if others.is_empty() { String::new() } else { format!("; Ollama also holds {}", others.join(", ")) };
    Step::Wait(format!("memory: {}% is free, and loading {model} (about {}) needs {need}%{holding}", seen.free, gb(size)))
}

fn ordinal(place: usize) -> String {
    match place {
        2 => "2nd".to_string(),
        3 => "3rd".to_string(),
        place => format!("{place}th"),
    }
}

fn percent(bytes: u64, total: u64) -> u64 {
    if total == 0 { 0 } else { (bytes * 100).div_ceil(total) }
}

fn gb(bytes: u64) -> String {
    format!("{:.1} GB", bytes as f64 / 1e9)
}

/// What a Mind takes once loaded, from its size on disk: its context and working memory come on top.
fn loaded_size(on_disk: u64) -> u64 {
    on_disk + on_disk / 5
}

/// One eval at a time in a test run, so `cargo test -- --ignored` doesn't ask every Mind at once.
static TURN: Semaphore = Semaphore::const_new(1);

/// An eval's guard, shared by its client's clones; the eval's turn ends when the last of them goes.
#[derive(Default)]
pub struct Guard {
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    started: bool,
    mine: Vec<String>,
    /// What each Mind took when it was last seen loaded, in bytes.
    sizes: HashMap<String, u64>,
    turn: Option<SemaphorePermit<'static>>,
}

/// This process's place in the line, taken at its first eval's first request and held until it ends.
static TICKET: OnceLock<Option<PathBuf>> = OnceLock::new();

impl Guard {
    /// Waits until the eval can ask `model` something, saying what it waits for, and unloads its Minds while memory is low.
    pub async fn before(&self, ollama: &Client, model: &str) {
        let mut state = self.state.lock().await;
        if state.turn.is_none() {
            state.turn = Some(match TURN.try_acquire() {
                Ok(turn) => turn,
                Err(_) => {
                    say("waits for the eval before it in this test run to finish");
                    TURN.acquire().await.expect("the turn is never closed")
                }
            });
        }
        // Started inside another heavy job's turn (heavy.sh sets UKOO_HEAVY), it takes no place in the line and waits
        // only for memory.
        let in_turn = std::env::var_os("UKOO_HEAVY").is_some();
        if !in_turn {
            TICKET.get_or_init(take_ticket);
        }
        let since = Instant::now();
        // When it last said what it waits for, and what kind of thing that was: a new kind is said at once.
        let mut said: Option<(Instant, String)> = None;
        let mut waited = false;
        loop {
            let seen = look(ollama, !state.started && !in_turn).await;
            for (name, size) in &seen.loaded {
                state.sizes.insert(tagged(name), *size);
            }
            let size = match state.sizes.get(&tagged(model)) {
                Some(size) => *size,
                None => ollama.on_disk(model).await.ok().flatten().map_or(0, loaded_size),
            };
            match step(&seen, model, size, &state.mine, state.started) {
                Step::Go => break,
                Step::Wait(why) => {
                    let kind = why.split([':', '(']).next().unwrap_or_default().to_string();
                    if said.as_ref().is_none_or(|(at, last)| *last != kind || at.elapsed() >= SAY_AGAIN_AFTER) {
                        let again = said.as_ref().is_some_and(|(_, last)| *last == kind);
                        say(&if again { format!("still waits ({}) for {why}", took(since)) } else { format!("waits for {why}") });
                        said = Some((Instant::now(), kind));
                    }
                }
                Step::Pause(models, why) => {
                    for model in &models {
                        if let Err(e) = ollama.unload(model).await {
                            say(&format!("couldn't unload {model}: {e:#}"));
                        }
                    }
                    say(&format!("pauses: {why}"));
                    said = None;
                }
            }
            waited = true;
            tokio::time::sleep(LOOK_EVERY).await;
        }
        if waited {
            say(&format!("goes on after {}", took(since)));
        }
        state.started = true;
        if !state.mine.iter().any(|m| same(m, model)) {
            state.mine.push(model.to_string());
        }
    }
}

/// What the eval sees now: free memory, Ollama's Minds and, if `jobs`, the line ahead of it and other processes'
/// heavy jobs.
async fn look(ollama: &Client, jobs: bool) -> Seen {
    let numbers = output("sysctl", &["-n", "kern.memorystatus_level", "hw.memsize"]).await;
    let mut numbers = numbers.lines().filter_map(|line| line.trim().parse::<u64>().ok());
    let (free, total) = (numbers.next().unwrap_or(100), numbers.next().unwrap_or(0));
    // UKOO_FREE=<file> reads the free percent from the file instead, to try a pause without filling the Mac.
    let free = std::env::var("UKOO_FREE")
        .ok()
        .and_then(|file| std::fs::read_to_string(file).ok())
        .and_then(|text| text.trim().parse().ok())
        .unwrap_or(free);
    let loaded = ollama.loaded().await.unwrap_or_default();
    if !jobs {
        return Seen { free, total, loaded, ..Seen::default() };
    }
    let listed = processes(&output("ps", &["-axww", "-o", "pid=,ppid=,etime=,args="]).await);
    let me = std::process::id();
    let line = in_line(&listed);
    let ahead = line.iter().position(|ticket| ticket.pid == me).map_or(Vec::new(), |mine| line[..mine].to_vec());
    let held: Vec<u32> = line.iter().map(|ticket| ticket.pid).collect();
    Seen { free, total, loaded, jobs: others(&listed, me, &held), ahead }
}

/// The line's folder, shared with `heavy.sh`: `~/.ukoo/queue`.
fn queue() -> PathBuf {
    crate::memory_folder().with_file_name("queue")
}

/// Microseconds since 1970, the line's clock.
fn micros() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |since| since.as_micros() as u64)
}

/// Takes this process's place at the back of the line; none if the line's folder can't be written.
fn take_ticket() -> Option<PathBuf> {
    std::fs::create_dir_all(queue()).ok()?;
    let file = queue().join(format!("{}-{}", micros(), std::process::id()));
    let what = std::iter::once("eval".to_string()).chain(std::env::args().skip(1)).collect::<Vec<_>>().join(" ");
    std::fs::write(&file, what).ok()?;
    Some(file)
}

/// The tickets holding a place in the line, oldest first; the files of those that don't are removed.
fn in_line(listed: &[Proc]) -> Vec<Ticket> {
    let now = micros();
    let mut line: Vec<Ticket> = std::fs::read_dir(queue())
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let ticket = Ticket::read(&entry.file_name().to_string_lossy(), &std::fs::read_to_string(entry.path()).unwrap_or_default())?;
            if ticket.holds(listed, now) {
                return Some(ticket);
            }
            let _ = std::fs::remove_file(entry.path());
            None
        })
        .collect();
    line.sort_by_key(|ticket| (ticket.at, ticket.pid));
    line
}

async fn output(program: &str, args: &[&str]) -> String {
    match tokio::process::Command::new(program).args(args).output().await {
        Ok(out) => String::from_utf8_lossy(&out.stdout).into_owned(),
        Err(_) => String::new(),
    }
}

fn took(since: Instant) -> String {
    match since.elapsed().as_secs() {
        seconds @ 0..60 => format!("{seconds} s"),
        seconds => format!("{} min", seconds / 60),
    }
}

/// Says what the eval is doing on the terminal, even when the test's own output is captured.
fn say(text: &str) {
    let _ = writeln!(std::io::stderr(), "eval {text}");
}

#[cfg(test)]
mod tests {
    use super::*;

    // Written for these tests; the paths are made up.
    const PS: &str = "    1     0 01-05:13:31 /sbin/launchd
  700     1    09:44:25 /bin/zsh -c while pgrep -f mlx_lm >/dev/null; do sleep 30; done
  701     1       02:27 /Users/me/.rustup/toolchains/1.95.0-aarch64-apple-darwin/bin/cargo test --release -- --ignored makes_rules_when_told
  702   701       02:20 /Users/me/ukoo-os/target/release/deps/ukoo-9f402acfc52c2cfe --ignored --nocapture makes_rules_when_told
  710     1       05:00 /Users/me/ukoo-os/target/release/deps/ukoo-9f402acfc52c2cfe --ignored --nocapture talks_like_a_reference_call
  711     1       00:30 /Users/me/ukoo-os/target/release/deps/ukoo-9f402acfc52c2cfe --ignored shows_only_when_asked
  720     1       00:12 /Users/me/.rustup/toolchains/1.95.0-aarch64-apple-darwin/bin/rustc --crate-name ukoo_engine --edition=2024
  730     1    01:02:03 /Users/me/ukoo-os/target/release/ukoo talk
  731     1       00:05 /Users/me/ukoo-os/target/release/ukoo memory list
  740     1       10:00 /opt/homebrew/bin/python3 -m mlx_lm lora --model base
  741     1    04:48:26 /opt/homebrew/Frameworks/Python.app/Contents/MacOS/Python main.py --listen 127.0.0.1 --port 8188
  750     1       00:40 ollama create pebble-4b-pilot150 -q int4
  760     1       00:01 /Users/me/ukoo-os/target/release/deps/ukoo-9f402acfc52c2cfe a_rule_counts
  770   780       29:00 /Applications/Ollama.app/Contents/Resources/llama-server --model /Users/me/.ollama/models/blobs/sha256-0edc --port 50000
";

    #[test]
    fn reads_what_ps_lists() {
        let listed = processes(PS);
        assert_eq!(listed.len(), 14);
        assert_eq!(listed[0], Proc { pid: 1, ppid: 0, age: 86_400 + 5 * 3600 + 13 * 60 + 31, args: "/sbin/launchd".into() });
        assert_eq!((listed[3].ppid, listed[3].age), (701, 140));
        assert_eq!(age("09:44:25"), Some(9 * 3600 + 44 * 60 + 25));
        assert_eq!(age("soon"), None);
    }

    #[test]
    fn knows_heavy_jobs_by_the_programs_own_name() {
        let jobs: Vec<Option<&str>> = processes(PS).iter().map(|p| job(&p.args)).collect();
        assert_eq!(
            jobs,
            [
                None,
                None, // a shell waiting with pgrep -f, whose words mention mlx_lm
                None, // cargo itself, which runs the eval or waits on rustc
                Some("an eval"),
                Some("an eval"),
                Some("an eval"),
                Some("a build"),
                Some("Fren"),
                None,
                Some("LoRA training"),
                None, // ComfyUI: its memory counts, not its name
                Some("a model import"),
                None, // unit tests
                None, // Ollama's runner, holding a Mind that may be the eval's own
            ]
        );
    }

    #[test]
    fn waits_for_jobs_but_not_its_own_or_the_lines() {
        let found = |line: &[u32]| others(&processes(PS), 702, line).iter().map(|job| job.pid).collect::<Vec<_>>();
        assert_eq!(found(&[]), [710, 711, 720, 730, 740, 750], "evals out of the line count, as old builds' do");
        assert_eq!(found(&[710, 711]), [720, 730, 740, 750], "evals in the line take their turns there");
        let build = &others(&processes(PS), 702, &[])[2];
        assert_eq!(build.to_string(), "a build (rustc --crate-name ukoo_engine --edition=2024, pid 720)");
    }

    #[test]
    fn a_ticket_holds_its_place_while_its_process_lives() {
        let at = 1_794_617_000_000_000;
        let ticket = Ticket::read(&format!("{at}-702"), "check.sh\n").unwrap();
        assert_eq!(ticket.to_string(), "check.sh (pid 702)");
        let listed = processes(PS);
        assert!(ticket.holds(&listed, at + 100_000_000), "pid 702 started 140 s ago, before the ticket");
        assert!(!ticket.holds(&listed, at + 200_000_000), "a process younger than the ticket has its pid again");
        assert!(!Ticket::read(&format!("{at}-999"), "").unwrap().holds(&listed, at), "its process is gone");
        assert_eq!(Ticket::read("notes.txt", ""), None);
    }

    #[test]
    fn waits_its_turn_behind_the_line_before_it_starts() {
        let ticket = |pid, what: &str| Ticket { at: 0, pid, what: what.to_string() };
        let queued = Seen { ahead: vec![ticket(4013, "./check.sh"), ticket(4100, "eval --ignored talks_like_a_reference_call")], ..mac(90, &[]) };
        let Step::Wait(why) = step(&queued, "qwen3:14b", 10 * GB, &[], false) else { panic!() };
        assert_eq!(why, "its turn: 3rd in line, behind ./check.sh (pid 4013) and 1 more");
        assert_eq!(step(&queued, "qwen3:14b", 10 * GB, &[], true), Step::Go, "started, it only watches memory");
    }

    const GB: u64 = 1_000_000_000;

    fn mac(free: u64, loaded: &[(&str, u64)]) -> Seen {
        Seen { free, total: 24 * GB, loaded: loaded.iter().map(|(name, size)| (name.to_string(), *size)).collect(), ..Seen::default() }
    }

    #[test]
    fn loads_a_mind_only_with_room_to_spare() {
        // 10 GB is 42% of 24, so loading it needs 62% free.
        assert_eq!(step(&mac(62, &[]), "qwen3:14b", 10 * GB, &[], false), Step::Go);
        let Step::Wait(why) = step(&mac(50, &[("pebble-4b", 4 * GB)]), "qwen3:14b", 10 * GB, &[], false) else { panic!() };
        assert_eq!(why, "memory: 50% is free, and loading qwen3:14b (about 10.0 GB) needs 62%; Ollama also holds pebble-4b (4.0 GB)");
        assert_eq!(step(&mac(30, &[("qwen3:14b", 10 * GB)]), "qwen3:14b", 10 * GB, &[], false), Step::Go, "loaded already");
    }

    #[test]
    fn pauses_under_the_line_by_unloading_only_its_own_minds() {
        let mine = ["qwen3:14b".to_string(), "embeddinggemma".to_string()];
        let loaded = [("qwen3:14b", 10 * GB), ("embeddinggemma:latest", GB), ("pebble-4b", 4 * GB)];
        assert_eq!(step(&mac(12, &loaded), "qwen3:14b", 10 * GB, &mine, true), Step::Go);
        let Step::Pause(unloaded, why) = step(&mac(8, &loaded), "embeddinggemma", GB, &mine, true) else { panic!() };
        assert_eq!(unloaded, ["qwen3:14b", "embeddinggemma:latest"]);
        assert_eq!(why, "8% is free, so it unloaded qwen3:14b and embeddinggemma:latest");
        // Unloaded, it goes on only once its Mind fits again with room to spare.
        assert!(matches!(step(&mac(52, &[]), "qwen3:14b", 10 * GB, &mine, true), Step::Wait(_)));
    }

    #[test]
    fn other_jobs_hold_it_back_only_before_it_starts() {
        let busy = Seen { jobs: others(&processes(PS), 702, &[710, 711])[..1].to_vec(), ..mac(90, &[]) };
        let Step::Wait(why) = step(&busy, "qwen3:14b", 10 * GB, &[], false) else { panic!() };
        assert_eq!(why, "a build (rustc --crate-name ukoo_engine --edition=2024, pid 720) to finish");
        assert_eq!(step(&busy, "qwen3:14b", 10 * GB, &[], true), Step::Go);
    }

    #[test]
    fn a_name_without_a_tag_is_latest() {
        assert!(same("embeddinggemma", "embeddinggemma:latest"));
        assert!(!same("qwen3:8b", "qwen3:14b"));
    }
}
