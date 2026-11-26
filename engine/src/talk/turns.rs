//! Whose turn it is. What the chat loop remembers of the conversation's floor is in `Turns`: asleep or listening, for how
//! long, and what Fren is waiting to say or to hear. `step` takes what happened and says what to do about it. It hears
//! nothing and says nothing itself, so every rule here runs in a test with a made-up clock.

use std::time::{Duration, Instant};

use jiff::Zoned;
use ukoo_core::skills::Switch;

use crate::audio::ears;
use crate::audio::speakers::Voices;
use crate::talk::aloud::{self, Aloud, Leaf, Opened, Source, Unread};
use crate::talk::beat::{Beat, Step};
use crate::talk::chat::{Chose, Started};
use crate::talk::chatty::{self, Chatty};
use crate::talk::company::{self, Company};
use crate::talk::people::{People, Who};
use crate::talk::quiet::Going;
use ukoo_core::library::asks::{self, Move};
use ukoo_core::library::teach::How;
use ukoo_protocol::Mode;

/// After this long with nothing said, only what's meant for Fren counts: its name, or a reply to its last line. It
/// sleeps only when asked, or when a plan that woke it goes unanswered.
pub(super) const OPEN_FOR: Duration = Duration::from_secs(15 * 60);
/// How long a call holds the floor for the first voice heard, and the quiet that sends Fren back to sleep after a plan
/// woke it; the quiet is first looked at this long after anything happens.
pub(super) const LISTEN_FOR: Duration = Duration::from_secs(30);
// Plenty for anything said aloud; a pasted page would crowd the conversation out of the context.
const MOST_CHARS: usize = 1_000;

/// When something happened: the clock that waits are counted on, the time of day, and a number that varies the waits.
pub(super) struct When {
    pub(super) at: Instant,
    pub(super) wall: Zoned,
    pub(super) roll: u32,
}

impl When {
    pub(super) fn now() -> Self {
        let wall = Zoned::now();
        Self { at: Instant::now(), roll: wall.timestamp().subsec_nanosecond() as u32, wall }
    }

    fn secs(&self) -> i64 {
        self.wall.timestamp().as_second()
    }
}

/// What happened, as the chat loop saw it.
pub(super) enum Event {
    /// A line typed here or on the page, trimmed; `meeting` while the first conversation is on.
    Line { text: String, meeting: bool },
    /// What the Mind's reply to `said` asked for, or what went wrong.
    Replied { said: String, chose: Result<Chose, String> },
    /// Memory upkeep has run, so the next waits for a whole quiet spell.
    Upkept,
    /// Someone is writing on the page.
    Typing,
    /// Its name was heard, or Talk pressed on the page.
    Called,
    /// Stop pressed on the page; `talking` if it was, `halted` if the page stopped the rover too.
    Hush { talking: bool, halted: bool },
    /// "Stop" was heard, and the ears have hushed it already; `halted` if the rover stopped too.
    Stopped { halted: bool },
    /// Someone talked over Fren, and not to it.
    Over,
    /// Words were heard.
    Heard(Words),
    /// The beat's moment has come, with Fren quiet for `quiet` and someone talking or not.
    BeatDue { quiet: Duration, talking: bool },
    /// What came of writing chatty mode's next line, after a line that `asked` or didn't.
    KeptGoing { asked: bool, went: Result<Going, String> },
    /// The beat was written, or why not.
    BeatTaken(Result<(), String>),
    /// The listening window has run out, with Fren quiet for `quiet` and someone talking or not.
    ListenDue { quiet: Duration, talking: bool },
    /// The line of Fren's that waits has had no answer for `quiet`.
    AnswerCheck { quiet: Duration },
    /// A plan's time has come, and the room is ready for its line.
    PlanReady { plan: i64, text: String },
    /// The page to read is in hand, or there's nothing to read.
    Fetched(Result<Opened, Unread>),
    /// Read or teach a Library document, asked on the page.
    Read(Source),
    /// All of a reading has been said.
    ReadDone,
    /// Another Mind picked on the page, by name.
    PickedMind(String),
    /// Go to sleep, picked in the app's menu; `talking` if Fren was.
    Sleep { talking: bool },
    /// Mute, picked in the window or the app's menu; `halted` if the page stopped the rover too.
    Mute { halted: bool },
    /// Unmute, picked there.
    Unmute,
    /// Chatty mode switched on or off on the page.
    Chatty { on: bool },
}

/// Words that were heard, and what the loop measured of them.
pub(super) struct Words {
    pub(super) text: String,
    /// How long ago they ended, how long they lasted, and how long hearing them took.
    pub(super) ago: Duration,
    pub(super) lasted: Duration,
    pub(super) took: Duration,
    /// Said over Fren, and it gave way.
    pub(super) over: bool,
    /// How long Fren has been quiet.
    pub(super) quiet: Duration,
    /// Fren's own voice, heard back.
    pub(super) own_voice: bool,
    /// The voice's print, once Fren knows its owner's.
    pub(super) voice: Option<Vec<f32>>,
    /// How many of the words Parakeet gave a low chance.
    pub(super) doubted: usize,
    /// Whether to note how the words were judged.
    pub(super) trace: bool,
    /// The first conversation is on.
    pub(super) meeting: bool,
}

