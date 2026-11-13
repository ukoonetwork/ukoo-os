//! Whose turn it is. What the chat loop remembers of the conversation's floor is in `Turns`: asleep or listening, for how
//! long, and what Fren is waiting to say or to hear. `step` takes what happened and says what to do about it. It hears
//! nothing and says nothing itself, so every rule here runs in a test with a made-up clock.

use std::time::{Duration, Instant};

use jiff::Zoned;
use ukoo_core::skills::Switch;

use crate::audio::ears;
use crate::audio::speakers::Voices;
use crate::talk::beat::{Beat, Step};
use crate::talk::chat::{Chose, Started};
use crate::talk::chatty::{self, Chatty};
use crate::talk::quiet::Going;

/// After this long with nothing said, only what's meant for Fren counts: its name, or a reply to its last line. It
/// sleeps only when asked.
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
    /// Told on the page to stop talking; `talking` if it was.
    Hush { talking: bool },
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
    /// Whether to note how the words were judged.
    pub(super) trace: bool,
    /// The first conversation is on.
    pub(super) meeting: bool,
}

/// What the chat loop is to do, in order.
#[derive(Debug, PartialEq)]
pub(super) enum Action {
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
    },
    EndReply,
    ShowStatus,
    SoftTone,
    /// Say a line of Fren's own.
    Say(String),
    /// Call the line out to its owner, by name.
    CallOut(String),
    /// Nobody answered the plan's line: its nudge is spent.
    PlanUnanswered(i64),
    /// Write chatty mode's next line; `Event::KeptGoing` brings what came of it.
    KeepGoing {
        asked: bool,
    },
    /// Write one more beat; `Event::BeatTaken` follows.
    TakeBeat {
        asked: bool,
    },
}

