//! `ukoo chat`, `ukoo talk` and `ukoo serve` starting: the memory's lock, the face page, a body, sight, the voice and the
//! Mind, until Fren can hear and answer.

use std::fs::File;
use std::io::Write;
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::Result;
use jiff::{Timestamp, Zoned};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use ukoo_core::contract::{self, Abilities, Body};
use ukoo_core::starting::{Starting, Starts, seconds};
use ukoo_protocol::{Step, ToClient};

use crate::audio::ears::{Ears, Heard};
use crate::audio::keywords;
use crate::audio::mouth::Mouth;
use crate::audio::speakers::{self, Speakers, Voices};
use crate::audio::voices::Voice;
use crate::body::eyes::{self, Eyes};
use crate::body::page::{self, FromPage, Page};
use crate::body::rover::{self, Brake, Rover};
use crate::memory::speech;
use crate::memory::store::Store;
use crate::memory::upkeep;
use crate::memory::words as taught_words;
use crate::mind::Mind;
use crate::mind::llama::{Client, same, stem};
use crate::mind::pick;
use crate::setup::minds;
use crate::setup::plan::With;
use crate::talk::chat::{Args, MUTED, Seen, VOICE_SPEED, VOICE_VOLUME, lock, remembered};
use crate::talk::screen::{Screen, Status, clock, draw_starting, paced, watch_face, watch_saying};
use crate::talk::trace::Trace;
use crate::talk::turns::Muted;
use crate::talk::{library, sarcasm};

/// How Fren runs.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum How {
    /// `ukoo chat`: typed, in the terminal or on the face page.
    Chat,
    /// `ukoo talk`: by voice too, with the face shown in the Ukoo app or the browser.
    Talk,
    /// `ukoo serve`: by voice, for the Ukoo app; the face page on `port`, any free one at 0, behind a token. The first
    /// line it prints is the page's address.
    Serve { port: u16 },
}

/// Where the memory keeps what the last starts took.
const STARTS: &str = "starts";
/// How often the starting line is drawn again.
const REDRAW: Duration = Duration::from_millis(250);

/// What the chat loop runs on once Fren is up.
pub(super) struct Up {
    /// Held while the chat runs: two chats on one memory would both summarize the same conversations.
    pub(super) lock: File,
    pub(super) screen: Screen,
    pub(super) from_page: Option<mpsc::UnboundedReceiver<FromPage>>,
    pub(super) rover: Option<Rover>,
    pub(super) reports: Option<mpsc::UnboundedReceiver<String>>,
    pub(super) brake: Option<Brake>,
    pub(super) eyes: Option<Eyes>,
    pub(super) mouth: Option<Arc<Mouth>>,
    pub(super) ears: Option<Ears>,
    pub(super) hearing: Option<mpsc::UnboundedReceiver<Heard>>,
    pub(super) speakers: Option<Arc<Speakers>>,
    pub(super) mind: Mind,
    pub(super) calling: Arc<AtomicBool>,
    pub(super) status: Status,
    /// When the conversation carried on had its last turn; now, when there's none.
    pub(super) quiet_since: i64,
    pub(super) seen: Seen,
    pub(super) voices: Voices,
    pub(super) trace: Trace,
    /// Muted, or only its microphone off, when it last stopped, so it starts that way.
    pub(super) muted: Option<Muted>,
}