/// What the chat loop is to do, in order.
#[derive(Debug, PartialEq)]
pub(super) enum Action {
    /// Halt the body at once, as of the line just said: a reply to words said before it won't start.
    Brake,
    Note(String),
    /// Awake now: the ears open, with the beep.
    Woke,
    /// Asleep now: the ears close, with the soft tone and why.
    Slept(&'static str),
    /// Stop talking.
    Hush,
    /// Memory keeps what was said of a reply cut short.
    KeepSaid,
    /// Talked over: stop, keep what was said, and say so if anything was.
    GiveWay,
    /// The first conversation is put off until Fren next starts.
    EndMeeting,
    /// A line meant for Fren: the calls just before it were its name, for the keyword learner.
    Answered,
    /// Show the line, on the terminal and the page.
    Echo,
    Quit,
    /// End the conversation and summarize it; `Event::Upkept` follows.
    NewConversation,
    /// The line is an answer in the first conversation.
    Meet,
    /// Ask the Mind for a reply to the line, which answers `started` if a line of Fren's waited; `Event::Replied`
    /// brings what it chose.
    TakeTurn {
        started: Option<Started>,
        chatty: bool,
        /// Who said the line, when anyone besides the owner is here.
        by: Option<Who>,
    },
    EndReply,
    ShowStatus,
    /// Say a line of Fren's own.
    Say(String),
    /// Say a plan's line, after the alarm.
    Remind(String),
    /// Call the line out to its owner, by name.
    CallOut(String),
    /// Nobody answered the plan's line: its nudge is spent.
    PlanUnanswered(i64),
    /// Write chatty mode's next line; `Event::KeptGoing` brings what came of it. `fresh` after a line nobody answered:
    /// something new, not more on that.
    KeepGoing {
        asked: bool,
        fresh: bool,
    },
    /// Write one more beat; `Event::BeatTaken` follows.
    TakeBeat {
        asked: bool,
    },
    /// Get the page to read; `Event::Fetched` brings what came of it.
    Fetch(Source),
    /// Read on from the reading's place.
    ReadOn,
    /// Stop reading where it is, keeping the place, and what was just read for the next turns.
    PauseReading,
    /// The reading is over, finished or stopped for good: its place is forgotten.
    EndReading,
    /// Say which Mind is in charge and which others can talk.
    ListMinds,
    /// Put the Mind of this name in charge until Fren restarts.
    SwitchMind(String),
    /// Muted now: the voice silent and the microphone closed, which memory and the page are told.
    Mute,
    /// Unmuted: the voice back and the microphone open, asleep.
    Unmute,
}

fn note(actions: &mut Vec<Action>, text: &str) {
    actions.push(Action::Note(text.to_string()));
}

/// Whether the page's live words for a line just heard stay: only when the line is shown as said, which takes their
/// place. Anything else, a line that isn't a turn, its own voice or one heard as it fell asleep, clears them.
pub(super) fn keeps_live_words(actions: &[Action]) -> bool {
    actions.contains(&Action::Echo)
}

const BACK_TO_KNOWN: &str = "Back to only the voices it knows.";
const CHATTY_ON: &str = "Chatty mode: staying awake and keeping the conversation going. No answer, a goodbye or \"go to sleep\" ends it.";
const CHATTY_MUTED: &str = "Muted, so no chatty mode: keeping you company needs its voice.";
const CHATTY_UNHEARD: &str = "No microphone, so no chatty mode: keeping you company needs its hearing.";
const CHATTY_OFF: &str = "Chatty mode off.";
const STILL_MUTED: &str = "Still muted: Unmute in the window or the menu bar, or ⇧⌘M, lets it hear and speak again.";

/// A line that's just "stop", "wait" or the like halts the body before anything else, without waiting for the Mind; so does
/// one that mutes Fren, which can't hear a "stop" after it.
fn brake_on_stop(said: &str, actions: &mut Vec<Action>) {
    if chatty::says_stop(said) || chatty::asks_to_mute(said) == Some(true) {
        actions.push(Action::Brake);
    }
}

pub(super) struct Turns {
    hears: bool,
    awake: bool,
    /// Replaces chatty mode's random wait, for trying it out.
    line_every: Option<Duration>,
    listen_until: Instant,
    /// After a quiet spell Fren stays awake but takes only what's said to it, as chatty mode does: awake to everything,
    /// it would answer a TV.
    addressed_only: bool,
    /// Off after every restart: it's never saved, so a power cut can't bring Fren back listening.
    chatty: Option<Chatty>,
    /// A line of Fren's own that waits for an answer.
    started: Option<Started>,
    /// Chatty mode has tried something new since a line of its own went unanswered: the next one is called out.
    tried_again: bool,
    /// The line after Fren's once a quiet spell follows: one more beat, or in chatty mode one that keeps it going.
    beat: Option<Beat>,
    /// Someone talked over Fren's last reply, and not to it, so what's heard next isn't an answer to it either.
    /// Without this, each reply to a TV opened the window for the next.
    talked_over: bool,
    /// In a conversation Fren gives way once when talked over, the way it does outside chatty mode. Twice running
    /// takes its name, or it would give way to a TV for ever.
    gave_way: bool,
    /// Someone called Fren: the first voice heard within LISTEN_FOR is theirs, so a guest can talk to it.
    called: Option<Instant>,
    /// A plan woke Fren from sleep: once the talk about it goes quiet, it sleeps again, as it was told to.
    back_to_sleep: bool,
    /// The voices it takes replies from.
    voices: Voices,
    /// Who else counts in this conversation: every voice, once someone is introduced.
    company: Company,
    /// Who's talking in this conversation, and who said the line about to be answered when others are here.
    people: People,
    by: Option<Who>,
    /// When the last line was dealt with, in seconds: quiet spells count from here.
    quiet_since: i64,
    /// A page being read aloud, or paused for a talk about it.
    aloud: Option<Aloud>,
    /// Muted, Fren neither speaks nor hears, and stays asleep until it's unmuted. Memory keeps it, so a restart can't
    /// open the microphone again.
    muted: bool,
}

impl Turns {
    /// Asleep; with no ears it never wakes.
    pub(super) fn new(hears: bool, line_every: Option<Duration>, voices: Voices, quiet_since: i64, now: Instant) -> Self {
        Self {
            hears,
            awake: false,
            line_every,
            listen_until: now + LISTEN_FOR,
            addressed_only: false,
            chatty: None,
            started: None,
            tried_again: false,
            beat: None,
            talked_over: false,
            gave_way: false,
            called: None,
            back_to_sleep: false,
            voices,
            company: Company::default(),
            people: People::default(),
            by: None,
            quiet_since,
            aloud: None,
            muted: false,
        }
    }

