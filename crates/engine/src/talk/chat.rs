//! `ukoo chat` and `ukoo talk`: the loop that hears and speaks. It tells `turns` what happened and does what it says.

use std::collections::VecDeque;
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
use ukoo_core::contract;
use ukoo_core::flourish::Flourishes;
use ukoo_core::manners::said_last;
use ukoo_core::research::Raised;
use ukoo_core::skills::Switch;
use ukoo_protocol::{OldMind, Setting, ToClient};

use crate::audio::ears::{self, Ears, Heard};
use crate::audio::mouth::Mouth;
use crate::audio::room::RoomSound;
use crate::audio::speakers;
use crate::audio::voices::{SAMPLE, Voice};
use crate::body::eyes::{self, Eyes, Look};
use crate::body::page::FromPage;
use crate::body::rover::Rover;
use crate::body::show::Lookups;
use crate::body::web;
use crate::memory::aloud as place;
use crate::memory::speech;
use crate::memory::store::Store;
use crate::memory::upkeep;
use crate::memory::words as taught_words;
use crate::mind::llama::{Client, same, stem};
use crate::mind::{self, Mind, pick};
use crate::setup::minds;
use crate::talk::aloud::{self, Opened, Reader, Riding, Source, Unread};
use crate::talk::chatty;
use crate::talk::coach::{Room, Table};
use crate::talk::docs;
use crate::talk::dropped;
use crate::talk::gather;
use crate::talk::library::{self, Choosing, Desk};
use crate::talk::lookup;
use crate::talk::meeting::{HOW, after_setup, meet, offer_due, remember_answer, set_aside, set_up, settle, sign, takes, welcome};
use crate::talk::memories;
use crate::talk::onboarding::{self, Change, FirstMeeting};
use crate::talk::people::{self, Who};
use crate::talk::quiet::{after_upkeep, keep_going, plan_due, plan_unanswered, take_beat, upkeep_when_quiet};
use crate::talk::reply::{keep_what_was_said, read_ahead, say_line, say_reminder, take_turn};
use crate::talk::report::{self, Reports};
use crate::talk::sarcasm;
use crate::talk::screen::{Screen, Status, clock};
use crate::talk::settings;
use crate::talk::start::{How, Up, start};
use crate::talk::topics::Kind;
use crate::talk::trace::Trace;
use crate::talk::turns::{Action, Event, Muted, OPEN_FOR, Turns, When, Words, keeps_live_words};

// Where the memory keeps how fast Fren speaks, in steps from its normal pace; a speed kept by an older version, as Kokoro's
// own number, doesn't read as one, so Fren starts at normal.
pub(super) const VOICE_SPEED: &str = "voice_speed";
// Where the memory keeps how loud Fren speaks, 0 to 1 of its full volume.
pub(super) const VOICE_VOLUME: &str = "voice_volume";
// Where the memory keeps that Fren is muted, while it is.
pub(super) const MUTED: &str = "muted";
// Said when the page sets the speed or volume while Fren is quiet, so the change is heard at once.
const LIKE_THIS: &str = "Like this.";

// How often chatty mode looks to see whether its line has been answered.
const ANSWER_CHECK: Duration = Duration::from_millis(250);
// The coach reads the wall clock at least this often while a plan waits: a Mac's timers stop while it sleeps, so one set
// for the plan's time would ring late after the lid was shut.
const COACH_CHECK: Duration = Duration::from_secs(60);
// How soon it looks again when a plan is due but the room isn't ready for it.
const COACH_AGAIN: Duration = Duration::from_secs(5);
// How long the Library's quiet-time work waits after it fails, so a fault can't spin.
const LIBRARY_AGAIN: Duration = Duration::from_secs(120);
// How often a reading aloud looks whether the voice needs its next piece.
const FEED_EVERY: Duration = Duration::from_millis(250);

/// The current conversation as the Mind saw it, after any turns carried over from the one before: each message
/// as sent, memories included, and each reply exactly as written. Replaying the same bytes lets the Mind's server reuse the prompt it has already read.
#[derive(Default)]
pub(super) struct Seen {
    pub(super) conversation: Option<i64>,
    pub(super) messages: Vec<Message>,
    /// The last look. Its note goes with messages while it's fresh but stays out of them here, so an old one can't
    /// answer for the room as it is now.
    pub(super) look: Option<Look>,
    /// When a laugh or a sigh last played, so they stay rare.
    pub(super) flourishes: Flourishes,
    /// A plan just set, or a reminder asked for with no time yet: what's said next may change it.
    pub(super) table: Option<Table>,
    /// The story Fren told last, kept with the next turns.
    pub(super) reading: Option<Raised>,
    /// What was just read aloud, kept with the next turns while the reading is paused.
    pub(super) aloud: Option<Riding>,
    /// The plan last on the face page: "how do I do the second one?" means its second step.
    pub(super) plan: Option<i64>,
    /// A plan kept and not laid out yet: the Mind lays it out in the next pause.
    pub(super) unlaid: Option<docs::Unlaid>,
    /// Someone besides the owner was here at the last turn, so what Fren knows of the owner stays out.
    pub(super) in_company: bool,
    /// The read-ahead reads company's prompt too (`people::reads_ahead_as_company`).
    pub(super) reads_ahead_as_company: bool,
    /// The kind of thing chatty mode brought up last, so the next is of another kind.
    pub(super) raised: Option<Kind>,
    /// A report asked for and not written yet, a line about one waiting for Fren to wake, and the one shown last.
    pub(super) reports: Reports,
    /// The document open in the Library.
    pub(super) desk: Option<Desk>,
    /// The web page read aloud last, until a document is opened: what a summary asked for is of.
    pub(super) page: Option<aloud::Page>,
    /// Documents whose titles fit what was asked for as well: Fren asked which.
    pub(super) choosing: Option<Choosing>,
    /// What a lookup found that Fren didn't get to say, talked over: it goes under their next words.
    pub(super) unsaid: Option<String>,
}

