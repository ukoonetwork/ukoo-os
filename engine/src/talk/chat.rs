//! `ukoo chat` and `ukoo talk`: the loop that hears and speaks. It tells `turns` what happened and does what it says.

use std::fs::{File, OpenOptions, TryLockError};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use jiff::{Timestamp, Zoned};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::sync::mpsc;
use ukoo_core::Message;
use ukoo_core::contract::{self, Abilities, Body};
use ukoo_core::flourish::Flourishes;
use ukoo_core::research::Raised;
use ukoo_core::skills::Switch;

use crate::audio::ears::{self, Ears, Heard};
use crate::audio::keywords::Learner;
use crate::audio::mouth::Mouth;
use crate::audio::speakers::{Speakers, Voices};
use crate::audio::voices::Voice;
use crate::body::eyes::{self, Eyes, Look};
use crate::body::page::{self, FromPage, Page};
use crate::body::rover::{self, Rover};
use crate::body::show::Lookups;
use crate::memory::speech;
use crate::memory::store::Store;
use crate::memory::upkeep;
use crate::mind::ollama::Client;
use crate::mind::{self, Mind};
use crate::talk::chatty;
use crate::talk::coach::{Room, Table};
use crate::talk::meeting::{Tries, first_meeting, keyword_of, meet, recorded, remember_answer, settle};
use crate::talk::onboarding::{self, Word};
use crate::talk::quiet::{keep_going, plan_due, plan_unanswered, take_beat, upkeep_when_quiet};
use crate::talk::reply::{keep_what_was_said, say_line, take_turn};
use crate::talk::screen::{Screen, Status, clock, watch_face};
use crate::talk::trace::Trace;
use crate::talk::turns::{Action, Event, LISTEN_FOR, Turns, When, Words};

// Where the memory keeps how fast Fren speaks, as a share of Kokoro's normal pace.
pub(super) const VOICE_SPEED: &str = "voice_speed";
// The voice models live beside the engine, in ukoo-os/models.
pub(crate) const MODELS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../models");

// How often chatty mode looks to see whether its line has been answered.
const ANSWER_CHECK: Duration = Duration::from_millis(250);
// How often a try waiting for Fren's line to end looks again.
const TRY_CHECK: Duration = Duration::from_millis(100);
// How often what the ears caught is taken, and learning looked at.
const EXAMPLES_EVERY: Duration = Duration::from_secs(2);
// Nobody talking this long is as quiet as asleep, for learning.
const LEARN_WHEN_QUIET: i64 = 10 * 60;
// The coach reads the wall clock at least this often while a plan waits: a Mac's timers stop while it sleeps, so one set
// for the plan's time would ring late after the lid was shut.
const COACH_CHECK: Duration = Duration::from_secs(60);
// How soon it looks again when a plan is due but the room isn't ready for it.
const COACH_AGAIN: Duration = Duration::from_secs(5);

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
    /// A plan just set, or a reminder asked for with no time yet: what's said next may change it.
    pub(super) table: Option<Table>,
    /// The story Fren told last, kept with the next turns.
    pub(super) reading: Option<Raised>,
}

/// What someone said to Fren: typed here, sent from the page, or heard.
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
    pub(super) fn typed(text: String, here: bool) -> Self {
        Self { text, typed_here: here, start: Instant::now(), sound: None, unsure: Vec::new() }
    }
}

/// A line Fren started itself, while it waits for an answer. It's saved only once someone answers, so lines to an
/// empty room leave nothing behind and can't keep a conversation open.
#[derive(Debug, PartialEq)]
pub(super) struct Started {
    pub(super) text: String,
    pub(super) at: i64,
    pub(super) called: bool,
    /// The plan this line brings up, if it's the coach's.
    pub(super) plan: Option<i64>,
    /// The line woke Fren, so it goes back to sleep once nobody answers.
    pub(super) woke: bool,
}