    /// Muted from the start, as memory kept it.
    pub(super) fn start_muted(mut self, muted: bool) -> Self {
        self.muted = muted;
        self
    }

    pub(super) fn awake(&self) -> bool {
        self.awake
    }

    pub(super) fn muted(&self) -> bool {
        self.muted
    }

    /// Whether chatty mode is on, for the page's switch.
    pub(super) fn chatty(&self) -> bool {
        self.chatty.is_some()
    }

    /// Whether it can hear: it has ears, and they aren't muted.
    fn hears(&self) -> bool {
        self.hears && !self.muted
    }

    /// Fren is reading a page aloud, so the chat loop keeps its voice fed.
    pub(super) fn reading_aloud(&self) -> bool {
        self.aloud.as_ref().is_some_and(|aloud| aloud.step == aloud::Step::Reading)
    }

    /// Giving way to words meant for it: a reading pauses where it is, anything else stops.
    fn give_way(&mut self) -> Action {
        match self.aloud.as_mut().filter(|aloud| aloud.step == aloud::Step::Reading) {
            Some(aloud) => {
                aloud.step = aloud::Step::Paused { offered: false };
                Action::PauseReading
            }
            None => Action::GiveWay,
        }
    }

    /// A reading going on pauses before Fren says or does anything else.
    fn pause_reading(&mut self, actions: &mut Vec<Action>) {
        if self.reading_aloud() {
            actions.push(self.give_way());
        }
    }

    /// What a line asks of a reading, if anything: whether it was dealt with here, so the Mind doesn't get it.
    fn reading_line(&mut self, said: &str, actions: &mut Vec<Action>) -> bool {
        // An offer to go back is answered by the very next line, whatever it says.
        let (asked, reading) = (self.aloud.as_ref().is_some_and(|aloud| aloud.step == aloud::Step::Asked), self.aloud.is_some());
        if asked {
            match self.aloud.as_mut().filter(|aloud| aloud.loaded || aloud.next.is_some()) {
                Some(aloud) => aloud.step = aloud::Step::Paused { offered: true },
                None => self.aloud = None,
            }
        }
        if let Some(moved) = self.book_move(said) {
            self.pause_reading(actions);
            actions.push(moved);
            (self.beat, self.addressed_only, self.talked_over) = (None, false, false);
            if asked {
                self.started = None;
            }
            return true;
        }
        if self.aloud.is_some() && aloud::stops_reading(said) {
            self.pause_reading(actions);
            let title = self.aloud.take().map(|aloud| aloud.title).unwrap_or_default();
            actions.extend([Action::EndReading, Action::Note(format!("Stopped reading \"{title}\" for good."))]);
        } else if aloud::goes_on(said, reading) || (asked && aloud::says_yes(said)) {
            let muted = self.muted;
            if let Some(next) = self.aloud.as_mut().and_then(|aloud| aloud.next.take()) {
                actions.push(if muted { Action::Say(aloud::NO_VOICE.to_string()) } else { Action::Fetch(next) });
                if asked {
                    self.started = None;
                }
                (self.beat, self.addressed_only, self.talked_over) = (None, false, false);
                return true;
            }
            match self.aloud.as_mut().filter(|aloud| aloud.loaded) {
                Some(aloud) if aloud.step == aloud::Step::Reading => {}
                // Its place waits for its voice.
                Some(_) if muted => actions.push(Action::Say(aloud::NO_VOICE.to_string())),
                Some(aloud) => {
                    aloud.step = aloud::Step::Reading;
                    actions.push(Action::ReadOn);
                }
                None => actions.push(Action::Fetch(Source::Saved)),
            }
        } else if let Some(source) = aloud::asked_to_read(said) {
            self.pause_reading(actions);
            actions.push(Action::Fetch(source));
        } else {
            // Not about the reading: the Mind gets it, with the offer it answers.
            return false;
        }
        if asked {
            self.started = None;
        }
        (self.beat, self.addressed_only, self.talked_over) = (None, false, false);
        true
    }

    /// A move through the Library document being read or taught, if the words ask for one: what to do about it.
    fn book_move(&self, said: &str) -> Option<Action> {
        let at = self.aloud.as_ref()?.book?;
        let leaf = at.leaf;
        let page = |page: usize| {
            if (1..=at.pages).contains(&page) {
                Action::Fetch(Source::Book(Leaf { page, part: (leaf.mode == Mode::Teach).then_some(1), how: How::Plain, ..leaf }))
            } else {
                Action::Say(format!("It has {} pages.", at.pages))
            }
        };
        // The part being read when they stopped is the engine's to find (`Source::Here`): a typed line gets here first.
        let here = |mode: Mode, how: How| Action::Fetch(Source::Here(Leaf { mode, how, ..leaf }));
        Some(match asks::moves(said)? {
            Move::Next if leaf.page >= at.pages => Action::Say("That's the last page.".to_string()),
            Move::Next => page(leaf.page + 1),
            Move::Back if leaf.page <= 1 => Action::Say("This is the first page.".to_string()),
            Move::Back => page(leaf.page - 1),
            Move::To(to) => page(to),
            Move::Again => here(leaf.mode, How::Plain),
            Move::Switch(mode) => here(mode, How::Plain),
            Move::Simpler => here(Mode::Teach, How::Simpler),
            Move::Deeper => here(Mode::Teach, How::Deeper),
            Move::Example => here(Mode::Teach, How::Example),
        })
    }