/// Starts Fren, showing how long is left as it goes; `launch` is when the program started.
pub(super) async fn start(store: &Store, llama: &Client, embedder: &str, db: &Path, args: &Args, how: How, launch: Instant) -> Result<Up> {
    let voice = how != How::Chat;
    let lock = lock(db)?;
    let port = match how {
        How::Serve { port } => port,
        How::Chat | How::Talk => page::PORT,
    };
    // Any program on the computer can claim the page's origin, so every Fren's socket wants the token made here.
    let (page, from_page, serving) = match Page::serve(port, Some(page::token())).await {
        Ok((page, from_page)) => {
            let serving = match how {
                How::Serve { .. } => format!("Face: {}", page.origin()),
                How::Chat | How::Talk => format!("Face: {}", page.address()),
            };
            (Some(page), Some(from_page), serving)
        }
        // The app shows nothing but the page.
        Err(e) if matches!(how, How::Serve { .. }) => return Err(e),
        Err(e) => (None, None, format!("No face page: {e:#}")),
    };
    match (&page, how) {
        // The app reads the address here, token and all; the notes that follow it go to a log, so they leave it out.
        (Some(page), How::Serve { .. }) => println!("{}", page.address()),
        (Some(page), How::Talk) => page.open_soon(),
        _ => {}
    }
    let face = page.clone();
    let screen = Screen::new(page, voice);
    // What the start holds decides how long it takes: summaries to write first, and a Mind out of memory to load.
    store.end_if_silent(Timestamp::now().as_second())?;
    match sarcasm::forget_switch_once(store, Timestamp::now().as_second()) {
        Ok(true) => screen.note("Sarcasm is off: its switch is out of Settings until it's ready."),
        Ok(false) => {}
        Err(e) => screen.note(&format!("The sarcasm switch's rule couldn't be forgotten: {e:#}")),
    }
    let waiting = store.unsummarized()?.len();
    let profile = waiting == 0 && store.setting(upkeep::PROFILE)?.is_none() && store.counts()?.1 > 0;
    let model = starting_mind(args, store, llama)?;
    let cold = !llama.loaded().iter().any(|(name, _)| same(name, &model));
    let loading = Loading::begin(&screen, Starting::new(&past(store), voice, (waiting + usize::from(profile)) as u32, cold), launch);
    // Fren is offered the skills of whatever body answers, and none when nothing does.
    let (body, rover, reports, found) = match rover::find().await {
        Ok(Some((rover, body, found, reports))) => (body, Some(rover), Some(reports), found),
        Ok(None) => (Body::Nothing, None, None, "Body: none connected".to_string()),
        Err(e) => (Body::Nothing, None, None, format!("Body: none connected ({e:#})")),
    };
    if let (Some(face), Some(rover)) = (&face, &rover) {
        face.brakes(rover.brake());
    }
    llama.has(embedder)?;
    let (eyes, sight) = sight(store, llama, args, &body)?;

    let (conversations, facts) = store.counts()?;
    screen.line(&format!("{} · Ukoo OS · mind {model}", contract::NAME));
    screen.note(&format!("Memory: {} ({conversations} conversations, {facts} facts)", db.display()));
    screen.note(&found);
    screen.note(&format!("Sight: {sight}"));
    screen.note(&serving);
    if voice {
        loading.step(Step::Voice);
    }
    let brake = rover.as_ref().map(Rover::brake);
    let muted = if voice { store.setting(MUTED)?.map(|kept| Muted::kept(&kept)) } else { None };
    let mut audio = Audio::load(store, voice, muted, brake.clone(), &screen).await?;
    let can = Abilities { hear: audio.ears.is_some(), see: eyes.is_some(), show: face.is_some() };
    let mind = Mind::new(llama, &model, body, can).await?;
    let calling = Arc::new(AtomicBool::new(false));
    if let (Some(face), Some(mouth)) = (face, &audio.mouth) {
        let awake = audio.ears.as_ref().map(|ears| ears.awake.clone());
        watch_saying(face.clone(), mouth.clone(), screen.replies.clone(), screen.lighting.clone());
        watch_face(face, mouth.clone(), screen.replying.clone(), screen.looking.clone(), screen.looking_up.clone(), awake, calling.clone());
    }
    let mut status = Status {
        mind: mind.contract.model.clone(),
        minds: Vec::new(),
        mind_files: Vec::new(),
        body: found.trim_start_matches("Body: ").to_string(),
        voice: match (&audio.mouth, &audio.ears, voice) {
            (Some(_), Some(_), _) => "Kokoro speaks, Parakeet hears".to_string(),
            (Some(_), None, _) => "Kokoro speaks; no hearing".to_string(),
            (None, _, true) => "unavailable".to_string(),
            (None, _, false) => "off: ukoo talk turns it on".to_string(),
        },
        voiced: audio.ears.is_some(),
        speed: audio.mouth.as_ref().map(|mouth| mouth.pace()),
        volume: audio.mouth.as_ref().map(|mouth| mouth.volume()),
        speaks_as: audio.mouth.as_ref().map(|mouth| mouth.voice()),
        muted: muted == Some(Muted::All),
        mic_off: muted == Some(Muted::Mic),
        chatty: false,
    };
    status.show(&screen, store)?;

    // Summaries are what recall searches, so earlier conversations get theirs before anything is asked.
    if waiting > 0 {
        loading.step(Step::Summaries);
        screen.note(&format!("Summarizing {waiting} earlier conversation{}…", if waiting == 1 { "" } else { "s" }));
        screen.upkept(upkeep::catch_up(store, llama, &mind, embedder).await);
        status.show(&screen, store)?;
    } else if profile {
        loading.step(Step::Summaries);
        screen.note("Writing what Fren keeps in mind about you…");
        screen.upkept(upkeep::catch_up(store, llama, &mind, embedder).await);
    }
    match library::read_again_once(store).await {
        Ok(Some(note)) => screen.note(&note),
        Ok(None) => {}
        Err(e) => screen.note(&format!("The Library couldn't read its documents again: {e:#}")),
    }
    loading.step(Step::Mind);
    let mut quiet_since = Timestamp::now().as_second();
    let mut seen = Seen::default();
    if let Some(open) = store.open_conversation()? {
        screen.note(&format!("Carrying on the conversation from {} ({} turns).", clock(open.started_at), open.turns));
        quiet_since = open.last_turn_at;
        seen = remembered(store, open.id, &screen)?;
    }
    // Last, since summarizing replaces what the Mind has read: after a restart, rereading a long conversation took 3.6 s.
    let (system, hi) = (
        mind.contract.system_prompt(&Zoned::now(), &store.preferences(contract::MOST_PREFERENCES)?, &upkeep::profile(store)?),
        ["hi".to_string()],
    );
    let history = &contract::history(&seen.messages);
    let (warmed, embedded) = tokio::join!(mind.warm_up(llama, &system, history), llama.embed(embedder, &hi));
    // Only a head start: on a swapping 8 GB PC loading can outlast the read timeout, and that mustn't end Fren.
    for (what, done) in [("the Mind", warmed), ("memory search", embedded.map(drop))] {
        if let Err(e) = done {
            eprintln!("couldn't load {what} ahead: {e:#}");
        }
    }
    status.minds = llama.minds();
    status.mind_files = minds::here(&crate::ukoo_folder());
    status.show(&screen, store)?;
    let picked = store.setting(minds::PICKED)?;
    if let Some(offer) = minds::offer(&crate::ukoo_folder(), &mind.contract.model, picked.as_deref()) {
        screen.to_page(offer);
    }
    if let Some(page) = screen.page.clone() {
        tokio::spawn(minds::look_and_offer(page, mind.contract.model.clone(), picked));
    }
    let voices = audio.voices(store, &screen).await?;
    loading.finish(&screen, store)?;
    let trace = Trace::start(db, std::env::var_os("UKOO_TRACE").is_some());
    if let Some(path) = trace.path() {
        screen.note(&format!("Trace: a line a turn in {}", path.display()));
    }
    screen.note("Type to talk. /new ends the conversation, /mind changes the Mind, /quit leaves.");
    let Audio { mouth, ears, hearing, speakers, .. } = audio;
    Ok(Up {
        lock,
        screen,
        from_page,
        rover,
        reports,
        brake,
        eyes,
        mouth,
        ears,
        hearing,
        speakers,
        mind,
        calling,
        status,
        quiet_since,
        seen,
        voices,
        trace,
        muted,
    })
}

