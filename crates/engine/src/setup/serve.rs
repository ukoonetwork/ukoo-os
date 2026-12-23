//! `ukoo setup --serve`: setup in the Ukoo app's window rather than a terminal. The face page
//! shows what Fren needs and asks before anything downloads. While the parts come down, voice first, it keeps the name
//! the person types, says a line in each voice once the voice is in, and checks the microphone, which macOS then asks
//! about for Ukoo, since this runs as the app's own child. Setup ends, and the app starts Fren, once everything is in
//! and the person is through the screens.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use std::time::{Duration, Instant};

use anyhow::Result;
use tokio::io::AsyncReadExt;
use tokio::sync::mpsc;
use ukoo_core::contract::NAME;
use ukoo_protocol::{MindChoice, Need, Needed, Pane, ToClient};

use crate::audio::microphone::{Input, Microphone};
use crate::audio::mouth::Mouth;
use crate::audio::voices::Voice;
use crate::body::page::{self, FromPage, Page};
use crate::memory::store::Store;
use crate::memory::vault;
use crate::setup::fetch::{self, Refused};
use crate::setup::minds;
use crate::setup::plan::{self, Download, Found, Have, Part, Plan, With};
use crate::talk::{chatty, onboarding};

/// How often the page hears how the download goes, at most.
const SHOW_EVERY: Duration = Duration::from_millis(500);
/// How often it hears how loud the microphone is.
const LEVEL_EVERY: Duration = Duration::from_millis(80);
/// Nothing at all from the microphone for this long is what a microphone the system refuses gives; long enough to answer
/// macOS's question about it first.
const SILENT_AFTER: Duration = Duration::from_secs(5);
/// How often a silent microphone is opened again, so turning it on in the system's settings is noticed without a restart.
const REOPEN_EVERY: Duration = Duration::from_secs(3);
/// Seconds before a stopped download is tried again, longer each time up to the last.
const RETRY_AFTER: [u64; 4] = [5, 10, 20, 30];
/// The longest name kept, in characters: a name, not a paragraph.
const LONGEST_NAME: usize = 40;