    /// The Library document being read aloud or taught right now, if one is.
    pub(super) fn reading_book(&self) -> Option<i64> {
        self.aloud.as_ref().filter(|aloud| aloud.step == aloud::Step::Reading).and_then(|aloud| aloud.book).map(|at| at.leaf.book)
    }

    /// A turn for the Mind, with the line of Fren's it answers if one waited.
    fn take_turn(&mut self, over: bool, actions: &mut Vec<Action>) {
        (self.talked_over, self.addressed_only, self.gave_way, self.beat, self.tried_again) = (false, false, over, None, false);
        actions.push(Action::TakeTurn { started: self.started.take(), chatty: self.chatty.is_some(), by: self.by.take() });
    }

    /// The page to read is in hand, or why it isn't.
    fn fetched(&mut self, fetched: Result<Opened, Unread>, now: &When, actions: &mut Vec<Action>) {
        match fetched {
            Ok(opened) => {
                let title = opened.title.clone();
                actions.push(Action::Note(format!("Reading \"{title}\" aloud: talk to stop it, \"carry on\" to go on.")));
                self.aloud = Some(Aloud { book: opened.book, ..Aloud::new(title, aloud::Step::Reading, true) });
                (self.started, self.beat) = (None, None);
                // Started from the page or typed while it slept, a reading still has to hear them talk over it.
                if self.wake() {
                    actions.push(Action::Woke);
                }
                actions.push(Action::ReadOn);
            }
            // "Read me that" with no story told, or "carry on" with nothing kept: the Mind answers it after all.
            Err(Unread::Nothing) => return self.take_turn(false, actions),
            Err(Unread::Failed(line)) => {
                if self.aloud.as_ref().is_some_and(|aloud| !aloud.loaded) {
                    self.aloud = None;
                }
                // Going on to a page that can't be read: the reading waits there, or the reading just finished would be
                // fed again, and fetch it again, until someone talked.
                if let Some(aloud) = self.aloud.as_mut().filter(|aloud| aloud.step == aloud::Step::Reading) {
                    aloud.step = aloud::Step::Paused { offered: true };
                }
                actions.push(Action::Say(line.to_string()));
            }
        }
        self.listen_until = now.at + LISTEN_FOR;
    }

    /// All of the reading has been said: a document goes on to its next part or page, and at a page's end in a lesson
    /// Fren asks first.
    fn read_done(&mut self, now: &When, actions: &mut Vec<Action>) {
        if let Some(at) = self.aloud.as_ref().and_then(|aloud| aloud.book) {
            let leaf = at.leaf;
            let part = leaf.part.unwrap_or(1);
            if leaf.mode == Mode::Teach && part < at.parts {
                return actions.push(Action::Fetch(Source::Book(Leaf { part: Some(part + 1), how: How::Plain, ..leaf })));
            }
            if leaf.page < at.pages {
                let next = Leaf { page: leaf.page + 1, part: (leaf.mode == Mode::Teach).then_some(1), how: How::Plain, ..leaf };
                // A page with nothing taught on it, one read too badly to read out, isn't a lesson to ask about.
                if leaf.mode == Mode::Read || at.parts == 0 {
                    return actions.push(Action::Fetch(Source::Book(next)));
                }
                if let Some(aloud) = self.aloud.as_mut() {
                    (aloud.step, aloud.next) = (aloud::Step::Asked, Some(Source::Book(next)));
                }
                actions.push(Action::Say(format!("That's page {}. Shall I go on to page {}?", leaf.page, leaf.page + 1)));
                (self.listen_until, self.quiet_since) = (now.at + LISTEN_FOR, now.secs());
                return;
            }
        }
        if let Some(aloud) = self.aloud.take() {
            actions.extend([
                Action::EndReading,
                Action::Note(format!("Finished reading \"{}\".", aloud.title)),
                Action::Say(aloud::THE_END.to_string()),
            ]);
        }
        (self.listen_until, self.quiet_since) = (now.at + LISTEN_FOR, now.secs());
    }

    /// Whether the ears take only its name: in chatty mode, once it has given way or while a line of its own waits.
    pub(super) fn strict(&self) -> bool {
        self.chatty.is_some() && (self.gave_way || self.started.is_some())
    }

    /// Whether Fren is calling its line out, for the face.
    pub(super) fn calling(&self) -> bool {
        self.started.as_ref().is_some_and(|line| line.called)
    }

    pub(super) fn quiet_since(&self) -> i64 {
        self.quiet_since
    }

    /// The line of Fren's that waits for an answer.
    pub(super) fn awaiting(&self) -> Option<&Started> {
        self.started.as_ref()
    }

    /// When the beat next looks: only awake, and with no line of Fren's waiting.
    pub(super) fn beat_at(&self) -> Option<Instant> {
        self.beat.as_ref().filter(|_| self.awake && self.started.is_none()).map(|beat| beat.at)
    }

    /// When the listening window runs out, while everything said still counts.
    pub(super) fn listen_at(&self) -> Option<Instant> {
        (self.awake && self.chatty.is_none() && !self.addressed_only).then_some(self.listen_until)
    }