/// Fren's eyes, if it has any, and a line saying what sight is. Sight is the computer's camera, so it's for Fren with no
/// body; a body looks with its own.
fn sight(store: &Store, llama: &Client, args: &Args, body: &Body) -> Result<(Option<Eyes>, String)> {
    Ok(match (body, eyes::is_on(store)? || args.photo.is_some()) {
        (_, false) => (None, "off: `ukoo sight on` turns it on".to_string()),
        (Body::Rover { .. }, true) => (None, "off while a body is connected".to_string()),
        (Body::Nothing, true) => match llama.has(&args.eyes) {
            Ok(_) if args.photo.is_some() || !crate::setup::ffmpeg_missing() => {
                (Some(Eyes::new(&args.eyes, args.photo.clone())), format!("the camera, described by {} when Fren looks", args.eyes))
            }
            // Sight was turned on before its parts came: they come now, in the background, rather than at every first run.
            _ => {
                tokio::spawn(async move {
                    if let Err(e) = crate::setup::get_parts(With::SIGHT, true).await {
                        eprintln!("couldn't get sight's parts: {e:#}");
                    }
                });
                (None, "getting ready: its download runs now, and it works from the next start".to_string())
            }
        },
    })
}

/// Fren's voice and hearing, and the voices it tells apart: none of them in `ukoo chat`.
#[derive(Default)]
struct Audio {
    mouth: Option<Arc<Mouth>>,
    ears: Option<Ears>,
    hearing: Option<mpsc::UnboundedReceiver<Heard>>,
    speakers: Option<Arc<Speakers>>,
    learning: Option<Learning>,
}

