//! `ukoo chat` and `ukoo talk`: the loop that listens, starts each turn and goes to sleep.

use std::fs::{File, OpenOptions, TryLockError};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use jiff::{Timestamp, Zoned};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::sync::mpsc;

use crate::audio::ears::{self, Ears, Heard};
use crate::audio::keywords::Learner;
use crate::audio::mouth::Mouth;
use crate::audio::speakers::{Speakers, Voices, Whose};
use crate::body::eyes::{self, Eyes, Look};
use crate::body::page::{self, FromPage, Page};
use crate::body::rover::{self, Rover};
use crate::body::show::Lookups;
use crate::memory::store::Store;
use crate::memory::upkeep;
use crate::memory::speech;
use crate::mind::ollama::{Client, Message};
use crate::mind::skills::Switch;
use crate::mind::{self, Abilities, Body, Mind};
use crate::talk::beat::{Beat, Step};
use crate::talk::chatty::{self, Chatty};
use crate::talk::flourish::Flourishes;
use crate::talk::meeting::{Tries, first_meeting, keyword_of, meet, recorded, remember_answer, settle};
use crate::talk::onboarding::{self, Word};
use crate::talk::quiet::{Going, keep_going, roll, stopped_chatty, take_beat, upkeep_when_quiet};
use crate::talk::reply::{keep_what_was_said, say_line, take_turn};
use crate::talk::screen::{Screen, Status, clock, watch_face};

// Where the memory keeps how fast Pebble speaks, as a share of Kokoro's normal pace.
pub(super) const VOICE_SPEED: &str = "voice_speed";
// The voice models live beside the engine, in ukoo-os/models.
pub(crate) const MODELS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../models");

// After this long with nothing said, only what's meant for Pebble counts: its name, or a reply to its last line. It
// sleeps only when asked.
const LISTEN_FOR: Duration = Duration::from_secs(30);
// Plenty for anything said aloud; a pasted page would crowd the conversation out of the context.
const MOST_CHARS: usize = 1_000;
// How often chatty mode looks to see whether its line has been answered.
const ANSWER_CHECK: Duration = Duration::from_millis(250);
// How often a try waiting for Pebble's line to end looks again.
const TRY_CHECK: Duration = Duration::from_millis(100);
// How often what the ears caught is taken, and learning looked at.
const EXAMPLES_EVERY: Duration = Duration::from_secs(2);
// Nobody talking this long is as quiet as asleep, for learning.
const LEARN_WHEN_QUIET: i64 = 10 * 60;

/// The current conversation as the Mind saw it, after any turns carried over from the one before: each message
/// as sent, memories included, and each reply exactly as written. Replaying the same bytes lets Ollama reuse the prompt it has already read.
#[derive(Default)]
pub(super) struct Seen {
    pub(super) conversation: Option<i64>,
    pub(super) messages: Vec<Message>,
    /// The last look. Its note goes with messages while it's fresh but stays out of them here, so an old one can't
    /// answer for the room as it is now.
    pub(super) look: Option<Look>,
    /// When a laugh or a sigh last played, so they stay rare.
    pub(super) flourishes: Flourishes,
    /// Where the history the Mind last read starts in `messages`.
    pub(super) read_from: Option<usize>,
}

/// What someone said to Pebble: typed here, sent from the page, or heard.
pub(super) struct Said {
    pub(super) text: String,
    typed_here: bool,
    /// When they finished: a reply is timed from here.
    pub(super) start: Instant,
    /// When heard: the sound, and the words Whisper gave a low chance.
    pub(super) sound: Option<Vec<f32>>,
    pub(super) unsure: Vec<String>,
}

impl Said {
    fn typed(text: String, here: bool) -> Self {
        Self { text, typed_here: here, start: Instant::now(), sound: None, unsure: Vec::new() }
    }
}

/// A line Pebble started itself, while it waits for an answer. It's saved only once someone answers, so lines to an
/// empty room leave nothing behind and can't keep a conversation open.
pub(super) struct Started {
    pub(super) text: String,
    pub(super) at: i64,
    called: bool,
}