impl Started {
    /// The coach's line bringing up `plan`; `woke` if it woke Fren to say it.
    pub(super) fn plan(text: String, at: i64, plan: i64, woke: bool) -> Self {
        Self { text, at, called: false, plan: Some(plan), woke }
    }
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
    #[arg(long, default_value = contract::MODEL)]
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
    // Fren is offered the skills of whatever body answers, and none when nothing does.
    let (body, rover, mut reports, found) = match Rover::connect(rover::ROSBRIDGE).await {
        Ok(Some((rover, body, reports))) => {
            let found = format!("Body: the simulator's rover ({}; {} places)", body.skills.join(", "), body.places.len());
            (body.as_body(), Some(rover), Some(reports), found)
        }
        Ok(None) => (Body::Nothing, None, None, "Body: none connected; sim/run.sh starts the simulator's rover".to_string()),
        Err(e) => (Body::Nothing, None, None, format!("Body: none connected ({e:#})")),
    };
    ollama.capabilities(embedder).await?;
    // Sight is the computer's camera, so it's for Fren with no body; a body looks with its own.
    let (eyes, sight) = match (&body, eyes::is_on(store)? || args.photo.is_some()) {
        (_, false) => (None, "off: `ukoo sight on` turns it on".to_string()),
        (Body::Rover { .. }, true) => (None, "off while a body is connected".to_string()),
        (Body::Nothing, true) => match ollama.capabilities(&args.eyes).await {
            Ok(_) => (Some(Eyes::new(&args.eyes, args.photo.clone())), format!("the camera, described by {} when Fren looks", args.eyes)),
            Err(e) => (None, format!("off: {e:#}")),
        },
    };

