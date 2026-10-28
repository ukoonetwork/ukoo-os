use std::cell::Cell;
use std::fs::{File, OpenOptions};
use std::io::{IsTerminal, Write};
use std::os::fd::AsRawFd;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use jiff::{Timestamp, Zoned};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::sync::mpsc;

use crate::ears::{self, Ears, Heard};
use crate::memory::recall;
use crate::memory::store::{CONVERSATION_GAP, Speaker, Store};
use crate::memory::upkeep::{self, Summarized};
use crate::mind::{self, Body, Mind};
use crate::mouth::{Clauses, Mouth};
use crate::ollama::{Client, Message};
use crate::page::{self, FromPage, Page};
use crate::rover::{self, Rover};

// The voice models live beside the engine, in ukoo-os/models.
const MODELS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../models");
// Listening ends after this long with nothing said, as if someone had said "mind your business".
const LISTEN_FOR: Duration = Duration::from_secs(30);
// Plenty for anything said aloud; a pasted page would crowd the conversation out of the context.
const MOST_CHARS: usize = 1_000;

/// The current conversation as the Mind saw it, after any turns carried over from the one before: each message
/// as sent, memories included, and each reply exactly as written. Replaying the same bytes lets Ollama reuse the prompt it has already read.
#[derive(Default)]
struct Seen {
    conversation: Option<i64>,
    messages: Vec<Message>,
}

#[derive(clap::Args)]
pub struct Args {
    /// The model that thinks and talks
    #[arg(long, default_value = "qwen3:14b")]
    mind: String,
}