    /// Awake from here, unless it can't hear; whether that's a change.
    pub(super) fn wake(&mut self) -> bool {
        let woke = self.hears() && !self.awake;
        self.awake = self.hears();
        woke
    }

    fn fall_asleep(&mut self, why: &'static str, actions: &mut Vec<Action>) {
        self.forget_the_floor();
        if std::mem::take(&mut self.awake) {
            actions.push(Action::Slept(why));
        }
    }

    /// A line for Fren, typed or heard: `over` if it was said over it.
    fn line(&mut self, said: &str, over: bool, meeting: bool, now: &When, actions: &mut Vec<Action>) {
        if said.is_empty() {
            (self.beat, self.addressed_only, self.back_to_sleep) = (None, false, false);
            if self.wake() {
                actions.push(Action::Woke);
            }
            self.listen_until = now.at + LISTEN_FOR;
            return;
        }
        actions.push(Action::Echo);
        match said {
            "/quit" | "/exit" => {
                self.pause_reading(actions);
                return actions.push(Action::Quit);
            }
            "/new" => {
                self.forget_the_floor();
                return actions.push(Action::NewConversation);
            }
            "/mind" => return actions.push(Action::ListMinds),
            _ if said.starts_with("/mind ") => return self.switch_mind(&said["/mind ".len()..], actions),
            _ if said.chars().count() > MOST_CHARS => {
                actions.push(Action::Note(format!("That's too long for one message: {MOST_CHARS} characters at most.")));
            }
            // Typed or said to it, the same switch as the window's Mute. Unmuting is the window's or the menu's: muted, it
            // hears nothing.
            _ if chatty::asks_to_mute(said) == Some(true) => return self.mute(actions),
            _ if chatty::asks_to_mute(said) == Some(false) => note(actions, if self.muted { STILL_MUTED } else { "Fren isn't muted." }),
            // The first conversation takes every answer, and the tries said as lines, until it's done.
            _ if meeting => {
                actions.push(Action::Meet);
                self.listen_until = now.at + LISTEN_FOR;
            }
            // Spoken, these never reach here. Typed, they're the same off-switch, not something for the Mind to weigh.
            _ if self.chatty.is_some() && ears::asks_for_quiet(said) => {
                (self.chatty, self.started) = (None, None);
                self.fall_asleep("Asleep.", actions);
            }
            _ => {
                if !self.reading_line(said, actions) {
                    // Typed while it reads, a line pauses the reading as words said over it do.
                    self.pause_reading(actions);
                    return self.take_turn(over, actions);
                }
                self.listen_until = now.at + LISTEN_FOR;
            }
        }
        self.quiet_since = now.secs();
    }

    /// A switch pauses a reading, as anything typed while it reads does.
    fn switch_mind(&mut self, name: &str, actions: &mut Vec<Action>) {
        self.pause_reading(actions);
        actions.push(Action::SwitchMind(name.trim().to_string()));
    }

    /// Being talked over, having given way, and who was let in belong to the talk that's ending: the next starts fresh.
    fn forget_the_floor(&mut self) {
        (self.talked_over, self.gave_way) = (false, false);
        self.company.end();
        self.people.forget();
    }

    /// "Meet my friend" lets every voice in until the conversation ends; "only listen to me" goes back.
    fn choose_company(&mut self, said: &str, actions: &mut Vec<Action>) {
        if !self.company.everyone() && company::opens_up(said) {
            self.company.open();
            note(actions, "Listening to every voice until this conversation ends: \"only listen to me\" goes back.");
        } else if self.company.everyone() && company::closes_up(said) {
            self.company.close();
            note(actions, BACK_TO_KNOWN);
        }
    }

    /// Something that wasn't a turn for Fren just ended, so the beat waits for a new quiet spell or lets it go.
    fn hold_up(&mut self, now: &When) {
        self.beat = self.beat.take().and_then(|beat| beat.held_up(now.at, self.chatty.as_ref(), now.roll));
    }

    /// Stopped while chatty mode is on, it takes the hint: keeping the conversation going would only start it again.
    fn stop_chatty(&mut self, actions: &mut Vec<Action>) {
        if self.chatty.take().is_some() {
            actions.push(Action::Note("Chatty mode off: you stopped it.".into()));
        }
    }