    let (conversations, facts) = store.counts()?;
    screen.line(&format!("{} · Ukoo OS · mind {}", contract::NAME, args.mind));
    screen.note(&format!("Memory: {} ({conversations} conversations, {facts} facts)", db.display()));
    screen.note(&found);
    screen.note(&format!("Sight: {sight}"));
    screen.note(&serving);
    let mouth = if voice {
        let chosen = Voice::chosen(store)?;
        match Mouth::new(Path::new(MODELS), chosen) {
            Ok(mouth) => {
                screen.note(&format!("Voice: {}; `ukoo voice` picks another", chosen.name()));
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
        Some(mouth) => match Ears::start(
            Path::new(MODELS),
            mouth.clone(),
            Some(&db.with_file_name("keywords").join("detector.onnx")),
            rover.as_ref().map(Rover::brake),
        )
        .await
        {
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
        mind: mind.contract.model.clone(),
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
        screen.note("Writing what Fren keeps in mind about you…");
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
    let (system, hi) = (
        mind.contract.system_prompt(&Zoned::now(), &store.preferences(contract::MOST_PREFERENCES)?, &upkeep::profile(store)?),
        ["hi".to_string()],
    );
    let history = &seen.messages[contract::history_start(&seen.messages)..];
    let learning = match &speakers {
        Some(speakers) => {
            let (speakers, pieces) = (speakers.clone(), speech::newest_first(store)?);
            Some(tokio::task::spawn_blocking(move || speakers.learn(&pieces)))
        }
        None => None,
    };
    tokio::try_join!(mind.warm_up(ollama, &system, history), ollama.embed(embedder, &hi))?;
    seen.read_from = Some(contract::history_start(&seen.messages));
    let voices = match learning {
        Some(learning) => {
            match learning.await.ok().flatten() {
                Some((owner, pieces)) => {
                    screen.note(&format!("Voices: knows yours, from {pieces} pieces of kept speech; anyone else starts with its name."));
                    Voices::new(Some(owner))
                }
                None => {
                    screen.note("Voices: doesn't know yours yet, so it answers any voice. It learns yours from kept speech (`ukoo memory speech on`).");
                    Voices::default()
                }
            }
        }
        None => Voices::default(),
    };
    let trace = Trace::start(db, std::env::var_os("UKOO_TRACE").is_some());
    if let Some(path) = trace.path() {
        screen.note(&format!("Trace: a line a turn in {}", path.display()));
    }
    screen.note("Type to talk. /new ends the conversation, /quit leaves.");
    let lookups = Lookups::new()?;
    let parts = Parts {
        store,
        ollama,
        mind: &mind,
        rover: rover.as_ref(),
        eyes: eyes.as_ref(),
        lookups: &lookups,
        mouth: mouth.as_deref(),
        embedder,
        screen: &screen,
        trace: &trace,
    };

    if let Some(ears) = &ears {
        let name = if ears.hears_its_name.load(Ordering::SeqCst) { format!("say \"{}\", ", contract::CALL) } else { String::new() };
        screen.note(&format!("Asleep: {name}press Enter on an empty line, or Talk on the page, to wake {}.", contract::NAME));
    }
    let (mut learner, speech_dir) = (Learner::new(db.with_file_name("keywords")), store.speech().unwrap_or_default());
    let (mut meeting, mut tries) = (first_meeting(store, args.meet, ears.is_some())?, Tries::default());
    let mut turns = Turns::new(ears.is_some(), args.line_every.map(Duration::from_secs), voices, quiet_since, Instant::now());
    if let Some(steps) = &meeting {
        if turns.wake() {
            woke(&ears, &mouth, &screen);
        }
        screen.note("The first conversation: a few questions, then its name and \"stop\" said a few times. \"Skip\" moves on.");
        meet(parts, steps, &ears, &mut tries);
    }
    let (mut dropped_shown, mut gaps_shown) = (0, (0, 0));
    let mut coach_at = Instant::now();
    let mut lines = BufReader::new(tokio::io::stdin()).lines();
    // One upkeep for a whole quiet spell, kept from pass to pass: made anew on every pass, it was dropped by whichever
    // branch fired first, the 2 s learning tick among them, so with ears on it only ever finished at startup.
    let mut upkeep: Option<(i64, Pin<Box<_>>)> = None;
    screen.prompt();
    loop {
        let quiet_since = turns.quiet_since();
        let pending = store.open_conversation()?.is_some()
            || !store.unsummarized()?.is_empty()
            || !store.due_topics(Timestamp::now().as_second())?.is_empty();
        if !pending || upkeep.as_ref().is_some_and(|(since, _)| *since != quiet_since) {
            upkeep = None;
        }
        if pending && upkeep.is_none() {
            upkeep = Some((quiet_since, Box::pin(upkeep_when_quiet(store, ollama, &mind, embedder, &lookups, quiet_since))));
        }
        // Only while a plan waits, so nothing else is woken for it: each wake cancels upkeep under way.
        let coach_wake = store.next_plan_at()?.map(|at| {
            let wait = (at - Timestamp::now().as_second()).clamp(0, COACH_CHECK.as_secs() as i64);
            coach_at.max(Instant::now() + Duration::from_secs(wait as u64))
        });
        sync(&turns, &ears, &calling);
        // The line just said, kept until the Mind takes it; and whether the prompt is wiped, or left behind already.
        let (mut line, mut shown): (Option<Said>, bool) = (None, false);
        let event = tokio::select! {
            typed = lines.next_line() => match typed? {
                // Enter has left the prompt behind: nothing to wipe, and a new one to draw.
                Some(text) => {
                    shown = true;
                    let event = Event::Line { text: text.trim().to_string(), meeting: meeting.is_some() };
                    line = Some(Said::typed(text, true));
                    Some(event)
                }
                None => break,
            },
            done = upkept(&mut upkeep), if upkeep.is_some() => {
                upkeep = None;
                screen.clear_prompt();
                let (summarized, read) = match done {
                    Ok((summarized, read)) => (Ok(summarized), read),
                    Err(e) => (Err(e), Vec::new()),
                };
                screen.upkept(summarized);
                for line in read {
                    screen.note(&line);
                }
                status.show(&screen, store)?;
                screen.prompt();
                // A whole quiet spell before the next try, so a failure can't spin.
                Some(Event::Upkept)
            }
            Some(from) = next(&mut from_page) => match from {
                FromPage::Said(text) => {
                    screen.clear_prompt();
                    shown = true;
                    let event = Event::Line { text: text.trim().to_string(), meeting: meeting.is_some() };
                    line = Some(Said::typed(text, false));
                    Some(event)
                }
                FromPage::Typing => Some(Event::Typing),
                FromPage::Wake => Some(Event::Called),
                FromPage::Hush => Some(Event::Hush { talking: mouth.as_ref().is_some_and(|mouth| mouth.busy()) }),
            },
            Some(heard) = next(&mut hearing) => match heard {
                Heard::Words { text, ended, took, lasted, over, sound, unsure } => {
                    screen.clear_prompt();
                    shown = true;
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
                    let (ago, quiet) = (ended.elapsed(), mouth.as_ref().map_or(Duration::ZERO, |mouth| mouth.quiet_for()));
                    let own_voice = mouth.as_ref().is_some_and(|mouth| ears::repeats(&text, &mouth.saying()));
                    let voice = match &speakers {
                        Some(speakers) if turns.knows_owner() => {
                            let (speakers, heard) = (speakers.clone(), sound.clone());
                            tokio::task::spawn_blocking(move || speakers.voice(&heard)).await.ok().flatten()
                        }
                        _ => None,
                    };
                    let (trace, meeting) = (std::env::var_os("UKOO_TRACE").is_some(), meeting.is_some());
                    let event = Event::Heard(Words { text: text.clone(), ago, lasted, took, over, quiet, own_voice, voice, trace, meeting });
                    line = Some(Said { text, typed_here: false, start: ended - ears::END_OF_SPEECH, sound: Some(sound), unsure });
                    Some(event)
                }
                Heard::Over => Some(Event::Over),
                Heard::Failed(e) => {
                    screen.clear_prompt();
                    screen.note(&format!("Didn't catch that: {e}"));
                    screen.prompt();
                    None
                }
                Heard::Called => Some(Event::Called),
                // The ears have hushed it already, the moment the word was heard.
                Heard::Stopped { halted } => {
                    if matches!(tries.recording, Some((Word::Stop, ..))) {
                        tries.stop_at = Some(Instant::now());
                    }
                    Some(Event::Stopped { halted })
                }
                Heard::Trace(what) => {
                    screen.clear_prompt();
                    screen.note(&what);
                    screen.prompt();
                    None
                }
            },
            _ = tokio::time::sleep_until(turns.beat_at().unwrap_or_else(Instant::now).into()), if turns.beat_at().is_some() => Some(Event::BeatDue {
                quiet: mouth.as_ref().map_or(Duration::MAX, |mouth| mouth.quiet_for()),
                talking: ears.as_ref().is_some_and(|ears| ears.speaking.load(Ordering::SeqCst)),
            }),
            _ = tokio::time::sleep_until(turns.listen_at().unwrap_or_else(Instant::now).into()), if turns.listen_at().is_some() => Some(Event::ListenDue {
                quiet: mouth.as_ref().map_or(LISTEN_FOR, |mouth| mouth.quiet_for()),
                talking: ears.as_ref().is_some_and(|ears| ears.speaking.load(Ordering::SeqCst)),
            }),
            _ = tokio::time::sleep(TRY_CHECK), if tries.after_line.is_some() => {
                if mouth.as_ref().is_none_or(|mouth| !mouth.busy())
                    && let (Some(word), Some(ears)) = (tries.after_line.take(), &ears)
                {
                    tries.recording = Some((word, Instant::now(), ears.record(onboarding::TRY_SECONDS)));
                }
                None
            }
            Some((word, began, sound)) = recorded(&mut tries.recording) => {
                screen.clear_prompt();
                if let Some(steps) = meeting.as_mut() {
                    // A "stop" counts only where one was heard: the rest is Fren counting.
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
                None
            }
            _ = tokio::time::sleep(EXAMPLES_EVERY), if ears.is_some() => {
                let caught = ears.as_ref().map(|ears| ears.examples.lock().unwrap().drain(..).collect()).unwrap_or_default();
                learner.take(caught, speech::is_on(store)?, Instant::now())?;
                let quiet = !turns.awake() || Timestamp::now().as_second() - quiet_since >= LEARN_WHEN_QUIET;
                if let Some(note) = learner.start(store, &speech_dir, quiet, Instant::now())? {
                    screen.clear_prompt();
                    screen.note(&note);
                    screen.prompt();
                }
                None
            }
            note = learner.finished() => {
                screen.clear_prompt();
                screen.note(&note);
                screen.prompt();
                None
            }
            Some(report) = next(&mut reports) => {
                screen.clear_prompt();
                screen.note(&report);
                screen.prompt();
                None
            }
            _ = tokio::time::sleep_until(coach_wake.unwrap_or_else(Instant::now).into()), if coach_wake.is_some() => {
                coach_at = Instant::now() + COACH_AGAIN;
                let room = Room {
                    quiet: mouth.as_ref().map_or(Duration::MAX, |mouth| mouth.quiet_for()).min(since(quiet_since)),
                    talking: ears.as_ref().is_some_and(|ears| ears.speaking.load(Ordering::SeqCst)),
                    waiting: turns.awaiting().is_some(),
                    meeting: meeting.is_some(),
                };
                match plan_due(parts, &room).await {
                    Ok(Some((plan, text))) => Some(Event::PlanReady { plan, text }),
                    Ok(None) => None,
                    Err(e) => {
                        screen.clear_prompt();
                        screen.note(&format!("Couldn't bring a plan up: {e:#}"));
                        screen.prompt();
                        None
                    }
                }
            }
            // Typed, nobody hears it end: the wait counts from when the line went up.
            _ = tokio::time::sleep(ANSWER_CHECK), if turns.awaiting().is_some() => turns
                .awaiting()
                .map(|line| Event::AnswerCheck { quiet: mouth.as_ref().map_or_else(|| since(line.at), |mouth| mouth.quiet_for()) }),
        };
        let (mut next_event, mut quit) = (event, false);
        while let Some(event) = next_event.take() {
            let actions = turns.step(event, &When::now());
            sync(&turns, &ears, &calling);
            let interrupted = || {
                ears.as_ref().is_some_and(|ears| ears.speaking.load(Ordering::SeqCst))
                    || hearing.as_ref().is_some_and(|heard| !heard.is_empty())
            };
            for action in actions {
                if !std::mem::replace(&mut shown, true) {
                    screen.clear_prompt();
                }
                match action {
                    Action::Note(text) => screen.note(&text),
                    Action::Woke => woke(&ears, &mouth, &screen),
                    Action::Slept(why) => slept(&ears, &mouth, &screen, why),
                    Action::Hush => {
                        if let Some(mouth) = &mouth {
                            mouth.hush();
                        }
                    }
                    Action::KeepSaid => {
                        if let Some(mouth) = &mouth {
                            keep_what_was_said(store, &mut seen, mouth)?;
                        }
                    }
                    Action::GiveWay => {
                        if let Some(mouth) = &mouth {
                            mouth.hush();
                            if keep_what_was_said(store, &mut seen, mouth)? {
                                screen.note("Stopped: you started talking.");
                            }
                        }
                    }
                    Action::EndMeeting => {
                        if meeting.take().is_some() {
                            tries = Tries::default();
                            screen.note("The first conversation carries on the next time Fren starts.");
                        }
                    }
                    Action::Answered => {
                        learner.answered(speech::is_on(store)?, Instant::now())?;
                    }
                    Action::Echo => {
                        if let Some(said) = &line {
                            screen.heard(said.text.trim(), said.typed_here);
                        }
                    }
                    Action::Quit => quit = true,
                    Action::NewConversation => {
                        match store.open_conversation()? {
                            Some(open) => {
                                store.end_conversation(open.id)?;
                                screen.note("Summarizing…");
                                screen.upkept(upkeep::catch_up(store, ollama, &mind, embedder).await);
                                status.show(&screen, store)?;
                            }
                            None => screen.note("There's no conversation going."),
                        }
                        next_event = Some(Event::Upkept);
                    }
                    Action::Meet => {
                        let done = match (meeting.as_mut(), &line) {
                            (Some(steps), Some(said)) => {
                                let (asked, answer) = (steps.line(), said.text.trim());
                                if asked.tries == Some(Word::Stop) && chatty::says_stop(answer) {
                                    tries.stop_at = Some(said.start);
                                }
                                if let Some(changes) = steps.heard(answer) {
                                    if asked.tries.is_none() {
                                        remember_answer(store, &asked.text, answer)?;
                                    }
                                    settle(store, &screen, &mut learner, changes)?;
                                    store.set_setting(onboarding::PROGRESS, &steps.progress())?;
                                    meet(parts, steps, &ears, &mut tries);
                                }
                                steps.done()
                            }
                            _ => false,
                        };
                        if done {
                            meeting = None;
                        }
                    }
                    Action::TakeTurn { started, chatty } => {
                        if let Some(said) = line.take() {
                            let chose = take_turn(parts, &mut seen, &said, started, chatty).await;
                            next_event =
                                Some(Event::Replied { said: said.text.trim().to_string(), chose: chose.map_err(|e| format!("{e:#}")) });
                        }
                    }
                    Action::EndReply => screen.end_reply(),
                    Action::ShowStatus => status.show(&screen, store)?,
                    Action::SoftTone => {
                        if let Some(mouth) = &mouth {
                            mouth.soft_tone();
                        }
                    }
                    Action::Say(text) => say_line(parts, &text, false),
                    Action::CallOut(text) => {
                        let name = store.setting(chatty::OWNER_NAME)?;
                        say_line(parts, &chatty::call_out(name.as_deref(), &text), true);
                    }
                    Action::PlanUnanswered(plan) => screen.note(&plan_unanswered(store, plan)?),
                    Action::KeepGoing { asked } => {
                        let went = keep_going(parts, &mut seen, asked, interrupted).await;
                        next_event = Some(Event::KeptGoing { asked, went: went.map_err(|e| format!("{e:#}")) });
                    }
                    Action::TakeBeat { asked } => {
                        let taken = take_beat(parts, &mut seen, asked, interrupted).await;
                        next_event = Some(Event::BeatTaken(taken.map_err(|e| format!("{e:#}"))));
                    }
                }
            }
        }
        if quit {
            break;
        }
        if shown {
            screen.prompt();
        }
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
    pub(super) trace: &'a Trace,
}

/// How long ago a time in Unix seconds was.
fn since(at: i64) -> Duration {
    Duration::from_secs((Timestamp::now().as_second() - at).max(0) as u64)
}

/// Tells the ears and the face where the conversation stands.
fn sync(turns: &Turns, ears: &Option<Ears>, calling: &AtomicBool) {
    if let Some(ears) = ears {
        ears.strict.store(turns.strict(), Ordering::SeqCst);
    }
    calling.store(turns.calling(), Ordering::SeqCst);
}

/// The ears open, with a beep so people know it can hear them.
fn woke(ears: &Option<Ears>, mouth: &Option<Arc<Mouth>>, screen: &Screen) {
    if let Some(ears) = ears {
        ears.awake.store(true, Ordering::SeqCst);
    }
    if let Some(mouth) = mouth {
        mouth.beep();
    }
    screen.note("Listening. Say \"go to sleep\" when you're done.");
}

/// A conversation as the Mind's history: its turns, after the last few of the one before when it began within a break.
pub(super) fn remembered(store: &Store, conversation: i64, screen: &Screen) -> Result<Seen> {
    let (mut turns, own) = (store.carried_over(conversation, contract::HISTORY_BLOCK)?, store.turns(conversation)?);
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
        Some(ears) if ears.hears_its_name.load(Ordering::SeqCst) => {
            "Only its name is listened for, and nothing is kept, until you wake Fren."
        }
        _ => "Nothing is heard or kept until you wake Fren.",
    }
}

/// The ears close, with a soft tone: from here nothing said is transcribed or kept.
fn slept(ears: &Option<Ears>, mouth: &Option<Arc<Mouth>>, screen: &Screen, why: &str) {
    if let Some(ears) = ears {
        ears.awake.store(false, Ordering::SeqCst);
    }
    if let Some(mouth) = mouth {
        mouth.soft_tone();
    }
    screen.note(&format!("{why} {}", unheard(ears)));
}

/// The next message on a channel that may not exist; never, when it doesn't.
pub(super) async fn next<T>(channel: &mut Option<mpsc::UnboundedReceiver<T>>) -> Option<T> {
    match channel {
        Some(channel) => channel.recv().await,
        None => std::future::pending().await,
    }
}

/// The quiet spell's upkeep under way; with none, never done.
async fn upkept<F: Future>(upkeep: &mut Option<(i64, Pin<Box<F>>)>) -> F::Output {
    match upkeep {
        Some((_, upkeep)) => upkeep.as_mut().await,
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
        Err(TryLockError::WouldBlock) => bail!("{} is already running in another chat; close that one first", contract::NAME),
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