/// What a reply asked for, beyond moving a body.
#[derive(Default)]
pub(super) struct Chose {
    pub(super) sleep: bool,
    pub(super) chatty: Option<Switch>,
    /// The reply ended on a question.
    pub(super) asked: bool,
}

#[derive(clap::Args)]
pub struct Args {
    /// The model that thinks and talks
    #[arg(long, default_value = mind::MODEL)]
    mind: String,

    /// The model that describes what the camera sees, when sight is on
    #[arg(long, default_value = eyes::MODEL)]
    eyes: String,

    /// Seconds of quiet before chatty mode keeps the conversation going, instead of 3 to 20 at random, with calls at
    /// night too, for trying it out
    #[arg(long, hide = true)]
    line_every: Option<u64>,

    /// A photo to look at instead of the camera's, with sight on for this run, for trying it out
    #[arg(long, hide = true)]
    photo: Option<PathBuf>,

    /// Starts the first conversation, as with an empty memory, for trying it out
    #[arg(long, hide = true)]
    meet: bool,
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
        Ok(Some((rover, body, reports))) => {
            let found = format!("Body: the simulator's rover ({}; {} places)", body.skills.join(", "), body.places.len());
            (Body::Rover(body), Some(rover), Some(reports), found)
        }
        Ok(None) => (Body::Nothing, None, None, "Body: none connected; sim/run.sh starts the simulator's rover".to_string()),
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
    let (ears, mut hearing) = match &mouth {
        Some(mouth) => match Ears::start(Path::new(MODELS), mouth.clone(), Some(&db.with_file_name("keywords").join("detector.onnx")), rover.as_ref().map(Rover::brake)).await {
            Ok((ears, hearing)) => {
                screen.note(&format!("Hearing: {}, Parakeet TDT 0.6B v2", ears.microphone));
                (Some(ears), Some(hearing))
            }
            Err(e) => {
                screen.note(&format!("No hearing: {e:#}"));
                (None, None)
            }
        },
        None => (None, None),
    };
    let speakers = match &ears {
        Some(_) => match Speakers::load(Path::new(MODELS)) {
            Ok(speakers) => Some(Arc::new(speakers)),
            Err(e) => {
                screen.note(&format!("Can't tell voices apart: {e:#}"));
                None
            }
        },
        None => None,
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
            (Some(_), Some(_), _) => "Kokoro speaks, Parakeet hears".to_string(),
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
    let learning = match &speakers {
        Some(speakers) => {
            let (speakers, pieces) = (speakers.clone(), speech::newest_first(store)?);
            Some(tokio::task::spawn_blocking(move || speakers.learn(&pieces)))
        }
        None => None,
    };
    tokio::try_join!(mind.warm_up(ollama, &system, history), ollama.embed(embedder, &hi))?;
    seen.read_from = Some(mind::history_start(&seen.messages));
    let mut voices = match learning {
        Some(learning) => match learning.await.ok().flatten() {
            Some((owner, pieces)) => {
                screen.note(&format!("Voices: knows yours, from {pieces} pieces of kept speech; anyone else starts with its name."));
                Voices::new(Some(owner))
            }
            None => {
                screen.note("Voices: doesn't know yours yet, so it answers any voice. It learns yours from kept speech (`ukoo memory speech on`).");
                Voices::default()
            }
        },
        None => Voices::default(),
    };
    screen.note("Type to talk. /new ends the conversation, /quit leaves.");
    let lookups = Lookups::new()?;
    let parts = Parts { store, ollama, mind: &mind, rover: rover.as_ref(), eyes: eyes.as_ref(), lookups: &lookups, mouth: mouth.as_deref(), embedder, screen: &screen };

    if let Some(ears) = &ears {
        let name = if ears.hears_its_name.load(Ordering::SeqCst) { "say \"Pebble\", " } else { "" };
        screen.note(&format!("Asleep: {name}press Enter on an empty line, or Talk on the page, to wake Pebble."));
    }
    let (mut learner, speech_dir) = (Learner::new(db.with_file_name("keywords")), store.speech().unwrap_or_default());
    let (mut meeting, mut tries) = (first_meeting(store, args.meet, ears.is_some())?, Tries::default());
    if let Some(steps) = &meeting {
        wake(&ears, &mouth, &screen);
        screen.note("The first conversation: a few questions, then its name and \"stop\" said a few times. \"Skip\" moves on.");
        meet(parts, steps, &ears, &mut tries);
    }
    let (mut listen_until, mut dropped_shown, mut gaps_shown) = (Instant::now() + LISTEN_FOR, 0, (0, 0));
    // Off after every restart: it's never saved, so a power cut can't bring Pebble back listening.
    let (mut chatty, mut started): (Option<Chatty>, Option<Started>) = (None, None);
    // Someone talked over Pebble's last reply, and not to it, so what's heard next isn't an answer to it either.
    // Without this, each reply to a TV opened the window for the next.
    let mut talked_over = false;
    // After a quiet spell Pebble stays awake but takes only what's said to it, as chatty mode does: awake to everything,
    // it would answer a TV.
    let mut addressed_only = false;
    // The line after Pebble's once a quiet spell follows: one more beat, or in chatty mode one that keeps it going.
    let mut beat: Option<Beat> = None;
    // In a conversation Pebble gives way once when talked over, the way it does outside chatty mode. Twice running
    // takes its name, or it would give way to a TV for ever.
    let mut gave_way = false;
    // Someone called Pebble: the first voice heard within LISTEN_FOR is theirs, so a guest can talk to it.
    let mut called: Option<Instant> = None;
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
                line = lines.next_line() => break line?.map(|line| Said::typed(line, true)),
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
                        break Some(Said::typed(said, false));
                    }
                    // Someone writing a long reply on the page is still in the conversation.
                    FromPage::Typing => {
                        if is_awake(&ears) {
                            listen_until = listen_until.max(Instant::now() + LISTEN_FOR);
                        }
                        beat = beat.take().and_then(|beat| beat.held_up(Instant::now(), chatty.as_ref(), roll()));
                    }
                    FromPage::Wake => {
                        (beat, addressed_only, called) = (None, false, Some(Instant::now()));
                        screen.clear_prompt();
                        wake(&ears, &mouth, &screen);
                        listen_until = Instant::now() + LISTEN_FOR;
                        screen.prompt();
                    }
                    FromPage::Hush => {
                        beat = None;
                        let talking = mouth.as_ref().is_some_and(|mouth| mouth.busy());
                        if let Some(mouth) = mouth.as_ref().filter(|_| talking) {
                            mouth.hush();
                            keep_what_was_said(store, &mut seen, mouth)?;
                            screen.clear_prompt();
                            screen.note("Stopped talking.");
                            screen.prompt();
                        }
                        listen_until = Instant::now() + LISTEN_FOR;
                        if started.take().is_some() {
                            calling.store(false, Ordering::SeqCst);
                        }
                        if talking && chatty.is_some() {
                            screen.clear_prompt();
                            stopped_chatty(&mut chatty, &screen);
                            screen.prompt();
                        } else if chatty.is_some() {
                            beat = Some(Beat::after(Instant::now(), false, chatty.as_ref(), roll()));
                        }
                    }
                },
                Some(heard) = next(&mut hearing) => match heard {
                    Heard::Words { text, ended, took, lasted, over, sound, unsure } => {
                        screen.clear_prompt();
                        if let Some(ears) = &ears {
                            let dropped = ears.dropped.load(Ordering::SeqCst);
                            if dropped > dropped_shown {
                                screen.note(&format!("The microphone lost sound {} times: the Mac is too busy, so words can go missing.", dropped - dropped_shown));
                                dropped_shown = dropped;
                            }
                        }
                        if let Some(mouth) = &mouth {
                            let (late, skipped) = mouth.gaps();
                            if (late, skipped) != gaps_shown {
                                screen.note(&format!("The speaker left gaps: {} late, {} for a busy lock.", late - gaps_shown.0, skipped - gaps_shown.1));
                                gaps_shown = (late, skipped);
                            }
                        }
                        // With the ears left open, only what's meant for Pebble is a turn, and its own voice never is.
                        let (ago, quiet) = (ended.elapsed(), mouth.as_ref().map_or(Duration::ZERO, |mouth| mouth.quiet_for()));
                        let own_voice = mouth.as_ref().is_some_and(|mouth| ears::repeats(&text, &mouth.saying()));
                        let now = Timestamp::now().as_second();
                        let voice = match &speakers {
                            Some(speakers) if voices.knows_owner() => {
                                let (speakers, heard) = (speakers.clone(), sound.clone());
                                tokio::task::spawn_blocking(move || speakers.voice(&heard)).await.ok().flatten()
                            }
                            _ => None,
                        };
                        let piece = chatty::Piece {
                            began: ago + lasted,
                            ended: ago,
                            over,
                            calls_it: chatty::names_pebble(&text) || called.is_some_and(|at| at.elapsed() <= LISTEN_FOR),
                            own_voice,
                            whose: voices.whose(voice.as_deref(), now),
                        };
                        if std::env::var_os("UKOO_TRACE").is_some() {
                            let like = voice.as_deref().and_then(|voice| voices.likeness(voice, now)).map_or("-".to_string(), |like| format!("{like:.2}"));
                            screen.note(&format!(
                                "trace: \"{text}\": began {:.1} s ago, ended {:.1} s ago, Pebble quiet {:.1} s, over {over}, talked over {talked_over}, own voice {own_voice}, voice {like} ({:?})",
                                (ago + lasted).as_secs_f64(),
                                ago.as_secs_f64(),
                                quiet.as_secs_f64(),
                                piece.whose,
                            ));
                        }
                        let floor = chatty::Floor { open: chatty.is_none() && !addressed_only, awaited: started.is_some(), talked_over, quiet };
                        let for_pebble = chatty::for_pebble(&piece, &floor);
                        // A call stays open until a voice long enough to learn is heard.
                        if let Some(voice) = voice.as_deref().filter(|_| for_pebble) {
                            voices.talked(voice, now);
                            called = None;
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
                            if meeting.take().is_some() {
                                tries = Tries::default();
                                screen.note("The first conversation carries on the next time Pebble starts.");
                            }
                            (chatty, started) = (None, None);
                            calling.store(false, Ordering::SeqCst);
                            go_to_sleep(&ears, &mouth, &screen, &format!("Asleep. {}", unheard(&ears)));
                            screen.prompt();
                        } else if for_pebble {
                            screen.note(&format!("Heard in {:.2} s", took.as_secs_f64()));
                            // A line meant for Pebble: the calls just before it were its name.
                            learner.answered(speech::is_on(store)?, Instant::now())?;
                            giving_way = over;
                            break Some(Said { text, typed_here: false, start: ended - ears::END_OF_SPEECH, sound: Some(sound), unsure });
                        } else {
                            if !own_voice {
                                beat = beat.take().and_then(|beat| beat.held_up(Instant::now(), chatty.as_ref(), roll()));
                                screen.note(&chatty::dropped(quiet, talked_over, piece.whose == Whose::Stranger));
                            }
                            screen.prompt();
                        }
                    }
                    Heard::Over => {
                        talked_over = true;
                        beat = beat.take().and_then(|beat| beat.held_up(Instant::now(), chatty.as_ref(), roll()));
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
                        (beat, addressed_only, called) = (None, false, Some(Instant::now()));
                        screen.clear_prompt();
                        wake(&ears, &mouth, &screen);
                        listen_until = Instant::now() + LISTEN_FOR;
                        screen.prompt();
                    }
                    // The ears have hushed it already, the moment the word was heard.
                    Heard::Stopped { halted } => {
                        beat = None;
                        if matches!(tries.recording, Some((Word::Stop, ..))) {
                            tries.stop_at = Some(Instant::now());
                        }
                        screen.clear_prompt();
                        if let Some(mouth) = &mouth {
                            keep_what_was_said(store, &mut seen, mouth)?;
                        }
                        screen.note(if halted { "Stopped the rover: you said \"stop\"." } else { "Stopped: you said \"stop\"." });
                        if started.take().is_some() {
                            calling.store(false, Ordering::SeqCst);
                        }
                        stopped_chatty(&mut chatty, &screen);
                        listen_until = Instant::now() + LISTEN_FOR;
                        screen.prompt();
                    }
                    Heard::Trace(what) => {
                        screen.clear_prompt();
                        screen.note(&what);
                        screen.prompt();
                    }
                },
                _ = tokio::time::sleep_until(beat.as_ref().map_or_else(Instant::now, |beat| beat.at).into()), if beat.is_some() && is_awake(&ears) && started.is_none() => {
                    // Chatty mode's line is left unsaid once the mode has ended.
                    let Some(mut next) = beat.take().filter(|beat| !beat.keeps_going || chatty.is_some()) else { continue };
                    let quiet = mouth.as_ref().map_or(Duration::MAX, |mouth| mouth.quiet_for());
                    let talking = ears.as_ref().is_some_and(|ears| ears.speaking.load(Ordering::SeqCst));
                    match next.step(Instant::now(), quiet, talking) {
                        Step::Wait => beat = Some(next),
                        // Held up past its moment, asleep or waiting on an answer to a line of its own.
                        Step::Drop => {}
                        // Once per quiet spell: the next waits until they've said something.
                        Step::Go => {
                            screen.clear_prompt();
                            let interrupted = || {
                                ears.as_ref().is_some_and(|ears| ears.speaking.load(Ordering::SeqCst)) || hearing.as_ref().is_some_and(|heard| !heard.is_empty())
                            };
                            if next.keeps_going {
                                match keep_going(parts, &mut seen, next.asked, interrupted).await {
                                    Ok(Going::Said(text)) => {
                                        say_line(parts, &text, false);
                                        started = Some(Started { text, at: Timestamp::now().as_second(), called: false });
                                    }
                                    // What they said gets its turn, or else a new quiet spell after it.
                                    Ok(Going::Interrupted) => beat = Some(Beat::after(Instant::now(), next.asked, chatty.as_ref(), roll())),
                                    Ok(Going::Nothing) => {
                                        chatty = None;
                                        screen.note("Nothing left to bring up, so chatty mode is off.");
                                    }
                                    Err(e) => {
                                        chatty = None;
                                        screen.note(&format!("Couldn't keep the conversation going, so chatty mode is off: {e:#}"));
                                    }
                                }
                            } else if let Err(e) = take_beat(parts, &mut seen, next.asked, interrupted).await {
                                screen.note(&format!("No beat: {e:#}"));
                            }
                            listen_until = Instant::now() + LISTEN_FOR;
                            screen.prompt();
                        }
                    }
                }
                _ = tokio::time::sleep_until(listen_until.into()), if is_awake(&ears) && chatty.is_none() && !addressed_only => {
                    // The quiet only counts once Pebble itself has stopped talking, and it isn't quiet while someone is.
                    let quiet = mouth.as_ref().map_or(LISTEN_FOR, |mouth| mouth.quiet_for());
                    if quiet < LISTEN_FOR {
                        listen_until = Instant::now() + (LISTEN_FOR - quiet);
                    } else if ears.as_ref().is_some_and(|ears| ears.speaking.load(Ordering::SeqCst)) {
                        listen_until = Instant::now() + ears::END_OF_SPEECH;
                    } else {
                        addressed_only = true;
                        screen.clear_prompt();
                        screen.note("Quiet for 30 s: still listening, for its name or a reply to it.");
                        screen.prompt();
                    }
                }
                _ = tokio::time::sleep(TRY_CHECK), if tries.after_line.is_some() => {
                    if mouth.as_ref().is_none_or(|mouth| !mouth.busy())
                        && let (Some(word), Some(ears)) = (tries.after_line.take(), &ears)
                    {
                        tries.recording = Some((word, Instant::now(), ears.record(onboarding::TRY_SECONDS)));
                    }
                }
                Some((word, began, sound)) = recorded(&mut tries.recording) => {
                    screen.clear_prompt();
                    if let Some(steps) = meeting.as_mut() {
                        // A "stop" counts only where one was heard: the rest is Pebble counting.
                        let (said, sound) = match (word, tries.stop_at.take()) {
                            (Word::Name, _) => (onboarding::heard_a_word(&sound), sound),
                            (Word::Stop, Some(at)) => {
                                let clip = onboarding::around(&sound, at.saturating_duration_since(began));
                                (onboarding::heard_a_word(&clip), clip)
                            }
                            (Word::Stop, None) => (false, sound),
                        };
                        if said {
                            learner.tried(keyword_of(word), &sound)?;
                        }
                        let changes = steps.tried(said);
                        settle(store, &screen, &mut learner, changes)?;
                        store.set_setting(onboarding::PROGRESS, &steps.progress())?;
                        meet(parts, steps, &ears, &mut tries);
                    }
                    screen.prompt();
                }
                _ = tokio::time::sleep(EXAMPLES_EVERY), if ears.is_some() => {
                    let caught = ears.as_ref().map(|ears| ears.examples.lock().unwrap().drain(..).collect()).unwrap_or_default();
                    learner.take(caught, speech::is_on(store)?, Instant::now())?;
                    let quiet = !is_awake(&ears) || Timestamp::now().as_second() - quiet_since >= LEARN_WHEN_QUIET;
                    if let Some(note) = learner.start(store, &speech_dir, quiet, Instant::now())? {
                        screen.clear_prompt();
                        screen.note(&note);
                        screen.prompt();
                    }
                }
                note = learner.finished() => {
                    screen.clear_prompt();
                    screen.note(&note);
                    screen.prompt();
                }
                Some(report) = next(&mut reports) => {
                    screen.clear_prompt();
                    screen.note(&report);
                    screen.prompt();
                }
                _ = tokio::time::sleep(ANSWER_CHECK), if started.is_some() => {
                    let quiet = mouth.as_ref().map_or(Duration::MAX, |mouth| mouth.quiet_for());
                    let Some(line) = started.as_mut() else { continue };
                    let wait = if line.called { chatty::CALL_WAIT } else { chatty::ANSWER_WAIT };
                    if quiet >= wait {
                        screen.clear_prompt();
                        if !line.called && chatty.as_ref().is_some_and(|mode| mode.may_call(&Zoned::now())) {
                            line.called = true;
                            calling.store(true, Ordering::SeqCst);
                            let name = store.setting(chatty::OWNER_NAME)?;
                            say_line(parts, &chatty::call_out(name.as_deref(), &line.text), true);
                        } else {
                            // Nobody's there, or nobody wants to talk: back to answering when it's spoken to.
                            calling.store(false, Ordering::SeqCst);
                            (chatty, started, addressed_only) = (None, None, true);
                            if let Some(mouth) = &mouth {
                                mouth.soft_tone();
                            }
                            screen.note("No answer, so chatty mode is off: Pebble answers its name, or a reply to it.");
                        }
                        screen.prompt();
                    }
                }
            }
        };
        let Some(line) = line else {
            break;
        };
        let said = line.text.trim();
        if said.is_empty() {
            (beat, addressed_only) = (None, false);
            wake(&ears, &mouth, &screen);
            listen_until = Instant::now() + LISTEN_FOR;
            continue;
        }
        screen.heard(said, line.typed_here);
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
            // The first conversation takes every answer, and the tries said as lines, until it's done.
            _ if meeting.is_some() => {
                let steps = meeting.as_mut().expect("checked above");
                let asked = steps.line();
                if asked.tries == Some(Word::Stop) && chatty::says_stop(said) {
                    tries.stop_at = Some(line.start);
                }
                if let Some(changes) = steps.heard(said) {
                    if asked.tries.is_none() {
                        remember_answer(store, &asked.text, said)?;
                    }
                    settle(store, &screen, &mut learner, changes)?;
                    store.set_setting(onboarding::PROGRESS, &steps.progress())?;
                    meet(parts, steps, &ears, &mut tries);
                    if steps.done() {
                        meeting = None;
                    }
                }
                listen_until = Instant::now() + LISTEN_FOR;
            }
            // Spoken, these never reach here. Typed, they're the same off-switch, not something for the Mind to weigh.
            _ if chatty.is_some() && ears::asks_for_quiet(said) => {
                (chatty, started) = (None, None);
                calling.store(false, Ordering::SeqCst);
                go_to_sleep(&ears, &mouth, &screen, &format!("Asleep. {}", unheard(&ears)));
            }
            _ => {
                calling.store(false, Ordering::SeqCst);
                (talked_over, addressed_only) = (false, false);
                gave_way = giving_way;
                if let Some(ears) = &ears {
                    ears.strict.store(chatty.is_some() && gave_way, Ordering::SeqCst);
                }
                beat = None;
                match take_turn(parts, &mut seen, &line, started.take(), chatty.is_some()).await {
                    Ok(chose) => {
                        match chose.chatty.or(chatty::asked_for(said)) {
                            Some(Switch::On) if chatty.is_none() => {
                                wake(&ears, &mouth, &screen);
                                chatty = Some(Chatty::new(args.line_every.map(Duration::from_secs)));
                                screen.note("Chatty mode: staying awake and keeping the conversation going. No answer, a goodbye or \"go to sleep\" ends it.");
                            }
                            Some(Switch::Off) if chatty.is_some() => {
                                chatty = None;
                                screen.note("Chatty mode off.");
                            }
                            _ => {}
                        }
                        let goodbye = chatty::is_goodbye(said);
                        if goodbye && chatty.take().is_some() {
                            screen.note("Chatty mode off: you said goodbye.");
                        }
                        if chose.sleep {
                            chatty = None;
                            go_to_sleep(&ears, &mouth, &screen, &format!("Asleep, as asked. {}", unheard(&ears)));
                        } else if ears.is_some() && !goodbye {
                            beat = Some(Beat::after(Instant::now(), chose.asked, chatty.as_ref(), roll()));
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

/// What every turn talks to.
#[derive(Clone, Copy)]
pub(super) struct Parts<'a> {
    pub(super) store: &'a Store,
    pub(super) ollama: &'a Client,
    pub(super) mind: &'a Mind,
    pub(super) rover: Option<&'a Rover>,
    pub(super) eyes: Option<&'a Eyes>,
    pub(super) lookups: &'a Lookups,
    pub(super) mouth: Option<&'a Mouth>,
    pub(super) embedder: &'a str,
    pub(super) screen: &'a Screen,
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

/// A conversation as the Mind's history: its turns, after the last few of the one before when it began within a break.
pub(super) fn remembered(store: &Store, conversation: i64, screen: &Screen) -> Result<Seen> {
    let (mut turns, own) = (store.carried_over(conversation, mind::HISTORY_BLOCK)?, store.turns(conversation)?);
    if own.is_empty()
        && let Some(first) = turns.first()
    {
        screen.note(&format!("Carried over {} turns from {}.", turns.len(), clock(first.at)));
    }
    turns.extend(own);
    Ok(Seen { conversation: Some(conversation), messages: mind::history(&turns), ..Seen::default() })
}

/// What being asleep means for what it hears.
fn unheard(ears: &Option<Ears>) -> &'static str {
    match ears {
        Some(ears) if ears.hears_its_name.load(Ordering::SeqCst) => "Only its name is listened for, and nothing is kept, until you wake Pebble.",
        _ => "Nothing is heard or kept until you wake Pebble.",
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
pub(super) async fn next<T>(channel: &mut Option<mpsc::UnboundedReceiver<T>>) -> Option<T> {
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
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(TryLockError::WouldBlock) => bail!("{} is already running in another chat; close that one first", mind::NAME),
        Err(TryLockError::Error(e)) => Err(e.into()),
    }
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