    pub(super) fn step(&mut self, event: Event, now: &When) -> Vec<Action> {
        let mut actions = Vec::new();
        match event {
            Event::Line { text, meeting } => {
                brake_on_stop(&text, &mut actions);
                self.choose_company(&text, &mut actions);
                // Typed here or on the page, a line has no voice to tell whose it is.
                self.by = self.people.in_company(now.secs()).then_some(Who::Unsure);
                self.line(&text, false, meeting, now, &mut actions)
            }
            Event::Replied { said, chose } => self.replied(said, chose, now, &mut actions),
            Event::Upkept => self.quiet_since = now.secs(),
            // Someone writing a long reply on the page is still in the conversation.
            Event::Typing => {
                if self.awake {
                    self.listen_until = self.listen_until.max(now.at + LISTEN_FOR);
                }
                self.hold_up(now);
            }
            Event::Called => {
                (self.beat, self.addressed_only, self.called, self.back_to_sleep) = (None, false, Some(now.at), false);
                if self.wake() {
                    actions.push(Action::Woke);
                }
                self.listen_until = now.at + LISTEN_FOR;
            }
            Event::Hush { talking, halted } => self.hush(talking, halted, now, &mut actions),
            Event::Stopped { halted } => self.stopped(halted, now, &mut actions),
            Event::Over => {
                self.talked_over = true;
                self.hold_up(now);
                note(&mut actions, "Someone talked over Fren, not to it: dropped.");
            }
            Event::Heard(words) => self.heard(words, now, &mut actions),
            Event::BeatDue { quiet, talking } => self.beat_due(quiet, talking, now, &mut actions),
            Event::KeptGoing { asked, went } => self.kept_going(asked, went, now, &mut actions),
            Event::BeatTaken(taken) => {
                if let Err(e) = taken {
                    note(&mut actions, &format!("No beat: {e}"));
                }
                self.listen_until = now.at + LISTEN_FOR;
            }
            Event::ListenDue { quiet, talking } => self.listen_due(quiet, talking, now, &mut actions),
            Event::AnswerCheck { quiet } => self.answer_check(quiet, now, &mut actions),
            Event::PlanReady { plan, text } => self.plan_ready(plan, text, now, &mut actions),
            Event::Fetched(fetched) => self.fetched(fetched, now, &mut actions),
            Event::Read(source) => {
                self.pause_reading(&mut actions);
                actions.push(Action::Fetch(source));
                self.listen_until = now.at + LISTEN_FOR;
            }
            Event::ReadDone => self.read_done(now, &mut actions),
            Event::PickedMind(name) => self.switch_mind(&name, &mut actions),
            // As if told to, after Stop: what it was saying or reading stops first.
            Event::Sleep { talking } => {
                if talking || self.reading_aloud() {
                    self.hush(talking, false, now, &mut actions);
                }
                self.chatty = None;
                self.fall_asleep("Asleep, as asked.", &mut actions);
            }
            Event::Mute { halted } => {
                if halted {
                    note(&mut actions, "Stopped the rover: you muted Fren.");
                }
                self.mute(&mut actions);
            }
            Event::Unmute => {
                if std::mem::take(&mut self.muted) {
                    actions.push(Action::Unmute);
                }
            }
            Event::Chatty { on } => self.switch_chatty(on, now, &mut actions),
        }
        actions
    }

    /// Chatty mode switched on the page, as if "be chatty" or "stop being chatty" were said. With nothing said to
    /// answer, its first line comes after the quiet one of its own lines would get.
    fn switch_chatty(&mut self, on: bool, now: &When, actions: &mut Vec<Action>) {
        match (on, self.chatty.is_some()) {
            (true, _) if self.muted => note(actions, CHATTY_MUTED),
            (true, _) if !self.hears => note(actions, CHATTY_UNHEARD),
            (true, false) => {
                if self.wake() {
                    actions.push(Action::Woke);
                }
                self.chatty = Some(Chatty::new(self.line_every));
                note(actions, CHATTY_ON);
                self.beat = Some(Beat::after(now.at, false, self.chatty.as_ref(), now.roll));
                self.listen_until = now.at + LISTEN_FOR;
            }
            (false, true) => {
                self.chatty = None;
                note(actions, CHATTY_OFF);
            }
            _ => {}
        }
        actions.push(Action::ShowStatus);
    }

    /// Muted, from the window, the menu or its own words: it stops what it's saying or reading, as Stop does, and neither
    /// speaks nor hears, asleep, until it's unmuted. Chatty mode, a line waiting for an answer and the first
    /// conversation end with it.
    fn mute(&mut self, actions: &mut Vec<Action>) {
        if std::mem::replace(&mut self.muted, true) {
            return;
        }
        if self.reading_aloud() {
            self.pause_reading(actions);
        } else {
            actions.extend([Action::Hush, Action::KeepSaid]);
        }
        (self.chatty, self.started, self.beat, self.called, self.back_to_sleep) = (None, None, None, None, false);
        self.forget_the_floor();
        self.awake = false;
        actions.extend([Action::EndMeeting, Action::Mute]);
    }

    /// What the Mind's reply to `said` chose, once it's said.
    fn replied(&mut self, said: String, chose: Result<Chose, String>, now: &When, actions: &mut Vec<Action>) {
        match chose {
            Ok(chose) => {
                match chose.chatty.or(chatty::asked_for(&said)) {
                    Some(Switch::On) if self.muted => note(actions, CHATTY_MUTED),
                    Some(Switch::On) if self.chatty.is_none() => {
                        if self.wake() {
                            actions.push(Action::Woke);
                        }
                        self.chatty = Some(Chatty::new(self.line_every));
                        note(actions, CHATTY_ON);
                    }
                    Some(Switch::Off) if self.chatty.is_some() => {
                        self.chatty = None;
                        note(actions, CHATTY_OFF);
                    }
                    _ => {}
                }
                let goodbye = chatty::is_goodbye(&said);
                if goodbye && self.chatty.take().is_some() {
                    note(actions, "Chatty mode off: you said goodbye.");
                }
                // Asked for a document by name, Fren reads or teaches it.
                if let Some(source) = chose.read {
                    actions.push(Action::Fetch(source));
                }
                // A hello was answered with an offer to go on with a reading kept from another day.
                if let Some(title) = chose.offered {
                    self.aloud = Some(Aloud::new(title, aloud::Step::Asked, false));
                }
                if chose.sleep {
                    self.chatty = None;
                    self.fall_asleep("Asleep, as asked.", actions);
                } else if self.hears() && !goodbye {
                    self.beat = Some(Beat::after(now.at, chose.asked, self.chatty.as_ref(), now.roll));
                }
            }
            Err(e) => {
                actions.push(Action::EndReply);
                note(actions, &format!("Something went wrong: {e}"));
            }
        }
        actions.push(Action::ShowStatus);
        (self.listen_until, self.quiet_since) = (now.at + LISTEN_FOR, now.secs());
    }