/// The owner's voice and how many pieces of kept speech it came from, learned on another thread.
type Learning = JoinHandle<Option<(Vec<f32>, usize)>>;

impl Audio {
    /// Loads Kokoro to speak and Parakeet to hear when `voice` is on, learning the owner's voice meanwhile. `muted`, the
    /// microphone stays closed, and the voice is silent unless only the microphone is off.
    async fn load(store: &Store, voice: bool, muted: Option<Muted>, brake: Option<Brake>, screen: &Screen) -> Result<Audio> {
        if !voice {
            return Ok(Audio::default());
        }
        let models = crate::models_folder();
        if crate::setup::voices_missing() {
            screen.note(&format!("Some voice models aren't in {}: `ukoo setup` gets them.", models.display()));
        }
        // First, since the voice and hearing need none of it: learned after them, it held up the start.
        let speakers = Speakers::load(&models).map(Arc::new);
        let learning = match &speakers {
            Ok(speakers) => {
                let (speakers, pieces) = (speakers.clone(), speech::newest_first(store)?);
                Some(tokio::task::spawn_blocking(move || speakers.learn(&pieces)))
            }
            Err(_) => None,
        };
        let chosen = Voice::chosen(store)?;
        let mouth = match Mouth::new(&models, chosen) {
            Ok(mouth) => {
                screen.note(&format!("Voice: {}; `ukoo voice` picks another", chosen.name()));
                if let Some(pace) = store.setting(VOICE_SPEED)?.and_then(|pace| pace.parse().ok()) {
                    screen.note(&format!("Speaking {}, as asked before.", paced(mouth.pace_to(pace))));
                }
                if let Some(volume) = store.setting(VOICE_VOLUME)?.and_then(|volume| volume.parse().ok()) {
                    mouth.set_volume(volume);
                    screen.note(&format!("Speaking at {:.0}% volume, as set before.", mouth.volume() * 100.0));
                }
                mouth.mute(muted == Some(Muted::All));
                mouth.say_as(taught_words::said(store)?);
                Some(Arc::new(mouth))
            }
            Err(e) => {
                screen.note(&format!("No voice: {e:#}"));
                None
            }
        };
        let detector = models.join(keywords::ANY_VOICE);
        let (ears, hearing) = match &mouth {
            Some(mouth) => match Ears::start(&models, mouth.clone(), Some(&detector), brake, muted.is_some()).await {
                Ok((ears, hearing)) => {
                    screen.note(&format!("Hearing: {}, Parakeet TDT 0.6B v2", ears.microphone.name));
                    (Some(ears), Some(hearing))
                }
                Err(e) => {
                    screen.note(&format!("No hearing: {e:#}"));
                    (None, None)
                }
            },
            None => (None, None),
        };
        let speakers = match (speakers, &ears) {
            (Ok(speakers), Some(_)) => Some(speakers),
            (Err(e), Some(_)) => {
                screen.note(&format!("Can't tell voices apart: {e:#}"));
                None
            }
            (_, None) => None,
        };
        Ok(Audio { learning: learning.filter(|_| speakers.is_some()), mouth, ears, hearing, speakers })
    }

