//! What the terminal and the face page show.

use crate::talk::aloud::READ_ALONG;
use crate::talk::library::{Lighting, lit_at};
use std::cell::Cell;
use std::io::{IsTerminal, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use anyhow::Result;
use jiff::{Timestamp, Zoned};
use ukoo_core::contract;
use ukoo_core::face::Doing;
use ukoo_protocol::{Card, Face, MindFile, ToClient};

use crate::audio::mouth::{Mouth, Reading, Shown};
use crate::audio::voices::Voice;
use crate::body::page::Page;
use crate::memory::store::{Speaker, Store};
use crate::memory::upkeep::Summarized;

/// What the page's status panel shows.
pub(super) struct Status {
    pub(super) mind: String,
    /// The installed models the page offers to switch the Mind to.
    pub(super) minds: Vec<String>,
    /// The Minds' files on this computer, for Settings.
    pub(super) mind_files: Vec<MindFile>,
    pub(super) body: String,
    pub(super) voice: String,
    pub(super) voiced: bool,
    /// The voice's speed, in steps from its normal pace, and volume, as last shown; none without a voice.
    pub(super) speed: Option<i8>,
    pub(super) volume: Option<f32>,
    /// The voice it speaks in, as last shown; none without a voice.
    pub(super) speaks_as: Option<Voice>,
    pub(super) muted: bool,
    /// Only the microphone is off, as last shown.
    pub(super) mic_off: bool,
    /// Chatty mode is on, as last shown.
    pub(super) chatty: bool,
}

impl Status {
    pub(super) fn show(&self, screen: &Screen, store: &Store) -> Result<()> {
        let (conversations, facts) = store.counts()?;
        screen.to_page(ToClient::Status {
            mind: self.mind.clone(),
            memory: format!("{conversations} conversations · {facts} facts"),
            body: self.body.clone(),
            voice: self.voice.clone(),
            voiced: self.voiced,
            minds: self.minds.clone(),
            mind_files: self.mind_files.clone(),
            mind_offers: crate::setup::minds::offered(&crate::ukoo_folder()),
            speed: self.speed,
            volume: self.volume,
            voices: if self.speaks_as.is_some() { Voice::names() } else { Vec::new() },
            speaks_as: self.speaks_as.map(|voice| voice.name().to_string()),
            muted: self.muted,
            mic_off: self.mic_off,
            chatty: self.chatty,
        });
        Ok(())
    }

    /// Takes the voice, its speed and volume as they are now; true when any changed, so the page needs telling.
    pub(super) fn follow(&mut self, mouth: &Mouth) -> bool {
        let now = (Some(mouth.pace()), Some(mouth.volume()), Some(mouth.voice()));
        let changed = (self.speed, self.volume, self.speaks_as) != now;
        (self.speed, self.volume, self.speaks_as) = now;
        changed
    }
}

/// A pace in steps from normal, for a note: "at its normal pace", "a step faster", "2 steps slower".
pub(super) fn paced(pace: i8) -> String {
    let way = if pace > 0 { "faster" } else { "slower" };
    match pace.unsigned_abs() {
        0 => "at its normal pace".to_string(),
        1 => format!("a step {way}"),
        steps => format!("{steps} steps {way}"),
    }
}

/// With a voice, the face follows the sound: speaking while there's any, looking while the camera's photo is taken and
/// described, looking it up while a lookup is online, thinking while a reply is being written.
pub(super) fn watch_face(
    page: Page,
    mouth: Arc<Mouth>,
    replying: Arc<AtomicBool>,
    looking: Arc<AtomicBool>,
    looking_up: Arc<AtomicBool>,
    awake: Option<Arc<AtomicBool>>,
    calling: Arc<AtomicBool>,
) {
    tokio::spawn(async move {
        let mut shown = None;
        loop {
            let state = Doing {
                calling: calling.load(Ordering::SeqCst),
                speaking: mouth.busy(),
                looking: looking.load(Ordering::SeqCst),
                looking_up: looking_up.load(Ordering::SeqCst),
                replying: replying.load(Ordering::SeqCst),
                awake: awake.as_ref().map(|awake| awake.load(Ordering::SeqCst)),
            }
            .face();
            if shown != Some(state) {
                page.send(ToClient::State { state });
                shown = Some(state);
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    });
}

// Often enough that the page lights a sound's first word as its voice starts.
const SAYING_CHECK: Duration = Duration::from_millis(25);

/// Tells the face page how far each sound of the reply it shows goes, and for how long, as it starts. An earlier reply's
/// sound, still playing once the page has moved on, isn't told, so wrong words never light.
pub(super) fn watch_saying(page: Page, mouth: Arc<Mouth>, replies: Arc<AtomicU64>, lighting: Lighting) {
    tokio::spawn(async move {
        loop {
            match mouth.reading() {
                Some(Reading { shown, ms }) if shown.reply == READ_ALONG => {
                    if let Some(at) = lit_at(&lighting, shown.upto, ms) {
                        page.send(at);
                    }
                }
                Some(Reading { shown, ms }) if shown.reply == replies.load(Ordering::SeqCst) => {
                    page.send(ToClient::Saying { upto: shown.upto, ms });
                }
                _ => {}
            }
            tokio::time::sleep(SAYING_CHECK).await;
        }
    });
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

pub(super) struct Screen {
    color: bool,
    typed: bool,
    /// The face page, which gets everything the terminal shows.
    pub(super) page: Option<Page>,
    /// From the start of a reply to its end; with a voice, the face follows this and the sound instead.
    pub(super) replying: Arc<AtomicBool>,
    /// While the camera's photo is taken and described.
    pub(super) looking: Arc<AtomicBool>,
    /// While a lookup is online, so the page never says the camera is on for one.
    pub(super) looking_up: Arc<AtomicBool>,
    /// How many things have been shown, so the camp's map stops moving once something else is.
    pub(super) shown: Arc<AtomicU64>,
    /// How many replies the page has been sent, the one it shows last, so what the voice says lights the right one.
    pub(super) replies: Arc<AtomicU64>,
    /// Where each piece of a Library page read aloud sits on it.
    pub(super) lighting: Lighting,
    voiced: bool,
    spoke: Cell<bool>,
    /// While Fren starts, the terminal's last line is redrawn (`draw_starting`), so a line printed wipes it first.
    starting: Cell<bool>,
}

impl Screen {
    pub(super) fn new(page: Option<Page>, voiced: bool) -> Self {
        Self {
            color: std::io::stdout().is_terminal(),
            typed: std::io::stdin().is_terminal(),
            page,
            replying: Arc::new(AtomicBool::new(false)),
            looking: Arc::new(AtomicBool::new(false)),
            looking_up: Arc::new(AtomicBool::new(false)),
            shown: Arc::new(AtomicU64::new(0)),
            replies: Arc::new(AtomicU64::new(0)),
            lighting: Lighting::default(),
            voiced,
            spoke: Cell::new(false),
            starting: Cell::new(false),
        }
    }

    pub(super) fn to_page(&self, event: ToClient) {
        if let Some(page) = &self.page {
            page.send(event);
        }
    }

    fn state(&self, state: Face) {
        if self.voiced {
            return;
        }
        self.to_page(ToClient::State { state });
    }

    pub(super) fn line(&self, text: &str) {
        println!("{}{text}", self.wipe());
    }

    pub(super) fn note(&self, text: &str) {
        let pad = " ".repeat(speaker_label(Speaker::Person).len() + 3);
        if self.color {
            println!("{}\x1b[2m{pad}{text}\x1b[0m", self.wipe());
        } else {
            println!("{pad}{text}");
        }
        self.to_page(ToClient::Note { text: text.to_string() });
    }

    fn remembered(&self, done: &Summarized) {
        let learned = match done.learned {
            0 => String::new(),
            1 => ", 1 new fact".to_string(),
            n => format!(", {n} new facts"),
        };
        let dropped = if done.dropped > 0 { format!(", {} not kept", done.dropped) } else { String::new() };
        let gist = if done.gist.is_empty() { "nothing worth keeping" } else { &done.gist };
        self.note(&format!("Remembered c{}: {gist}{learned}{dropped} ({:.1} s)", done.id, done.took.as_secs_f64()));
    }

    /// Each conversation memory upkeep summarized, or why it couldn't.
    pub(super) fn upkept(&self, outcome: Result<Vec<Result<Summarized>>>) {
        for done in outcome.unwrap_or_else(|e| vec![Err(e)]) {
            match done {
                Ok(done) => self.remembered(&done),
                Err(e) => self.note(&format!("Memory upkeep failed: {e:#}")),
            }
        }
    }

    /// Whether the terminal can redraw a line: not when it's piped to a file.
    pub(super) fn redraws(&self) -> bool {
        self.color
    }

    /// While Fren starts, so lines printed wipe the starting line first.
    pub(super) fn starting(&self, on: bool) {
        self.starting.set(on && self.color);
    }

    fn wipe(&self) -> &'static str {
        if self.starting.get() { "\r\x1b[2K" } else { "" }
    }

    pub(super) fn prompt(&self) {
        if self.typed {
            print!("{} › ", speaker_label(Speaker::Person));
            std::io::stdout().flush().ok();
        }
    }

    /// Wipes the waiting prompt so a note can take its line.
    pub(super) fn clear_prompt(&self) {
        if self.typed && self.color {
            print!("\r\x1b[2K");
        }
    }

    /// The person's words: the terminal repeats them unless they were typed into it, and the page always shows them.
    pub(super) fn heard(&self, said: &str, typed_here: bool) {
        if !(typed_here && self.typed) {
            println!("{} › {said}", speaker_label(Speaker::Person));
        }
        self.to_page(ToClient::Said { text: said.to_string() });
    }

    pub(super) fn ukoo(&self) {
        print!("{} › ", speaker_label(Speaker::Ukoo));
        std::io::stdout().flush().ok();
        self.replying.store(true, Ordering::SeqCst);
        self.spoke.set(false);
        self.state(Face::Thinking);
    }

    pub(super) fn watched(&self) -> bool {
        self.page.as_ref().is_some_and(Page::watched)
    }

    /// Where the face page is, without the token `ukoo serve` gives it, for notes.
    pub(super) fn face(&self) -> &str {
        self.page.as_ref().map_or("there's none", Page::origin)
    }

    /// Puts a card on the face page; returns its number.
    pub(super) fn show(&self, card: Card) -> u64 {
        self.to_page(ToClient::Show(card));
        self.shown.fetch_add(1, Ordering::SeqCst) + 1
    }

    /// For the camera only: the page says it's on.
    pub(super) fn looking(&self, on: bool) {
        self.looking.store(on, Ordering::SeqCst);
        if on {
            self.state(Face::Looking);
        }
    }

    pub(super) fn looking_up(&self, on: bool) {
        self.looking_up.store(on, Ordering::SeqCst);
        if on {
            self.state(Face::LookingUp);
        }
    }

    pub(super) fn piece(&self, text: &str) {
        print!("{text}");
        std::io::stdout().flush().ok();
        if !self.spoke.replace(true) {
            self.replies.fetch_add(1, Ordering::SeqCst);
            self.state(Face::Speaking);
        }
        self.to_page(ToClient::Reply { piece: text.to_string() });
    }

    /// Where the reply the page shows now ends at `upto` characters, for the voice to light it as it's said.
    pub(super) fn shown(&self, upto: usize) -> Shown {
        Shown { reply: self.replies.load(Ordering::SeqCst), upto }
    }

    pub(super) fn end_reply(&self) {
        println!();
        self.replying.store(false, Ordering::SeqCst);
        self.to_page(ToClient::ReplyEnd);
        self.state(Face::Idle);
    }
}

/// Draws the starting line over the terminal's last line, as a note looks.
pub(super) fn draw_starting(text: &str) {
    let pad = " ".repeat(speaker_label(Speaker::Person).len() + 3);
    print!("\r\x1b[2K\x1b[2m{pad}{text}\x1b[0m");
    std::io::stdout().flush().ok();
}

/// "you" or the robot's name, padded to the same width so the lines line up.
pub fn speaker_label(speaker: Speaker) -> String {
    let name = contract::NAME.to_lowercase();
    let who = if speaker == Speaker::Ukoo { name.as_str() } else { "you" };
    format!("{who:<width$}", width = name.len().max(3))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pace_is_said_in_steps() {
        assert_eq!(paced(0), "at its normal pace");
        assert_eq!(paced(1), "a step faster");
        assert_eq!(paced(-3), "3 steps slower");
    }
}
