use std::cell::Cell;
use std::fs::{File, OpenOptions};
use std::io::{IsTerminal, Write};
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use jiff::{Timestamp, Zoned};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::sync::mpsc;

use crate::chatty::{self, Chatty, Topic};
use crate::ears::{self, Ears, Heard};
use crate::eyes::{self, Eyes, Look};
use crate::guardian::{self, Claim};
use crate::memory::store::{CONVERSATION_GAP, Speaker, Store};
use crate::memory::{recall, speech};
use crate::memory::upkeep::{self, Summarized};
use crate::mind::{self, Abilities, Body, Mind, Reply};
use crate::mouth::{Clauses, Mouth};
use crate::ollama::{Client, Message};
use crate::page::{self, FromPage, Page};
use crate::rover::{self, Rover};
use crate::show::Lookups;
use crate::skills::{ShowKind, Skill, Switch};

// Where the memory keeps how fast Pebble speaks, as a share of Kokoro's normal pace.
const VOICE_SPEED: &str = "voice_speed";
// The voice models live beside the engine, in ukoo-os/models.
pub(crate) const MODELS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../models");
// What Pebble says when it said it would do something and, asked again, still wouldn't.
const NOT_DOING: &str = "Actually, I'm not doing that.";
// Listening ends after this long with nothing said, as if someone had said "go to sleep".
const LISTEN_FOR: Duration = Duration::from_secs(30);
// Plenty for anything said aloud; a pasted page would crowd the conversation out of the context.
const MOST_CHARS: usize = 1_000;
// How often chatty mode looks to see whether a line is due, and whether one has been answered.
const LINE_CHECK: Duration = Duration::from_secs(5);
const ANSWER_CHECK: Duration = Duration::from_millis(250);

/// The current conversation as the Mind saw it, after any turns carried over from the one before: each message
/// as sent, memories included, and each reply exactly as written. Replaying the same bytes lets Ollama reuse the prompt it has already read.
#[derive(Default)]
struct Seen {
    conversation: Option<i64>,
    messages: Vec<Message>,
    /// The last look. Its note goes with messages while it's fresh but stays out of them here, so an old one can't
    /// answer for the room as it is now.
    look: Option<Look>,
}

/// A line Pebble started itself, while it waits for an answer. It's saved only once someone answers, so lines to an
/// empty room leave nothing behind and can't keep a conversation open.
struct Started {
    text: String,
    at: i64,
    called: bool,
}

/// What a reply asked for, beyond moving a body.
#[derive(Default)]
struct Chose {
    sleep: bool,
    chatty: Option<Switch>,
}

#[derive(clap::Args)]
pub struct Args {
    /// The model that thinks and talks
    #[arg(long, default_value = mind::MODEL)]
    mind: String,

    /// The model that describes what the camera sees, when sight is on
    #[arg(long, default_value = eyes::MODEL)]
    eyes: String,

    /// Seconds between chatty lines, whatever the usual waits and hours, for trying it out
    #[arg(long, hide = true)]
    line_every: Option<i64>,

    /// A photo to look at instead of the camera's, with sight on for this run, for trying it out
    #[arg(long, hide = true)]
    photo: Option<PathBuf>,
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
    ollama.capabilities(embedder).await?;
    // Sight is the computer's camera, so it's for Pebble with no body; a body looks with its own.
    let (eyes, sight) = match (&body, eyes::is_on(store)? || args.photo.is_some()) {
        (_, false) => (None, "off: `ukoo sight on` turns it on".to_string()),
        (Body::Rover(_), true) => (None, "off while a body is connected".to_string()),
        (Body::Nothing, true) => match ollama.capabilities(&args.eyes).await {
            Ok(_) => (Some(Eyes::new(&args.eyes, args.photo.clone())), format!("the camera, described by {} when Pebble looks", args.eyes)),
            Err(e) => (None, format!("off: {e:#}")),
        },
    };