/// What Fren knows of its owner, for the Mind's system prompt: only their name while others are here.
pub(super) fn profile(store: &Store, in_company: bool) -> Result<Vec<String>> {
    if !in_company {
        return upkeep::profile(store);
    }
    // Left empty, the prompt has Fren introduce itself as to a stranger.
    Ok(store.setting(chatty::OWNER_NAME)?.map(|owner| contract::lives_with(&owner)).into_iter().collect())
}

/// What someone said to Fren: typed here, sent from the page, or heard.
pub(super) struct Said {
    pub(super) text: String,
    typed_here: bool,
    /// When they finished: a reply is timed from here.
    pub(super) start: Instant,
    /// How long hearing took to write it, and how many lines heard it is: those waiting while Fren answered join.
    pub(super) took: Duration,
    pub(super) joined: usize,
    /// When heard: the sound, and the words Whisper gave a low chance.
    pub(super) sound: Option<Vec<f32>>,
    pub(super) unsure: Vec<String>,
    /// Who said it, when anyone besides the owner is here.
    pub(super) by: Option<Who>,
    /// Said in the owner's voice, as Fren knows it; typed lines are the owner's anyway.
    pub(super) owners: bool,
    /// Fren knows the owner's voice, so a heard line that isn't `owners` is one it couldn't place.
    pub(super) owner_known: bool,
}

impl Said {
    pub(super) fn typed(text: String, here: bool) -> Self {
        Self {
            text,
            typed_here: here,
            start: Instant::now(),
            took: Duration::ZERO,
            joined: 1,
            sound: None,
            unsure: Vec::new(),
            by: None,
            owners: false,
            owner_known: false,
        }
    }

    /// What Fren's hearing wrote, with a moment of silence for its sound.
    #[cfg(test)]
    pub(super) fn heard(text: String) -> Self {
        Self {
            text,
            typed_here: false,
            start: Instant::now(),
            took: Duration::ZERO,
            joined: 1,
            sound: Some(vec![0.0; 1_600]),
            unsure: Vec::new(),
            by: None,
            owners: true,
            owner_known: true,
        }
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
    /// The title of a reading kept from another day, which a hello's reply offered to go on with.
    pub(super) offered: Option<String>,
    /// A Library document asked for by name, to read or teach.
    pub(super) read: Option<aloud::Source>,
}

#[derive(clap::Args)]
pub struct Args {
    /// The model that thinks and talks; qwen3:14b where the default isn't installed
    #[arg(long, default_value = pick::DEFAULT)]
    pub(super) mind: String,

    /// The model that describes what the camera sees, when sight is on
    #[arg(long, default_value = eyes::MODEL)]
    pub(super) eyes: String,

    /// Seconds of quiet before chatty mode keeps the conversation going, instead of 3 to 20 at random, with calls at
    /// night too, for trying it out
    #[arg(long, hide = true)]
    pub(super) line_every: Option<u64>,

    /// A photo to look at instead of the camera's, with sight on for this run, for trying it out
    #[arg(long, hide = true)]
    pub(super) photo: Option<PathBuf>,