    /// Stop pressed on the page, which braked the rover itself.
    fn hush(&mut self, talking: bool, halted: bool, now: &When, actions: &mut Vec<Action>) {
        if halted {
            note(actions, "Stopped the rover: you pressed Stop.");
        }
        self.beat = None;
        if self.reading_aloud() {
            self.pause_reading(actions);
            note(actions, "Paused the reading: \"carry on\" goes on.");
        } else if talking {
            actions.extend([Action::Hush, Action::KeepSaid]);
            note(actions, "Stopped talking.");
        }
        (self.listen_until, self.started) = (now.at + LISTEN_FOR, None);
        if talking {
            self.stop_chatty(actions);
        } else if self.chatty.is_some() {
            self.beat = Some(Beat::after(now.at, false, self.chatty.as_ref(), now.roll));
        }
    }

    /// "Stop" was heard.
    fn stopped(&mut self, halted: bool, now: &When, actions: &mut Vec<Action>) {
        self.beat = None;
        // The ears have hushed it already; a reading keeps its place instead of memory keeping what was said.
        if self.reading_aloud() {
            self.pause_reading(actions);
        } else {
            actions.push(Action::KeepSaid);
        }
        note(actions, if halted { "Stopped the rover: you said \"stop\"." } else { "Stopped: you said \"stop\"." });
        self.started = None;
        self.stop_chatty(actions);
        self.listen_until = now.at + LISTEN_FOR;
    }

    /// With the ears left open, only what's meant for Fren is a turn, and its own voice never is.
    fn heard(&mut self, words: Words, now: &When, actions: &mut Vec<Action>) {
        let Words { text, ago, lasted, took, over, quiet, own_voice, voice, doubted, trace, meeting } = words;
        // Whoever says it, awake or not: a moving body stops first and asks later.
        if !own_voice {
            brake_on_stop(&text, actions);
        }
        // The ears stop listening as Fren falls asleep, but words already on their way still come: they're no turn.
        if !self.awake {
            return note(actions, &format!("Asleep, so not a turn: \"{text}\""));
        }
        // The line that lets everyone in, or sends them out, is heard as if everyone counted.
        let everyone = self.company.everyone();
        if !own_voice {
            self.choose_company(&text, actions);
        }
        let at = now.secs();
        let named = chatty::calls_it(&text);
        let piece = chatty::Piece {
            began: ago + lasted,
            ended: ago,
            over,
            calls_it: named || self.called.is_some_and(|called| now.at.saturating_duration_since(called) <= LISTEN_FOR),
            own_voice,
            whose: self.voices.heard(voice.as_deref(), own_voice, at),
            unclear: chatty::unclear(&text, doubted),
            thinking: chatty::only_thinking(&text),
        };
        let floor = chatty::Floor {
            open: self.chatty.is_none() && !self.addressed_only,
            awaited: self.started.is_some(),
            talked_over: self.talked_over,
            quiet,
            strangers: self.voices.strangers_near(at),
            everyone: everyone || self.company.everyone(),
        };
        if trace {
            let like =
                voice.as_deref().and_then(|voice| self.voices.likeness(voice, at)).map_or("-".to_string(), |like| format!("{like:.2}"));
            actions.push(Action::Note(format!(
                        "trace: \"{text}\": began {:.1} s ago, ended {:.1} s ago, Fren quiet {:.1} s, over {over}, talked over {}, own voice {own_voice}, voice {like} ({:?}), {doubted} words doubted (unclear {}), other voices near {}, every voice counts {}",
                        (ago + lasted).as_secs_f64(),
                        ago.as_secs_f64(),
                        quiet.as_secs_f64(),
                        self.talked_over,
                        piece.whose,
                        piece.unclear,
                        floor.strangers,
                        floor.everyone,
                    )));
        }
        let for_it = chatty::is_for_it(&piece, &floor);
        // A call stays open until a voice long enough to learn is heard. While every voice counts nobody is learned, or
        // a TV's would still count after "only listen to me".
        if let Some(voice) = voice.as_deref().filter(|_| for_it && (!floor.everyone || piece.calls_it)) {
            self.voices.talked(voice, at);
            self.called = None;
        } else if named && !own_voice {
            // Its name alone is too short to tell whose voice it is: the next voice is theirs, as after the wake word.
            self.called = Some(now.at);
        }
        let wants_quiet = ears::asks_for_quiet(&text);
        // Talked over, Fren stops (the ears may have already) and lets them have the turn; a reading keeps its place.
        if for_it || wants_quiet {
            let way = self.give_way();
            actions.push(way);
        }
        if wants_quiet {
            actions.push(Action::Note(format!("Heard \"{text}\"")));
            actions.push(Action::EndMeeting);
            (self.chatty, self.started) = (None, None);
            self.fall_asleep("Asleep.", actions);
        } else if for_it {
            actions.push(Action::Note(format!("Heard in {:.2} s", took.as_secs_f64())));
            actions.push(Action::Answered);
            let who = self.people.heard(&text, voice.as_deref(), self.voices.owner(), at);
            self.by = self.people.in_company(at).then_some(who);
            self.line(text.trim(), over, meeting, now, actions);
        } else if !own_voice {
            self.hold_up(now);
            // As after a voice it doesn't know, the short lines that follow need its name: they're likelier more of the same.
            if piece.unclear {
                self.voices.unclear_heard(at);
            }
            actions.push(Action::Note(chatty::dropped(&floor, &piece)));
            if !self.reading_aloud() {
                actions.extend(self.company.ask_in(&piece, &floor, now.roll).map(Action::Say));
            }
        }
    }