pub async fn run(store: &Store, ollama: &Client, embedder: &str, db: &Path, args: Args, voice: bool) -> Result<()> {
    let _lock = lock(db)?;
    let (page, mut from_page, serving) = match Page::serve().await {
        Ok((page, from_page)) => (Some(page), Some(from_page), format!("Face: {}", page::URL)),
        Err(e) => (None, None, format!("No face page: {e:#}")),
    };
    let face = page.clone();
    let screen = Screen::new(page, voice);
    // Pebble is offered the skills of whatever body answers, and none when nothing does.
    let (body, rover, mut reports, found) = match Rover::connect(rover::ROSBRIDGE).await {
        Ok((rover, body, reports)) => {
            let found = format!("Body: the simulator's rover ({}; {} places)", body.skills.join(", "), body.places.len());
            (Body::Rover(body), Some(rover), Some(reports), found)
        }
        // Nothing listening is the usual case; anything else is worth reading.
        Err(e) if e.to_string().starts_with("nothing at") || e.to_string().starts_with("no answer") => {
            (Body::Nothing, None, None, "Body: none connected; sim/run.sh starts the simulator's rover".to_string())
        }
        Err(e) => (Body::Nothing, None, None, format!("Body: none connected ({e:#})")),
    };
    let mind = Mind::new(ollama, &args.mind, body).await?;
    ollama.capabilities(embedder).await?;

    let (conversations, facts) = store.counts()?;
    screen.line(&format!("{} · Ukoo OS · mind {}", mind::NAME, mind.model));
    screen.note(&format!("Memory: {} ({conversations} conversations, {facts} facts)", db.display()));
    screen.note(&found);
    screen.note(&serving);
    let mouth = if voice {
        match Mouth::new(Path::new(MODELS)) {
            Ok(mouth) => Some(Arc::new(mouth)),
            Err(e) => {
                screen.note(&format!("No voice: {e:#}"));
                None
            }
        }
    } else {
        None
    };
    let (ears, mut hearing) = match &mouth {
        Some(mouth) => match Ears::start(Path::new(MODELS), mouth.clone()).await {
            Ok((ears, hearing)) => {
                screen.note(&format!("Hearing: {}, Whisper large-v3-turbo", ears.microphone));
                (Some(ears), Some(hearing))
            }
            Err(e) => {
                screen.note(&format!("No hearing: {e:#}"));
                (None, None)
            }
        },
        None => (None, None),
    };
    if let (Some(face), Some(mouth)) = (face, &mouth) {
        watch_face(face, mouth.clone(), screen.replying.clone(), ears.as_ref().map(|ears| ears.awake.clone()));
    }
    let status = Status {
        mind: mind.model.clone(),
        body: found.trim_start_matches("Body: ").to_string(),
        voice: match (&mouth, &ears, voice) {
            (Some(_), Some(_), _) => "Kokoro speaks, Whisper hears".to_string(),
            (Some(_), None, _) => "Kokoro speaks; no hearing".to_string(),
            (None, _, true) => "unavailable".to_string(),
            (None, _, false) => "off: ukoo talk turns it on".to_string(),
        },
        voiced: ears.is_some(),
    };
    status.show(&screen, store)?;
    screen.note("Waking up…");
    let (system, hi) = (mind.system_prompt(&Zoned::now(), &store.preferences(mind::MOST_PREFERENCES)?), ["hi".to_string()]);
    tokio::try_join!(mind.warm_up(ollama, &system), ollama.embed(embedder, &hi))?;

    // Summaries are what recall searches, so earlier conversations get theirs before anything is asked.
    store.end_if_silent(Timestamp::now().as_second())?;
    let waiting = store.unsummarized()?.len();
    if waiting > 0 {
        screen.note(&format!("Summarizing {waiting} earlier conversation{}…", if waiting == 1 { "" } else { "s" }));
        screen.upkept(upkeep::catch_up(store, ollama, &mind, embedder).await);
        status.show(&screen, store)?;
    }
    let mut quiet_since = Timestamp::now().as_second();
    let mut seen = Seen::default();
    if let Some(open) = store.open_conversation()? {
        screen.note(&format!("Carrying on the conversation from {} ({} turns).", clock(open.started_at), open.turns));
        quiet_since = open.last_turn_at;
    }
    screen.note("Type to talk. /new ends the conversation, /quit leaves.");
    let parts = Parts { store, ollama, mind: &mind, rover: rover.as_ref(), mouth: mouth.as_deref(), embedder, screen: &screen };

    if ears.is_some() {
        screen.note("Asleep: press Enter on an empty line, or Talk on the page, to wake Pebble.");
    }
    let mut listen_until = Instant::now() + LISTEN_FOR;
    let mut lines = BufReader::new(tokio::io::stdin()).lines();
    loop {
        screen.prompt();
        let line = loop {
            let pending = store.open_conversation()?.is_some() || !store.unsummarized()?.is_empty();
            tokio::select! {
                line = lines.next_line() => break line?.map(|line| (line, true, Instant::now())),
                done = upkeep_when_quiet(store, ollama, &mind, embedder, quiet_since), if pending => {
                    screen.clear_prompt();
                    screen.upkept(done);
                    status.show(&screen, store)?;
                    // A whole quiet spell before the next try, so a failure can't spin.
                    quiet_since = Timestamp::now().as_second();
                    screen.prompt();
                }
                Some(from) = next(&mut from_page) => match from {
                    FromPage::Said(said) => {
                        screen.clear_prompt();
                        break Some((said, false, Instant::now()));
                    }
                    FromPage::Wake => {
                        screen.clear_prompt();
                        wake(&ears, &mouth, &screen);
                        listen_until = Instant::now() + LISTEN_FOR;
                        screen.prompt();
                    }
                },
                Some(heard) = next(&mut hearing) => match heard {
                    Heard::Words { text, .. } if ears::asks_for_quiet(&text) => {
                        screen.clear_prompt();
                        screen.note(&format!("Heard \"{text}\""));
                        go_to_sleep(&ears, &mouth, &screen, "Asleep. Nothing is heard or kept until you wake Pebble.");
                        screen.prompt();
                    }
                    Heard::Words { text, ended, took } => {
                        screen.clear_prompt();
                        screen.note(&format!("Heard in {:.2} s", took.as_secs_f64()));
                        break Some((text, false, ended - ears::END_OF_SPEECH));
                    }
                    Heard::Failed(e) => {
                        screen.clear_prompt();
                        screen.note(&format!("Didn't catch that: {e}"));
                        screen.prompt();
                    }
                },
                _ = tokio::time::sleep_until(listen_until.into()), if is_awake(&ears) => {
                    if mouth.as_ref().is_some_and(|mouth| mouth.busy()) {
                        listen_until = Instant::now() + LISTEN_FOR;
                    } else {
                        screen.clear_prompt();
                        go_to_sleep(&ears, &mouth, &screen, "Asleep after 30 s of quiet.");
                        screen.prompt();
                    }
                }
                Some(report) = next(&mut reports) => {
                    screen.clear_prompt();
                    screen.note(&report);
                    screen.prompt();
                }
            }
        };
        let Some((line, typed_here, start)) = line else {
            break;
        };
        let said = line.trim();
        if said.is_empty() {
            wake(&ears, &mouth, &screen);
            listen_until = Instant::now() + LISTEN_FOR;
            continue;
        }
        screen.heard(said, typed_here);
        match said {
            "/quit" | "/exit" => break,
            "/new" => match store.open_conversation()? {
                Some(open) => {
                    store.end_conversation(open.id)?;
                    screen.note("Summarizing…");
                    screen.upkept(upkeep::catch_up(store, ollama, &mind, embedder).await);
                    status.show(&screen, store)?;
                }
                None => screen.note("There's no conversation going."),
            },
            _ if said.chars().count() > MOST_CHARS => {
                screen.note(&format!("That's too long for one message: {MOST_CHARS} characters at most."));
            }
            _ => {
                if let Err(e) = take_turn(parts, &mut seen, said, start).await {
                    screen.end_reply();
                    screen.note(&format!("Something went wrong: {e:#}"));
                }
                status.show(&screen, store)?;
                listen_until = Instant::now() + LISTEN_FOR;
            }
        }
        quiet_since = Timestamp::now().as_second();
    }
    Ok(())
}