fn note(actions: &mut Vec<Action>, text: &str) {
    actions.push(Action::Note(text.to_string()));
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
    /// When the last line was dealt with, in seconds: quiet spells count from here.
    quiet_since: i64,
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
            beat: None,
            talked_over: false,
            gave_way: false,
            called: None,
            back_to_sleep: false,
            voices,
            quiet_since,
        }
    }

    pub(super) fn awake(&self) -> bool {
        self.awake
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

    /// Whether voices are told apart yet: only once it knows its owner's.
    pub(super) fn knows_owner(&self) -> bool {
        self.voices.knows_owner()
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

    /// Awake from here; whether that's a change.
    pub(super) fn wake(&mut self) -> bool {
        let woke = self.hears && !self.awake;
        self.awake = self.hears;
        woke
    }

    fn fall_asleep(&mut self, why: &'static str, actions: &mut Vec<Action>) {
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
            "/quit" | "/exit" => return actions.push(Action::Quit),
            "/new" => return actions.push(Action::NewConversation),
            _ if said.chars().count() > MOST_CHARS => {
                actions.push(Action::Note(format!("That's too long for one message: {MOST_CHARS} characters at most.")));
            }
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
                (self.talked_over, self.addressed_only, self.gave_way, self.beat) = (false, false, over, None);
                return actions.push(Action::TakeTurn { started: self.started.take(), chatty: self.chatty.is_some() });
            }
        }
        self.quiet_since = now.secs();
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
            Event::Line { text, meeting } => self.line(&text, false, meeting, now, &mut actions),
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
            Event::Hush { talking } => self.hush(talking, now, &mut actions),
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
        }
        actions
    }

    /// What the Mind's reply to `said` chose, once it's said.
    fn replied(&mut self, said: String, chose: Result<Chose, String>, now: &When, actions: &mut Vec<Action>) {
        match chose {
            Ok(chose) => {
                match chose.chatty.or(chatty::asked_for(&said)) {
                    Some(Switch::On) if self.chatty.is_none() => {
                        if self.wake() {
                            actions.push(Action::Woke);
                        }
                        self.chatty = Some(Chatty::new(self.line_every));
                        let how = "Chatty mode: staying awake and keeping the conversation going. No answer, a goodbye or \"go to sleep\" ends it.";
                        note(actions, how);
                    }
                    Some(Switch::Off) if self.chatty.is_some() => {
                        self.chatty = None;
                        note(actions, "Chatty mode off.");
                    }
                    _ => {}
                }
                let goodbye = chatty::is_goodbye(&said);
                if goodbye && self.chatty.take().is_some() {
                    note(actions, "Chatty mode off: you said goodbye.");
                }
                if chose.sleep {
                    self.chatty = None;
                    self.fall_asleep("Asleep, as asked.", actions);
                } else if self.hears && !goodbye {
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

    /// Told on the page to stop talking.
    fn hush(&mut self, talking: bool, now: &When, actions: &mut Vec<Action>) {
        self.beat = None;
        if talking {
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
        actions.push(Action::KeepSaid);
        note(actions, if halted { "Stopped the rover: you said \"stop\"." } else { "Stopped: you said \"stop\"." });
        self.started = None;
        self.stop_chatty(actions);
        self.listen_until = now.at + LISTEN_FOR;
    }

    /// With the ears left open, only what's meant for Fren is a turn, and its own voice never is.
    fn heard(&mut self, words: Words, now: &When, actions: &mut Vec<Action>) {
        let Words { text, ago, lasted, took, over, quiet, own_voice, voice, trace, meeting } = words;
        let at = now.secs();
        let piece = chatty::Piece {
            began: ago + lasted,
            ended: ago,
            over,
            calls_it: chatty::calls_it(&text) || self.called.is_some_and(|called| now.at.saturating_duration_since(called) <= LISTEN_FOR),
            own_voice,
            whose: self.voices.heard(voice.as_deref(), own_voice, at),
        };
        let floor = chatty::Floor {
            open: self.chatty.is_none() && !self.addressed_only,
            awaited: self.started.is_some(),
            talked_over: self.talked_over,
            quiet,
            strangers: self.voices.strangers_near(at),
        };
        if trace {
            let like =
                voice.as_deref().and_then(|voice| self.voices.likeness(voice, at)).map_or("-".to_string(), |like| format!("{like:.2}"));
            actions.push(Action::Note(format!(
                        "trace: \"{text}\": began {:.1} s ago, ended {:.1} s ago, Fren quiet {:.1} s, over {over}, talked over {}, own voice {own_voice}, voice {like} ({:?}), other voices near {}",
                        (ago + lasted).as_secs_f64(),
                        ago.as_secs_f64(),
                        quiet.as_secs_f64(),
                        self.talked_over,
                        piece.whose,
                        floor.strangers,
                    )));
        }
        let for_it = chatty::is_for_it(&piece, &floor);
        // A call stays open until a voice long enough to learn is heard.
        if let Some(voice) = voice.as_deref().filter(|_| for_it) {
            self.voices.talked(voice, at);
            self.called = None;
        }
        let wants_quiet = ears::asks_for_quiet(&text);
        // Talked over, Fren stops (the ears may have already) and lets them have the turn.
        if for_it || wants_quiet {
            actions.push(Action::GiveWay);
        }
        if wants_quiet {
            actions.push(Action::Note(format!("Heard \"{text}\"")));
            actions.push(Action::EndMeeting);
            (self.chatty, self.started) = (None, None);
            self.fall_asleep("Asleep.", actions);
        } else if for_it {
            actions.push(Action::Note(format!("Heard in {:.2} s", took.as_secs_f64())));
            actions.push(Action::Answered);
            self.line(text.trim(), over, meeting, now, actions);
        } else if !own_voice {
            self.hold_up(now);
            actions.push(Action::Note(chatty::dropped(&floor, piece.whose)));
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
            Step::Go if beat.keeps_going => actions.push(Action::KeepGoing { asked: beat.asked }),
            Step::Go => actions.push(Action::TakeBeat { asked: beat.asked }),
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
        if quiet < LISTEN_FOR {
            self.listen_until = now.at + (LISTEN_FOR - quiet);
        } else if talking {
            self.listen_until = now.at + ears::END_OF_SPEECH;
        } else if std::mem::take(&mut self.back_to_sleep) {
            self.fall_asleep("Back to sleep after the plan.", actions);
        } else {
            self.addressed_only = true;
            note(actions, "Quiet for 30 s: still listening, for its name or a reply to it.");
        }
    }

    /// A line of Fren's has waited `quiet` for an answer.
    fn answer_check(&mut self, quiet: Duration, now: &When, actions: &mut Vec<Action>) {
        let Some(line) = self.started.as_mut() else { return };
        if quiet < if line.called { chatty::CALL_WAIT } else { chatty::ANSWER_WAIT } {
            return;
        }
        // A plan's time was theirs to pick, so its line is called out at any hour.
        let may_call = line.plan.is_some() || self.chatty.as_ref().is_some_and(|mode| mode.may_call(&now.wall));
        if !line.called && may_call {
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
            // Nobody's there, or nobody wants to talk: back to answering when it's spoken to.
            (self.chatty, self.started, self.addressed_only) = (None, None, true);
            actions.push(Action::SoftTone);
            note(actions, "No answer, so chatty mode is off: Fren answers its name, or a reply to it.");
        }
    }

    /// A plan's time has come, and the room is ready for its line.
    fn plan_ready(&mut self, plan: i64, text: String, now: &When, actions: &mut Vec<Action>) {
        actions.push(Action::Note(format!("Plan p{plan}: its time has come.")));
        let woke = self.wake();
        if woke {
            actions.push(Action::Woke);
        }
        (self.back_to_sleep, self.beat) = (self.back_to_sleep || woke, None);
        self.started = Some(Started::plan(text.clone(), now.secs(), plan, woke));
        actions.push(Action::Say(text));
        (self.addressed_only, self.listen_until) = (false, now.at + LISTEN_FOR);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn secs(n: u64) -> Duration {
        Duration::from_secs(n)
    }

    /// `n` seconds after `start`, at noon or at 2 in the night.
    fn after(start: Instant, n: u64, by_day: bool) -> When {
        let wall = if by_day { "2026-11-13T12:00[UTC]" } else { "2026-11-13T02:00[UTC]" };
        When { at: start + secs(n), wall: wall.parse().unwrap(), roll: 0 }
    }

    /// Awake since `start`, with the window open.
    fn awake(start: Instant) -> Turns {
        let mut turns = Turns::new(true, None, Voices::default(), 0, start);
        assert_eq!(turns.step(Event::Called, &after(start, 0, true)), [Action::Woke]);
        turns
    }

    fn note(text: &str) -> Action {
        Action::Note(text.to_string())
    }

    #[test]
    fn its_name_wakes_it_and_opens_the_window() {
        let start = Instant::now();
        let mut turns = Turns::new(true, None, Voices::default(), 0, start);
        assert!(!turns.awake() && turns.listen_at().is_none(), "asleep, no window runs");
        assert_eq!(turns.step(Event::Called, &after(start, 5, true)), [Action::Woke]);
        assert_eq!(turns.listen_at(), Some(start + secs(35)));
        turns.addressed_only = true;
        assert_eq!(turns.step(Event::Called, &after(start, 50, true)), [], "awake already: no beep");
        assert_eq!(turns.listen_at(), Some(start + secs(80)), "everything said counts again");
        let mut typed = Turns::new(false, None, Voices::default(), 0, start);
        assert_eq!(typed.step(Event::Called, &after(start, 0, true)), []);
        assert!(!typed.awake(), "with no ears there's nothing to wake");
    }

    #[test]
    fn the_window_closes_after_thirty_quiet_seconds() {
        let start = Instant::now();
        let mut turns = awake(start);
        let due = |quiet, talking| Event::ListenDue { quiet: secs(quiet), talking };
        assert_eq!(turns.step(due(10, false), &after(start, 30, true)), [], "Fren spoke 10 s ago");
        assert_eq!(turns.listen_at(), Some(start + secs(50)));
        assert_eq!(turns.step(due(30, true), &after(start, 50, true)), [], "someone is talking");
        assert_eq!(turns.listen_at(), Some(start + secs(50) + ears::END_OF_SPEECH));
        let closed = turns.step(due(31, false), &after(start, 51, true));
        assert_eq!(closed, [note("Quiet for 30 s: still listening, for its name or a reply to it.")]);
        assert!(turns.awake() && turns.listen_at().is_none(), "awake, but only for what's said to it");
    }

    #[test]
    fn typing_on_the_page_keeps_the_window_open() {
        let start = Instant::now();
        let mut turns = awake(start);
        turns.step(Event::Typing, &after(start, 20, true));
        assert_eq!(turns.listen_at(), Some(start + secs(50)));
        turns.step(Event::Typing, &after(start, 10, true));
        assert_eq!(turns.listen_at(), Some(start + secs(50)), "never shorter");
    }

    #[test]
    fn a_beat_goes_once_the_quiet_has_lasted() {
        let start = Instant::now();
        let mut turns = awake(start);
        turns.beat = Some(Beat::after(start, false, None, 0));
        assert_eq!(turns.beat_at(), Some(start + secs(5)));
        let due = |quiet, talking| Event::BeatDue { quiet: secs(quiet), talking };
        assert_eq!(turns.step(due(2, false), &after(start, 5, true)), [], "Fren stopped talking 2 s ago");
        assert_eq!(turns.beat_at(), Some(start + secs(8)));
        assert_eq!(turns.step(due(5, false), &after(start, 8, true)), [Action::TakeBeat { asked: false }]);
        assert!(turns.beat_at().is_none(), "once per quiet spell");
        assert_eq!(turns.step(Event::BeatTaken(Err("no Mind".into())), &after(start, 9, true)), [note("No beat: no Mind")]);
        assert_eq!(turns.listen_at(), Some(start + secs(39)));
        turns.beat = Some(Beat::after(start, false, None, 0));
        assert_eq!(turns.step(due(9, false), &after(start, 9, true)), [], "too late to follow on");
        assert!(turns.beat.is_none());
    }

    #[test]
    fn chatty_mode_keeps_going_until_theres_nothing_left() {
        let start = Instant::now();
        let mut turns = awake(start);
        turns.chatty = Some(Chatty::new(Some(secs(4))));
        turns.beat = Some(Beat::after(start, true, turns.chatty.as_ref(), 0));
        let due = Event::BeatDue { quiet: secs(60), talking: false };
        assert_eq!(turns.step(due, &after(start, 60, true)), [Action::KeepGoing { asked: true }]);
        let said = Event::KeptGoing { asked: true, went: Ok(Going::Said("How's the garden?".into())) };
        assert_eq!(turns.step(said, &after(start, 62, true)), [Action::Say("How's the garden?".into())]);
        assert!(turns.awaiting().is_some() && turns.strict(), "its line waits, so the ears take only its name");
        turns.started = None;
        let interrupted = Event::KeptGoing { asked: true, went: Ok(Going::Interrupted) };
        assert_eq!(turns.step(interrupted, &after(start, 70, true)), []);
        assert!(turns.beat_at().is_some_and(|at| at > start + secs(70)), "a new quiet spell after what they said");
        let nothing = Event::KeptGoing { asked: false, went: Ok(Going::Nothing) };
        assert_eq!(turns.step(nothing, &after(start, 80, true)), [note("Nothing left to bring up, so chatty mode is off.")]);
        assert!(turns.chatty.is_none());
        let late = Event::BeatDue { quiet: secs(60), talking: false };
        assert_eq!(turns.step(late, &after(start, 90, true)), [], "its line is left unsaid once the mode has ended");
        assert!(turns.beat.is_none());
    }

    #[test]
    fn an_unanswered_line_is_called_out_by_day_then_chatty_mode_ends() {
        let start = Instant::now();
        let line = || Some(Started { text: "How's the garden?".into(), at: 0, called: false, plan: None, woke: false });
        let check = |quiet| Event::AnswerCheck { quiet: secs(quiet) };
        let mut turns = awake(start);
        (turns.chatty, turns.started) = (Some(Chatty::new(None)), line());
        assert_eq!(turns.step(check(9), &after(start, 9, true)), []);
        assert_eq!(turns.step(check(10), &after(start, 10, true)), [Action::CallOut("How's the garden?".into())]);
        assert!(turns.calling());
        assert_eq!(turns.step(check(19), &after(start, 29, true)), [], "20 s for an answer to the call");
        let ended = turns.step(check(20), &after(start, 30, true));
        assert_eq!(ended, [Action::SoftTone, note("No answer, so chatty mode is off: Fren answers its name, or a reply to it.")]);
        assert!(turns.chatty.is_none() && turns.awaiting().is_none() && !turns.calling());
        assert!(turns.awake() && turns.listen_at().is_none(), "awake, for its name or a reply");

        (turns.chatty, turns.started) = (Some(Chatty::new(None)), line());
        let at_night = turns.step(check(10), &after(start, 40, false));
        assert_eq!(at_night[0], Action::SoftTone, "no calling out at night");
    }

    #[test]
    fn a_plan_wakes_it_and_it_sleeps_again_when_nobody_answers() {
        let start = Instant::now();
        let mut turns = Turns::new(true, None, Voices::default(), 0, start);
        let ready = || Event::PlanReady { plan: 7, text: "Time to call mum.".into() };
        let said = turns.step(ready(), &after(start, 0, false));
        assert_eq!(said, [note("Plan p7: its time has come."), Action::Woke, Action::Say("Time to call mum.".into())]);
        assert!(turns.awake() && turns.awaiting().is_some_and(|line| line.plan == Some(7)));
        let check = |quiet| Event::AnswerCheck { quiet: secs(quiet) };
        assert_eq!(turns.step(check(10), &after(start, 10, false)), [Action::CallOut("Time to call mum.".into())], "at any hour");
        assert_eq!(turns.step(check(20), &after(start, 30, false)), [Action::PlanUnanswered(7), Action::Slept("Back to sleep.")]);
        assert!(!turns.awake() && turns.awaiting().is_none());

        // Its line was taken up, and the talk about it went quiet.
        turns.step(ready(), &after(start, 100, true));
        turns.step(Event::Hush { talking: false }, &after(start, 105, true));
        let quiet = turns.step(Event::ListenDue { quiet: secs(30), talking: false }, &after(start, 135, true));
        assert_eq!(quiet, [Action::Slept("Back to sleep after the plan.")]);

        // Awake already, it stays awake: only for its name or a reply.
        let mut up = awake(start);
        assert_eq!(up.step(ready(), &after(start, 0, true)).len(), 2, "no beep");
        up.step(check(10), &after(start, 10, true));
        assert_eq!(up.step(check(20), &after(start, 30, true)), [Action::PlanUnanswered(7)]);
        assert!(up.awake() && up.listen_at().is_none());
    }

    #[test]
    fn hush_and_stop_end_a_line_and_chatty_mode() {
        let start = Instant::now();
        let chatting = || {
            let mut turns = awake(start);
            turns.chatty = Some(Chatty::new(None));
            turns.started = Some(Started { text: "Still there?".into(), at: 0, called: true, plan: None, woke: false });
            turns
        };
        let mut turns = chatting();
        let hushed = turns.step(Event::Hush { talking: true }, &after(start, 3, true));
        assert_eq!(hushed, [Action::Hush, Action::KeepSaid, note("Stopped talking."), note("Chatty mode off: you stopped it.")]);
        assert!(turns.chatty.is_none() && turns.awaiting().is_none() && !turns.calling());

        let mut turns = chatting();
        assert_eq!(turns.step(Event::Hush { talking: false }, &after(start, 3, true)), [], "nothing to stop");
        assert!(turns.chatty.is_some() && turns.awaiting().is_none());
        assert!(turns.beat_at().is_some(), "chatty mode goes on after a new quiet spell");

        let mut turns = chatting();
        let stopped = turns.step(Event::Stopped { halted: false }, &after(start, 3, true));
        assert_eq!(stopped, [Action::KeepSaid, note("Stopped: you said \"stop\"."), note("Chatty mode off: you stopped it.")]);
        assert!(turns.chatty.is_none() && turns.awaiting().is_none() && turns.beat.is_none());
        let rover = awake(start).step(Event::Stopped { halted: true }, &after(start, 3, true));
        assert_eq!(rover[1], note("Stopped the rover: you said \"stop\"."));
    }

    #[test]
    fn talked_over_it_lets_a_beat_go_but_chatty_mode_waits() {
        let start = Instant::now();
        let mut turns = awake(start);
        turns.beat = Some(Beat::after(start, false, None, 0));
        assert_eq!(turns.step(Event::Over, &after(start, 2, true)), [note("Someone talked over Fren, not to it: dropped.")]);
        assert!(turns.talked_over && turns.beat.is_none());
        turns.chatty = Some(Chatty::new(Some(secs(4))));
        turns.beat = Some(Beat::after(start, false, turns.chatty.as_ref(), 0));
        turns.step(Event::Over, &after(start, 3, true));
        assert_eq!(turns.beat_at(), Some(start + secs(7)), "a new quiet spell, counted from when they stopped");
    }

    /// Words that ended a second ago, with Fren quiet for `quiet` seconds.
    fn heard(text: &str, quiet: u64) -> Event {
        heard_as(text, quiet, false)
    }

    /// The same, in Fren's own voice or not.
    fn heard_as(text: &str, quiet: u64, own_voice: bool) -> Event {
        Event::Heard(Words {
            text: text.to_string(),
            ago: secs(1),
            lasted: secs(2),
            took: Duration::from_millis(200),
            over: false,
            quiet: secs(quiet),
            own_voice,
            voice: None,
            trace: false,
            meeting: false,
        })
    }

    #[test]
    fn with_the_window_open_whatever_is_said_is_a_turn() {
        let start = Instant::now();
        let mut turns = awake(start);
        let turn = turns.step(heard("What's a good name for a goat?", 40), &after(start, 10, true));
        let its_turn = Action::TakeTurn { started: None, chatty: false };
        assert_eq!(turn, [Action::GiveWay, note("Heard in 0.20 s"), Action::Answered, Action::Echo, its_turn]);
    }

    #[test]
    fn after_a_quiet_spell_only_its_name_or_a_reply_is_a_turn() {
        let start = Instant::now();
        let mut turns = awake(start);
        turns.addressed_only = true;
        turns.beat = Some(Beat::after(start, false, None, 0));
        let dropped = turns.step(heard("Did you see the match last night?", 40), &after(start, 40, true));
        assert!(
            matches!(&dropped[..], [Action::Note(text)] if text.starts_with("Heard someone") && text.contains("dropped")),
            "{dropped:?}"
        );
        assert!(turns.beat.is_none(), "talk in the room isn't a quiet spell to fill");
        let its_turn = Some(Action::TakeTurn { started: None, chatty: false });
        let named = turns.step(heard("Hey Fren, did you see the match?", 40), &after(start, 45, true));
        assert_eq!(named.last(), its_turn.as_ref());
        assert!(!turns.addressed_only, "a turn opens the window again");
        turns.addressed_only = true;
        let reply = turns.step(heard("Yes, the second one.", 3), &after(start, 50, true));
        assert_eq!(reply.last(), its_turn.as_ref(), "begun as Fren finished: a reply to it");
        turns.addressed_only = true;
        let own = heard_as("So that's the plan.", 40, true);
        assert_eq!(turns.step(own, &after(start, 55, true)), [], "its own voice, heard back, is nobody's turn");
    }

    #[test]
    fn someone_who_called_it_is_heard_for_thirty_seconds() {
        let start = Instant::now();
        let mut turns = awake(start);
        turns.chatty = Some(Chatty::new(None));
        turns.step(Event::Called, &after(start, 100, true));
        let guest = turns.step(heard("Can you hear me?", 60), &after(start, 120, true));
        assert_eq!(guest.last(), Some(&Action::TakeTurn { started: None, chatty: true }), "the first voice after its name");
        let later = turns.step(heard("Can you hear me?", 60), &after(start, 140, true));
        assert!(matches!(&later[..], [Action::Note(_)]), "40 s after the call: {later:?}");
    }

    #[test]
    fn told_to_sleep_it_sleeps_whoever_says_so() {
        let start = Instant::now();
        let mut turns = awake(start);
        turns.addressed_only = true;
        turns.chatty = Some(Chatty::new(None));
        turns.started = Some(Started { text: "Still there?".into(), at: 0, called: true, plan: None, woke: false });
        let slept = turns.step(heard("Go to sleep.", 40), &after(start, 60, true));
        assert_eq!(slept, [Action::GiveWay, note("Heard \"Go to sleep.\""), Action::EndMeeting, Action::Slept("Asleep.")]);
        assert!(!turns.awake() && turns.chatty.is_none() && turns.awaiting().is_none() && !turns.calling());
    }

    fn line(text: &str) -> Event {
        Event::Line { text: text.to_string(), meeting: false }
    }

    #[test]
    fn an_empty_line_wakes_it_and_other_lines_go_where_they_belong() {
        let start = Instant::now();
        let mut turns = Turns::new(true, None, Voices::default(), 5, start);
        assert_eq!(turns.step(line(""), &after(start, 0, true)), [Action::Woke]);
        assert_eq!(turns.quiet_since(), 5, "an empty line isn't talk");
        assert_eq!(turns.step(line("/quit"), &after(start, 1, true)), [Action::Echo, Action::Quit]);
        assert_eq!(turns.step(line("/new"), &after(start, 1, true)), [Action::Echo, Action::NewConversation]);
        let long = turns.step(line(&"a".repeat(1_001)), &after(start, 1, true));
        assert_eq!(long, [Action::Echo, note("That's too long for one message: 1000 characters at most.")]);
        let answer = Event::Line { text: "Sam".into(), meeting: true };
        assert_eq!(turns.step(answer, &after(start, 2, true)), [Action::Echo, Action::Meet]);
        assert_eq!(turns.step(line("Go to sleep."), &after(start, 3, true)).len(), 2, "outside chatty mode the Mind weighs it");
        turns.chatty = Some(Chatty::new(None));
        assert_eq!(turns.step(line("Go to sleep."), &after(start, 4, true)), [Action::Echo, Action::Slept("Asleep.")]);
        assert!(turns.chatty.is_none() && !turns.awake());
    }

    #[test]
    fn a_turn_answers_the_line_that_waited_and_opens_the_floor() {
        let start = Instant::now();
        let mut turns = awake(start);
        let waiting = || Started { text: "How's the garden?".into(), at: 0, called: true, plan: None, woke: false };
        (turns.chatty, turns.started) = (Some(Chatty::new(None)), Some(waiting()));
        (turns.talked_over, turns.addressed_only, turns.gave_way) = (true, true, true);
        let turn = turns.step(line("Full of tomatoes."), &after(start, 5, true));
        assert_eq!(turn, [Action::Echo, Action::TakeTurn { started: Some(waiting()), chatty: true }]);
        assert!(!turns.calling() && !turns.strict(), "typed, so it didn't give way");
        assert!(!turns.talked_over && !turns.addressed_only && turns.awaiting().is_none());
    }

    #[test]
    fn what_the_reply_asked_for_happens_after_it() {
        let start = Instant::now();
        // A line at `n` seconds, and what the Mind's reply to it chose.
        let reply = |turns: &mut Turns, n: u64, said: &str, chose: Result<Chose, String>| {
            assert!(matches!(turns.step(line(said), &after(start, n, true)).last(), Some(Action::TakeTurn { .. })));
            turns.step(Event::Replied { said: said.to_string(), chose }, &after(start, n, true))
        };
        let mut turns = Turns::new(true, None, Voices::default(), 0, start);
        let on = reply(&mut turns, 4, "Be chatty.", Ok(Chose { chatty: Some(Switch::On), ..Chose::default() }));
        assert_eq!(on[0], Action::Woke);
        assert!(matches!(&on[1], Action::Note(text) if text.starts_with("Chatty mode: staying awake")));
        assert_eq!(on[2], Action::ShowStatus);
        assert!(turns.chatty.is_some() && turns.beat.as_ref().is_some_and(|beat| beat.keeps_going));
        let bye = reply(&mut turns, 9, "Okay, bye!", Ok(Chose::default()));
        assert_eq!(bye, [note("Chatty mode off: you said goodbye."), Action::ShowStatus]);
        assert!(turns.beat.is_none(), "nothing more after a goodbye");

        let asked = reply(&mut turns, 20, "I'm back.", Ok(Chose { asked: true, ..Chose::default() }));
        assert_eq!(asked, [Action::ShowStatus]);
        assert_eq!(turns.beat_at(), Some(start + secs(28)), "8 s of room after a question");
        assert_eq!((turns.listen_at(), turns.quiet_since()), (Some(start + secs(50)), after(start, 20, true).secs()));

        let asleep = reply(&mut turns, 30, "Leave me alone.", Ok(Chose { sleep: true, ..Chose::default() }));
        assert_eq!(asleep, [Action::Slept("Asleep, as asked."), Action::ShowStatus]);
        assert!(turns.beat.is_none());

        let failed = reply(&mut turns, 40, "Hi.", Err("no Mind".into()));
        assert_eq!(failed, [Action::EndReply, note("Something went wrong: no Mind"), Action::ShowStatus]);

        let mut typed = Turns::new(false, None, Voices::default(), 0, start);
        reply(&mut typed, 1, "Hi.", Ok(Chose::default()));
        assert!(typed.beat.is_none(), "with no ears there's no quiet to hear");
        typed.step(Event::Upkept, &after(start, 2, true));
        assert_eq!(typed.quiet_since(), after(start, 2, true).secs());
    }

    #[test]
    fn the_ears_take_only_its_name_in_a_conversation_it_gave_way_in() {
        let mut turns = Turns::new(true, None, Voices::default(), 0, Instant::now());
        turns.gave_way = true;
        assert!(!turns.strict(), "outside chatty mode it gives way every time");
        turns.chatty = Some(Chatty::new(None));
        assert!(turns.strict());
        turns.gave_way = false;
        assert!(!turns.strict());
    }
}