    /// The beat's moment has come.
    fn beat_due(&mut self, quiet: Duration, talking: bool, now: &When, actions: &mut Vec<Action>) {
        // Chatty mode's line is left unsaid once the mode has ended.
        let Some(mut beat) = self.beat.take().filter(|beat| !beat.keeps_going || self.chatty.is_some()) else {
            return;
        };
        match beat.step(now.at, quiet, talking) {
            Step::Wait => self.beat = Some(beat),
            // Held up past its moment.
            Step::Drop => {}
            // Once per quiet spell: the next waits until they've said something.
            Step::Go => match self.aloud.as_mut().filter(|aloud| aloud.loaded && aloud.step == aloud::Step::Paused { offered: false }) {
                // The talk about a stop has gone quiet: going back is theirs to choose, so Fren asks, once a stop.
                Some(aloud) => {
                    aloud.step = aloud::Step::Asked;
                    let text = aloud::offer(&aloud.title);
                    self.started = Some(Started { text: text.clone(), at: now.secs(), called: false, plan: None, woke: false });
                    actions.push(Action::Say(text));
                    self.listen_until = now.at + LISTEN_FOR;
                }
                None if beat.keeps_going => actions.push(Action::KeepGoing { asked: beat.asked, fresh: false }),
                None => actions.push(Action::TakeBeat { asked: beat.asked }),
            },
        }
    }

    /// Chatty mode's next line is written, or isn't.
    fn kept_going(&mut self, asked: bool, went: Result<Going, String>, now: &When, actions: &mut Vec<Action>) {
        match went {
            Ok(Going::Said(text)) => {
                self.started = Some(Started { text: text.clone(), at: now.secs(), called: false, plan: None, woke: false });
                actions.push(Action::Say(text));
            }
            // What they said gets its turn, or else a new quiet spell after it.
            Ok(Going::Interrupted) => self.beat = Some(Beat::after(now.at, asked, self.chatty.as_ref(), now.roll)),
            Ok(Going::Nothing) => {
                self.chatty = None;
                note(actions, "Nothing left to bring up, so chatty mode is off.");
            }
            Err(e) => {
                self.chatty = None;
                note(actions, &format!("Couldn't keep the conversation going, so chatty mode is off: {e}"));
            }
        }
        self.listen_until = now.at + LISTEN_FOR;
    }

    /// The quiet only counts once Fren itself has stopped talking, and it isn't quiet while someone is.
    fn listen_due(&mut self, quiet: Duration, talking: bool, now: &When, actions: &mut Vec<Action>) {
        let open_for = if self.back_to_sleep { LISTEN_FOR } else { OPEN_FOR };
        if quiet < open_for {
            self.listen_until = now.at + (open_for - quiet);
        } else if talking {
            self.listen_until = now.at + ears::END_OF_SPEECH;
        } else if std::mem::take(&mut self.back_to_sleep) {
            self.fall_asleep("Back to sleep after the plan.", actions);
        } else {
            self.addressed_only = true;
            let why = format!("Quiet for {} min: still listening, for its name or a reply to it.", OPEN_FOR.as_secs() / 60);
            note(actions, &why);
            if self.company.everyone() {
                note(actions, BACK_TO_KNOWN);
            }
            self.company.end();
        }
    }

    /// A line of Fren's has waited `quiet` for an answer.
    fn answer_check(&mut self, quiet: Duration, now: &When, actions: &mut Vec<Action>) {
        let Some(line) = self.started.as_mut() else { return };
        // The second line running with no answer gets longer: they may be busy, not gone.
        let patient = line.called || (self.tried_again && line.plan.is_none());
        if quiet < if patient { chatty::CALL_WAIT } else { chatty::ANSWER_WAIT } {
            return;
        }
        // A plan's time was theirs to pick, so its line is called out at any hour.
        let may_call = line.plan.is_some() || self.chatty.as_ref().is_some_and(|mode| mode.may_call(&now.wall));
        // A friend whose line gets no answer tries another subject before calling your name. Not with others here, when
        // nothing Fren knows may be raised, nor at night, when the mode just ends.
        let try_again = line.plan.is_none() && !line.called && may_call && !self.tried_again && !self.people.in_company(now.secs());
        if try_again {
            (self.tried_again, self.started) = (true, None);
            note(actions, "No answer, so Fren tries something else.");
            actions.push(Action::KeepGoing { asked: false, fresh: true });
        } else if !line.called && may_call {
            line.called = true;
            actions.push(Action::CallOut(line.text.clone()));
        } else if let Some(plan) = line.plan {
            let woke = line.woke;
            (self.started, self.back_to_sleep) = (None, false);
            actions.push(Action::PlanUnanswered(plan));
            if woke {
                self.fall_asleep("Back to sleep.", actions);
            } else {
                self.addressed_only = true;
            }
        } else {
            // Nobody answered: the mode just stops; a tone here sounded like falling asleep.
            (self.chatty, self.started, self.listen_until) = (None, None, now.at + LISTEN_FOR);
            let why =
                format!("No answer, so chatty mode is off: Fren answers what's said to it until {} min of quiet.", OPEN_FOR.as_secs() / 60);
            note(actions, &why);
        }
    }

    /// A plan's time has come, and the room is ready for its line.
    fn plan_ready(&mut self, plan: i64, text: String, now: &When, actions: &mut Vec<Action>) {
        self.pause_reading(actions);
        actions.push(Action::Note(format!("Plan p{plan}: its time has come.")));
        let woke = self.wake();
        if woke {
            actions.push(Action::Woke);
        }
        (self.back_to_sleep, self.beat) = (self.back_to_sleep || woke, None);
        self.started = Some(Started::plan(text.clone(), now.secs(), plan, woke));
        actions.push(Action::Remind(text));
        (self.addressed_only, self.listen_until) = (false, now.at + LISTEN_FOR);
    }
}

#[cfg(test)]
mod tests;