    /// The voices Fren takes replies from, once the owner's is learned: theirs, and any guest's from then on.
    async fn voices(&mut self, store: &Store, screen: &Screen) -> Result<Voices> {
        let Some(learning) = self.learning.take() else {
            return Ok(Voices::default());
        };
        Ok(match learning.await.ok().flatten() {
            Some((owner, pieces)) => {
                screen.note(&format!("Voices: knows yours, from {pieces} pieces of kept speech; anyone else starts with its name."));
                Voices::new(Some(owner))
            }
            None if let Some(print) = speakers::kept_print(store)? => {
                screen.note("Voices: knows yours, from your first conversation; anyone else starts with its name.");
                Voices::new(Some(print))
            }
            None => {
                screen.note(
                    "Voices: doesn't know yours yet, so it answers any voice and keeps what it remembers of you to typing. It learns yours in the first conversation, or from kept speech.",
                );
                Voices::default()
            }
        })
    }
}

/// A start under way, shown as it goes: the terminal's last line is drawn again four times a second, and the page is told
/// each second and whenever the step changes.
struct Loading {
    starting: Arc<Mutex<Starting>>,
    launch: Instant,
    redraws: bool,
    ticker: JoinHandle<()>,
}

impl Loading {
    fn begin(screen: &Screen, starting: Starting, launch: Instant) -> Self {
        if !screen.redraws()
            && let Some(shown) = starting.shown(launch.elapsed())
        {
            screen.note(&format!("Starting: about {} s.", seconds(shown.left)));
        }
        screen.starting(true);
        let starting = Arc::new(Mutex::new(starting));
        let ticker = tokio::spawn(tick(starting.clone(), launch, screen.page.clone(), screen.redraws()));
        Self { starting, launch, redraws: screen.redraws(), ticker }
    }

    fn step(&self, step: Step) {
        self.starting.lock().unwrap().begin(step, self.launch.elapsed());
    }

    /// Fren is up: the line says how long it took, the page is told, and the times are kept for the next start.
    fn finish(self, screen: &Screen, store: &Store) -> Result<()> {
        let took = self.launch.elapsed();
        let steps = self.starting.lock().unwrap().finish(took);
        screen.note(&format!("Ready after {:.1} s.", took.as_secs_f64()));
        screen.starting(false);
        screen.to_page(ToClient::Started { took_ms: millis(took) });
        let mut starts = past(store);
        starts.keep(steps);
        store.set_setting(STARTS, &serde_json::to_string(&starts)?)
    }
}

impl Drop for Loading {
    // A start that failed leaves no line behind for its error to land on.
    fn drop(&mut self) {
        if let Ok(mut starting) = self.starting.lock() {
            starting.finish(self.launch.elapsed());
        }
        self.ticker.abort();
        if self.redraws {
            print!("\r\x1b[2K");
            std::io::stdout().flush().ok();
        }
    }
}

async fn tick(starting: Arc<Mutex<Starting>>, launch: Instant, page: Option<Page>, redraws: bool) {
    let (mut every, mut told) = (tokio::time::interval(REDRAW), None);
    loop {
        every.tick().await;
        // Drawn while it's held, so nothing is drawn after `finish`.
        let start = starting.lock().unwrap();
        let Some(shown) = start.shown(launch.elapsed()) else {
            return;
        };
        if redraws {
            draw_starting(&shown.line());
        }
        if let Some(page) = &page
            && told != Some((shown.step, shown.took.as_secs()))
        {
            page.send(ToClient::Starting { step: shown.step, took_ms: millis(shown.took), left_ms: millis(shown.left) });
            told = Some((shown.step, shown.took.as_secs()));
        }
    }
}

/// What the last starts took, as the memory keeps them; none when there's nothing to read.
fn past(store: &Store) -> Starts {
    store.setting(STARTS).ok().flatten().and_then(|json| serde_json::from_str(&json).ok()).unwrap_or_default()
}

fn millis(took: Duration) -> u64 {
    took.as_millis() as u64
}

/// The Mind Fren starts with: one asked for by name, or else the one picked in Settings, the newest, or the newest here
/// while an update's new Mind isn't downloaded.
fn starting_mind(args: &Args, store: &Store, llama: &Client) -> Result<String> {
    if args.mind != pick::DEFAULT {
        return Ok(args.mind.clone());
    }
    let here = llama.minds();
    let files: Vec<String> = here.iter().map(|name| stem(name)).collect();
    let picked = store.setting(minds::PICKED)?;
    Ok(minds::starting(picked.as_deref(), &minds::newest(), &files)
        .and_then(|file| here.iter().find(|name| same(name, &file)).cloned())
        .unwrap_or_else(|| args.mind.clone()))
}