pub async fn serve(db: &Path) -> Result<()> {
    let root = crate::ukoo_folder();
    std::fs::create_dir_all(&root)?;
    let store = vault::open(db)?;
    let (page, mut from_page) = Page::serve(0, Some(page::token())).await?;
    // The first line, which the app opens its window at.
    println!("{}", page.address());

    let mut stops = super::machine_check()?;
    minds::look(&root).await;
    let mut choices = minds::choices(&root);
    let suits = minds::for_setup(&root);
    let states = {
        let root = root.clone();
        let others = choices.clone().into_iter().filter(|mind| mind.to != suits.to);
        let downloads = plan::downloads(suits).chain(others);
        tokio::task::spawn_blocking(move || downloads.map(|d| Ok((d, fetch::found(&root, d)?))).collect::<Result<Vec<_>>>()).await??
    };
    let free = super::free_disk(&root)?;
    // Picked in a setup that didn't finish, it's still the pick.
    let picked = store.setting(minds::PICKED)?;
    let mut mind = starting_pick(&states, &choices, suits, picked.as_deref(), free);
    let (mut found, mut plan) = with_mind(&states, mind);
    if !plan.is_empty() && free < plan.disk_needed() {
        stops.push(no_room(plan.disk_needed() - free));
    }
    let mut board = Board::new(&found);
    // A memory kept through an uninstall already has these, so the page skips asking.
    let (name, voice) = (store.setting(chatty::OWNER_NAME)?, Voice::kept(&store)?.map(|voice| voice.name().to_string()));
    let setup = |board: &Board, plan: &Plan, choices: &[&'static Download], mind: &'static Download| ToClient::Setup {
        parts: board.parts(),
        download_bytes: plan.to_download(),
        disk_bytes: plan.disk_needed(),
        free_bytes: free,
        stops: stops.clone(),
        ready: board.ready,
        name: name.clone(),
        voice: voice.clone(),
        minds: choices.iter().map(|&choice| offered(&states, choice, suits)).collect(),
        mind: (!choices.is_empty()).then(|| minds::file_of(mind)),
    };
    page.send(setup(&board, &plan, &choices, mind));

    let (news_in, mut news) = mpsc::unbounded_channel();
    if plan.is_empty() && stops.is_empty() {
        news_in.send(News::AllGot).ok();
    }
    let (heard_in, mut heard) = mpsc::unbounded_channel();
    let mut downloading = false;
    let mut finished = false;
    let mut shown_at: Option<Instant> = None;
    let mut sample: Option<Mouth> = None;
    let mut check: Option<Check> = None;
    let mut reopen = tokio::time::interval(REOPEN_EVERY);
    // The app holds this program's input open: it closes when the app quits.
    let mut closed = std::pin::pin!(async {
        let (mut input, mut sink) = (tokio::io::stdin(), [0u8; 64]);
        while input.read(&mut sink).await.is_ok_and(|read| read > 0) {}
    });
    loop {
        tokio::select! {
            () = &mut closed => return Ok(()),
            Some(event) = from_page.recv() => match event {
                FromPage::Download(file) if !downloading && stops.is_empty() && !board.ready => {
                    if let Some(pick) = choices.iter().find(|choice| file.as_ref() == Some(&minds::file_of(choice))) {
                        let (pick_found, pick_plan) = with_mind(&states, pick);
                        if free < pick_plan.disk_needed() {
                            page.send(ToClient::SetupTrouble { text: no_room(pick_plan.disk_needed() - free), retry_ms: None });
                            continue;
                        }
                        store.set_setting(minds::PICKED, &minds::file_of(pick))?;
                        (mind, found, plan) = (*pick, pick_found, pick_plan);
                        board = Board::new(&found);
                    }
                    choices.clear();
                    page.send(setup(&board, &plan, &choices, mind));
                    downloading = true;
                    tokio::spawn(download_all(root.clone(), plan.downloads.clone(), news_in.clone()));
                }
                FromPage::Name(name) => {
                    if let Some(name) = tidy_name(&name) {
                        store.set_setting(chatty::OWNER_NAME, &name)?;
                    }
                }
                FromPage::Voice(name) => {
                    if let Some(voice) = Voice::named(&name) {
                        voice.keep(&store)?;
                        if board.has(Part::Voice) {
                            say_hello(&mut sample, voice, &store)?;
                        }
                    }
                }
                FromPage::Mic { on, .. } => {
                    check = None;
                    if on {
                        match Check::start(heard_in.clone()) {
                            Ok(started) => check = Some(started),
                            // No microphone to name: the page shows it as one that hears nothing.
                            Err(e) => {
                                eprintln!("The microphone didn't open: {e:#}");
                                page.send(ToClient::Heard { level: 0.0, microphone: String::new(), silent: true });
                            }
                        }
                    }
                }
                FromPage::OpenSettings(pane) => open_settings(pane),
                FromPage::Finish => {
                    finished = true;
                    if board.ready {
                        return through(&store);
                    }
                }
                _ => {}
            },
            Some(event) = news.recv() => match event {
                News::Progress { download, done } => {
                    board.heard(download, done, Instant::now());
                    if shown_at.is_none_or(|at| at.elapsed() >= SHOW_EVERY) {
                        shown_at = Some(Instant::now());
                        show_progress(&page, &board);
                    }
                }
                News::Got(download) => {
                    let part_in = board.got(download);
                    show_progress(&page, &board);
                    if part_in {
                        page.send(setup(&board, &plan, &choices, mind));
                    }
                }
                News::Trouble { text, retry_ms } => page.send(ToClient::SetupTrouble { text, retry_ms }),
                News::AllGot => {
                    // The program runs its models: ONNX Runtime from beside it, and the end-of-turn model on it.
                    match tokio::task::spawn_blocking(|| crate::audio::turn::Turn::load(&crate::models_folder())).await? {
                        Ok(_) => {
                            board.ready = true;
                            page.send(setup(&board, &plan, &choices, mind));
                            println!("downloaded 100");
                            if finished {
                                return through(&store);
                            }
                        }
                        Err(e) => page.send(ToClient::SetupTrouble { text: format!("Fren's voice doesn't load: {e:#}."), retry_ms: None }),
                    }
                }
            },
            Some(level) = heard.recv() => {
                if let (Some(check), ToClient::Heard { silent, .. }) = (&mut check, &level) {
                    check.silent = *silent;
                }
                page.send(level);
            }
            _ = reopen.tick(), if check.as_ref().is_some_and(|check| check.silent) => {
                if let Some(check) = &check {
                    check.microphone.close().and_then(|()| check.microphone.open()).ok();
                }
            }
        }
    }
}

type Findings = Vec<(&'static Download, Found)>;

/// What's here and what's left to get when Fren thinks with `mind`.
fn with_mind(states: &Findings, mind: &Download) -> (Findings, Plan<'static>) {
    let is_mind = |download: &Download| download.part == Part::Mind && !download.is_archive();
    let found: Findings = states.iter().copied().filter(|(download, _)| !is_mind(download) || download.to == mind.to).collect();
    let plan = plan::plan(&found, Have::default(), With::default());
    (found, plan)
}

/// The Mind picked until the person says otherwise: the one `picked` before, else the one that `suits` this computer, or
/// another of the `choices` when only that has room in `free` bytes.
fn starting_pick(
    states: &Findings,
    choices: &[&'static Download],
    suits: &'static Download,
    picked: Option<&str>,
    free: u64,
) -> &'static Download {
    let before = choices.iter().copied().find(|choice| picked == Some(minds::file_of(choice).as_str()));
    let first = before.unwrap_or(suits);
    let has_room = |mind: &&'static Download| with_mind(states, mind).1.disk_needed() <= free;
    std::iter::once(first).chain(choices.iter().copied()).find(has_room).unwrap_or(first)
}

fn offered(states: &Findings, mind: &Download, suits: &Download) -> MindChoice {
    let (file, plan) = (minds::file_of(mind), with_mind(states, mind).1);
    MindChoice {
        name: minds::shown(&file),
        file,
        bytes: mind.bytes,
        download_bytes: plan.to_download(),
        disk_bytes: plan.disk_needed(),
        suggested: mind.to == suits.to,
    }
}

fn no_room(short: u64) -> String {
    format!("There isn't room on this computer: free {} more.", plan::size(short))
}

/// The page told how the download goes, and the app the share done, for its menu.
fn show_progress(page: &Page, board: &Board) {
    if let Some(downloading) = board.downloading() {
        page.send(downloading);
    }
    println!("downloaded {}", board.percent());
}

/// Setup is through: Fren's first start greets the person, unless this memory has been through the first conversation.
fn through(store: &Store) -> Result<()> {
    if store.setting(onboarding::PROGRESS)?.is_none() {
        store.set_setting(onboarding::PROGRESS, onboarding::AFTER_SETUP)?;
    }
    Ok(())
}

/// A name as typed, trimmed and at most LONGEST_NAME characters; none when nothing's left.
fn tidy_name(typed: &str) -> Option<String> {
    let name: String = typed.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(LONGEST_NAME).collect();
    let name = name.trim().to_string();
    (!name.is_empty()).then_some(name)
}

/// "Hi Amara, I'm Fren." in `voice`, with the name typed so far.
fn say_hello(sample: &mut Option<Mouth>, voice: Voice, store: &Store) -> Result<()> {
    let mouth = match sample {
        Some(mouth) => mouth,
        None => sample.insert(Mouth::new(&crate::models_folder(), voice)?),
    };
    // A new line: what's left of the last voice's is dropped.
    mouth.mark();
    mouth.voice_to(voice);
    let name = store.setting(chatty::OWNER_NAME)?.map(|name| format!(" {name}")).unwrap_or_default();
    mouth.say(&format!("Hi{name}, I'm {NAME}."));
    Ok(())
}

fn open_settings(pane: Pane) {
    let Pane::Microphone = pane;
    #[cfg(target_os = "macos")]
    let opened = std::process::Command::new("/usr/bin/open")
        .arg("x-apple.systempreferences:com.apple.preference.security?Privacy_Microphone")
        .spawn();
    #[cfg(windows)]
    let opened = std::process::Command::new("explorer.exe").arg("ms-settings:privacy-microphone").spawn();
    #[cfg(target_os = "linux")]
    let opened = std::process::Command::new("gnome-control-center")
        .arg("sound")
        .spawn()
        .or_else(|_| std::process::Command::new("systemsettings").arg("kcm_pulseaudio").spawn());
    if let Err(e) = opened {
        eprintln!("Couldn't open the microphone's settings: {e}");
    }
}

/// What the download tells setup's loop.
enum News {
    Progress { download: &'static Download, done: u64 },
    Got(&'static Download),
    Trouble { text: String, retry_ms: Option<u64> },
    AllGot,
}

/// Gets each download in turn, trying one that stopped again after a wait; one refused for what came stops it all.
async fn download_all(root: PathBuf, downloads: Vec<&'static Download>, news: mpsc::UnboundedSender<News>) {
    let http = match fetch::client() {
        Ok(http) => http,
        Err(e) => {
            news.send(News::Trouble { text: sentence(&e), retry_ms: None }).ok();
            return;
        }
    };
    for download in downloads {
        let mut tries = 0;
        loop {
            let progress = |done, _| drop(news.send(News::Progress { download, done }));
            match super::get_one(&http, &root, download, progress, || {}).await {
                Ok(()) => break,
                Err(e) if e.is::<Refused>() => {
                    news.send(News::Trouble { text: sentence(&e), retry_ms: None }).ok();
                    return;
                }
                Err(e) => {
                    let wait = retry_after(tries);
                    tries += 1;
                    news.send(News::Trouble { text: sentence(&e), retry_ms: Some(wait.as_millis() as u64) }).ok();
                    tokio::time::sleep(wait).await;
                }
            }
        }
        news.send(News::Got(download)).ok();
    }
    news.send(News::AllGot).ok();
}

fn retry_after(tries: usize) -> Duration {
    Duration::from_secs(RETRY_AFTER[tries.min(RETRY_AFTER.len() - 1)])
}

/// An error as the page says it: its first letter up, ending in a full stop.
fn sentence(error: &anyhow::Error) -> String {
    let text = error.to_string();
    let mut chars = text.chars();
    let mut said: String = chars.next().map(|first| first.to_uppercase().chain(chars).collect()).unwrap_or_default();
    if !said.ends_with(['.', '!', '?']) {
        said.push('.');
    }
    said
}

/// The page's part for a download's.
fn need(part: Part) -> Option<Need> {
    match part {
        Part::Voice => Some(Need::Voice),
        Part::Hearing => Some(Need::Hearing),
        Part::Mind => Some(Need::Mind),
        Part::Memory => Some(Need::Memory),
        Part::Library | Part::Sight | Part::Camera => None,
    }
}

/// What setup gets and how far it is, by part: what the page's `setup` and `downloading` say.
struct Board {
    /// Talking's parts, in the order Fren wakes up with them: the bytes in all, and those in place.
    tallies: Vec<Tally>,
    /// The download coming down: its part, and its bytes so far.
    current: Option<(Part, u64)>,
    speed: Speed,
    /// Everything is in and checked.
    ready: bool,
}

struct Tally {
    part: Part,
    bytes: u64,
    /// The bytes of its downloads in place, the one coming down left out.
    have: u64,
}

impl Board {
    fn new(found: &[(&Download, Found)]) -> Board {
        let tallies = Part::TALKING
            .into_iter()
            .map(|part| {
                let mine = found.iter().filter(|(download, _)| download.part == part);
                let bytes = mine.clone().map(|(download, _)| download.bytes).sum();
                let have = mine.filter(|(_, state)| *state == Found::InPlace).map(|(download, _)| download.bytes).sum();
                Tally { part, bytes, have }
            })
            .collect();
        Board { tallies, current: None, speed: Speed::default(), ready: false }
    }

    fn parts(&self) -> Vec<Needed> {
        self.tallies
            .iter()
            .filter_map(|tally| Some(Needed { part: need(tally.part)?, bytes: tally.bytes, done: tally.have >= tally.bytes }))
            .collect()
    }

    fn has(&self, part: Part) -> bool {
        self.tallies.iter().any(|tally| tally.part == part && tally.have >= tally.bytes)
    }

    /// `done` bytes of `download` are down, at `at`.
    fn heard(&mut self, download: &Download, done: u64, at: Instant) {
        if self.current.is_none() {
            self.speed.restart();
        }
        self.current = Some((download.part, done));
        self.speed.heard(done, at);
    }

    /// `download` is in place: whether its part is now all in.
    fn got(&mut self, download: &Download) -> bool {
        self.current = None;
        let Some(tally) = self.tallies.iter_mut().find(|tally| tally.part == download.part) else { return false };
        tally.have += download.bytes;
        tally.have >= tally.bytes
    }

    fn all(&self) -> (u64, u64) {
        let have: u64 = self.tallies.iter().map(|tally| tally.have).sum::<u64>() + self.current.map_or(0, |(_, done)| done);
        (have, self.tallies.iter().map(|tally| tally.bytes).sum())
    }

    fn percent(&self) -> u64 {
        let (have, all) = self.all();
        if self.ready { 100 } else { (have * 100).checked_div(all).unwrap_or(0).min(99) }
    }

    fn downloading(&self) -> Option<ToClient> {
        let (part, done) = self.current?;
        let tally = self.tallies.iter().find(|tally| tally.part == part)?;
        let (all_done, all) = self.all();
        let per_s = self.speed.per_s();
        Some(ToClient::Downloading {
            part: need(part)?,
            done_bytes: tally.have + done,
            total_bytes: tally.bytes,
            all_done_bytes: all_done,
            all_bytes: all,
            bytes_per_s: per_s as u64,
            left_ms: if per_s > 0.0 { ((all - all_done) as f64 / per_s * 1000.0) as u64 } else { 0 },
        })
    }
}

/// How fast the download goes, smoothed over the last few seconds so the time left doesn't jump about.
#[derive(Default)]
struct Speed {
    last: Option<(Instant, u64)>,
    per_s: Option<f64>,
}

impl Speed {
    /// A new download: its first count is where it starts, which may be part way through a file.
    fn restart(&mut self) {
        self.last = None;
    }

    fn heard(&mut self, done: u64, at: Instant) {
        if let Some((before, had)) = self.last {
            let took = at.duration_since(before).as_secs_f64();
            if took < 0.2 {
                return;
            }
            let now = done.saturating_sub(had) as f64 / took;
            // Weighted toward the last few seconds: a quarter of each new second's speed.
            let weight = (took / 4.0).min(1.0);
            self.per_s = Some(self.per_s.map_or(now, |per_s| per_s + (now - per_s) * weight));
        }
        self.last = Some((at, done));
    }

    fn per_s(&self) -> f64 {
        self.per_s.unwrap_or(0.0)
    }
}

/// The microphone's check: it stays open while this is kept, and what it hears goes to the page.
struct Check {
    microphone: Microphone,
    silent: bool,
}

impl Check {
    fn start(to_page: mpsc::UnboundedSender<ToClient>) -> Result<Check> {
        let (microphone, input) = Microphone::start(false, Arc::new(AtomicU64::new(0)))?;
        let name = microphone.name.clone();
        // Ends with the microphone's thread, as the check is dropped.
        std::thread::spawn(move || {
            let mut meter = Meter::new(Instant::now());
            for input in input {
                let Input::Sound(piece) = input else { continue };
                if let Some((level, silent)) = meter.heard(&piece, Instant::now())
                    && to_page.send(ToClient::Heard { level, microphone: name.clone(), silent }).is_err()
                {
                    return;
                }
            }
        });
        Ok(Check { microphone, silent: false })
    }
}

/// How loud the microphone is, from its pieces of sound: a level every LEVEL_EVERY, and silent once it has given
/// nothing at all for SILENT_AFTER.
struct Meter {
    since: Instant,
    squares: f64,
    samples: usize,
    last_sound: Instant,
}

impl Meter {
    fn new(at: Instant) -> Meter {
        Meter { since: at, squares: 0.0, samples: 0, last_sound: at }
    }

    fn heard(&mut self, piece: &[f32], at: Instant) -> Option<(f32, bool)> {
        self.squares += piece.iter().map(|&s| f64::from(s) * f64::from(s)).sum::<f64>();
        self.samples += piece.len();
        if piece.iter().any(|&s| s != 0.0) {
            self.last_sound = at;
        }
        if at.duration_since(self.since) < LEVEL_EVERY {
            return None;
        }
        let rms = (self.squares / self.samples.max(1) as f64).sqrt() as f32;
        (self.since, self.squares, self.samples) = (at, 0.0, 0);
        Some((loudness(rms), at.duration_since(self.last_sound) >= SILENT_AFTER))
    }
}

/// A level from 0, at -60 dBFS and below, to 1, at -10 dBFS and above: a quiet room near 0, a voice nearby well up.
fn loudness(rms: f32) -> f32 {
    if rms <= 0.0 {
        return 0.0;
    }
    ((20.0 * rms.log10() + 60.0) / 50.0).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn download(part: Part, bytes: u64) -> &'static Download {
        Box::leak(Box::new(Download {
            what: "a test file",
            part,
            url: "https://example.com/a",
            bytes,
            sha256: "",
            licence: "MIT",
            to: "models/a",
            inside: &[],
        }))
    }

    #[test]
    fn the_board_counts_each_part_and_all_of_them() {
        let (voice, ears, mind, search) =
            (download(Part::Voice, 100), download(Part::Hearing, 200), download(Part::Mind, 600), download(Part::Memory, 100));
        let found = [
            (voice, Found::InPlace),
            (ears, Found::Missing { have: 0 }),
            (mind, Found::Missing { have: 0 }),
            (search, Found::Missing { have: 0 }),
            (download(Part::Sight, 999), Found::Missing { have: 0 }),
        ];
        let mut board = Board::new(&found);
        let parts = board.parts();
        assert_eq!(parts.len(), 4, "sight isn't talking's: {parts:?}");
        assert_eq!(parts[0], Needed { part: Need::Voice, bytes: 100, done: true });
        assert!(board.has(Part::Voice) && !board.has(Part::Hearing));
        assert_eq!(board.percent(), 10);

        let start = Instant::now();
        board.heard(ears, 50, start);
        board.heard(ears, 150, start + Duration::from_secs(1));
        let Some(ToClient::Downloading { part, done_bytes, total_bytes, all_done_bytes, all_bytes, bytes_per_s, left_ms }) =
            board.downloading()
        else {
            panic!("downloading");
        };
        assert_eq!((part, done_bytes, total_bytes, all_done_bytes, all_bytes), (Need::Hearing, 150, 200, 250, 1000));
        assert_eq!(bytes_per_s, 100, "100 bytes in its first second");
        assert_eq!(left_ms, 7_500, "750 bytes left at 100 a second");

        assert!(board.got(ears), "hearing is all in");
        assert!(board.downloading().is_none(), "nothing coming down between files");
        assert_eq!(board.percent(), 30);
        board.ready = true;
        assert_eq!(board.percent(), 100);
    }

    #[test]
    fn setup_gets_only_the_mind_picked_and_starts_on_one_there_is_room_for() {
        let [big, small] = plan::built_in_minds();
        let states: Findings = plan::downloads(big).chain([small]).map(|d| (d, Found::Missing { have: 0 })).collect();
        let minds_of = |mind| -> Vec<&str> {
            with_mind(&states, mind).1.downloads.iter().filter(|d| d.to.starts_with("models/minds/")).map(|d| d.to).collect()
        };
        assert_eq!((minds_of(big), minds_of(small)), (vec![big.to], vec![small.to]));

        let need = |mind| with_mind(&states, mind).1.disk_needed();
        assert_eq!(need(big) - need(small), big.bytes - small.bytes);
        let choices = [big, small];
        let pick = |picked, free| starting_pick(&states, &choices, big, picked, free).to;
        assert_eq!(pick(None, u64::MAX), big.to, "the one that suits");
        assert_eq!(pick(Some("ufren-0.3-1.7b"), u64::MAX), small.to, "picked before");
        assert_eq!(pick(None, need(small)), small.to, "room for the smaller alone");
        assert_eq!(pick(None, 0), big.to, "room for neither: setup says how much it needs");

        let (suggested, other) = (offered(&states, big, big), offered(&states, small, big));
        assert!(suggested.suggested && !other.suggested);
        assert_eq!((other.file.as_str(), other.name.as_str()), ("ufren-0.3-1.7b", "UFren 0.3 · 1.7B"));
    }

    #[test]
    fn a_resumed_file_counts_its_speed_from_where_it_starts() {
        let mind = download(Part::Mind, 1_000_000);
        let mut board = Board::new(&[(mind, Found::Missing { have: 600_000 })]);
        let start = Instant::now();
        board.heard(mind, 600_000, start);
        board.heard(mind, 600_500, start + Duration::from_secs(1));
        assert_eq!(board.speed.per_s() as u64, 500, "not the 600 kB already there");
    }

    #[test]
    fn the_meter_hears_a_voice_and_tells_a_refused_microphone_by_its_silence() {
        let start = Instant::now();
        let mut meter = Meter::new(start);
        assert_eq!(meter.heard(&[0.0; 100], start + Duration::from_millis(10)), None, "a level every 80 ms at most");
        let (level, silent) = meter.heard(&[0.1; 100], start + Duration::from_millis(90)).unwrap();
        assert!(level > 0.5 && !silent, "a voice nearby: {level}");
        let mut at = start + Duration::from_millis(100);
        let mut last = None;
        while at < start + Duration::from_secs(6) {
            at += Duration::from_millis(100);
            last = meter.heard(&[0.0; 100], at).or(last);
        }
        assert_eq!(last, Some((0.0, true)), "nothing at all for over 5 s is a refused microphone");
        assert!(!meter.heard(&[0.000_1; 100], at + Duration::from_millis(100)).unwrap().1, "a quiet room isn't silence");
    }

    #[test]
    fn loudness_runs_from_a_quiet_room_to_a_voice() {
        assert_eq!(loudness(0.0), 0.0);
        assert_eq!(loudness(0.000_1), 0.0, "-80 dBFS");
        assert!((loudness(0.01) - 0.4).abs() < 1e-5, "-40 dBFS");
        assert_eq!(loudness(0.5), 1.0);
    }

    #[test]
    fn a_stopped_download_waits_longer_each_time_up_to_half_a_minute() {
        let waits: Vec<u64> = (0..6).map(|tries| retry_after(tries).as_secs()).collect();
        assert_eq!(waits, [5, 10, 20, 30, 30, 30]);
    }

    #[test]
    fn a_typed_name_is_kept_tidy() {
        assert_eq!(tidy_name("  Amara  "), Some("Amara".into()));
        assert_eq!(tidy_name("Mary   Jane"), Some("Mary Jane".into()));
        assert_eq!(tidy_name("   "), None);
        assert_eq!(tidy_name(&"a".repeat(60)).unwrap().chars().count(), LONGEST_NAME);
    }

    #[test]
    fn an_error_reads_as_a_sentence() {
        assert_eq!(sentence(&anyhow::anyhow!("couldn't reach huggingface.co")), "Couldn't reach huggingface.co.");
        assert_eq!(sentence(&anyhow::anyhow!("Run setup again.")), "Run setup again.");
    }
}