/// What the page's status panel shows.
struct Status {
    mind: String,
    body: String,
    voice: String,
    voiced: bool,
}

impl Status {
    fn show(&self, screen: &Screen, store: &Store) -> Result<()> {
        let (conversations, facts) = store.counts()?;
        screen.to_page(json!({
            "type": "status",
            "mind": self.mind,
            "memory": format!("{conversations} conversations · {facts} facts"),
            "body": self.body,
            "voice": self.voice,
            "voiced": self.voiced,
        }));
        Ok(())
    }
}

/// What every turn talks to.
#[derive(Clone, Copy)]
struct Parts<'a> {
    store: &'a Store,
    ollama: &'a Client,
    mind: &'a Mind,
    rover: Option<&'a Rover>,
    mouth: Option<&'a Mouth>,
    embedder: &'a str,
    screen: &'a Screen,
}

/// One exchange; `start` is when the person finished, so the times count from there.
async fn take_turn(parts: Parts<'_>, seen: &mut Seen, said: &str, start: Instant) -> Result<()> {
    let Parts { store, ollama, mind, rover, mouth, embedder, screen } = parts;
    let now = Zoned::now();
    let at = now.timestamp().as_second();
    let conversation = match store.open_conversation()? {
        Some(open) if at - open.last_turn_at < CONVERSATION_GAP => open.id,
        open => {
            // A conversation that went quiet while upkeep was interrupted gets summarized at the next quiet spell.
            if let Some(open) = open {
                store.end_conversation(open.id)?;
            }
            store.start_conversation(at)?
        }
    };
    // After a restart the history is rebuilt from memory: a reread once, then reused again.
    if seen.conversation != Some(conversation) {
        let (mut turns, own) = (store.carried_over(conversation, mind::HISTORY_BLOCK)?, store.turns(conversation)?);
        if own.is_empty()
            && let Some(first) = turns.first()
        {
            screen.note(&format!("Carried over {} turns from {}.", turns.len(), clock(first.at)));
        }
        turns.extend(own);
        *seen = Seen { conversation: Some(conversation), messages: mind::history(&turns) };
    }
    store.add_turn(conversation, at, Speaker::Person, said, None)?;

    let recall = recall::recall(store, ollama, embedder, said, &now, Some(conversation)).await?;
    if !recall.lines.is_empty() {
        screen.note(&format!("remembered: {}", recall.lines.join(" | ")));
    }
    let asked = Message::user(mind::message(said, &recall.lines));
    let mut messages = vec![Message::system(mind.system_prompt(&now, &store.preferences(mind::MOST_PREFERENCES)?))];
    messages.extend_from_slice(&seen.messages[mind::history_start(&seen.messages)..]);
    messages.push(asked.clone());

    let mut clauses = Clauses::default();
    if let Some(mouth) = mouth {
        mouth.mark();
    }
    screen.ukoo();
    let reply = mind
        .reply(ollama, &messages, start, |piece| {
            screen.piece(piece);
            if let Some(mouth) = mouth {
                clauses.push(piece).iter().for_each(|clause| mouth.say(clause));
            }
        })
        .await?;
    if let (Some(mouth), Some(rest)) = (mouth, clauses.finish()) {
        mouth.say(&rest);
    }
    screen.end_reply();

    let actions = (!reply.actions.is_empty()).then(|| serde_json::to_string(&reply.actions)).transpose()?;
    store.add_turn(conversation, Timestamp::now().as_second(), Speaker::Ukoo, &reply.say, actions.as_deref())?;
    seen.messages.push(asked);
    seen.messages.push(Message::assistant(reply.raw.clone()));
    store.mark_used(&recall.ids(), at)?;

    if let Some(problem) = &reply.problem {
        screen.note(&format!("The reply broke the contract: {problem}"));
    }
    if !reply.actions.is_empty() {
        let chose: Vec<String> = reply.actions.iter().map(ToString::to_string).collect();
        match rover {
            Some(rover) => {
                screen.note(&format!("Doing: {}", chose.join(", ")));
                rover.run(reply.actions);
            }
            None => screen.note(&format!("No body is connected, so this didn't happen: {}", chose.join(", "))),
        }
    }
    let first_word = reply.first_word.map_or("—".to_string(), |t| format!("{:.2} s", t.as_secs_f64()));
    let read = match (reply.prompt_tokens, reply.prefill) {
        (Some(n), Some(t)) => format!("prompt {n} tokens, read in {:.2} s · ", t.as_secs_f64()),
        _ => String::new(),
    };
    let first_sound = match mouth {
        Some(mouth) => {
            // The first clause may still be on its way to the speaker.
            let deadline = Instant::now() + Duration::from_secs(3);
            while mouth.first_sound(start).is_none() && mouth.busy() && Instant::now() < deadline {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            mouth.first_sound(start).map_or(" · first sound —".to_string(), |t| format!(" · first sound {:.2} s", t.as_secs_f64()))
        }
        None => String::new(),
    };
    screen.to_page(json!({
        "type": "timing",
        "recall_ms": recall.took.as_millis() as u64,
        "first_word": reply.first_word.map(|t| t.as_secs_f64()),
        "first_sound": mouth.and_then(|m| m.first_sound(start)).map(|t| t.as_secs_f64()),
        "done": reply.done.as_secs_f64(),
    }));
    screen.note(&format!(
        "recall {} ms · {read}first word {first_word}{first_sound} · done {:.1} s",
        recall.took.as_millis(),
        reply.done.as_secs_f64(),
    ));
    Ok(())
}

async fn upkeep_when_quiet(
    store: &Store,
    ollama: &Client,
    mind: &Mind,
    embedder: &str,
    quiet_since: i64,
) -> Result<Vec<Result<Summarized>>> {
    let wait = quiet_since + CONVERSATION_GAP - Timestamp::now().as_second();
    if wait > 0 {
        tokio::time::sleep(Duration::from_secs(wait as u64)).await;
    }
    upkeep::catch_up(store, ollama, mind, embedder).await
}

/// With a voice, the face follows the sound: speaking while there's any, thinking while a reply is being written.
fn watch_face(page: Page, mouth: Arc<Mouth>, replying: Arc<AtomicBool>, awake: Option<Arc<AtomicBool>>) {
    tokio::spawn(async move {
        let mut shown = "";
        loop {
            let state = if mouth.busy() {
                "speaking"
            } else if replying.load(Ordering::SeqCst) {
                "thinking"
            } else {
                match &awake {
                    Some(awake) if awake.load(Ordering::SeqCst) => "listening",
                    Some(_) => "asleep",
                    None => "idle",
                }
            };
            if state != shown {
                page.send(json!({ "type": "state", "state": state }));
                shown = state;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    });
}

fn is_awake(ears: &Option<Ears>) -> bool {
    ears.as_ref().is_some_and(|ears| ears.awake.load(Ordering::SeqCst))
}

/// Starts listening, with a beep so people know it can hear them.
fn wake(ears: &Option<Ears>, mouth: &Option<Arc<Mouth>>, screen: &Screen) {
    if let Some(ears) = ears
        && !ears.awake.swap(true, Ordering::SeqCst)
    {
        if let Some(mouth) = mouth {
            mouth.beep();
        }
        screen.note("Listening. Say \"mind your business\" when you're done.");
    }
}

/// Stops listening, with a soft tone: from here nothing said is transcribed or kept.
fn go_to_sleep(ears: &Option<Ears>, mouth: &Option<Arc<Mouth>>, screen: &Screen, why: &str) {
    if let Some(ears) = ears
        && ears.awake.swap(false, Ordering::SeqCst)
    {
        if let Some(mouth) = mouth {
            mouth.soft_tone();
        }
        screen.note(why);
    }
}

/// The next message on a channel that may not exist; never, when it doesn't.
async fn next<T>(channel: &mut Option<mpsc::UnboundedReceiver<T>>) -> Option<T> {
    match channel {
        Some(channel) => channel.recv().await,
        None => std::future::pending().await,
    }
}

/// Held while the chat runs: two chats on one memory would both summarize the same conversations.
fn lock(db: &Path) -> Result<File> {
    let mut path = db.as_os_str().to_owned();
    path.push(".lock");
    let file = OpenOptions::new().create(true).truncate(false).write(true).open(&path)?;
    // std's File::try_lock needs Rust 1.89, and this toolchain is 1.88.
    // SAFETY: flock only reads the descriptor, which `file` keeps open.
    if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        let e = std::io::Error::last_os_error();
        if e.kind() == std::io::ErrorKind::WouldBlock {
            bail!("{} is already running in another chat; close that one first", mind::NAME);
        }
        return Err(e.into());
    }
    Ok(file)
}

/// "09:12" today, "Tue 27 Oct 09:12" on other days.
pub fn clock(at: i64) -> String {
    let Ok(at) = Timestamp::from_second(at) else {
        return "?".to_string();
    };
    let at = at.to_zoned(jiff::tz::TimeZone::system());
    let format = if at.date() == Zoned::now().date() { "%H:%M" } else { "%a %-d %b %H:%M" };
    at.strftime(format).to_string()
}

struct Screen {
    color: bool,
    typed: bool,
    /// The face page, which gets everything the terminal shows.
    page: Option<Page>,
    /// From the start of a reply to its end; with a voice, the face follows this and the sound instead.
    replying: Arc<AtomicBool>,
    voiced: bool,
    spoke: Cell<bool>,
}

impl Screen {
    fn new(page: Option<Page>, voiced: bool) -> Self {
        Self {
            color: std::io::stdout().is_terminal(),
            typed: std::io::stdin().is_terminal(),
            page,
            replying: Arc::new(AtomicBool::new(false)),
            voiced,
            spoke: Cell::new(false),
        }
    }

    fn to_page(&self, event: Value) {
        if let Some(page) = &self.page {
            page.send(event);
        }
    }

    fn state(&self, state: &str) {
        if self.voiced {
            return;
        }
        self.to_page(json!({ "type": "state", "state": state }));
    }

    fn line(&self, text: &str) {
        println!("{text}");
    }

    fn note(&self, text: &str) {
        let pad = " ".repeat(speaker_label(Speaker::Person).len() + 3);
        if self.color {
            println!("\x1b[2m{pad}{text}\x1b[0m");
        } else {
            println!("{pad}{text}");
        }
        self.to_page(json!({ "type": "note", "text": text }));
    }

    fn remembered(&self, done: &Summarized) {
        let learned = match done.learned {
            0 => String::new(),
            1 => ", 1 new fact".to_string(),
            n => format!(", {n} new facts"),
        };
        let dropped = if done.dropped > 0 { format!(", {} without evidence dropped", done.dropped) } else { String::new() };
        let gist = if done.gist.is_empty() { "nothing worth keeping" } else { &done.gist };
        self.note(&format!("Remembered c{}: {gist}{learned}{dropped} ({:.1} s)", done.id, done.took.as_secs_f64()));
    }

    /// Each conversation memory upkeep summarized, or why it couldn't.
    fn upkept(&self, outcome: Result<Vec<Result<Summarized>>>) {
        for done in outcome.unwrap_or_else(|e| vec![Err(e)]) {
            match done {
                Ok(done) => self.remembered(&done),
                Err(e) => self.note(&format!("Memory upkeep failed: {e:#}")),
            }
        }
    }

    fn prompt(&self) {
        if self.typed {
            print!("{} › ", speaker_label(Speaker::Person));
            std::io::stdout().flush().ok();
        }
    }

    /// Wipes the waiting prompt so a note can take its line.
    fn clear_prompt(&self) {
        if self.typed && self.color {
            print!("\r\x1b[2K");
        }
    }

    /// The person's words: the terminal repeats them unless they were typed into it, and the page always shows them.
    fn heard(&self, said: &str, typed_here: bool) {
        if !(typed_here && self.typed) {
            println!("{} › {said}", speaker_label(Speaker::Person));
        }
        self.to_page(json!({ "type": "you", "text": said }));
    }

    fn ukoo(&self) {
        print!("{} › ", speaker_label(Speaker::Ukoo));
        std::io::stdout().flush().ok();
    }

    fn piece(&self, text: &str) {
        print!("{text}");
        std::io::stdout().flush().ok();
        if !self.spoke.replace(true) {
            self.state("speaking");
        }
        self.to_page(json!({ "type": "pebble", "piece": text }));
    }

    fn end_reply(&self) {
        println!();
        self.replying.store(false, Ordering::SeqCst);
        self.to_page(json!({ "type": "pebble_end" }));
        self.state("idle");
    }
}

/// "you" or the robot's name, padded to the same width so the lines line up.
pub fn speaker_label(speaker: Speaker) -> String {
    let name = mind::NAME.to_lowercase();
    let who = if speaker == Speaker::Ukoo { name.as_str() } else { "you" };
    format!("{who:<width$}", width = name.len().max(3))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_chat_on_the_same_memory_is_refused() {
        let db = std::env::temp_dir().join(format!("ukoo-lock-{}.sqlite", std::process::id()));
        let first = lock(&db).unwrap();
        assert!(lock(&db).is_err());
        drop(first);
        lock(&db).unwrap();
        std::fs::remove_file(db.with_extension("sqlite.lock")).unwrap();
    }
}