    /// Starts the first conversation, as with an empty memory, for trying it out
    #[arg(long, hide = true)]
    pub(super) meet: bool,
}

pub async fn run(store: &Store, llama: &Client, embedder: &str, db: &Path, args: Args, how: How, launch: Instant) -> Result<()> {
    let Up {
        lock: _lock,
        screen,
        mut from_page,
        rover,
        mut reports,
        brake,
        eyes,
        mouth,
        ears,
        mut hearing,
        speakers,
        mind,
        calling,
        mut status,
        quiet_since,
        mut seen,
        voices,
        trace,
        muted,
    } = start(store, llama, embedder, db, &args, how, launch).await?;
    let lookups = lookup::lookups(store, &screen)?;
    // `/mind` puts another Mind in charge mid-run, so each pass takes these parts with the one in charge then.
    let first = Arc::new(mind);
    let mut mind = first.clone();
    let parts = Parts {
        store,
        llama,
        mind: &first,
        rover: rover.as_ref(),
        eyes: eyes.as_ref(),
        lookups: &lookups,
        mouth: mouth.as_deref(),
        room: ears.as_ref().map(|ears| &ears.room),
        embedder,
        screen: &screen,
        trace: &trace,
    };

    if let Some(muted) = muted {
        screen.note(match muted {
            Muted::All => "Muted: Unmute in the window or the menu bar lets it hear and speak again.",
            Muted::Mic => "Microphone off: Talk, or Microphone On in Settings or the menu bar, turns it on.",
        });
    } else if let Some(ears) = &ears {
        let name = if ears.hears_its_name.load(Ordering::SeqCst) { format!("say \"{}\", ", contract::CALL) } else { String::new() };
        screen.note(&format!("Asleep: {name}press Enter on an empty line, or Talk on the page, to wake {}.", contract::NAME));
        if brake.is_some() && name.is_empty() {
            screen.note("No keyword detector: a spoken \"stop\" brakes once it's heard as words. Stop on the page brakes at once.");
        }
    }
    let mut meeting = if args.meet { Some(FirstMeeting::new(ears.is_some())) } else { after_setup(store, ears.is_some())? };
    // Voiceprints of the lines the first conversation asks for, until there are enough for the owner's.
    let mut prints: Vec<Vec<f32>> = Vec::new();
    // Said once, at the next wake.
    let mut offer = meeting.is_none() && offer_due(store)?;
    let mut turns =
        Turns::new(ears.is_some(), args.line_every.map(Duration::from_secs), voices, quiet_since, Instant::now()).start_muted(muted);
    turns.answer_only_me(people::only_me(store)?);
    let mut reader: Option<Reader> = None;
    if let Some(steps) = &meeting {
        if turns.wake() {
            woke(&ears, &mouth, &screen);
        }
        screen.note(HOW);
        meet(parts, steps);
        // Started by itself after setup once only: a restart before an answer leaves it to "set me up".
        store.set_setting(onboarding::PROGRESS, &steps.progress())?;
    }
    sign(store, &screen, meeting.as_ref(), ears.is_some())?;
    let (mut dropped_shown, mut gaps_shown) = (0, (0, 0));
    // A Mind picked for good in Settings or the new Mind's offer, and the one to delete once it's in charge.
    let (mut for_good, mut then_delete) = (false, None::<String>);
    let mut coach_at = Instant::now();
    let mut lines = BufReader::new(tokio::io::stdin()).lines();
    // One upkeep for a whole quiet spell, kept from pass to pass: made anew on every pass, it was dropped by whichever
    // branch fired first, the 2 s learning tick among them, so with ears on it only ever finished at startup.
    let mut upkeep: Option<(i64, Pin<Box<_>>)> = None;
    // A report's reading or writing, for its pause in the talk, kept from pass to pass the same way.
    let mut writing: Option<(i64, Pin<Box<_>>)> = None;
    // A plan's laying out, for its pause, the same way.
    let mut laying: Option<(i64, Pin<Box<_>>)> = None;
    // The Library's quiet-time work, one batch or one scanned page at a time; after a failure it waits a while.
    let mut shelving: Option<Pin<Box<_>>> = None;
    let mut shelve_after = Instant::now();
    // A web search key from Settings, being tried.
    let mut checking: Option<Pin<Box<_>>> = None;
    // What a gathering of lines heard stopped at, taken before anything newer.
    let mut held = VecDeque::new();
    screen.prompt();
    loop {
        // Muted, Fren's lines are shown and not said, as in `ukoo chat`.
        let parts = Parts { mind: &mind, mouth: mouth.as_deref().filter(|_| !turns.muted()), ..parts };
        let quiet_since = turns.quiet_since();
        let pending = store.open_conversation()?.is_some()
            || !store.unsummarized()?.is_empty()
            || !store.due_topics(Timestamp::now().as_second())?.is_empty();
        // A reading aloud isn't a quiet spell: upkeep uses the Mind, and the voice needs the computer to keep up.
        if !pending || turns.reading_aloud() || upkeep.as_ref().is_some_and(|(since, _)| *since != quiet_since) {
            upkeep = None;
        }
        if pending && upkeep.is_none() && !turns.reading_aloud() {
            // It holds its own Mind across passes, so a switch can't pull the one it uses away.
            let (mind, lookups) = (mind.clone(), &lookups);
            upkeep =
                Some((quiet_since, Box::pin(async move { upkeep_when_quiet(store, llama, &mind, embedder, lookups, quiet_since).await })));
        }
        let voice_busy = mouth.as_ref().is_some_and(|mouth| mouth.busy());
        if shelving.is_none() && Instant::now() >= shelve_after && !turns.reading_aloud() && !voice_busy && library::work_waiting(store) {
            shelving = Some(Box::pin(library::tidy(store, llama, embedder)));
        }
        // A report is read for and written in a pause, as upkeep's work is: anything said drops it until the next.
        if !seen.reports.waits() || turns.reading_aloud() || writing.as_ref().is_some_and(|(since, _)| *since != quiet_since) {
            writing = None;
        }
        if writing.is_none()
            && !turns.reading_aloud()
            && let Some(step) = seen.reports.step()
        {
            let (mind, lookups, screen) = (mind.clone(), &lookups, &screen);
            writing =
                Some((quiet_since, Box::pin(async move { report::when_quiet(lookups, llama, &mind, screen, quiet_since, step).await })));
        }
        // A plan is laid out in a pause too, once Fren has said its start, and anything said drops it until the next.
        if seen.unlaid.is_none() || turns.reading_aloud() || laying.as_ref().is_some_and(|(since, _)| *since != quiet_since) {
            laying = None;
        }
        if laying.is_none()
            && !turns.reading_aloud()
            && !voice_busy
            && let Some(unlaid) = seen.unlaid.clone()
        {
            let mind = mind.clone();
            laying = Some((quiet_since, Box::pin(async move { docs::lay_out(llama, &mind, quiet_since, unlaid).await })));
        }
        let coach_wake = store.next_plan_at()?.map(|at| {
            let wait = (at - Timestamp::now().as_second()).clamp(0, COACH_CHECK.as_secs() as i64);
            coach_at.max(Instant::now() + Duration::from_secs(wait as u64))
        });
        sync(&turns, &ears, &calling);
        // The page's voice, speed and volume follow the mouth, set there or by the pace skill.
        if let Some(mouth) = &mouth
            && status.follow(mouth)
        {
            status.show(&screen, store)?;
        }
        // The page's chatty switch follows the mode, however it ended: no answer, a goodbye, Stop, sleep or mute.
        if status.chatty != turns.chatty() {
            status.chatty = turns.chatty();
            status.show(&screen, store)?;
        }
        // A reading aloud gets its next piece as the voice runs low, and is over once all of it has been said.
        let read_out = match (reader.as_mut(), &mouth) {
            (Some(reader), Some(mouth)) if turns.reading_aloud() => feed(reader, mouth),
            _ => false,
        };
        // The line just said, kept until the Mind takes it; and whether the prompt is wiped, or left behind already.
        let (mut line, mut shown): (Option<Said>, bool) = (None, false);
        let event = tokio::select! {
            typed = lines.next_line() => match typed? {
                // Enter has left the prompt behind: nothing to wipe, and a new one to draw.
                Some(text) => {
                    shown = true;
                    let event = Event::Line { text: text.trim().to_string(), meeting: takes(meeting.as_ref(), &text) };
                    line = Some(Said::typed(text, true));
                    Some(event)
                }
                None => break,
            },
            done = finished(&mut upkeep), if upkeep.is_some() => {
                upkeep = None;
                screen.clear_prompt();
                after_upkeep(parts, done)?;
                status.show(&screen, store)?;
                screen.prompt();
                // A whole quiet spell before the next try, so a failure can't spin.
                Some(Event::Upkept)
            }
            done = worked(&mut shelving), if shelving.is_some() => {
                shelving = None;
                match done {
                    Ok(Some(note)) => {
                        screen.clear_prompt();
                        screen.note(&note);
                        screen.to_page(crate::memory::library::shelf(store)?);
                        screen.prompt();
                    }
                    Ok(None) => {}
                    Err(e) => {
                        shelve_after = Instant::now() + LIBRARY_AGAIN;
                        screen.clear_prompt();
                        screen.note(&format!("The Library's quiet-time work stopped for a while: {e:#}"));
                        screen.prompt();
                    }
                }
                None
            }
            (unlaid, laid) = finished(&mut laying), if laying.is_some() => {
                laying = None;
                screen.clear_prompt();
                docs::laid(store, &screen, &mut seen, unlaid, laid)?;
                screen.prompt();
                None
            }
            came = finished(&mut writing), if writing.is_some() => {
                writing = None;
                screen.clear_prompt();
                // Typed in `ukoo chat`, Fren never sleeps, so it tells at once.
                report::came(parts, &mut seen, came, ears.is_none() || turns.awake())?;
                screen.prompt();
                None
            }
            tried = worked(&mut checking), if checking.is_some() => {
                checking = None;
                let (result, key) = tried?;
                lookup::key_checked(store, &lookups, &screen, result, &key);
                screen.to_page(settings::shown(store, &lookups)?);
                None
            }
            Some(from) = next(&mut from_page) => match from {
                FromPage::Said(text) => {
                    screen.clear_prompt();
                    shown = true;
                    let event = Event::Line { text: text.trim().to_string(), meeting: takes(meeting.as_ref(), &text) };
                    line = Some(Said::typed(text, false));
                    Some(event)
                }
                FromPage::Typing => Some(Event::Typing),
                FromPage::Wake => Some(Event::Called),
                FromPage::FirstTalk(true) if meeting.is_none() => {
                    offer = false;
                    if turns.wake() {
                        woke(&ears, &mouth, &screen);
                    }
                    screen.note(HOW);
                    let steps = meeting.insert(set_up(store, ears.is_some())?);
                    meet(parts, steps);
                    store.set_setting(onboarding::PROGRESS, &steps.progress())?;
                    sign(store, &screen, Some(steps), ears.is_some())?;
                    None
                }
                FromPage::FirstTalk(false) => {
                    if let Some(steps) = meeting.take() {
                        set_aside(store, &screen, steps, ears.is_some())?;
                    }
                    None
                }
                FromPage::FirstTalk(true) => None,
                FromPage::Hush { halted } => Some(Event::Hush { talking: mouth.as_ref().is_some_and(|mouth| mouth.busy()), halted }),
                FromPage::Mind(name) => Some(Event::PickedMind(name)),
                FromPage::Sleep => Some(Event::Sleep { talking: mouth.as_ref().is_some_and(|mouth| mouth.busy()) }),
                FromPage::Mute { halted } => Some(Event::Mute { halted }),
                FromPage::Unmute => Some(Event::Unmute),
                FromPage::Mic { on, halted } => Some(Event::Mic { on, halted }),
                FromPage::Chatty(on) => Some(Event::Chatty { on }),
                FromPage::Sarcasm(on) => {
                    if let Err(e) = sarcasm::switch(store, llama, embedder, on).await {
                        screen.note(&format!("Sarcasm wasn't switched {}: {e:#}", if on { "on" } else { "off" }));
                    }
                    screen.to_page(settings::shown(store, &lookups)?);
                    None
                }
                FromPage::Settings => {
                    screen.to_page(settings::shown(store, &lookups)?);
                    None
                }
                FromPage::Set(setting) => {
                    if let Setting::OnlyMe(on) = setting {
                        turns.answer_only_me(on);
                    }
                    settings::set(store, setting)?;
                    screen.to_page(settings::shown(store, &lookups)?);
                    None
                }
                FromPage::ForgetSpeech => {
                    speech::forget_all(store)?;
                    screen.note("Deleted the kept speech.");
                    screen.to_page(settings::shown(store, &lookups)?);
                    None
                }
                FromPage::WebKey(key) => {
                    // Spawned, so a long reply doesn't use up its time.
                    checking = Some(Box::pin(tokio::spawn(web::check(key))));
                    None
                }
                FromPage::ForgetWebKey => {
                    checking = None;
                    lookup::forget_key(store, &lookups, &screen);
                    screen.to_page(settings::shown(store, &lookups)?);
                    None
                }
                FromPage::Words => {
                    screen.to_page(settings::words(store)?);
                    None
                }
                FromPage::GetMind(file) => {
                    match &screen.page {
                        Some(page) if minds::can_get(&crate::ukoo_folder(), &file) => {
                            tokio::spawn(minds::get(crate::ukoo_folder(), page.clone(), mind.contract.model.clone(), file));
                        }
                        _ => screen.note(&format!("{} isn't the Mind this Ukoo offers.", minds::shown(&file))),
                    }
                    None
                }
                FromPage::UseMind { file, old } => {
                    store.set_setting(minds::PICKED, &stem(&file))?;
                    if let Some(page) = &screen.page {
                        page.forget_mind_offer();
                    }
                    // Not now: the Mind in charge stays, at every start too.
                    if same(&file, &mind.contract.model) {
                        None
                    } else {
                        for_good = true;
                        then_delete = (old == OldMind::Delete).then(|| mind.contract.model.clone());
                        Some(Event::PickedMind(file))
                    }
                }
                FromPage::DeleteMind(file) => {
                    match minds::delete(&crate::ukoo_folder(), &file, &mind.contract.model) {
                        Ok(()) => screen.note(&format!("Deleted {}.", minds::shown(&file))),
                        Err(e) => screen.note(&format!("{e:#}.")),
                    }
                    (status.minds, status.mind_files) = (llama.minds(), minds::here(&crate::ukoo_folder()));
                    status.show(&screen, store)?;
                    None
                }
                FromPage::ForgetWord(word) => {
                    if let Some(gone) = taught_words::forget(store, &word)? {
                        screen.note(&format!("Forgot the word {}.", gone.word));
                    }
                    settings::words_changed(store, mouth.as_deref(), &screen)?;
                    None
                }
                FromPage::Speed(pace) => {
                    if let Some(mouth) = &mouth {
                        store.set_setting(VOICE_SPEED, &mouth.pace_to(pace).to_string())?;
                        if !mouth.busy() {
                            mouth.say(LIKE_THIS);
                        }
                    }
                    None
                }
                FromPage::Voice(name) => {
                    if let (Some(mouth), Some(voice)) = (&mouth, Voice::named(&name)) {
                        mouth.voice_to(voice);
                        voice.keep(store)?;
                        if !mouth.busy() {
                            for clause in SAMPLE {
                                mouth.say(clause);
                            }
                        }
                    }
                    None
                }
                FromPage::Volume(volume) => {
                    if let Some(mouth) = &mouth {
                        mouth.set_volume(volume);
                        store.set_setting(VOICE_VOLUME, &format!("{:.2}", mouth.volume()))?;
                        if !mouth.busy() {
                            mouth.say(LIKE_THIS);
                        }
                    }
                    None
                }
                FromPage::Docs => {
                    screen.to_page(docs::list(store)?);
                    None
                }
                FromPage::Open(id) => {
                    docs::open(store, &screen, &mut seen, id)?;
                    None
                }
                FromPage::Tick { doc: id, step, part, done } => {
                    docs::tick(store, &screen, &mut seen, id, step, part, done)?;
                    None
                }
                FromPage::TickItem { doc: id, list, item, done } => {
                    docs::tick_item(store, &screen, id, list, item, done)?;
                    None
                }
                FromPage::Memory(message) => {
                    if let Err(e) = memories::from_page(parts, message).await {
                        screen.note(&format!("The Memory view couldn't do that: {e:#}"));
                    }
                    None
                }
                FromPage::Library(message) => {
                    let parts = Parts { mind: &mind, mouth: mouth.as_deref().filter(|_| !turns.muted()), ..parts };
                    match library::from_page(parts, &mut seen, message, turns.reading_book()).await {
                        Ok(read) => read.map(Event::Read),
                        Err(e) => {
                            screen.note(&format!("The Library couldn't do that: {e:#}"));
                            None
                        }
                    }
                }
                // A step opened on the page asks for its smaller steps as they'd say it, so it goes through as a turn.
                FromPage::Upload { name, bytes } => {
                    let parts = Parts { mind: &mind, mouth: mouth.as_deref().filter(|_| !turns.muted()), ..parts };
                    if let Err(e) = library::uploaded(parts, &name, &bytes).await {
                        screen.note(&format!("The Library couldn't add {name}: {e:#}"));
                    }
                    None
                }
                FromPage::Expand { doc: id, step } => match docs::ask_for_smaller(store, id, step)? {
                    Some(text) => {
                        seen.plan = Some(id);
                        screen.clear_prompt();
                        shown = true;
                        let event = Event::Line { text: text.clone(), meeting: takes(meeting.as_ref(), &text) };
                        line = Some(Said::typed(text, false));
                        Some(event)
                    }
                    None => {
                        screen.note(&format!("There's no step {step} in d{id} to open."));
                        None
                    }
                },
                // Setup's, from a page left open since setup: Fren has everything already.
                FromPage::Download(_) | FromPage::Name(_) | FromPage::OpenSettings(_) | FromPage::Finish => None,
            }
            // Anything else done on the page is nothing to the floor, but says someone is there.
            .or(Some(Event::Touched)),
            Some(heard) = gather::next(&mut hearing, &mut held) => match gather::gather(heard, &mut hearing, &mut held) {
                (Heard::Words { text, ended, took, lasted, over, sound, unsure }, joined) => {
                    screen.clear_prompt();
                    shown = true;
                    if let Some(ears) = &ears {
                        let lost = ears.dropped.load(Ordering::SeqCst);
                        if lost > dropped_shown {
                            eprintln!("{}", dropped::lost_sound(&Zoned::now(), lost - dropped_shown));
                            screen.note(&format!("The microphone lost sound {} times: the Mac is too busy, so words can go missing.", lost - dropped_shown));
                            dropped_shown = lost;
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
                        // Whose voice it is tells people apart even before Fren knows its owner's.
                        Some(speakers) => {
                            let (speakers, heard) = (speakers.clone(), sound.clone());
                            tokio::task::spawn_blocking(move || speakers.voice(&heard)).await.ok().flatten()
                        }
                        _ => None,
                    };
                    let (trace, meeting, doubted) = (std::env::var_os("UKOO_TRACE").is_some(), takes(meeting.as_ref(), &text), unsure.len());
                    let event = Event::Heard(Words { text: text.clone(), ago, lasted, took, over, quiet, own_voice, voice, doubted, trace, meeting });
                    line = Some(Said {
                        text,
                        typed_here: false,
                        start: ended - ears::END_OF_SPEECH,
                        took,
                        joined,
                        sound: Some(sound),
                        unsure,
                        by: None,
                        owners: false,
                        owner_known: false,
                    });
                    Some(event)
                }
                (Heard::Over, _) => Some(Event::Over),
                (Heard::Failed(e), _) => {
                    screen.clear_prompt();
                    screen.note(&format!("Didn't catch that: {e}"));
                    screen.prompt();
                    None
                }
                (Heard::Called, _) => Some(Event::Called),
                // Shown while Fren is awake; a line it showed that came to nothing is cleared either way.
                (Heard::Hearing(text), _) => {
                    if text.is_empty() || turns.awake() {
                        screen.to_page(ToClient::Hearing { text });
                    }
                    None
                }
                // The ears have hushed it already, the moment the word was heard.
                (Heard::Stopped { halted }, _) => Some(Event::Stopped { halted }),
                (Heard::Trace(what), _) => {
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
                quiet: mouth.as_ref().map_or(OPEN_FOR, |mouth| mouth.quiet_for()),
                talking: ears.as_ref().is_some_and(|ears| ears.speaking.load(Ordering::SeqCst)),
            }),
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
            _ = std::future::ready(()), if read_out => Some(Event::ReadDone),
            _ = tokio::time::sleep(FEED_EVERY), if turns.reading_aloud() => None,
            // Typed, nobody hears it end: the wait counts from when the line went up.
            _ = tokio::time::sleep(ANSWER_CHECK), if turns.awaiting().is_some() => turns
                .awaiting()
                .map(|line| Event::AnswerCheck { quiet: parts.mouth.map_or_else(|| since(line.at), |mouth| mouth.quiet_for()) }),
        };
        // Anything said takes the computer first.
        if matches!(event, Some(Event::Line { .. } | Event::Heard(_))) {
            shelving = None;
        }
        let (mut next_event, mut quit, mut switched) = (event, false, None);
        while let Some(event) = next_event.take() {
            let heard = matches!(event, Event::Heard(_));
            let actions = turns.step(event, &When::now());
            if heard && !keeps_live_words(&actions) {
                screen.to_page(ToClient::Hearing { text: String::new() });
            }
            sync(&turns, &ears, &calling);
            let interrupted = || {
                ears.as_ref().is_some_and(|ears| ears.speaking.load(Ordering::SeqCst))
                    || hearing.as_ref().is_some_and(|heard| !heard.is_empty())
                    || !held.is_empty()
            };
            for action in actions {
                if !std::mem::replace(&mut shown, true) {
                    screen.clear_prompt();
                }
                match action {
                    // As of the line's words, so their own reply still runs and anything asked before them doesn't.
                    Action::Brake => {
                        if let (Some(brake), Some(said)) = (&brake, &line)
                            && brake.stop(said.start)
                        {
                            screen.note("Stopped the rover.");
                        }
                    }
                    Action::Note(text) => screen.note(&text),
                    Action::Log(line) => eprintln!("{line}"),
                    Action::Woke => {
                        woke(&ears, &mouth, &screen);
                        if std::mem::take(&mut offer) {
                            store.set_setting(onboarding::PROGRESS, "offered")?;
                            say_line(parts, &onboarding::offer(), false);
                        }
                        // A report written while it slept is told now, and shown.
                        if let Some((line, doc)) = seen.reports.take_held() {
                            report::tell(parts, &mut seen, &line, doc)?;
                        }
                    }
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
                            screen.note("The first conversation carries on the next time Fren starts.");
                            sign(store, &screen, None, ears.is_some())?;
                        }
                    }
                    Action::Echo => {
                        if let Some(said) = &line {
                            screen.heard(said.text.trim(), said.typed_here);
                        }
                    }
                    Action::Quit => quit = true,
                    Action::NewConversation => {
                        // The catch-up below does the held upkeep's work.
                        upkeep = None;
                        match store.open_conversation()? {
                            Some(open) => {
                                store.end_conversation(open.id)?;
                                screen.note("Summarizing…");
                                screen.upkept(upkeep::catch_up(store, llama, &mind, embedder).await);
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
                                if let Some(changes) = steps.heard(answer) {
                                    remember_answer(store, &asked, answer)?;
                                    // The owner's voiceprint from the lines asked for: the print is kept, never the sound.
                                    if changes.contains(&Change::VoiceLine)
                                        && let (Some(speakers), Some(sound)) = (&speakers, &said.sound)
                                    {
                                        let (speakers, sound) = (speakers.clone(), sound.clone());
                                        prints.extend(tokio::task::spawn_blocking(move || speakers.voice(&sound)).await.ok().flatten());
                                    }
                                    if changes.contains(&Change::VoiceDone) {
                                        match speakers::print_of(&std::mem::take(&mut prints)) {
                                            Some(print) => {
                                                store.set_setting(speakers::PRINT, &serde_json::to_string(&print)?)?;
                                                turns.knows_owner(print);
                                                screen.note("Voices: knows yours now, from the first conversation.");
                                            }
                                            None => screen.note("Voices: too little heard to know yours; kept speech can teach it later."),
                                        }
                                    }
                                    settle(store, &screen, changes)?;
                                    store.set_setting(onboarding::PROGRESS, &steps.progress())?;
                                    meet(parts, steps);
                                    if steps.done() {
                                        welcome(store, &screen)?;
                                    }
                                }
                                steps.done() || steps.paused()
                            }
                            _ => false,
                        };
                        if done {
                            meeting = None;
                        }
                        sign(store, &screen, meeting.as_ref(), ears.is_some())?;
                    }
                    Action::TakeTurn { started, chatty, by } => {
                        if let Some(mut said) = line.take() {
                            said.by = by;
                            said.owners = turns.owners();
                            said.owner_known = turns.owner_known();
                            if meeting.is_none() && onboarding::asks_for_setup(&said.text) {
                                // Asked for, the first conversation takes the turn instead of the Mind.
                                offer = false;
                                screen.note(HOW);
                                let steps = meeting.insert(set_up(store, ears.is_some())?);
                                meet(parts, steps);
                                sign(store, &screen, Some(steps), ears.is_some())?;
                            } else {
                                // Off script, the first conversation waits and the person is followed.
                                if let Some(steps) = meeting.take_if(|steps| steps.off_script(&said.text)) {
                                    set_aside(store, &screen, steps, ears.is_some())?;
                                }
                                // Dropping them ends their requests, so the Mind answers now instead of finishing a summary,
                                // a report or a plan's layout first.
                                (upkeep, writing, laying) = (None, None, None);
                                let chose = take_turn(parts, &mut seen, &said, started, chatty).await;
                                next_event =
                                    Some(Event::Replied { said: said.text.trim().to_string(), chose: chose.map_err(|e| format!("{e:#}")) });
                            }
                        }
                    }
                    Action::EndReply => screen.end_reply(),
                    Action::ShowStatus => {
                        status.chatty = turns.chatty();
                        status.show(&screen, store)?;
                    }
                    Action::Say(text) => say_line(parts, &text, false),
                    Action::Remind(text) => say_reminder(parts, &text),
                    Action::CallOut(text) => {
                        let name = store.setting(chatty::OWNER_NAME)?;
                        say_line(parts, &chatty::call_out(name.as_deref(), &text), true);
                    }
                    Action::PlanUnanswered(plan) => screen.note(&plan_unanswered(store, plan)?),
                    Action::KeepGoing { asked, fresh } => {
                        let went = keep_going(parts, &mut seen, asked, fresh, interrupted).await;
                        next_event = Some(Event::KeptGoing { asked, went: went.map_err(|e| format!("{e:#}")) });
                    }
                    Action::TakeBeat { asked } => {
                        let taken = take_beat(parts, &mut seen, asked, interrupted).await;
                        next_event = Some(Event::BeatTaken(taken.map_err(|e| format!("{e:#}"))));
                    }
                    Action::Fetch(source) => {
                        let said = said_last(&seen.messages);
                        let told = seen.reading.as_ref().filter(|told| told.fresh()).map(|told| told.page(&said).to_string());
                        let kept = place::saved(store).ok().flatten();
                        let in_library = kept.as_ref().and_then(|saved| library::saved_leaf(store, saved));
                        let fetched = match (&mouth, source) {
                            (Some(_), _) if turns.muted() => Err(Unread::Failed(aloud::NO_VOICE)),
                            (None, _) => Err(Unread::Failed(aloud::NO_VOICE)),
                            (Some(_), Source::Book(leaf)) => library::fetch(parts, &mut seen, leaf, None).await,
                            (Some(_), Source::Here(leaf)) => {
                                let leaf = library::here(&seen, leaf);
                                library::fetch(parts, &mut seen, leaf, None).await
                            }
                            (Some(_), Source::Saved) if let Some(leaf) = in_library => {
                                library::fetch(parts, &mut seen, leaf, kept.as_ref()).await
                            }
                            (Some(_), source) => place::fetch(store, &lookups, told.as_deref(), source).await.map(|fetched| {
                                let opened = Opened { title: fetched.text.title.clone(), book: None };
                                (fetched, opened)
                            }),
                        };
                        if let Ok((fetched, _)) = &fetched {
                            seen.page = fetched.text.page();
                        }
                        next_event = Some(Event::Fetched(fetched.map(|(fetched, opened)| {
                            reader = Some(fetched);
                            opened
                        })));
                    }
                    Action::ReadOn => {
                        if let (Some(reader), Some(mouth)) = (reader.as_mut(), &mouth) {
                            seen.aloud = None;
                            mouth.mark();
                            reader.go_on();
                            place::keep(store, &reader.saved(Timestamp::now().as_second()))?;
                        }
                    }
                    Action::PauseReading => {
                        if let Some(desk) = seen.desk.as_mut() {
                            desk.stop_ahead();
                        }
                        if let (Some(reader), Some(mouth)) = (reader.as_mut(), &mouth) {
                            // Nothing to hush means the voice had said all it was handed.
                            mouth.hush();
                            let stopped_in = reader.stopped(mouth.cut_off().as_deref());
                            seen.aloud = Some(reader.riding(stopped_in));
                            place::keep(store, &reader.saved(Timestamp::now().as_second()))?;
                            library::stopped_at(parts, &mut seen, reader.place());
                        }
                    }
                    Action::EndReading => {
                        (reader, seen.aloud) = (None, None);
                        *screen.lighting.lock().unwrap() = None;
                        place::forget(store)?;
                    }
                    Action::Mute => mute(Some(Muted::All), &ears, &mouth, store, &mut status, &screen)?,
                    Action::MicOff => mute(Some(Muted::Mic), &ears, &mouth, store, &mut status, &screen)?,
                    Action::Unmute => mute(None, &ears, &mouth, store, &mut status, &screen)?,
                    Action::ListMinds => {
                        let minds = llama.minds();
                        screen.note(&pick::listing(&parts.mind.contract.model, &minds));
                        status.minds = minds;
                        status.show(&screen, store)?;
                    }
                    Action::SwitchMind(asked) => {
                        // A summary, the news, a report or a layout would load the old Mind straight back.
                        (upkeep, writing, laying) = (None, None, None);
                        match switch_mind(parts, &seen, &asked).await {
                            Ok((next, names)) => {
                                let until = if std::mem::take(&mut for_good) { "" } else { " until Fren restarts" };
                                screen
                                    .note(&format!("Thinking with {}{until}; its first reply waits for it to load.", next.contract.model));
                                if let Some(old) = then_delete.take() {
                                    match minds::delete(&crate::ukoo_folder(), &old, &next.contract.model) {
                                        Ok(()) => screen.note(&format!("Deleted {}.", minds::shown(&old))),
                                        Err(e) => screen.note(&format!("{e:#}: Settings can delete it later.")),
                                    }
                                }
                                (status.mind, status.minds) = (next.contract.model.clone(), names);
                                status.mind_files = minds::here(&crate::ukoo_folder());
                                status.show(&screen, store)?;
                                switched = Some(next);
                            }
                            Err(why) => {
                                (for_good, then_delete) = (false, None);
                                screen.note(&why);
                                // The page's menu waits on a status to show the Mind still in charge.
                                status.show(&screen, store)?;
                            }
                        }
                    }
                }
            }
        }
        if let Some(next) = switched {
            mind = Arc::new(next);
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

/// Puts the Mind `asked` names in charge, and says which can talk. The one in charge unloads first so the two never
/// fill memory together: the new one loads as it's asked whether it thinks.
async fn switch_mind(parts: Parts<'_>, seen: &Seen, asked: &str) -> Result<(Mind, Vec<String>), String> {
    let Parts { llama, mind, .. } = parts;
    let minds = llama.minds();
    let name = pick::choose(asked, &mind.contract.model, &minds)?;
    let current = &mind.contract.model;
    llama.unload(current).await.map_err(|e| format!("Still thinking with {current}: it didn't unload ({e:#})."))?;
    let next = mind.on(llama, &name).await.map_err(|e| format!("Couldn't switch to {name}: {e:#}"))?;
    read_ahead(Parts { mind: &next, ..parts }, seen, &Zoned::now()).map_err(|e| format!("Couldn't load {name}: {e:#}"))?;
    Ok((next, minds))
}

/// What every turn talks to.
#[derive(Clone, Copy)]
pub(super) struct Parts<'a> {
    pub(super) store: &'a Store,
    pub(super) llama: &'a Client,
    pub(super) mind: &'a Mind,
    pub(super) rover: Option<&'a Rover>,
    pub(super) eyes: Option<&'a Eyes>,
    pub(super) lookups: &'a Lookups,
    pub(super) mouth: Option<&'a Mouth>,
    /// What the microphone heard lately, when Fren can hear.
    pub(super) room: Option<&'a RoomSound>,
    pub(super) embedder: &'a str,
    pub(super) screen: &'a Screen,
    pub(super) trace: &'a Trace,
}

/// How long ago a time in Unix seconds was.
fn since(at: i64) -> Duration {
    Duration::from_secs((Timestamp::now().as_second() - at).max(0) as u64)
}

/// Hands the voice the next piece of a reading once it runs low; true once all of the reading has been said.
fn feed(reader: &mut Reader, mouth: &Mouth) -> bool {
    let (waiting, making) = mouth.queued();
    if let Some(piece) = reader.next_piece(waiting, making) {
        match reader.handed_shown() {
            Some(shown) => mouth.say_shown(&piece, shown, false),
            None => mouth.say(&piece),
        }
    }
    reader.all_given() && !mouth.busy()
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
    eprintln!("{}", dropped::awake(&Zoned::now()));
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
fn slept(ears: &Option<Ears>, mouth: &Option<Arc<Mouth>>, screen: &Screen, why: &'static str) {
    if let Some(ears) = ears {
        ears.awake.store(false, Ordering::SeqCst);
    }
    if let Some(mouth) = mouth {
        mouth.soft_tone();
    }
    eprintln!("{}", dropped::asleep(&Zoned::now(), why));
    screen.note(&format!("{why} {}", unheard(ears)));
}

/// Muted, the voice goes silent and the microphone closes; with only the microphone off, the voice goes on. Memory keeps
/// either; unmuted, both are on.
fn mute(
    to: Option<Muted>,
    ears: &Option<Ears>,
    mouth: &Option<Arc<Mouth>>,
    store: &Store,
    status: &mut Status,
    screen: &Screen,
) -> Result<()> {
    if let Some(mouth) = mouth {
        mouth.mute(to == Some(Muted::All));
    }
    if let Some(ears) = ears {
        ears.awake.store(false, Ordering::SeqCst);
        let open = to.is_none();
        if let Err(e) = ears.hear(open) {
            screen.note(&format!("The microphone didn't {}: {e:#}", if open { "open" } else { "close" }));
        }
    }
    match to {
        Some(muted) => store.set_setting(MUTED, muted.keep())?,
        None => store.remove_setting(MUTED)?,
    }
    screen.note(match to {
        Some(Muted::All) => "Muted: it says nothing and hears nothing, its name included, until you unmute it.",
        Some(Muted::Mic) => "Microphone off: it hears nothing, its name included, and still talks and reads aloud.",
        None if status.muted => "Unmuted.",
        None => "Microphone on.",
    });
    (status.muted, status.mic_off) = (to == Some(Muted::All), to == Some(Muted::Mic));
    status.show(screen, store)
}

/// The next message on a channel that may not exist; never, when it doesn't.
pub(super) async fn next<T>(channel: &mut Option<mpsc::UnboundedReceiver<T>>) -> Option<T> {
    match channel {
        Some(channel) => channel.recv().await,
        None => std::future::pending().await,
    }
}

/// The Library's quiet-time work under way; with none, never done.
async fn worked<F: Future>(job: &mut Option<Pin<Box<F>>>) -> F::Output {
    match job {
        Some(job) => job.as_mut().await,
        None => std::future::pending().await,
    }
}

/// A quiet spell's work under way, upkeep's or a report's; with none, never done.
async fn finished<F: Future>(work: &mut Option<(i64, Pin<Box<F>>)>) -> F::Output {
    match work {
        Some((_, work)) => work.as_mut().await,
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

/// The lock, tried until `wait` runs out: a process another one starts can hold a lock just let go for a moment.
pub(crate) fn lock_within(db: &Path, wait: Duration) -> Result<File> {
    let until = Instant::now() + wait;
    loop {
        match lock(db) {
            Err(_) if Instant::now() < until => std::thread::sleep(Duration::from_millis(20)),
            taken => return taken,
        }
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

    #[test]
    fn waits_for_a_lock_let_go_soon_but_not_for_a_running_chat() {
        let db = std::env::temp_dir().join(format!("ukoo-lock-soon-{}.sqlite", std::process::id()));
        let first = lock(&db).unwrap();
        assert!(lock_within(&db, Duration::from_millis(60)).is_err());
        let letting_go = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(40));
            drop(first);
        });
        lock_within(&db, Duration::from_secs(2)).unwrap();
        letting_go.join().unwrap();
        std::fs::remove_file(db.with_extension("sqlite.lock")).unwrap();
    }
}
