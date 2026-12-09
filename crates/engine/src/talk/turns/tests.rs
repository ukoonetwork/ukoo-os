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

/// The log's line for words `spoken` by day, in a voice this like one it knows, dropped for `why`.
fn logged(why: &'static str, voice: Option<f32>, quiet: u64) -> Action {
    Action::Log(Dropped { why, lasted: secs(2), voice, quiet: Some(secs(quiet)) }.line(&after(Instant::now(), 0, true).wall))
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
fn the_window_closes_after_fifteen_quiet_minutes() {
    let start = Instant::now();
    let mut turns = awake(start);
    let due = |quiet, talking| Event::ListenDue { quiet: secs(quiet), talking };
    assert_eq!(turns.step(due(10, false), &after(start, 30, true)), [], "Fren spoke 10 s ago");
    assert_eq!(turns.listen_at(), Some(start + secs(920)));
    assert_eq!(turns.step(due(31, false), &after(start, 51, true)), [], "half a minute of quiet keeps it open");
    assert_eq!(turns.step(due(900, true), &after(start, 920, true)), [], "someone is talking");
    assert_eq!(turns.listen_at(), Some(start + secs(920) + ears::END_OF_SPEECH));
    let closed = turns.step(due(901, false), &after(start, 921, true));
    assert_eq!(closed, [note("Quiet for 15 min: still listening, for its name or a reply to it.")]);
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
    assert_eq!(turns.step(due, &after(start, 60, true)), [Action::KeepGoing { asked: true, fresh: false }]);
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
fn the_pages_switch_turns_chatty_mode_on_and_off_as_saying_so_does() {
    let start = Instant::now();
    let mut turns = Turns::new(true, None, Voices::default(), 0, start);
    let on = turns.step(Event::Chatty { on: true }, &after(start, 5, true));
    assert_eq!(on, [Action::Woke, note(CHATTY_ON), Action::ShowStatus], "asleep, it wakes first");
    assert!(turns.chatty() && turns.awake());
    let due = turns.beat_at().expect("its first line, with nothing said to answer");
    assert!(due > start + secs(5) && due <= start + secs(26), "after a quiet spell of 3 to 20 s");
    let first = turns.step(Event::BeatDue { quiet: secs(30), talking: false }, &When { at: due, ..after(start, 30, true) });
    assert_eq!(first, [Action::KeepGoing { asked: false, fresh: false }]);
    assert_eq!(turns.step(Event::Chatty { on: true }, &after(start, 40, true)), [Action::ShowStatus], "on already");
    assert_eq!(turns.step(Event::Chatty { on: false }, &after(start, 41, true)), [note(CHATTY_OFF), Action::ShowStatus]);
    assert!(!turns.chatty());
    assert_eq!(turns.step(Event::Chatty { on: false }, &after(start, 42, true)), [Action::ShowStatus], "off already");
}

#[test]
fn the_pages_switch_needs_its_voice_and_its_hearing() {
    let start = Instant::now();
    let mut muted = Turns::new(true, None, Voices::default(), 0, start).start_muted(Some(Muted::All));
    assert_eq!(muted.step(Event::Chatty { on: true }, &after(start, 1, true)), [note(CHATTY_MUTED), Action::ShowStatus]);
    assert!(!muted.chatty() && !muted.awake());
    let mut typed = Turns::new(false, None, Voices::default(), 0, start);
    assert_eq!(typed.step(Event::Chatty { on: true }, &after(start, 1, true)), [note(CHATTY_UNHEARD), Action::ShowStatus]);
    assert!(!typed.chatty());
}

#[test]
fn an_unanswered_line_gets_another_subject_then_a_call_then_chatty_mode_ends() {
    let start = Instant::now();
    let line = || Some(Started { text: "How's the garden?".into(), at: 0, called: false, plan: None, woke: false });
    let check = |quiet| Event::AnswerCheck { quiet: secs(quiet) };
    let mut turns = awake(start);
    (turns.chatty, turns.started) = (Some(Chatty::new(None)), line());
    assert_eq!(turns.step(check(9), &after(start, 9, true)), []);
    let again = [note("No answer, so Fren tries something else."), Action::KeepGoing { asked: false, fresh: true }];
    assert_eq!(turns.step(check(10), &after(start, 10, true)), again);
    assert!(turns.awaiting().is_none() && turns.chatty.is_some());
    let said = Event::KeptGoing { asked: false, went: Ok(Going::Said("Want to hear a fun fact about bees?".into())) };
    turns.step(said, &after(start, 12, true));
    assert_eq!(turns.step(check(19), &after(start, 31, true)), [], "the second line waits longer");
    let called = [Action::CallOut("Want to hear a fun fact about bees?".into())];
    assert_eq!(turns.step(check(20), &after(start, 32, true)), called);
    assert!(turns.calling());
    assert_eq!(turns.step(check(19), &after(start, 51, true)), [], "20 s for an answer to the call");
    let ended = turns.step(check(20), &after(start, 52, true));
    assert_eq!(ended, [note("No answer, so chatty mode is off: Fren answers what's said to it until 15 min of quiet.")], "no sleep tone");
    assert!(turns.chatty.is_none() && turns.awaiting().is_none() && !turns.calling());
    assert_eq!(turns.listen_at(), Some(start + secs(82)), "awake, and open to anything said, as after any quiet");

    (turns.chatty, turns.started, turns.tried_again) = (Some(Chatty::new(None)), line(), false);
    let at_night = turns.step(check(10), &after(start, 60, false));
    assert_eq!(at_night.len(), 1, "no second line and no calling out at night: {at_night:?}");
    assert!(turns.chatty.is_none());
}

#[test]
fn an_answer_gives_the_next_unanswered_line_its_second_try_back() {
    let start = Instant::now();
    let mut turns = awake(start);
    turns.chatty = Some(Chatty::new(None));
    turns.tried_again = true;
    turns.take_turn(false, &mut Vec::new());
    assert!(!turns.tried_again);
}

#[test]
fn a_plan_wakes_it_and_it_sleeps_again_when_nobody_answers() {
    let start = Instant::now();
    let mut turns = Turns::new(true, None, Voices::default(), 0, start);
    let ready = || Event::PlanReady { plan: 7, text: "Time to call mum.".into() };
    let said = turns.step(ready(), &after(start, 0, false));
    assert_eq!(said, [note("Plan p7: its time has come."), Action::Woke, Action::Remind("Time to call mum.".into())]);
    assert!(turns.awake() && turns.awaiting().is_some_and(|line| line.plan == Some(7)));
    let check = |quiet| Event::AnswerCheck { quiet: secs(quiet) };
    assert_eq!(turns.step(check(10), &after(start, 10, false)), [Action::CallOut("Time to call mum.".into())], "at any hour");
    assert_eq!(turns.step(check(20), &after(start, 30, false)), [Action::PlanUnanswered(7), Action::Slept("Back to sleep.")]);
    assert!(!turns.awake() && turns.awaiting().is_none());

    // Its line was taken up, and the talk about it went quiet.
    turns.step(ready(), &after(start, 100, true));
    turns.step(Event::Hush { talking: false, halted: false }, &after(start, 105, true));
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
    let hushed = turns.step(Event::Hush { talking: true, halted: false }, &after(start, 3, true));
    assert_eq!(hushed, [Action::Hush, Action::KeepSaid, note("Stopped talking."), note("Chatty mode off: you stopped it.")]);
    assert!(turns.chatty.is_none() && turns.awaiting().is_none() && !turns.calling());

    let mut turns = chatting();
    assert_eq!(turns.step(Event::Hush { talking: false, halted: false }, &after(start, 3, true)), [], "nothing to stop");
    assert!(turns.chatty.is_some() && turns.awaiting().is_none());
    assert!(turns.beat_at().is_some(), "chatty mode goes on after a new quiet spell");

    let mut turns = chatting();
    let stopped = turns.step(Event::Stopped { halted: false }, &after(start, 3, true));
    assert_eq!(stopped, [Action::KeepSaid, note("Stopped: you said \"stop\"."), note("Chatty mode off: you stopped it.")]);
    assert!(turns.chatty.is_none() && turns.awaiting().is_none() && turns.beat.is_none());
    let rover = awake(start).step(Event::Stopped { halted: true }, &after(start, 3, true));
    assert_eq!(rover[1], note("Stopped the rover: you said \"stop\"."));
    let pressed = awake(start).step(Event::Hush { talking: false, halted: true }, &after(start, 3, true));
    assert_eq!(pressed, [note("Stopped the rover: you pressed Stop.")], "the page braked it already");
}

#[test]
fn go_to_sleep_from_the_menu_stops_it_talking_first() {
    let start = Instant::now();
    let mut turns = awake(start);
    assert_eq!(turns.step(Event::Sleep { talking: false }, &after(start, 3, true)), [Action::Slept("Asleep, as asked.")]);
    assert!(!turns.awake());
    assert_eq!(turns.step(Event::Sleep { talking: false }, &after(start, 4, true)), [], "asleep already");

    let mut talking = awake(start);
    talking.chatty = Some(Chatty::new(None));
    let slept = talking.step(Event::Sleep { talking: true }, &after(start, 3, true));
    let stopped = [Action::Hush, Action::KeepSaid, note("Stopped talking."), note("Chatty mode off: you stopped it.")];
    assert_eq!(slept[..4], stopped);
    assert_eq!(slept[4..], [Action::Slept("Asleep, as asked.")]);
    assert!(talking.chatty.is_none() && talking.beat_at().is_none());
}

#[test]
fn muted_it_stops_talking_and_unmuted_it_listens() {
    let start = Instant::now();
    let mut turns = awake(start);
    turns.chatty = Some(Chatty::new(None));
    let muted = turns.step(Event::Mute { halted: false }, &after(start, 3, true));
    assert_eq!(muted, [Action::Hush, Action::KeepSaid, Action::EndMeeting, Action::Mute], "no soft tone: muted, it makes no sound");
    assert!(turns.muted() && !turns.awake() && turns.chatty.is_none());
    assert_eq!(turns.step(Event::Mute { halted: false }, &after(start, 4, true)), [], "muted already");
    assert_eq!(turns.step(Event::Called, &after(start, 5, true)), [], "Talk can't wake it");
    assert!(!turns.awake());

    let typed = turns.step(line("Hi."), &after(start, 6, true));
    assert_eq!(typed.last(), Some(&Action::TakeTurn { started: None, chatty: false, by: None }), "a typed line still gets its reply");
    let replied = turns.step(Event::Replied { said: "Hi.".into(), chose: Ok(Chose::default()) }, &after(start, 8, true));
    assert_eq!(replied, [Action::ShowStatus]);
    assert!(turns.beat.is_none(), "no beat: it can't hear whether anyone answers");
    let company = Chose { chatty: Some(Switch::On), ..Chose::default() };
    let refused = turns.step(Event::Replied { said: "Keep me company.".into(), chose: Ok(company) }, &after(start, 9, true));
    assert_eq!(refused, [note("Muted, so no chatty mode: keeping you company needs its voice."), Action::ShowStatus]);

    assert_eq!(turns.step(Event::Unmute, &after(start, 10, true)), [Action::Unmute, Action::Woke], "as Talk would, no name needed");
    assert!(!turns.muted() && turns.awake());
    assert_eq!(turns.listen_at(), Some(start + secs(40)));
    assert_eq!(turns.step(Event::Unmute, &after(start, 11, true)), []);
    let mut typed = Turns::new(false, None, Voices::default(), 0, start).start_muted(Some(Muted::All));
    assert_eq!(typed.step(Event::Unmute, &after(start, 12, true)), [Action::Unmute], "with no ears there's nothing to wake");
}

#[test]
fn told_to_mute_it_mutes_but_only_the_window_or_the_menu_unmutes_it() {
    let start = Instant::now();
    let mut turns = awake(start);
    let said = turns.step(heard("Fren, mute yourself.", 5), &after(start, 1, true));
    assert_eq!(said[..4], [Action::Brake, Action::GiveWay, note("Heard in 0.20 s"), Action::Echo], "it can't hear a stop after");
    assert_eq!(said[4..], [Action::Hush, Action::KeepSaid, Action::EndMeeting, Action::Mute]);
    assert!(turns.muted());
    assert_eq!(turns.step(line("Unmute."), &after(start, 2, true)), [Action::Echo, note(STILL_MUTED)]);
    assert!(turns.muted(), "typed, it's no way to unmute");
    turns.step(Event::Unmute, &after(start, 3, true));
    assert_eq!(turns.step(line("Unmute."), &after(start, 4, true)), [Action::Echo, note("Fren isn't muted.")]);
    let tv = turns.step(line("Mute the TV."), &after(start, 5, true));
    assert_eq!(tv.last(), Some(&Action::TakeTurn { started: None, chatty: false, by: None }), "the Mind's to answer");
    assert!(Turns::new(true, None, Voices::default(), 0, start).start_muted(Some(Muted::All)).muted(), "as memory kept it");
    let braked = awake(start).step(Event::Mute { halted: true }, &after(start, 6, true));
    assert_eq!(braked[0], note("Stopped the rover: you muted Fren."), "as Stop did in its place");
}

const MIC_OFF: Event = Event::Mic { on: false, halted: false };

#[test]
fn with_only_the_microphone_off_it_hears_nothing_but_still_talks() {
    let start = Instant::now();
    let mut turns = awake(start);
    turns.chatty = Some(Chatty::new(None));
    assert_eq!(turns.step(MIC_OFF, &after(start, 3, true)), [Action::EndMeeting, Action::MicOff], "no Hush: it can still talk");
    assert!(turns.mic_off() && !turns.muted() && !turns.awake() && turns.chatty.is_none());
    assert_eq!(turns.step(MIC_OFF, &after(start, 4, true)), [], "off already");
    assert_eq!(turns.step(Event::Chatty { on: true }, &after(start, 5, true)), [note(CHATTY_MIC_OFF), Action::ShowStatus]);
    assert_eq!(turns.step(line("Unmute."), &after(start, 6, true)), [Action::Echo, note(MIC_IS_OFF)]);

    let typed = turns.step(line("Hi."), &after(start, 7, true));
    assert_eq!(typed.last(), Some(&Action::TakeTurn { started: None, chatty: false, by: None }));
    let replied = turns.step(Event::Replied { said: "Hi.".into(), chose: Ok(Chose::default()) }, &after(start, 9, true));
    assert_eq!(replied, [Action::ShowStatus]);
    assert!(turns.beat.is_none(), "no beat: it can't hear whether anyone answers");

    assert_eq!(turns.step(Event::Called, &after(start, 10, true)), [Action::Unmute, Action::Woke], "Talk turns it on");
    assert!(!turns.mic_off() && turns.awake());
    assert_eq!(turns.step(Event::Mic { on: true, halted: false }, &after(start, 11, true)), [], "on already");
    let mut entered = awake(start);
    entered.step(MIC_OFF, &after(start, 12, true));
    assert_eq!(entered.step(line(""), &after(start, 13, true)), [Action::Unmute, Action::Woke], "an empty line is Talk too");
    let braked = awake(start).step(Event::Mic { on: false, halted: true }, &after(start, 14, true));
    assert_eq!(braked[0], note("Stopped the rover: you turned the microphone off."), "it can't hear a stop after");
}

#[test]
fn with_only_the_microphone_off_a_reading_goes_on() {
    let start = Instant::now();
    let mut turns = reading(start);
    assert_eq!(turns.step(MIC_OFF, &after(start, 10, true)), [Action::EndMeeting, Action::MicOff]);
    assert!(turns.reading_aloud() && !turns.awake());
    assert_eq!(turns.step(Event::ReadDone, &after(start, 300, true)).last(), Some(&Action::Say(aloud::THE_END.to_string())));
}

#[test]
fn muting_with_the_microphone_off_silences_it_and_unmute_brings_back_both() {
    let start = Instant::now();
    let mut turns = awake(start);
    turns.step(MIC_OFF, &after(start, 1, true));
    let muted = turns.step(Event::Mute { halted: false }, &after(start, 2, true));
    assert_eq!(muted, [Action::Hush, Action::KeepSaid, Action::EndMeeting, Action::Mute], "it stops talking now");
    assert!(turns.muted() && !turns.mic_off());
    assert_eq!(turns.step(Event::Mic { on: true, halted: false }, &after(start, 3, true)), [note(STILL_MUTED)], "only Unmute");
    assert_eq!(turns.step(MIC_OFF, &after(start, 4, true)), []);
    assert_eq!(turns.step(Event::Unmute, &after(start, 5, true)), [Action::Unmute, Action::Woke]);
    assert!(!turns.muted() && !turns.mic_off() && turns.awake());

    let mut kept = Turns::new(true, None, Voices::default(), 0, start).start_muted(Some(Muted::kept(Muted::Mic.keep())));
    assert!(kept.mic_off(), "as memory kept it");
    assert_eq!(kept.step(Event::Unmute, &after(start, 6, true)), [Action::Unmute, Action::Woke], "Unmute turns it on too");
    assert_eq!(Muted::kept("on"), Muted::All, "as memory kept Mute before there was a choice");
}

#[test]
fn a_stop_brakes_before_anything_else() {
    let start = Instant::now();
    let typed = awake(start).step(Event::Line { text: "Stop!".into(), meeting: false }, &after(start, 1, true));
    assert_eq!(typed[..2], [Action::Brake, Action::Echo], "then the Mind answers it");
    let asleep = Turns::new(true, None, Voices::default(), 0, start).step(heard("Wait, stop.", 5), &after(start, 1, true));
    assert_eq!(asleep.first(), Some(&Action::Brake), "awake or not");
    let own = awake(start).step(heard_as("Stop.", 5, true), &after(start, 1, true));
    assert!(!own.contains(&Action::Brake), "its own voice");
    let plan = awake(start).step(Event::Line { text: "Stop at the red tent, then wait.".into(), meeting: false }, &after(start, 1, true));
    assert!(!plan.contains(&Action::Brake), "more than a stop is the Mind's to plan");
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

/// Words that ended a second ago, with Fren quiet for `quiet` seconds and no print of the voice.
fn spoken(text: &str, quiet: u64) -> Words {
    Words {
        text: text.to_string(),
        ago: secs(1),
        lasted: secs(2),
        took: Duration::from_millis(200),
        over: false,
        quiet: secs(quiet),
        own_voice: false,
        voice: None,
        doubted: 0,
        trace: false,
        meeting: false,
    }
}

/// Those words, heard.
fn heard(text: &str, quiet: u64) -> Event {
    Event::Heard(spoken(text, quiet))
}

/// The same, in Fren's own voice or not.
fn heard_as(text: &str, quiet: u64, own_voice: bool) -> Event {
    Event::Heard(Words { own_voice, ..spoken(text, quiet) })
}

/// The same, with a print of the voice they were said in.
fn heard_in(text: &str, quiet: u64, voice: &[f32]) -> Event {
    Event::Heard(Words { voice: Some(voice.to_vec()), ..spoken(text, quiet) })
}

#[test]
fn live_words_stay_only_for_a_line_shown_as_said() {
    let start = Instant::now();
    let mut turns = awake(start);
    assert!(keeps_live_words(&turns.step(heard("What's the weather in Lamu?", 40), &after(start, 10, true))), "said takes their place");
    assert!(!keeps_live_words(&turns.step(heard("Uh", 5), &after(start, 12, true))), "a thinking sound, no turn");
    // Past the 30 s in which the voice that called it counts.
    turns.addressed_only = true;
    assert!(!keeps_live_words(&turns.step(heard_as("So that's the plan.", 40, true), &after(start, 40, true))), "its own voice");
    assert!(!keeps_live_words(&turns.step(heard("Did you see the match?", 40), &after(start, 42, true))), "talk in the room");
    assert!(!keeps_live_words(&turns.step(heard("Go to sleep.", 40), &after(start, 44, true))), "it sleeps, saying nothing");
    let asleep = Turns::new(true, None, Voices::default(), 0, start).step(heard("What's the time?", 5), &after(start, 1, true));
    assert!(!keeps_live_words(&asleep), "heard as it fell asleep");
}

#[test]
fn with_the_window_open_whatever_is_said_is_a_turn() {
    let start = Instant::now();
    let mut turns = awake(start);
    let turn = turns.step(heard("What's a good name for a goat?", 40), &after(start, 10, true));
    let its_turn = Action::TakeTurn { started: None, chatty: false, by: None };
    assert_eq!(turn, [Action::GiveWay, note("Heard in 0.20 s"), Action::Echo, its_turn]);
}

#[test]
fn uh_or_hmm_alone_is_no_turn_and_the_next_line_is() {
    let start = Instant::now();
    let mut turns = awake(start);
    // a lone "Uh" got a ramble made of old memories, three times in four minutes.
    let thinking = |quiet| [note("Only a thinking sound: still listening."), logged("only a thinking sound", None, quiet)];
    assert_eq!(turns.step(heard("Uh", 5), &after(start, 10, true)), thinking(5));
    assert_eq!(turns.step(heard("Hmm.", 7), &after(start, 12, true)), thinking(7));
    assert!(taken(&turns.step(heard("What's a good name for a goat?", 9), &after(start, 14, true))));
    assert!(taken(&turns.step(heard("Uh, Fren?", 3), &after(start, 20, true))), "with its name");
}

#[test]
fn after_a_quiet_spell_only_its_name_or_a_reply_is_a_turn() {
    let start = Instant::now();
    let mut turns = awake(start);
    turns.addressed_only = true;
    turns.beat = Some(Beat::after(start, false, None, 0));
    let dropped = turns.step(heard("Did you see the match last night?", 40), &after(start, 40, true));
    assert!(
        matches!(&dropped[..], [Action::Note(text), _] if text.starts_with("Heard someone") && text.contains("dropped")),
        "{dropped:?}"
    );
    assert_eq!(dropped.last(), Some(&logged("not a reply or its name, after a quiet spell", None, 40)));
    assert!(turns.beat.is_none(), "talk in the room isn't a quiet spell to fill");
    let its_turn = Some(Action::TakeTurn { started: None, chatty: false, by: None });
    let named = turns.step(heard("Hey Fren, did you see the match?", 40), &after(start, 45, true));
    assert_eq!(named.last(), its_turn.as_ref());
    assert!(!turns.addressed_only, "a turn opens the window again");
    turns.addressed_only = true;
    let reply = turns.step(heard("Yes, the second one.", 3), &after(start, 50, true));
    assert_eq!(reply.last(), its_turn.as_ref(), "begun as Fren finished: a reply to it");
    turns.addressed_only = true;
    let own = heard_as("So that's the plan.", 40, true);
    let own = turns.step(own, &after(start, 55, true));
    assert_eq!(own, [logged("its own words, heard back", None, 40)], "its own voice, heard back, is nobody's turn");
}

#[test]
fn someone_who_called_it_is_heard_for_thirty_seconds() {
    let start = Instant::now();
    let mut turns = awake(start);
    turns.chatty = Some(Chatty::new(None));
    turns.step(Event::Called, &after(start, 100, true));
    let guest = turns.step(heard("Can you hear me?", 60), &after(start, 120, true));
    assert_eq!(guest.last(), Some(&Action::TakeTurn { started: None, chatty: true, by: None }), "the first voice after its name");
    let later = turns.step(heard("Can you hear me?", 60), &after(start, 140, true));
    assert!(matches!(&later[..], [Action::Note(_), _]), "40 s after the call: {later:?}");
    assert_eq!(later.last(), Some(&logged("not a reply or its name, in chatty mode", None, 60)));
}

#[test]
fn its_name_said_alone_lets_the_next_voice_in() {
    let start = Instant::now();
    let (owner, guest) = (vec![1.0, 0.0, 0.0], vec![0.0, 1.0, 0.0]);
    let mut turns = Turns::new(true, None, Voices::new(Some(owner.clone())), 0, start);
    turns.step(Event::Called, &after(start, 0, true));
    let mut taken = |event: Event, n: u64| matches!(turns.step(event, &after(start, n, true)).last(), Some(Action::TakeTurn { .. }));
    assert!(taken(heard_in("What's a good name for a goat?", 40, &owner), 5), "its owner");
    assert!(!taken(heard_in("Nice to meet you, I'm Sam.", 10, &guest), 20), "a voice it doesn't know");
    assert!(!taken(heard_as("Say hey Fren to talk to me.", 0, true), 22), "its own voice");
    assert!(!taken(heard_in("Nice to meet you, I'm Sam.", 10, &guest), 24), "its own voice saying its name calls nobody");
    assert!(taken(heard("Hey Fren.", 10), 30), "too short to tell whose");
    assert!(taken(heard_in("Nice to meet you, I'm Sam.", 3, &guest), 40), "the first voice after its name");
    assert!(taken(heard_in("How long have you been around?", 3, &guest), 100), "a guest from then on");
}

fn taken(actions: &[Action]) -> bool {
    matches!(actions.last(), Some(Action::TakeTurn { .. }))
}

#[test]
fn words_it_could_not_make_out_need_its_name_and_so_do_short_lines_after_them() {
    let start = Instant::now();
    let owner = vec![1.0, 0.0, 0.0];
    let mut turns = Turns::new(true, None, Voices::new(Some(owner.clone())), 0, start);
    turns.step(Event::Called, &after(start, 0, true));
    assert!(taken(&turns.step(heard_in("Remind me to call Esther in five minutes.", 3, &owner), &after(start, 5, true))));
    // 2 min after Fren's last line, the owner rapped a song's lines in their own voice.
    let lyrics = "I'm on a kunkunchi nakoho tunchi. I got some fine riches I can";
    let rapped = Words { voice: Some(owner.clone()), doubted: 6, ..spoken(lyrics, 133) };
    let dropped = turns.step(Event::Heard(rapped), &after(start, 140, true));
    let unclear = note("Couldn't make out most of that: dropped. Say \"Hey Fren\" to talk to it.");
    assert_eq!(dropped, [unclear, logged("couldn't make out most of it", Some(1.0), 133)]);
    let next = turns.step(heard("I don't know what I would do.", 135), &after(start, 142, true));
    assert!(matches!(&next[..], [Action::Note(text), _] if text.contains("with other voices near")), "too short to tell whose: {next:?}");
    assert_eq!(next.last(), Some(&logged("too short to tell whose, with other voices near", None, 135)));
    assert!(taken(&turns.step(heard_in("You're supposed to ignore that.", 137, &owner), &after(start, 144, true))), "a line it made out");
    let answer = Words { voice: Some(owner.clone()), doubted: 3, ..spoken("For Ukuneto Pasha one.", 4) };
    assert!(taken(&turns.step(Event::Heard(answer), &after(start, 150, true))), "an answer to its line, names and all");
}

#[test]
fn meeting_a_friend_lets_every_voice_in_until_the_conversation_ends() {
    let start = Instant::now();
    let (owner, friend, tv) = (vec![1.0, 0.0, 0.0], vec![0.0, 1.0, 0.0], vec![0.0, 0.0, 1.0]);
    let mut turns = Turns::new(true, None, Voices::new(Some(owner.clone())), 0, start);
    turns.step(Event::Called, &after(start, 0, true));
    turns.step(heard_in("What's a good name for a goat?", 40, &owner), &after(start, 5, true));
    assert!(!taken(&turns.step(heard_in("Hi, I'm Sam.", 20, &friend), &after(start, 20, true))), "a voice it doesn't know");
    assert!(!taken(&turns.step(heard("I'm going to meet my friend tomorrow.", 25), &after(start, 22, true))));
    let met = turns.step(heard("Meet my friend.", 25), &after(start, 25, true));
    let open = "Listening to every voice until this conversation ends: \"only listen to me\" goes back.";
    assert!(met.contains(&note(open)) && taken(&met), "the introduction is a turn too: {met:?}");
    assert!(taken(&turns.step(heard_in("Hi, I'm Sam.", 3, &friend), &after(start, 35, true))), "the friend");
    assert!(taken(&turns.step(heard("Cool.", 30), &after(start, 60, true))), "a line too short to tell whose");
    assert!(taken(&turns.step(heard_in("And now, the news.", 3, &tv), &after(start, 70, true))), "every voice, a TV's too");
    let only_me = turns.step(heard("Only listen to me.", 3), &after(start, 80, true));
    assert!(only_me.contains(&note(BACK_TO_KNOWN)) && taken(&only_me));
    assert!(!taken(&turns.step(heard_in("And now, the news.", 3, &tv), &after(start, 90, true))));
    turns.step(heard("Talk to everyone.", 3), &after(start, 100, true));
    let closed = turns.step(Event::ListenDue { quiet: secs(901), talking: false }, &after(start, 1000, true));
    assert!(closed.contains(&note(BACK_TO_KNOWN)), "{closed:?}");
    assert!(!taken(&turns.step(heard_in("And now, the news.", 3, &tv), &after(start, 1010, true))), "the conversation is over");
}

#[test]
fn answering_only_its_owner_drops_every_other_voice_it_can_tell() {
    let start = Instant::now();
    let (owner, guest) = (vec![1.0, 0.0, 0.0], vec![0.0, 1.0, 0.0]);
    let mut turns = Turns::new(true, None, Voices::new(Some(owner.clone())), 0, start);
    turns.answer_only_me(true);
    turns.step(Event::Called, &after(start, 0, true));
    assert!(taken(&turns.step(heard_in("What's a good name for a goat?", 40, &owner), &after(start, 5, true))), "its owner");
    let dropped = turns.step(heard_in("Hey Fren, what's the time?", 3, &guest), &after(start, 10, true));
    let not_yours =
        [note("Only answering you: dropped a voice that isn't yours."), logged("only answering you: not your voice", Some(0.0), 3)];
    assert_eq!(dropped, not_yours, "its name in another voice");
    assert!(!taken(&turns.step(heard_in("Fren, meet my friend Sam.", 3, &guest), &after(start, 20, true))));
    let met = turns.step(heard_in("Fren, meet my friend Sam.", 3, &owner), &after(start, 30, true));
    assert!(taken(&met) && !met.iter().any(|action| matches!(action, Action::Note(text) if text.starts_with("Listening to every voice"))));
    assert!(!taken(&turns.step(heard_in("Hi, I'm Sam.", 3, &guest), &after(start, 35, true))), "an introduction lets nobody in");
    let short = turns.step(heard("How are you?", 10), &after(start, 40, true));
    let too_short = note("Only answering you: too short to tell it was you, dropped. Say a little more, or type.");
    assert_eq!(short, [too_short, logged("only answering you: too short to tell it was you", None, 10)]);
    turns.answer_only_me(false);
    assert!(taken(&turns.step(heard_in("Hey Fren, what's the time?", 3, &guest), &after(start, 50, true))), "switched off");
    let mut unknown = Turns::new(true, None, Voices::default(), 0, start);
    unknown.answer_only_me(true);
    unknown.step(Event::Called, &after(start, 0, true));
    assert!(taken(&unknown.step(heard_in("What's the time?", 40, &guest), &after(start, 5, true))), "before it knows its owner's voice");
}

#[test]
fn a_new_voice_that_answers_it_is_asked_in_once_a_conversation() {
    let start = Instant::now();
    let (owner, guest) = (vec![1.0, 0.0, 0.0], vec![0.0, 1.0, 0.0]);
    let mut turns = Turns::new(true, None, Voices::new(Some(owner.clone())), 0, start);
    turns.step(Event::Called, &after(start, 0, true));
    turns.step(heard_in("What's a good name for a goat?", 40, &owner), &after(start, 5, true));
    let asks = |actions: &[Action]| actions.iter().any(|action| matches!(action, Action::Say(_)));
    assert!(!asks(&turns.step(heard_in("Nice to meet you.", 25, &guest), &after(start, 20, true))), "begun long after its line");
    let answered = turns.step(heard_in("Nice to meet you.", 5, &guest), &after(start, 30, true));
    assert!(asks(&answered) && !taken(&answered), "an answer to its line: {answered:?}");
    assert!(!asks(&turns.step(heard_in("So, how are you?", 5, &guest), &after(start, 40, true))), "once a conversation");
    turns.step(Event::ListenDue { quiet: secs(901), talking: false }, &after(start, 1000, true));
    assert!(asks(&turns.step(heard_in("Hello?", 5, &guest), &after(start, 1010, true))), "the next conversation");
}

#[test]
fn with_other_voices_near_a_quick_short_line_needs_its_name() {
    let start = Instant::now();
    let (owner, talk) = (vec![1.0, 0.0, 0.0], vec![0.0, 1.0, 0.0]);
    let mut turns = Turns::new(true, None, Voices::new(Some(owner.clone())), 0, start);
    turns.step(Event::Called, &after(start, 0, true));
    turns.step(heard_in("What's a good name for a goat?", 40, &owner), &after(start, 5, true));
    turns.step(heard_in("Secondary sources are where we start.", 30, &talk), &after(start, 20, true));
    // 16 Nov: a talk playing on got its short lines answered this way, each begun soon after Fren's line.
    assert!(!taken(&turns.step(heard("So I added four buckets.", 4), &after(start, 30, true))));
    assert!(taken(&turns.step(heard("Hey Fren, yeah.", 4), &after(start, 40, true))));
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
    assert_eq!(turn, [Action::Echo, Action::TakeTurn { started: Some(waiting()), chatty: true, by: None }]);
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

const PAGE: &str = "https://example.com/batteries";

/// Reading "Batteries" aloud since `start`, after a typed "read" with its link.
fn reading(start: Instant) -> Turns {
    let mut turns = awake(start);
    let asked = turns.step(line(&format!("read {PAGE}")), &after(start, 1, true));
    assert_eq!(asked, [Action::Echo, Action::Fetch(Source::Link(PAGE.to_string()))]);
    let fetched = turns.step(Event::Fetched(Ok(Opened { title: "Batteries".to_string(), book: None })), &after(start, 2, true));
    assert_eq!(fetched, [note("Reading \"Batteries\" aloud: talk to stop it, \"carry on\" to go on."), Action::ReadOn]);
    assert!(turns.reading_aloud());
    turns
}

/// Words heard over the reading, as a turn for the Mind, with the reply it gets.
fn asked_over(turns: &mut Turns, start: Instant, n: u64, said: &str) {
    let its_turn = Action::TakeTurn { started: None, chatty: false, by: None };
    let asked = turns.step(heard(said, 0), &after(start, n, true));
    assert_eq!(asked, [Action::PauseReading, note("Heard in 0.20 s"), Action::Echo, its_turn]);
    assert!(!turns.reading_aloud());
    let replied = turns.step(Event::Replied { said: said.into(), chose: Ok(Chose::default()) }, &after(start, n + 2, true));
    assert_eq!(replied, [Action::ShowStatus]);
}

#[test]
fn talking_over_a_reading_pauses_it_and_carry_on_goes_back() {
    let start = Instant::now();
    let mut turns = reading(start);
    asked_over(&mut turns, start, 30, "Wait, what does ossified mean?");
    let back = turns.step(heard("Okay, carry on.", 3), &after(start, 34, true));
    assert_eq!(back, [Action::GiveWay, note("Heard in 0.20 s"), Action::Echo, Action::ReadOn]);
    assert!(turns.reading_aloud() && turns.beat.is_none(), "reading again, with no beat to come");
}

#[test]
fn read_or_teach_on_the_page_a_reading_stopped_at_goes_on_from_the_stop() {
    let start = Instant::now();
    let at = leaf(14, Some(2), Mode::Teach);
    let mut turns = in_a_book(start, at, 3, false);
    let asked = turns.step(heard("What's a token?", 0), &after(start, 10, true));
    assert!(asked.contains(&Action::PauseReading), "{asked:?}");
    turns.step(Event::Replied { said: "A piece of a word.".into(), chose: Ok(Chose::default()) }, &after(start, 12, true));
    // The page's play button sends the page and the mode, with no part: the lesson goes on, it isn't explained again.
    let again = turns.step(Event::Read(Source::Book(Leaf { part: None, ..at })), &after(start, 20, true));
    assert_eq!(again, [Action::ReadOn]);
    assert!(turns.reading_aloud());
    turns.step(heard("What's a vocabulary?", 0), &after(start, 30, true));
    let read = Leaf { part: None, mode: Mode::Read, ..at };
    let switched = turns.step(Event::Read(Source::Book(read)), &after(start, 40, true));
    assert_eq!(switched, [Action::Fetch(Source::Book(read))], "another mode is a new reading");
}

#[test]
fn talk_that_asks_nothing_during_a_reading_gets_no_reply_and_the_reading_goes_on() {
    let start = Instant::now();
    let mut turns = reading(start);
    // said to someone in the room during a lesson, and answered "I'm here, and I'm listening."
    let aside = turns.step(heard("They are your drivers.", 0), &after(start, 30, true));
    let room = note("Not asked of Fren during the reading, so no reply: \"They are your drivers.\"");
    assert_eq!(aside, [Action::PauseReading, room, logged("during the reading, not asked of Fren", None, 0)]);
    assert!(!turns.reading_aloud());
    let more = turns.step(heard("So by dragging it it's not breaking.", 0), &after(start, 33, true));
    assert!(!more.iter().any(|action| matches!(action, Action::TakeTurn { .. })), "more of the same, no reply: {more:?}");
    assert_eq!(turns.step(Event::BeatDue { quiet: secs(8), talking: false }, &after(start, 35, true)), [], "the quiet counts from its end");
    assert_eq!(turns.step(Event::BeatDue { quiet: secs(9), talking: false }, &after(start, 39, true)), [Action::ReadOn]);
    assert!(turns.reading_aloud(), "going on by itself, without asking");
}

#[test]
fn during_a_reading_a_question_its_name_or_a_wait_still_gets_its_turn() {
    let asks = ["Hmm, what is an embedding", "I have a question.", "Define latency."];
    for said in ["Do you not plug this?", "Fren, that's interesting.", "Wait.", "Note: ask about tokens."].into_iter().chain(asks) {
        let start = Instant::now();
        let mut turns = reading(start);
        let asked = turns.step(heard(said, 0), &after(start, 30, true));
        assert!(asked.iter().any(|action| matches!(action, Action::TakeTurn { .. })), "{said}: {asked:?}");
    }
}

#[test]
fn once_the_talk_goes_quiet_it_offers_once_to_go_back() {
    let start = Instant::now();
    let mut turns = reading(start);
    asked_over(&mut turns, start, 30, "Who is Ann Wanjiru?");
    let offer = "Back to \"Batteries\"?".to_string();
    assert_eq!(turns.step(Event::BeatDue { quiet: secs(6), talking: false }, &after(start, 38, true)), [Action::Say(offer.clone())]);
    assert_eq!(turns.awaiting().map(|line| line.text.as_str()), Some(offer.as_str()));
    let declined = turns.step(line("Not yet, tell me more about her."), &after(start, 40, true));
    let offered = Started { text: offer, at: after(start, 38, true).secs(), called: false, plan: None, woke: false };
    assert_eq!(
        declined,
        [Action::Echo, Action::TakeTurn { started: Some(offered), chatty: false, by: None }],
        "the Mind sees what it answers"
    );
    turns.step(Event::Replied { said: "Not yet.".into(), chose: Ok(Chose::default()) }, &after(start, 42, true));
    let beat = turns.step(Event::BeatDue { quiet: secs(6), talking: false }, &after(start, 50, true));
    assert_eq!(beat, [Action::TakeBeat { asked: false }], "once a stop: the beat is the Mind's again");
    assert_eq!(
        turns.step(line("Sure."), &after(start, 60, true)).last(),
        Some(&Action::TakeTurn { started: None, chatty: false, by: None })
    );
    assert_eq!(turns.step(line("Back to the article."), &after(start, 70, true)), [Action::Echo, Action::ReadOn]);
}

#[test]
fn an_unanswered_offer_to_go_back_is_not_asked_again() {
    let start = Instant::now();
    let mut turns = reading(start);
    asked_over(&mut turns, start, 30, "Who is Ann Wanjiru?");
    turns.chatty = Some(Chatty::new(None));
    let offer = "Back to \"Batteries\"?".to_string();
    assert_eq!(turns.step(Event::BeatDue { quiet: secs(6), talking: false }, &after(start, 38, true)), [Action::Say(offer)]);
    let check = |quiet| Event::AnswerCheck { quiet: secs(quiet) };
    assert_eq!(turns.step(check(10), &after(start, 48, true)), [], "no other subject and no call: going back is theirs");
    assert!(turns.awaiting().is_none());
    assert_eq!(turns.step(check(40), &after(start, 78, true)), []);
    assert_eq!(turns.step(line("Yes."), &after(start, 90, true)), [Action::Echo, Action::ReadOn], "a later yes still goes back");
}

#[test]
fn a_yes_to_the_offer_goes_back() {
    let start = Instant::now();
    let mut turns = reading(start);
    asked_over(&mut turns, start, 30, "What's a gigafactory?");
    turns.step(Event::BeatDue { quiet: secs(6), talking: false }, &after(start, 38, true));
    assert_eq!(turns.step(line("Yeah."), &after(start, 40, true)), [Action::Echo, Action::ReadOn]);
    assert!(turns.reading_aloud() && turns.awaiting().is_none());
}

#[test]
fn a_stop_the_page_a_plan_or_a_typed_line_pauses_a_reading() {
    let start = Instant::now();
    let mut turns = reading(start);
    assert_eq!(
        turns.step(Event::Stopped { halted: false }, &after(start, 10, true)),
        [Action::PauseReading, note("Stopped: you said \"stop\".")]
    );
    turns.step(line("carry on"), &after(start, 12, true));
    assert_eq!(
        turns.step(Event::Hush { talking: true, halted: false }, &after(start, 14, true)),
        [Action::PauseReading, note("Paused the reading: \"carry on\" goes on.")]
    );
    turns.step(line("go on"), &after(start, 16, true));
    let typed = turns.step(line("What year was that?"), &after(start, 20, true));
    assert_eq!(typed, [Action::Echo, Action::PauseReading, Action::TakeTurn { started: None, chatty: false, by: None }]);
    assert_eq!(turns.step(line("Where were we?"), &after(start, 30, true)), [Action::Echo, Action::ReadOn]);
    let plan = turns.step(Event::PlanReady { plan: 4, text: "Time for the call.".into() }, &after(start, 40, true));
    assert_eq!(plan[0], Action::PauseReading, "{plan:?}");
    assert_eq!(turns.step(line("continue"), &after(start, 50, true)), [Action::Echo, Action::ReadOn]);
    assert!(turns.awaiting().is_some(), "the plan's line still waits for its answer");
    assert_eq!(turns.step(line("/quit"), &after(start, 60, true)), [Action::Echo, Action::PauseReading, Action::Quit], "its place is kept");
}

#[test]
fn muted_a_reading_waits_for_its_voice() {
    let start = Instant::now();
    let mut turns = reading(start);
    assert_eq!(
        turns.step(Event::Mute { halted: false }, &after(start, 10, true)),
        [Action::PauseReading, Action::EndMeeting, Action::Mute]
    );
    assert!(!turns.reading_aloud());
    assert_eq!(turns.step(line("Carry on."), &after(start, 12, true)), [Action::Echo, Action::Say(aloud::NO_VOICE.to_string())]);
    turns.step(Event::Unmute, &after(start, 14, true));
    assert_eq!(turns.step(line("Carry on."), &after(start, 16, true)), [Action::Echo, Action::ReadOn]);
}

#[test]
fn a_reading_ends_at_its_end_or_when_told_to_stop() {
    let start = Instant::now();
    let mut turns = reading(start);
    assert_eq!(
        turns.step(Event::ReadDone, &after(start, 300, true)),
        [Action::EndReading, note("Finished reading \"Batteries\"."), Action::Say(aloud::THE_END.to_string())]
    );
    assert_eq!(
        turns.step(line("go on"), &after(start, 310, true)).last(),
        Some(&Action::TakeTurn { started: None, chatty: false, by: None })
    );
    let mut turns = reading(start);
    // "Stop" in it brakes a body first, as it always does.
    let stopped = turns.step(heard("Okay, stop reading.", 0), &after(start, 20, true));
    assert_eq!(
        stopped,
        [
            Action::Brake,
            Action::PauseReading,
            note("Heard in 0.20 s"),
            Action::Echo,
            Action::EndReading,
            note("Stopped reading \"Batteries\" for good.")
        ]
    );
    assert!(turns.aloud.is_none());
}

#[test]
fn what_cant_be_read_is_said_or_goes_to_the_mind() {
    let start = Instant::now();
    let mut turns = awake(start);
    assert_eq!(turns.step(line("Read me that."), &after(start, 1, true)), [Action::Echo, Action::Fetch(Source::Told)]);
    let nothing = turns.step(Event::Fetched(Err(Unread::Nothing)), &after(start, 2, true));
    assert_eq!(nothing, [Action::TakeTurn { started: None, chatty: false, by: None }], "no story was told: the Mind answers");
    turns.step(line(&format!("read {PAGE}")), &after(start, 3, true));
    let failed = turns.step(Event::Fetched(Err(Unread::Failed(aloud::COULDNT_OPEN))), &after(start, 4, true));
    assert_eq!(failed, [Action::Say(aloud::COULDNT_OPEN.to_string())]);
    assert!(turns.aloud.is_none());
}

#[test]
fn a_hello_offers_a_reading_kept_from_another_day() {
    let start = Instant::now();
    let mut turns = awake(start);
    let hello = Chose { offered: Some("Batteries".into()), ..Chose::default() };
    turns.step(line("Hi Fren."), &after(start, 1, true));
    turns.step(Event::Replied { said: "Hi Fren.".into(), chose: Ok(hello) }, &after(start, 3, true));
    assert_eq!(turns.step(line("Sure, go on."), &after(start, 5, true)), [Action::Echo, Action::Fetch(Source::Saved)]);
    let mut turns = awake(start);
    let hello = Chose { offered: Some("Batteries".into()), ..Chose::default() };
    turns.step(Event::Replied { said: "Hi Fren.".into(), chose: Ok(hello) }, &after(start, 3, true));
    assert_eq!(
        turns.step(line("Not now."), &after(start, 5, true)).last(),
        Some(&Action::TakeTurn { started: None, chatty: false, by: None })
    );
    assert!(turns.aloud.is_none(), "declined, it's left in memory");
    assert_eq!(turns.step(line("Yes."), &after(start, 9, true)).last(), Some(&Action::TakeTurn { started: None, chatty: false, by: None }));
    assert_eq!(turns.step(line("Carry on reading."), &after(start, 20, true)), [Action::Echo, Action::Fetch(Source::Saved)]);
}

#[test]
fn sleep_and_a_new_conversation_end_being_talked_over() {
    let start = Instant::now();
    let mut turns = awake(start);
    (turns.talked_over, turns.gave_way) = (true, true);
    turns.step(Event::Line { text: "/new".into(), meeting: false }, &after(start, 1, true));
    assert!(!turns.talked_over && !turns.gave_way, "a new conversation");
    (turns.talked_over, turns.gave_way) = (true, true);
    turns.step(heard("Go to sleep.", 5), &after(start, 2, true));
    assert!(!turns.awake() && !turns.talked_over && !turns.gave_way, "asleep");
}

#[test]
fn the_log_says_why_words_were_dropped_and_never_the_words() {
    let start = Instant::now();
    let said = "The blue kettle sits by the window.";
    let (owner, guest) = (vec![1.0, 0.0, 0.0], vec![0.0, 1.0, 0.0]);
    let mut turns = Turns::new(true, None, Voices::new(Some(owner.clone())), 0, start);
    turns.step(Event::Called, &after(start, 0, true));
    turns.chatty = Some(Chatty::new(None));
    let mut logs = Vec::new();
    let mut log = |actions: Vec<Action>| logs.extend(actions.into_iter().filter(|action| matches!(action, Action::Log(_))));
    log(turns.step(heard_in(said, 60, &owner), &after(start, 100, true)));
    log(turns.step(heard_in(said, 60, &guest), &after(start, 110, true)));
    log(turns.step(heard_as(said, 60, true), &after(start, 120, true)));
    turns.answer_only_me(true);
    log(turns.step(heard_in(said, 3, &guest), &after(start, 130, true)));
    log(Turns::new(true, None, Voices::default(), 0, start).step(heard(said, 5), &after(start, 1, true)));
    let lines = [
        "dropped: 12:00:00 · not a reply or its name, in chatty mode · 2.0 s · voice 1.00 · Fren quiet 60 s",
        "dropped: 12:00:00 · a voice it doesn't know · 2.0 s · voice 0.00 · Fren quiet 60 s",
        "dropped: 12:00:00 · its own words, heard back · 2.0 s · Fren quiet 60 s",
        "dropped: 12:00:00 · only answering you: not your voice · 2.0 s · voice 0.00 · Fren quiet 3 s",
        "dropped: 12:00:00 · asleep · 2.0 s · Fren quiet 5 s",
    ];
    assert_eq!(logs, lines.map(|line| Action::Log(line.to_string())));
}

#[test]
fn words_on_their_way_as_it_falls_asleep_are_no_turn() {
    let start = Instant::now();
    let asleep = Turns::new(true, None, Voices::default(), 0, start).step(heard("What's the time?", 5), &after(start, 1, true));
    assert_eq!(asleep, [note("Asleep, so not a turn: \"What's the time?\""), logged("asleep", None, 5)]);
}

#[test]
fn mind_lists_the_minds_and_a_name_switches_them() {
    let start = Instant::now();
    let mut turns = awake(start);
    assert_eq!(turns.step(line("/mind"), &after(start, 1, true)), [Action::Echo, Action::ListMinds]);
    let switched = turns.step(line("/mind  qwen3:8b"), &after(start, 2, true));
    assert_eq!(switched, [Action::Echo, Action::SwitchMind("qwen3:8b".into())]);
    assert_eq!(turns.quiet_since(), 0, "a command isn't talk");
    let picked = turns.step(Event::PickedMind("qwen3:14b".into()), &after(start, 3, true));
    assert_eq!(picked, [Action::SwitchMind("qwen3:14b".into())], "picked on the page, it isn't echoed");
    assert_eq!(turns.step(line("/mindful"), &after(start, 4, true)).len(), 2, "not a command: the Mind weighs it");
    let mut turns = reading(start);
    let switched = turns.step(line("/mind qwen3:8b"), &after(start, 5, true));
    assert_eq!(switched, [Action::Echo, Action::PauseReading, Action::SwitchMind("qwen3:8b".into())], "the voice would stall");
}

#[test]
fn each_line_is_answered_as_whoever_said_it_once_someone_else_is_here() {
    let start = Instant::now();
    let (owner, guest) = (vec![1.0, 0.0, 0.0], vec![0.0, 1.0, 0.0]);
    let mut turns = Turns::new(true, None, Voices::new(Some(owner.clone())), 0, start);
    turns.step(Event::Called, &after(start, 0, true));
    let by = |actions: Vec<Action>| match actions.last() {
        Some(Action::TakeTurn { by, .. }) => by.clone(),
        other => panic!("no turn: {other:?}"),
    };
    assert_eq!(by(turns.step(heard_in("How's it going?", 3, &owner), &after(start, 5, true))), None, "the owner alone");
    // introduced, then told her name, Fren took everyone after for her.
    let met = turns.step(heard_in("Friend meets Imani. She's my colleague.", 3, &owner), &after(start, 10, true));
    assert_eq!(by(met), Some(Who::Owner));
    assert_eq!(by(turns.step(heard_in("Hello Fren.", 3, &guest), &after(start, 20, true))), Some(Who::Named("Imani".into())));
    assert_eq!(by(turns.step(heard_in("It's Amara.", 3, &owner), &after(start, 30, true))), Some(Who::Owner));
    assert_eq!(by(turns.step(line("Who's here?"), &after(start, 40, true))), Some(Who::Unsure), "typed: no voice to tell by");
}

const BOOK: i64 = 3;

fn leaf(page: usize, part: Option<usize>, mode: Mode) -> Leaf {
    Leaf { book: BOOK, page, part, mode, how: How::Plain }
}

/// Reading or teaching a Library document asked for on the page, at `leaf`, with `parts` parts on a page of 48, and the
/// Auto pages switch on or off.
fn in_a_book(start: Instant, at: Leaf, parts: usize, turns_pages: bool) -> Turns {
    let mut turns = awake(start);
    assert_eq!(turns.step(Event::Read(Source::Book(at)), &after(start, 1, true)), [Action::Fetch(Source::Book(at))]);
    let opened =
        Opened { title: format!("Lecture 4, page {}", at.page), book: Some(aloud::BookAt { leaf: at, pages: 48, parts, turns_pages }) };
    let fetched = turns.step(Event::Fetched(Ok(opened)), &after(start, 2, true));
    assert_eq!(fetched.last(), Some(&Action::ReadOn));
    turns
}

#[test]
fn a_reading_started_while_asleep_wakes_it_to_hear_them_talk_over_it() {
    let start = Instant::now();
    let mut turns = Turns::new(true, None, Voices::default(), 0, start);
    let at = leaf(12, None, Mode::Read);
    assert_eq!(turns.step(Event::Read(Source::Book(at)), &after(start, 1, true)), [Action::Fetch(Source::Book(at))]);
    let opened =
        Opened { title: "Lecture 4, page 12".into(), book: Some(aloud::BookAt { leaf: at, pages: 48, parts: 4, turns_pages: false }) };
    let fetched = turns.step(Event::Fetched(Ok(opened)), &after(start, 2, true));
    assert_eq!(fetched[1..], [Action::Woke, Action::ReadOn], "{fetched:?}");
    assert!(turns.awake());
}

#[test]
fn reading_a_document_with_auto_pages_goes_straight_on_to_its_next_page() {
    let start = Instant::now();
    let mut turns = in_a_book(start, leaf(12, None, Mode::Read), 4, true);
    assert_eq!(turns.step(Event::ReadDone, &after(start, 40, true)), [Action::Fetch(Source::Book(leaf(13, None, Mode::Read)))]);
}

#[test]
fn reading_a_document_without_auto_pages_asks_at_the_pages_end() {
    let start = Instant::now();
    let mut turns = in_a_book(start, leaf(12, None, Mode::Read), 4, false);
    let asked = turns.step(Event::ReadDone, &after(start, 40, true));
    assert_eq!(asked, [Action::Say("That's page 12. Shall I go on to page 13?".into())]);
    let yes = turns.step(line("Yes"), &after(start, 44, true));
    assert_eq!(yes, [Action::Echo, Action::Fetch(Source::Book(leaf(13, None, Mode::Read)))]);
}

#[test]
fn the_last_page_read_ends_the_document() {
    let start = Instant::now();
    let mut turns = in_a_book(start, leaf(48, None, Mode::Read), 4, true);
    let done = turns.step(Event::ReadDone, &after(start, 40, true));
    assert_eq!(done[0], Action::EndReading);
    assert!(!turns.reading_aloud());
}

#[test]
fn a_lesson_goes_part_by_part_and_asks_at_the_pages_end() {
    let start = Instant::now();
    let mut turns = in_a_book(start, leaf(14, Some(2), Mode::Teach), 3, false);
    assert_eq!(turns.step(Event::ReadDone, &after(start, 20, true)), [Action::Fetch(Source::Book(leaf(14, Some(3), Mode::Teach)))]);
    let opened = Opened {
        title: "Lecture 4, page 14".into(),
        book: Some(aloud::BookAt { leaf: leaf(14, Some(3), Mode::Teach), pages: 48, parts: 3, turns_pages: false }),
    };
    turns.step(Event::Fetched(Ok(opened)), &after(start, 21, true));
    let asked = turns.step(Event::ReadDone, &after(start, 40, true));
    assert_eq!(asked, [Action::Say("That's page 14. Shall I go on to page 15?".into())]);
    let yes = turns.step(line("Yes please"), &after(start, 44, true));
    assert_eq!(yes, [Action::Echo, Action::Fetch(Source::Book(leaf(15, Some(1), Mode::Teach)))]);
}

/// A lesson on page 14's last part with the Library's switch on, `n` seconds after `start`, having said nothing since.
fn lesson_turning_pages(start: Instant, n: u64) -> Vec<Action> {
    let at = leaf(14, Some(3), Mode::Teach);
    let mut turns = awake(start);
    turns.step(Event::Read(Source::Book(at)), &after(start, 1, true));
    let opened =
        Opened { title: "Lecture 4, page 14".into(), book: Some(aloud::BookAt { leaf: at, pages: 48, parts: 3, turns_pages: true }) };
    turns.step(Event::Fetched(Ok(opened)), &after(start, 2, true));
    turns.step(Event::ReadDone, &after(start, n, false))
}

#[test]
fn a_lesson_that_turns_pages_goes_on_without_asking() {
    let start = Instant::now();
    assert_eq!(lesson_turning_pages(start, 40), [Action::Fetch(Source::Book(leaf(15, Some(1), Mode::Teach)))]);
}

#[test]
fn a_lesson_that_turns_pages_still_asks_whether_anyone_is_listening_after_half_an_hour() {
    let start = Instant::now();
    assert_eq!(lesson_turning_pages(start, HALF_HOUR + 1), [Action::Say(still::ASK.to_string())]);
}

/// A lesson at the end of page 25 of 48, asking whether to go on to page 26.
fn at_a_pages_end(start: Instant) -> Turns {
    let mut turns = in_a_book(start, leaf(25, Some(6), Mode::Teach), 6, false);
    let asked = turns.step(Event::ReadDone, &after(start, 40, true));
    assert_eq!(asked, [Action::Say("That's page 25. Shall I go on to page 26?".into())]);
    turns
}

#[test]
fn at_a_pages_end_talk_that_answers_neither_way_gets_no_reply_and_the_question_waits() {
    let start = Instant::now();
    let mut turns = at_a_pages_end(start);
    // "So" got "I'm not sure what you mean by 'so'", and the "Sure." after it was no answer any more.
    let so = turns.step(heard("So", 0), &after(start, 44, true));
    let no_answer = logged("a few words at a page's end, no answer to going on", None, 0);
    assert_eq!(so, [Action::GiveWay, note("No answer to going on, so no reply: \"So\""), no_answer]);
    let sure = turns.step(heard("Sure.", 2), &after(start, 47, true));
    assert!(sure.ends_with(&[Action::Echo, Action::Fetch(Source::Book(leaf(26, Some(1), Mode::Teach)))]), "{sure:?}");
}

#[test]
fn at_a_pages_end_a_yes_with_more_after_it_goes_on() {
    let start = Instant::now();
    let mut turns = at_a_pages_end(start);
    let yes = turns.step(heard("Yep, I see him.", 0), &after(start, 44, true));
    assert!(yes.ends_with(&[Action::Echo, Action::Fetch(Source::Book(leaf(26, Some(1), Mode::Teach)))]), "{yes:?}");
}

#[test]
fn at_a_pages_end_a_no_or_a_question_still_gets_its_turn() {
    for said in ["No, not yet.", "What's a stream processor?", "Yes, but first tell me what that word means."] {
        let start = Instant::now();
        let mut turns = at_a_pages_end(start);
        let asked = turns.step(heard(said, 0), &after(start, 44, true));
        assert!(asked.iter().any(|action| matches!(action, Action::TakeTurn { .. })), "{said}: {asked:?}");
    }
}

#[test]
fn partway_through_a_page_a_yes_said_in_a_lesson_gets_no_reply() {
    // said after part 3 of page 25's 6, and answered "I remember that…".
    let yep = "Yep, I see him.";
    let aside = |quiet| {
        let room = note("Not asked of Fren during the reading, so no reply: \"Yep, I see him.\"");
        [Action::PauseReading, room, logged("during the reading, not asked of Fren", None, quiet)]
    };
    let start = Instant::now();
    let mut turns = in_a_book(start, leaf(25, Some(3), Mode::Teach), 6, false);
    assert_eq!(turns.step(heard(yep, 0), &after(start, 20, true)), aside(0), "while it's said");
    let mut turns = in_a_book(start, leaf(25, Some(3), Mode::Teach), 6, false);
    let over = Event::Heard(Words { over: true, ..spoken(yep, 0) });
    assert_eq!(turns.step(over, &after(start, 20, true)), aside(0), "said over it");
    let mut turns = in_a_book(start, leaf(25, Some(3), Mode::Teach), 6, false);
    assert_eq!(turns.step(Event::ReadDone, &after(start, 20, true)), [Action::Fetch(Source::Book(leaf(25, Some(4), Mode::Teach)))]);
    assert_eq!(turns.step(heard(yep, 1), &after(start, 21, true)), aside(1), "while the next part is fetched");
}

#[test]
fn page_moves_said_over_a_reading_go_where_they_ask() {
    let start = Instant::now();
    let mut turns = in_a_book(start, leaf(12, None, Mode::Read), 4, true);
    let next = turns.step(line("Next page."), &after(start, 10, true));
    assert_eq!(next, [Action::Echo, Action::PauseReading, Action::Fetch(Source::Book(leaf(13, None, Mode::Read)))]);
    let to = turns.step(line("Go to page 30"), &after(start, 12, true));
    assert_eq!(to, [Action::Echo, Action::Fetch(Source::Book(leaf(30, None, Mode::Read)))]);
    let past = turns.step(line("go to page 90"), &after(start, 14, true));
    assert_eq!(past, [Action::Echo, Action::Say("It has 48 pages.".into())]);
    // Taught from where the reading is: the part it stopped in is the engine's to find.
    let teach = turns.step(line("Teach me this page."), &after(start, 16, true));
    assert_eq!(teach, [Action::Echo, Action::Fetch(Source::Here(leaf(12, None, Mode::Teach)))]);
}

#[test]
fn in_a_lesson_simpler_explains_the_same_part_again() {
    let start = Instant::now();
    let mut turns = in_a_book(start, leaf(14, Some(2), Mode::Teach), 3, false);
    let simpler = turns.step(line("Say it simpler"), &after(start, 10, true));
    let again = Leaf { how: How::Simpler, ..leaf(14, Some(2), Mode::Teach) };
    assert_eq!(simpler, [Action::Echo, Action::PauseReading, Action::Fetch(Source::Here(again))]);
}

#[test]
fn a_page_that_cant_be_read_leaves_the_reading_waiting_there() {
    let start = Instant::now();
    let mut turns = in_a_book(start, leaf(12, None, Mode::Read), 4, true);
    assert_eq!(turns.step(Event::ReadDone, &after(start, 30, true)), [Action::Fetch(Source::Book(leaf(13, None, Mode::Read)))]);
    let unread = turns.step(Event::Fetched(Err(Unread::Failed("Not read yet."))), &after(start, 31, true));
    assert_eq!(unread, [Action::Say("Not read yet.".into())]);
    assert!(!turns.reading_aloud(), "the reading just finished isn't fed again, to fetch the page again, until someone talks");
    let on = turns.step(line("carry on"), &after(start, 40, true));
    assert_eq!(on, [Action::Echo, Action::ReadOn], "going on tries again");
}

#[test]
fn a_page_with_nothing_taught_on_it_goes_straight_on_in_a_lesson() {
    let start = Instant::now();
    let mut turns = in_a_book(start, leaf(14, Some(1), Mode::Teach), 0, false);
    assert_eq!(turns.step(Event::ReadDone, &after(start, 20, true)), [Action::Fetch(Source::Book(leaf(15, Some(1), Mode::Teach)))]);
}

/// The next page in hand, `n` seconds after `start`, as reading on with Auto pages fetches it.
fn on_to(turns: &mut Turns, start: Instant, n: u64, at: Leaf) {
    let opened = Opened {
        title: format!("Lecture 4, page {}", at.page),
        book: Some(aloud::BookAt { leaf: at, pages: 48, parts: 4, turns_pages: true }),
    };
    assert_eq!(turns.step(Event::Fetched(Ok(opened)), &after(start, n, false)).last(), Some(&Action::ReadOn));
}

/// Reading page 12 since it was asked for at 1 s, with nothing from anyone until its end at `n`.
fn read_to_the_end_of_page_12(start: Instant, n: u64) -> (Turns, Vec<Action>) {
    let mut turns = in_a_book(start, leaf(12, None, Mode::Read), 4, true);
    let done = turns.step(Event::ReadDone, &after(start, n, false));
    (turns, done)
}

const HALF_HOUR: u64 = still::ASK_AFTER.as_secs();

#[test]
fn half_an_hour_with_nothing_from_anyone_asks_before_the_next_page() {
    let start = Instant::now();
    let (mut turns, done) = read_to_the_end_of_page_12(start, HALF_HOUR);
    assert_eq!(done, [Action::Fetch(Source::Book(leaf(13, None, Mode::Read)))], "a second short");
    on_to(&mut turns, start, HALF_HOUR + 1, leaf(13, None, Mode::Read));
    let asked = turns.step(Event::ReadDone, &after(start, HALF_HOUR + 120, false));
    assert_eq!(asked, [Action::Say(still::ASK.to_string())], "pages it turned itself aren't anyone there");
    assert!(!turns.reading_aloud() && turns.awaiting().is_some_and(|line| line.text == still::ASK));
}

#[test]
fn saying_youre_there_goes_on_and_the_wait_starts_again() {
    for answer in ["Yeah, I'm here.", "Yes.", "Still listening!", "Carry on."] {
        let start = Instant::now();
        let late = HALF_HOUR + 1;
        let (mut turns, _) = read_to_the_end_of_page_12(start, late);
        let on = turns.step(line(answer), &after(start, late + 5, false));
        assert_eq!(on, [Action::Echo, Action::Fetch(Source::Book(leaf(13, None, Mode::Read)))], "{answer}");
        assert!(turns.awaiting().is_none(), "{answer}");
        on_to(&mut turns, start, late + 6, leaf(13, None, Mode::Read));
        let next = turns.step(Event::ReadDone, &after(start, late + HALF_HOUR, false));
        assert_eq!(next, [Action::Fetch(Source::Book(leaf(14, None, Mode::Read)))], "{answer}: not asked again so soon");
    }
}

#[test]
fn with_no_answer_the_reading_waits_at_the_next_page_and_fren_sleeps() {
    let start = Instant::now();
    let late = HALF_HOUR + 1;
    let (mut turns, _) = read_to_the_end_of_page_12(start, late);
    let check = |quiet| Event::AnswerCheck { quiet: secs(quiet) };
    assert_eq!(turns.step(check(29), &after(start, late + 30, false)), [], "longer than a chatty line's wait");
    let stopped = turns.step(check(30), &after(start, late + 31, false));
    let why = "Nobody answered \"Still listening?\", so the reading stopped after \"Lecture 4, page 12\": \"carry on\" goes on.";
    assert_eq!(stopped, [note(why), Action::Slept("Asleep.")]);
    assert!(!turns.awake() && turns.awaiting().is_none() && !turns.reading_aloud());
    assert_eq!(turns.step(check(60), &after(start, late + 61, false)), [], "said once");
    let night = turns.step(heard("Yeah.", 3), &after(start, late + 600, false));
    let asleep = Action::Log("dropped: 02:00:00 · asleep · 2.0 s · Fren quiet 3 s".into());
    assert_eq!(night, [note("Asleep, so not a turn: \"Yeah.\""), asleep], "a sound in the night can't answer for them");
    // In the morning, its name, then going on.
    assert_eq!(turns.step(Event::Called, &after(start, 30_000, true)), [Action::Woke]);
    let on = turns.step(line("Carry on."), &after(start, 30_005, true));
    assert_eq!(on, [Action::Echo, Action::Fetch(Source::Book(leaf(13, None, Mode::Read)))]);
}

#[test]
fn something_else_from_them_while_it_asks_keeps_fren_up_and_the_reading_waiting() {
    let start = Instant::now();
    let late = HALF_HOUR + 1;
    let (mut turns, _) = read_to_the_end_of_page_12(start, late);
    turns.step(Event::Touched, &after(start, late + 5, false));
    let check = |quiet| Event::AnswerCheck { quiet: secs(quiet) };
    assert_eq!(turns.step(check(10), &after(start, late + 15, false)), [], "the question drops, with no note");
    assert!(turns.awake() && turns.awaiting().is_none());
    assert_eq!(
        turns.step(line("Yes."), &after(start, late + 40, false)),
        [Action::Echo, Action::Fetch(Source::Book(leaf(13, None, Mode::Read)))]
    );
}

#[test]
fn only_something_from_someone_starts_the_wait_again() {
    let start = Instant::now();
    let next = || vec![Action::Fetch(Source::Book(leaf(13, None, Mode::Read)))];
    for sign in [Event::Touched, Event::Typing, Event::Called] {
        let mut turns = in_a_book(start, leaf(12, None, Mode::Read), 4, true);
        turns.step(sign, &after(start, HALF_HOUR - 60, false));
        assert_eq!(turns.step(Event::ReadDone, &after(start, HALF_HOUR + 60, false)), next());
    }
    // Talk in the room that asks nothing of Fren still says someone's up.
    let mut turns = in_a_book(start, leaf(12, None, Mode::Read), 4, true);
    turns.step(heard("They are your drivers.", 0), &after(start, HALF_HOUR - 60, false));
    assert_eq!(turns.step(Event::BeatDue { quiet: secs(6), talking: false }, &after(start, HALF_HOUR - 54, false)), [Action::ReadOn]);
    assert_eq!(turns.step(Event::ReadDone, &after(start, HALF_HOUR + 60, false)), next());
    let mut turns = in_a_book(start, leaf(12, None, Mode::Read), 4, true);
    turns.step(Event::Over, &after(start, HALF_HOUR - 60, false));
    let asked = turns.step(Event::ReadDone, &after(start, HALF_HOUR + 60, false));
    assert_eq!(asked, [Action::Say(still::ASK.to_string())], "talk over it that isn't to Fren, a TV's, isn't them");
}

#[test]
fn a_lesson_still_asks_at_every_pages_end_as_it_did() {
    let start = Instant::now();
    let mut turns = in_a_book(start, leaf(14, Some(3), Mode::Teach), 3, false);
    let asked = turns.step(Event::ReadDone, &after(start, HALF_HOUR * 2, false));
    assert_eq!(asked, [Action::Say("That's page 14. Shall I go on to page 15?".into())]);
}

#[test]
fn outside_a_document_page_moves_are_the_minds() {
    let start = Instant::now();
    let mut turns = reading(start);
    let asked = turns.step(line("Next page."), &after(start, 10, true));
    assert!(matches!(asked.last(), Some(Action::TakeTurn { .. })), "a web page has no pages to turn");
}