    let (conversations, facts) = store.counts()?;
    screen.line(&format!("{} · Ukoo OS · mind {}", mind::NAME, args.mind));
    screen.note(&format!("Memory: {} ({conversations} conversations, {facts} facts)", db.display()));
    screen.note(&found);
    screen.note(&format!("Sight: {sight}"));
    screen.note(&serving);
    let mouth = if voice {
        match Mouth::new(Path::new(MODELS)) {
            Ok(mouth) => {
                if let Some(speed) = store.setting(VOICE_SPEED)?.and_then(|speed| speed.parse().ok()) {
                    mouth.set_speed(speed);
                    screen.note(&format!("Speaking at {:.1} of Kokoro's pace, as asked before.", mouth.speed()));
                }
                Some(Arc::new(mouth))
            }
            Err(e) => {
                screen.note(&format!("No voice: {e:#}"));
                None
            }
        }
    } else {
        None
    };
    // The body's place names go to Whisper as words to expect: from the speakers, "blue tent" came out "blue tanned".
    let expect = match &body {
        Body::Rover(rover) => {
            let places: Vec<String> = rover.place_names().iter().filter(|&&p| p != "user").map(|p| p.replace('_', " ")).collect();
            format!("Places: {}.", places.join(", "))
        }
        Body::Nothing => String::new(),
    };
    let (ears, mut hearing) = match &mouth {
        Some(mouth) => match Ears::start(Path::new(MODELS), mouth.clone(), expect, Some(&db.with_file_name("keywords").join("detector.onnx")), rover.as_ref().map(Rover::brake)).await {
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
    let can = Abilities { hear: ears.is_some(), see: eyes.is_some(), show: face.is_some() };
    let mind = Mind::new(ollama, &args.mind, body, can).await?;
    let calling = Arc::new(AtomicBool::new(false));
    if let (Some(face), Some(mouth)) = (face, &mouth) {
        let awake = ears.as_ref().map(|ears| ears.awake.clone());
        watch_face(face, mouth.clone(), screen.replying.clone(), screen.looking.clone(), awake, calling.clone());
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

    // Summaries are what recall searches, so earlier conversations get theirs before anything is asked.
    store.end_if_silent(Timestamp::now().as_second())?;
    let waiting = store.unsummarized()?.len();
    if waiting > 0 {
        screen.note(&format!("Summarizing {waiting} earlier conversation{}…", if waiting == 1 { "" } else { "s" }));
        screen.upkept(upkeep::catch_up(store, ollama, &mind, embedder).await);
        status.show(&screen, store)?;
    } else if store.setting(upkeep::PROFILE)?.is_none() && store.counts()?.1 > 0 {
        screen.note("Writing what Pebble keeps in mind about you…");
        screen.upkept(upkeep::catch_up(store, ollama, &mind, embedder).await);
    }
    let mut quiet_since = Timestamp::now().as_second();
    let mut seen = Seen::default();
    if let Some(open) = store.open_conversation()? {
        screen.note(&format!("Carrying on the conversation from {} ({} turns).", clock(open.started_at), open.turns));
        quiet_since = open.last_turn_at;
        seen = remembered(store, open.id, &screen)?;
    }
    // Last, since summarizing replaces what Ollama has read: after a restart, rereading a long conversation took 3.6 s.
    let (system, hi) = (mind.system_prompt(&Zoned::now(), &store.preferences(mind::MOST_PREFERENCES)?, &upkeep::profile(store)?), ["hi".to_string()]);
    let history = &seen.messages[mind::history_start(&seen.messages)..];
    tokio::try_join!(mind.warm_up(ollama, &system, history), ollama.embed(embedder, &hi))?;
    screen.note("Type to talk. /new ends the conversation, /quit leaves.");
    let lookups = Lookups::new()?;
    let parts = Parts { store, ollama, mind: &mind, rover: rover.as_ref(), eyes: eyes.as_ref(), lookups: &lookups, mouth: mouth.as_deref(), embedder, screen: &screen };

    if let Some(ears) = &ears {
        let name = if ears.hears_its_name { "say \"Pebble\", " } else { "" };
        screen.note(&format!("Asleep: {name}press Enter on an empty line, or Talk on the page, to wake Pebble."));
    }
    let (mut listen_until, mut dropped_shown) = (Instant::now() + LISTEN_FOR, 0);
    // Off after every restart: it's never saved, so a power cut can't bring Pebble back listening.
    let (mut chatty, mut started): (Option<Chatty>, Option<Started>) = (None, None);
    // Someone talked over Pebble's last reply, and not to it, so what's heard next isn't an answer to it either.
    // Without this, each reply to a TV opened the window for the next.
    let mut talked_over = false;
    // In a conversation Pebble gives way once when talked over, the way it does outside chatty mode. Twice running
    // takes its name, or it would give way to a TV for ever.
    let mut gave_way = false;
    let mut lines = BufReader::new(tokio::io::stdin()).lines();
    loop {
        screen.prompt();
        let mut giving_way = false;
        let line = loop {
            let pending = store.open_conversation()?.is_some() || !store.unsummarized()?.is_empty();
            if let Some(ears) = &ears {
                ears.strict.store(chatty.is_some() && (gave_way || started.is_some()), Ordering::SeqCst);
            }
            tokio::select! {
                line = lines.next_line() => break line?.map(|line| (line, true, Instant::now(), None)),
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
                        break Some((said, false, Instant::now(), None));
                    }
                    // Someone writing a long reply on the page is still in the conversation.
                    FromPage::Typing => {
                        if is_awake(&ears) {
                            listen_until = listen_until.max(Instant::now() + LISTEN_FOR);
                        }
                    }
                    FromPage::Wake => {
                        screen.clear_prompt();
                        wake(&ears, &mouth, &screen);
                        listen_until = Instant::now() + LISTEN_FOR;
                        screen.prompt();
                    }
                    FromPage::Hush => {
                        if let Some(mouth) = mouth.as_ref().filter(|mouth| mouth.busy()) {
                            mouth.hush();
                            keep_what_was_said(store, &mut seen, mouth)?;
                            screen.clear_prompt();
                            screen.note("Stopped talking.");
                            screen.prompt();
                        }
                        listen_until = Instant::now() + LISTEN_FOR;
                        if started.take().is_some() {
                            calling.store(false, Ordering::SeqCst);
                            if let Some(mode) = &mut chatty {
                                mode.no_answer(Timestamp::now().as_second(), roll());
                            }
                        }
                    }
                },
                Some(heard) = next(&mut hearing) => match heard {
                    Heard::Words { text, ended, took, lasted, over, sound } => {
                        screen.clear_prompt();
                        if let Some(ears) = &ears {
                            let dropped = ears.dropped.load(Ordering::SeqCst);
                            if dropped > dropped_shown {
                                screen.note(&format!("The microphone lost sound {} times: the Mac is too busy, so words can go missing.", dropped - dropped_shown));
                                dropped_shown = dropped;
                            }
                        }
                        // With the ears left open, only what's meant for Pebble is a turn, and its own voice never is.
                        let (ago, quiet) = (ended.elapsed(), mouth.as_ref().map_or(Duration::ZERO, |mouth| mouth.quiet_for()));
                        let own_voice = mouth.as_ref().is_some_and(|mouth| ears::repeats(&text, &mouth.saying()));
                        if std::env::var_os("UKOO_TRACE").is_some() {
                            screen.note(&format!(
                                "trace: \"{text}\": began {:.1} s ago, ended {:.1} s ago, Pebble quiet {:.1} s, over {over}, talked over {talked_over}, own voice {own_voice}",
                                (ago + lasted).as_secs_f64(),
                                ago.as_secs_f64(),
                                quiet.as_secs_f64(),
                            ));
                        }
                        let for_pebble = chatty.is_none()
                            || (!own_voice
                                && (started.is_some()
                                    || over
                                    || chatty::names_pebble(&text)
                                    || (!talked_over && chatty::is_a_reply(ago + lasted, ago, quiet))));
                        if let Some(mode) = &mut chatty {
                            mode.heard(Timestamp::now().as_second(), roll());
                        }
                        // Talked over, Pebble stops (the ears may have already) and lets them have the turn.
                        if let Some(mouth) = mouth.as_ref().filter(|_| for_pebble || ears::asks_for_quiet(&text)) {
                            mouth.hush();
                            if keep_what_was_said(store, &mut seen, mouth)? {
                                screen.note("Stopped: you started talking.");
                            }
                        }
                        if ears::asks_for_quiet(&text) {
                            screen.note(&format!("Heard \"{text}\""));
                            (chatty, started) = (None, None);
                            calling.store(false, Ordering::SeqCst);
                            go_to_sleep(&ears, &mouth, &screen, &format!("Asleep. {}", unheard(&ears)));
                            screen.prompt();
                        } else if for_pebble {
                            screen.note(&format!("Heard in {:.2} s", took.as_secs_f64()));
                            giving_way = over;
                            break Some((text, false, ended - ears::END_OF_SPEECH, Some(sound)));
                        } else {
                            if !own_voice {
                                screen.note(&chatty::dropped(quiet, talked_over));
                            }
                            screen.prompt();
                        }
                    }
                    Heard::Over => {
                        talked_over = true;
                        if let Some(mode) = &mut chatty {
                            mode.heard(Timestamp::now().as_second(), roll());
                        }
                        screen.clear_prompt();
                        screen.note("Someone talked over Pebble, not to it: dropped.");
                        screen.prompt();
                    }
                    Heard::Failed(e) => {
                        screen.clear_prompt();
                        screen.note(&format!("Didn't catch that: {e}"));
                        screen.prompt();
                    }
                    Heard::Called => {
                        screen.clear_prompt();
                        wake(&ears, &mouth, &screen);
                        listen_until = Instant::now() + LISTEN_FOR;
                        screen.prompt();
                    }
                    // The ears have hushed it already, the moment the word was heard.
                    Heard::Stopped { halted } => {
                        screen.clear_prompt();
                        if let Some(mouth) = &mouth {
                            keep_what_was_said(store, &mut seen, mouth)?;
                        }
                        screen.note(if halted { "Stopped the rover: you said \"stop\"." } else { "Stopped: you said \"stop\"." });
                        listen_until = Instant::now() + LISTEN_FOR;
                        screen.prompt();
                    }
                    Heard::Trace(what) => {
                        screen.clear_prompt();
                        screen.note(&what);
                        screen.prompt();
                    }
                },
                _ = tokio::time::sleep_until(listen_until.into()), if is_awake(&ears) && chatty.is_none() => {
                    // The quiet only counts once Pebble itself has stopped talking, and it isn't quiet while someone is.
                    let quiet = mouth.as_ref().map_or(LISTEN_FOR, |mouth| mouth.quiet_for());
                    if quiet < LISTEN_FOR {
                        listen_until = Instant::now() + (LISTEN_FOR - quiet);
                    } else if ears.as_ref().is_some_and(|ears| ears.speaking.load(Ordering::SeqCst)) {
                        listen_until = Instant::now() + ears::END_OF_SPEECH;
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
                // Memory upkeep goes first: this line would stop it, the way a person speaking does.
                line = next_line(parts, chatty.as_ref()), if chatty.is_some() && started.is_none() && !pending => {
                    screen.clear_prompt();
                    let now = Zoned::now();
                    let at = now.timestamp().as_second();
                    if let Some(mode) = &mut chatty {
                        match line {
                            Ok(Some(text)) => {
                                say_line(parts, &text, false);
                                mode.spoke(&now);
                                started = Some(Started { text, at, called: false });
                            }
                            Ok(None) => mode.nothing_to_say(at, roll()),
                            Err(e) => {
                                screen.note(&format!("Couldn't start a line: {e:#}"));
                                mode.nothing_to_say(at, roll());
                            }
                        }
                    }
                    screen.prompt();
                }
                _ = tokio::time::sleep(ANSWER_CHECK), if started.is_some() => {
                    let quiet = mouth.as_ref().map_or(Duration::MAX, |mouth| mouth.quiet_for());
                    if let (Some(line), Some(mode)) = (started.as_mut(), chatty.as_mut()) {
                        let wait = if line.called { chatty::CALL_WAIT } else { chatty::ANSWER_WAIT };
                        if quiet >= wait {
                            let now = Zoned::now();
                            screen.clear_prompt();
                            if !line.called && mode.may_call(&now) {
                                line.called = true;
                                calling.store(true, Ordering::SeqCst);
                                let name = store.setting(chatty::OWNER_NAME)?;
                                say_line(parts, &chatty::call_out(name.as_deref(), &line.text), true);
                            } else {
                                calling.store(false, Ordering::SeqCst);
                                mode.no_answer(now.timestamp().as_second(), roll());
                                started = None;
                                screen.note("No answer, so Pebble let it go.");
                            }
                            screen.prompt();
                        }
                    }
                }
            }
        };
        let Some((line, typed_here, start, sound)) = line else {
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
            // Spoken, these never reach here. Typed, they're the same off-switch, not something for the Mind to weigh.
            _ if chatty.is_some() && ears::asks_for_quiet(said) => {
                (chatty, started) = (None, None);
                calling.store(false, Ordering::SeqCst);
                go_to_sleep(&ears, &mouth, &screen, &format!("Asleep. {}", unheard(&ears)));
            }
            _ => {
                calling.store(false, Ordering::SeqCst);
                talked_over = false;
                gave_way = giving_way;
                if let Some(ears) = &ears {
                    ears.strict.store(chatty.is_some() && gave_way, Ordering::SeqCst);
                }
                match take_turn(parts, &mut seen, said, start, sound.as_deref(), started.take()).await {
                    Ok(chose) => {
                        let now = Timestamp::now().as_second();
                        if let Some(mode) = &mut chatty {
                            mode.answered(now, roll());
                        }
                        match chose.chatty.or(chatty::asked_for(said)) {
                            Some(Switch::On) if chatty.is_none() => {
                                wake(&ears, &mouth, &screen);
                                chatty = Some(Chatty::new(now, roll(), args.line_every));
                                screen.note("Chatty mode: staying awake and speaking first now and then. \"Go to sleep\" ends it.");
                            }
                            Some(Switch::Off) if chatty.is_some() => {
                                chatty = None;
                                screen.note("Chatty mode off.");
                            }
                            _ => {}
                        }
                        let goodbye = chatty::is_goodbye(said);
                        if let Some(mode) = chatty.as_mut().filter(|_| goodbye) {
                            mode.hush(now);
                            screen.note("Staying awake, and starting nothing for an hour.");
                        } else if chose.sleep {
                            chatty = None;
                            go_to_sleep(&ears, &mouth, &screen, &format!("Asleep, as asked. {}", unheard(&ears)));
                        }
                    }
                    Err(e) => {
                        screen.end_reply();
                        screen.note(&format!("Something went wrong: {e:#}"));
                    }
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
    eyes: Option<&'a Eyes>,
    lookups: &'a Lookups,
    mouth: Option<&'a Mouth>,
    embedder: &'a str,
    screen: &'a Screen,
}

/// One exchange; `start` is when the person finished, so the times count from there. `sound` is what they said, when
/// they said it aloud. `line` is the line Pebble started that this answers, if any.
async fn take_turn(parts: Parts<'_>, seen: &mut Seen, said: &str, start: Instant, sound: Option<&[f32]>, line: Option<Started>) -> Result<Chose> {
    let Parts { store, ollama, mind, rover, eyes, mouth, embedder, screen, .. } = parts;
    let now = Zoned::now();
    let at = now.timestamp().as_second();
    let conversation = match store.open_conversation()? {
        Some(open) if at - open.last_turn_at < CONVERSATION_GAP => open.id,
        open => {
            // A conversation that went quiet while upkeep was interrupted gets summarized at the next quiet spell.
            if let Some(open) = open {
                store.end_conversation(open.id)?;
            }
            store.start_conversation(line.as_ref().map_or(at, |line| line.at))?
        }
    };
    // After a restart the history is rebuilt from memory: a reread once, then reused again.
    if seen.conversation != Some(conversation) {
        *seen = remembered(store, conversation, screen)?;
    }
    if let Some(line) = line {
        store.add_turn(conversation, line.at, Speaker::Ukoo, &line.text, None)?;
        seen.messages.push(Message::assistant(json!({ "say": line.text, "do": [] }).to_string()));
    }
    let turn = store.add_turn(conversation, at, Speaker::Person, said, None)?;
    if let Some(sound) = sound
        && let Err(e) = speech::keep(store, conversation, turn, sound)
    {
        screen.note(&format!("What you said wasn't kept as sound: {e:#}"));
    }

    let recall = recall::recall(store, ollama, embedder, said, &now, Some(conversation)).await?;
    if !recall.lines.is_empty() {
        screen.note(&format!("remembered: {}", recall.lines.join(" | ")));
    }
    let fresh = seen.look.as_ref().filter(|look| look.at.elapsed() < eyes::FRESH_FOR).map(|look| mind::camera_note(&look.note, look.at.elapsed()));
    let asked = Message::user(mind::message(said, &recall.lines, fresh.as_deref()));
    let kept = Message::user(mind::message(said, &recall.lines, None));
    let mut messages = vec![Message::system(mind.system_prompt(&now, &store.preferences(mind::MOST_PREFERENCES)?, &upkeep::profile(store)?))];
    messages.extend_from_slice(&seen.messages[mind::history_start(&seen.messages)..]);
    messages.push(asked);

    let asked_last = seen.messages.iter().rev().find(|m| m.role == "assistant").is_some_and(|m| {
        serde_json::from_str::<Value>(&m.content).ok().and_then(|reply| reply["say"].as_str().map(|say| say.trim_end().ends_with('?'))) == Some(true)
    });
    if let Some(mouth) = mouth {
        mouth.mark();
    }
    screen.ukoo();
    let mut asking = NoSecondQuestion::new(asked_last);
    let Some(mut reply) = speak(parts, &messages, start, &mut asking).await? else {
        return talked_over(parts, seen, conversation, kept, &[]);
    };
    screen.end_reply();
    as_spoken(&mut reply, &asking, screen);

    // Said it would, and didn't: asked once more, so what it said happens, or it says it won't. Saying it's stopping
    // is enough, since stopping is always safe.
    let mut changed = false;
    let checked: Vec<Claim> = [(Claim::Moving, rover.is_some()), (Claim::Stopping, rover.is_some()), (Claim::Looking, eyes.is_some())]
        .into_iter()
        .filter_map(|(claim, on)| on.then_some(claim))
        .collect();
    match guardian::unkept(&reply.say, &reply.actions, &mind.places(), &checked) {
        Some(Claim::Stopping) => {
            reply.actions.push(Skill::Stop {});
            changed = true;
        }
        Some(claim) => {
            screen.note(&format!("Said it's {}, with nothing in \"do\": asking again.", claim.doing()));
            let mut again = messages.clone();
            again.push(Message::assistant(reply.raw.clone()));
            again.push(Message::user(mind::unkept(claim.doing())));
            let kept: Vec<Skill> = mind.reply(ollama, &again, start, |_| {}).await?.actions.into_iter().filter(|skill| claim.kept_by(skill)).collect();
            if kept.is_empty() {
                say_after(parts, NOT_DOING);
                reply.say = format!("{} {NOT_DOING}", reply.say.trim());
            } else {
                reply.actions.extend(kept);
            }
            changed = true;
        }
        None => {}
    }

    // Asked to look, it takes a photo and answers again from what it saw.
    let mut looked = None;
    if let Some(eyes) = eyes.filter(|_| reply.actions.iter().any(|skill| matches!(skill, Skill::Look { .. }))) {
        screen.looking(true);
        let look = eyes.look(ollama, said).await;
        screen.looking(false);
        match &look {
            Ok(look) => screen.note(&format!(
                "Saw in {:.1} s, {:.1} s of it taking the photo: {}",
                (look.photo_took + look.note_took).as_secs_f64(),
                look.photo_took.as_secs_f64(),
                look.note
            )),
            Err(e) => screen.note(&format!("Couldn't look: {e:#}")),
        }
        messages.push(Message::assistant(reply.raw.clone()));
        messages.push(Message::user(mind::after_looking(look.as_ref().ok().map(|look| look.note.as_str()))));
        screen.ukoo();
        let mut answering = NoSecondQuestion::new(asked_last);
        let Some(mut answer) = speak(parts, &messages, start, &mut answering).await? else {
            return talked_over(parts, seen, conversation, kept, &reply.actions);
        };
        screen.end_reply();
        as_spoken(&mut answer, &answering, screen);
        reply.say = format!("{} {}", reply.say.trim(), answer.say.trim()).trim().to_string();
        // One look a turn: another would see the same.
        reply.actions.extend(answer.actions.into_iter().filter(|skill| !matches!(skill, Skill::Look { .. })));
        reply.problem = reply.problem.or(answer.problem);
        reply.done = answer.done;
        reply.raw = json!({ "say": reply.say, "do": reply.actions }).to_string();
        looked = look.ok();
    }

    // Following a remembered preference, it turned chatty mode on at a "hi" and opened the microphone to a video in the
    // room, so "on" counts only when the words are about chatting. Memory keeps what really happened.
    let unasked = reply.actions.iter().any(|skill| matches!(skill, Skill::Chatty { mode: Switch::On })) && !chatty::about_chatting(said);
    // The Guardian has the last word on what a body does: refused moves don't happen, and memory says so.
    let sees = eyes.is_some();
    let moving: Vec<Skill> = reply.actions.iter().filter(|skill| moves(skill, sees)).cloned().collect();
    if let Some(rover) = rover.filter(|_| !moving.is_empty())
        && let Err(refusal) = rover.check(&moving)
    {
        let refused: Vec<String> = moving.iter().map(ToString::to_string).collect();
        screen.note(&format!("The Guardian refused: {}", refused.join(", ")));
        say_after(parts, &refusal);
        reply.say = format!("{} {refusal}", reply.say.trim());
        reply.actions.retain(|skill| !moves(skill, sees));
        changed = true;
    }
    // Put on the face page, or said why not: memory keeps only what was shown.
    if let Some(Skill::Show { kind, query }) = reply.actions.iter().find(|skill| matches!(skill, Skill::Show { .. })).cloned() {
        match show(parts, kind, query.as_deref()).await {
            Ok(what) => screen.note(&format!("Showing {what}.")),
            Err(why) => {
                say_after(parts, &why);
                reply.say = format!("{} {why}", reply.say.trim());
                reply.actions.retain(|skill| !matches!(skill, Skill::Show { .. }));
                changed = true;
            }
        }
    }
    let raw = if unasked || asking.dropped || changed {
        if unasked {
            reply.actions.retain(|skill| !matches!(skill, Skill::Chatty { .. }));
            screen.note("Chatty mode stays off until you ask for it.");
        }
        json!({ "say": reply.say, "do": reply.actions }).to_string()
    } else {
        reply.raw.clone()
    };
    let actions = (!reply.actions.is_empty()).then(|| serde_json::to_string(&reply.actions)).transpose()?;
    store.add_turn(conversation, Timestamp::now().as_second(), Speaker::Ukoo, &reply.say, actions.as_deref())?;
    seen.messages.push(kept);
    seen.messages.push(Message::assistant(raw));
    if looked.is_some() {
        seen.look = looked;
    }
    store.mark_used(&recall.ids(), at)?;

    if let Some(problem) = &reply.problem {
        screen.note(&format!("The reply broke the contract: {problem}"));
    }
    let sleep = reply.actions.iter().any(|skill| matches!(skill, Skill::Sleep {}));
    let chatty = reply.actions.iter().find_map(|skill| match skill {
        Skill::Chatty { mode } => Some(*mode),
        _ => None,
    });
    for skill in &reply.actions {
        if let (Skill::Pace { speed }, Some(mouth)) = (skill, mouth) {
            let now = mouth.pace(*speed);
            store.set_setting(VOICE_SPEED, &format!("{now:.1}"))?;
            screen.note(&format!("Speaking at {now:.1} of Kokoro's pace."));
        }
    }
    let to_do: Vec<Skill> = reply.actions.into_iter().filter(|skill| moves(skill, sees)).collect();
    if !to_do.is_empty() {
        let chose: Vec<String> = to_do.iter().map(ToString::to_string).collect();
        match rover {
            Some(rover) => {
                screen.note(&format!("Doing: {}", chose.join(", ")));
                rover.run(to_do, start);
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
    Ok(Chose { sleep, chatty })
}

/// Streams a reply to the screen and the voice as it's written; none when someone talks over it.
async fn speak(parts: Parts<'_>, messages: &[Message], start: Instant, asking: &mut NoSecondQuestion) -> Result<Option<Reply>> {
    let Parts { ollama, mind, mouth, screen, .. } = parts;
    let mut clauses = Clauses::default();
    let reply = mind.reply(ollama, messages, start, |piece| {
        let out = asking.push(piece);
        if out.is_empty() {
            return;
        }
        screen.piece(&out);
        if let Some(mouth) = mouth {
            clauses.push(&out).iter().for_each(|clause| mouth.say(clause));
        }
    });
    // Talked over mid-reply, the Mind stops writing: dropping the stream ends the request.
    let reply = match mouth {
        Some(mouth) => {
            let hushed = mouth.hushed();
            tokio::pin!(reply, hushed);
            tokio::select! {
                reply = &mut reply => reply?,
                () = &mut hushed => return Ok(None),
            }
        }
        None => reply.await?,
    };
    if let Some(rest) = asking.finish() {
        screen.piece(&rest);
        if let Some(mouth) = mouth {
            clauses.push(&rest).iter().for_each(|clause| mouth.say(clause));
        }
    }
    if let (Some(mouth), Some(rest)) = (mouth, clauses.finish()) {
        mouth.say(&rest);
    }
    Ok(Some(reply))
}

/// Whether a skill is for the body: sleep, pace, chatty and show are Pebble's own, and so is a look through the
/// computer's camera.
fn moves(skill: &Skill, sees: bool) -> bool {
    !matches!(skill, Skill::Sleep {} | Skill::Pace { .. } | Skill::Chatty { .. } | Skill::Show { .. }) && !(sees && matches!(skill, Skill::Look { .. }))
}

// What, asked to show "a map", means the camp the rover drives in.
const THE_CAMP: &[&str] = &["here", "map", "the map", "your map", "a map", "where you are", "where we are", "this place"];
// "Look up who won the match" came out as a picture of "who won the match last night": a picture or a map is of a thing
// or a place, and a question or a whole sentence isn't one.
const NOT_A_THING: &[&str] = &["who", "what", "when", "why", "how", "which", "whose", "did", "does", "won", "news", "score", "latest", "result", "results"];
const MOST_WORDS: usize = 6;

fn asks_a_question(query: &str) -> bool {
    let words: Vec<String> = query.split_whitespace().map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase()).collect();
    words.len() > MOST_WORDS || words.iter().any(|w| NOT_A_THING.contains(&w.as_str()))
}

/// Puts what a show asks for on the face page, and says what; Pebble's words for why not, when it can't.
async fn show(parts: Parts<'_>, kind: ShowKind, query: Option<&str>) -> Result<String, String> {
    let Parts { rover, eyes, lookups, screen, .. } = parts;
    let query = query.map(str::trim).filter(|query| !query.is_empty());
    let camp = |query: &str| query.to_lowercase().contains("camp") || THE_CAMP.contains(&query.to_lowercase().as_str());
    let looked_up = |found: anyhow::Result<Value>, failed: String| {
        found.map_err(|e| {
            screen.note(&format!("{failed} ({e:#})"));
            failed
        })
    };
    if query.is_some_and(asks_a_question) && kind != ShowKind::Camera {
        return Err("I can only show pictures and maps, not look things up.".into());
    }
    let (card, what) = match (kind, query, rover) {
        (ShowKind::Camera, _, _) => match eyes {
            Some(eyes) => (looked_up(eyes.snapshot().await, "My camera didn't work.".into())?, "the camera's photo".to_string()),
            None => return Err("My camera's off.".into()),
        },
        (ShowKind::Map, None, Some(rover)) => (rover.camp(), "the camp".to_string()),
        (ShowKind::Map, Some(query), Some(rover)) if camp(query) => (rover.camp(), "the camp".to_string()),
        (ShowKind::Map, Some(query), _) => (looked_up(lookups.place(query).await, format!("I couldn't find a map of {query}."))?, format!("a map of {query}")),
        (ShowKind::Image, Some(query), _) => {
            (looked_up(lookups.picture(query).await, format!("I couldn't find a picture of {query}."))?, format!("a picture of {query}"))
        }
        (ShowKind::Map, None, None) => return Err("A map of where?".into()),
        (ShowKind::Image, None, _) => return Err("A picture of what?".into()),
    };
    if !screen.watched() {
        screen.note(&format!("Nothing has the face page open to show it on: {}", page::URL));
    }
    let shown = screen.show(card.clone());
    // The rover moves on the camp's map until something else is shown, for two minutes at most.
    if card["kind"] == "camp"
        && let (Some(rover), Some(page)) = (rover, screen.page.clone())
    {
        let (tracker, showing) = (rover.tracker(), screen.shown.clone());
        tokio::spawn(async move {
            for _ in 0..240 {
                tokio::time::sleep(Duration::from_millis(500)).await;
                if showing.load(Ordering::SeqCst) != shown {
                    break;
                }
                page.send(tracker.now());
            }
        });
    }
    Ok(what)
}

/// A line the engine adds after the Mind's reply, spoken once the reply has been.
fn say_after(parts: Parts<'_>, text: &str) {
    let Parts { mouth, screen, .. } = parts;
    screen.ukoo();
    screen.piece(text);
    screen.end_reply();
    if let Some(mouth) = mouth {
        mouth.say(text);
    }
}

/// Memory keeps a reply as it was spoken: without a closing question that was left off.
fn as_spoken(reply: &mut Reply, asking: &NoSecondQuestion, screen: &Screen) {
    if asking.dropped {
        reply.say = asking.said.trim().to_string();
        if std::env::var_os("UKOO_TRACE").is_some() {
            screen.note("trace: left off a closing question, after one last time");
        }
    }
}

/// Talked over mid-reply: memory keeps what Pebble got out, and what it did.
fn talked_over(parts: Parts<'_>, seen: &mut Seen, conversation: i64, asked: Message, did: &[Skill]) -> Result<Chose> {
    let Parts { store, mouth, screen, .. } = parts;
    screen.end_reply();
    seen.messages.push(asked);
    let said = mouth.and_then(Mouth::cut_off).and_then(|said| cut_short(&said));
    if said.is_some() || !did.is_empty() {
        let actions = (!did.is_empty()).then(|| serde_json::to_string(did)).transpose()?;
        let said = said.unwrap_or_default();
        store.add_turn(conversation, Timestamp::now().as_second(), Speaker::Ukoo, &said, actions.as_deref())?;
        seen.messages.push(Message::assistant(json!({ "say": said, "do": did }).to_string()));
    }
    screen.note("Stopped: you started talking.");
    Ok(Chose::default())
}

/// Waits until a line is due, then works out what to say: none when nothing is worth saying.
async fn next_line(parts: Parts<'_>, chatty: Option<&Chatty>) -> Result<Option<String>> {
    let Some(chatty) = chatty else {
        return std::future::pending().await;
    };
    while !chatty.may_speak(&Zoned::now()) {
        tokio::time::sleep(LINE_CHECK).await;
    }
    let Parts { store, ollama, mind, .. } = parts;
    let now = Zoned::now();
    let at = now.timestamp().as_second();
    let asked: Vec<Option<i64>> = (0..chatty::QUESTIONS.len())
        .map(|i| Ok(store.setting(&chatty::asked_setting(i))?.and_then(|at| at.parse().ok())))
        .collect::<Result<_>>()?;
    match chatty::pick(&store.facts_to_raise(at - chatty::NOT_AGAIN)?, &asked, &now, roll()) {
        Some(Topic::Fact { id, text }) => {
            let system = mind.system_prompt(&now, &store.preferences(mind::MOST_PREFERENCES)?, &upkeep::profile(store)?);
            let line = mind.bring_up(ollama, &system, &text, chatty.quiet_minutes(at), &now).await?;
            store.mark_raised(id, at)?;
            Ok(Some(line))
        }
        Some(Topic::Question(question)) => {
            store.set_setting(&chatty::asked_setting(question), &at.to_string())?;
            Ok(Some(chatty::QUESTIONS[question].to_string()))
        }
        None => Ok(None),
    }
}

/// Says a line Pebble started itself, on the screen and aloud.
fn say_line(parts: Parts<'_>, text: &str, loud: bool) {
    let Parts { mouth, screen, .. } = parts;
    screen.ukoo();
    screen.piece(text);
    screen.end_reply();
    if let Some(mouth) = mouth {
        mouth.mark();
        if loud {
            mouth.say_loud(text);
        } else {
            mouth.say(text);
        }
    }
}

/// A little chance for chatty mode's timing, from the clock.
fn roll() -> u32 {
    Timestamp::now().subsec_nanosecond() as u32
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

/// With a voice, the face follows the sound: speaking while there's any, looking while the camera's photo is described,
/// thinking while a reply is being written.
fn watch_face(page: Page, mouth: Arc<Mouth>, replying: Arc<AtomicBool>, looking: Arc<AtomicBool>, awake: Option<Arc<AtomicBool>>, calling: Arc<AtomicBool>) {
    tokio::spawn(async move {
        let mut shown = "";
        loop {
            let state = if calling.load(Ordering::SeqCst) {
                "calling"
            } else if mouth.busy() {
                "speaking"
            } else if looking.load(Ordering::SeqCst) {
                "looking"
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
        screen.note("Listening. Say \"go to sleep\" when you're done.");
    }
}

/// Stops listening, with a soft tone: from here nothing said is transcribed or kept.
/// A conversation as the Mind's history: its turns, after the last few of the one before when it began within a break.
fn remembered(store: &Store, conversation: i64, screen: &Screen) -> Result<Seen> {
    let (mut turns, own) = (store.carried_over(conversation, mind::HISTORY_BLOCK)?, store.turns(conversation)?);
    if own.is_empty()
        && let Some(first) = turns.first()
    {
        screen.note(&format!("Carried over {} turns from {}.", turns.len(), clock(first.at)));
    }
    turns.extend(own);
    Ok(Seen { conversation: Some(conversation), messages: mind::history(&turns), look: None })
}

/// After a stop, memory keeps only what Pebble actually said of its reply, so its next one knows where it was cut
/// off. False when there was nothing to fix.
fn keep_what_was_said(store: &Store, seen: &mut Seen, mouth: &Mouth) -> Result<bool> {
    let (Some(said), Some(open)) = (mouth.cut_off(), store.open_conversation()?) else {
        return Ok(false);
    };
    let said = cut_short(&said);
    store.cut_last_reply(open.id, said.as_deref())?;
    if seen.conversation == Some(open.id) && seen.messages.last().is_some_and(|last| last.role == "assistant") {
        let last = &seen.messages.last().expect("checked above").content;
        let mut reply: Value = serde_json::from_str(last).unwrap_or_else(|_| json!({ "do": [] }));
        // What it did stays, as in memory.
        let did = reply["do"].as_array().is_some_and(|did| !did.is_empty());
        match (&said, did) {
            (None, false) => {
                seen.messages.pop();
            }
            (said, _) => {
                reply["say"] = json!(said.as_deref().unwrap_or(""));
                seen.messages.last_mut().expect("checked above").content = reply.to_string();
            }
        }
    }
    Ok(true)
}

/// What Pebble said before it was stopped, marked as cut short; none if it hadn't started.
/// After a reply that ended on a question, the next one may not: a sentence ending in "?" waits until a statement follows
/// it, and one still waiting at the end is left off, unless it's all there is. Four questions in a row made talking to
/// Pebble feel like an interview.
struct NoSecondQuestion {
    on: bool,
    held: String,
    said: String,
    dropped: bool,
}

impl NoSecondQuestion {
    fn new(on: bool) -> Self {
        Self { on, held: String::new(), said: String::new(), dropped: false }
    }

    /// What of the reply can go out now.
    fn push(&mut self, piece: &str) -> String {
        if !self.on {
            self.said.push_str(piece);
            return piece.to_string();
        }
        self.held.push_str(piece);
        let Some(end) = after_statement(&self.held) else { return String::new() };
        let out: String = self.held.drain(..end).collect();
        self.said.push_str(&out);
        out
    }

    /// The rest, once the reply is complete: nothing when it's a closing question after other words.
    fn finish(&mut self) -> Option<String> {
        let rest = std::mem::take(&mut self.held);
        if rest.trim_end().ends_with('?') && !self.said.trim().is_empty() {
            self.dropped = true;
            return None;
        }
        self.said.push_str(&rest);
        (!rest.is_empty()).then_some(rest)
    }
}

/// Where the next sentence starts, after the last one in `text` that ends in a full stop or "!", or None.
fn after_statement(text: &str) -> Option<usize> {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut start = None;
    for (i, &(_, c)) in chars.iter().enumerate() {
        if !matches!(c, '.' | '!' | '…') {
            continue;
        }
        let mut j = i + 1;
        while j < chars.len() && matches!(chars[j].1, '"' | '\'' | ')' | '’' | '”') {
            j += 1;
        }
        if j < chars.len() && chars[j].1.is_whitespace() {
            while j < chars.len() && chars[j].1.is_whitespace() {
                j += 1;
            }
            start = Some(chars.get(j).map_or(text.len(), |&(at, _)| at));
        }
    }
    start
}

fn cut_short(said: &str) -> Option<String> {
    let said = said.trim().trim_end_matches(|c: char| c.is_ascii_punctuation() || c.is_whitespace());
    (!said.is_empty()).then(|| format!("{said}…"))
}

/// What being asleep means for what it hears.
fn unheard(ears: &Option<Ears>) -> &'static str {
    match ears {
        Some(ears) if ears.hears_its_name => "Only its name is listened for, and nothing is kept, until you wake Pebble.",
        _ => "Nothing is heard or kept until you wake Pebble.",
    }
}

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
pub(crate) fn lock(db: &Path) -> Result<File> {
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
    /// While the camera's photo is taken and described.
    looking: Arc<AtomicBool>,
    /// How many things have been shown, so the camp's map stops moving once something else is.
    shown: Arc<AtomicU64>,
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
            looking: Arc::new(AtomicBool::new(false)),
            shown: Arc::new(AtomicU64::new(0)),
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
        self.replying.store(true, Ordering::SeqCst);
        self.spoke.set(false);
        self.state("thinking");
    }

    fn watched(&self) -> bool {
        self.page.as_ref().is_some_and(Page::watched)
    }

    /// Puts a card on the face page; returns its number.
    fn show(&self, card: Value) -> u64 {
        self.to_page(card);
        self.shown.fetch_add(1, Ordering::SeqCst) + 1
    }

    fn looking(&self, on: bool) {
        self.looking.store(on, Ordering::SeqCst);
        if on {
            self.state("looking");
        }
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
    fn shows_things_not_answers() {
        assert!(asks_a_question("who won the match last night") && asks_a_question("What time is it?"));
        assert!(asks_a_question("the tallest building in the whole wide world today"));
        assert!(!asks_a_question("Eiffel Tower") && !asks_a_question("a lion") && !asks_a_question("Mombasa, Kenya"));
    }

    #[test]
    fn asks_no_second_question_in_a_row() {
        let run = |on: bool, pieces: &[&str]| {
            let mut asking = NoSecondQuestion::new(on);
            let mut out: String = pieces.iter().map(|piece| asking.push(piece)).collect();
            out.extend(asking.finish());
            (out, asking.dropped)
        };
        assert_eq!(run(true, &["They'll move ", "overseas. What stops ", "them?"]), ("They'll move overseas. ".into(), true));
        assert_eq!(run(true, &["Taxing them? ", "They'll just ", "move."]), ("Taxing them? They'll just move.".into(), false));
        assert_eq!(run(true, &["What do you ", "mean?"]), ("What do you mean?".into(), false), "a question alone stays");
        assert_eq!(run(true, &["Fine! ", "Really? ", "Sure?"]), ("Fine! ".into(), true));
        assert_eq!(run(false, &["Fine. ", "What then?"]), ("Fine. What then?".into(), false));
        // Nothing goes out until a statement ends, so a closing question is never half said.
        let mut asking = NoSecondQuestion::new(true);
        assert_eq!(asking.push("Is it 3.5 or"), "");
        assert_eq!(asking.push(" 4? It's 4. "), "Is it 3.5 or 4? It's 4. ");
    }

    #[test]
    fn a_cut_reply_ends_in_an_ellipsis() {
        assert_eq!(cut_short("Qubits can be zero and one at once."), Some("Qubits can be zero and one at once…".to_string()));
        assert_eq!(cut_short(" "), None);
    }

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
