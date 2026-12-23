//! Whole turns against a scripted Mind: the engine's real path from what's said to what's kept, with replies written
//! beforehand in place of a model's, so they run on every build.

use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::time::Duration;

use ukoo_core::contract::{self, Abilities, Body};
use ukoo_core::count;
use ukoo_core::lookup::{Found, WebPage};
use ukoo_core::manners::said_last;
use ukoo_core::numbers;
use ukoo_core::report::Read;
use ukoo_core::research::Raised;
use ukoo_core::skills::Switch;
use ukoo_core::{layout, notice, smaller, steps};
use ukoo_protocol::{Face, Shows, ToClient};

use crate::body::eyes::Eyes;
use crate::body::show::Lookups;
use crate::body::web::Web;
use crate::memory::aloud as place;
use crate::memory::docs::Kept;
use crate::memory::plans::{NewPlan, State};
use crate::memory::store::{PROFILE, Speaker, Store};
use crate::memory::words as taught_words;
use crate::mind::Mind;
use crate::mind::llama::Client;
use crate::talk::aloud::{Reader, Saved, Text};
use crate::talk::chat::{Chose, Parts, Said, Seen, Started, VOICE_SPEED};
use crate::talk::chatty::{OWNER_NAME, Topic};
use crate::talk::docs;
use crate::talk::lookup;
use crate::talk::people;
use crate::talk::quiet::{after_upkeep, opening_topic, upkeep_when_quiet};
use crate::talk::reply::take_turn;
use crate::talk::report::{self, Came, Step};
use crate::talk::screen::Screen;
use crate::talk::trace::Trace;

struct Room {
    folder: PathBuf,
    store: Store,
    llama: Client,
    script: std::sync::Arc<std::sync::Mutex<crate::mind::llama::Script>>,
    mind: Mind,
    screen: Screen,
    lookups: Lookups,
    trace: Trace,
    seen: Seen,
    eyes: Option<Eyes>,
}

impl Room {
    async fn new(name: &str, can: Abilities, replies: &[&str]) -> Room {
        let folder = std::env::temp_dir().join(format!("ukoo-scripted-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let db = folder.join("memory.sqlite");
        let (llama, script) = Client::scripted(replies);
        let mind = Mind::new(&llama, "scripted", Body::Nothing, can).await.unwrap();
        let (screen, lookups, trace) = (Screen::new(None, false), Lookups::unreachable().unwrap(), Trace::start(&db, false));
        Room { store: Store::open(&db).unwrap(), folder, llama, script, mind, screen, lookups, trace, seen: Seen::default(), eyes: None }
    }

    async fn says(&mut self, text: &str) -> Chose {
        self.answers(None, text).await
    }

    fn parts(&self) -> Parts<'_> {
        Parts {
            store: &self.store,
            llama: &self.llama,
            mind: &self.mind,
            rover: None,
            eyes: self.eyes.as_ref(),
            lookups: &self.lookups,
            mouth: None,
            room: None,
            embedder: "scripted",
            screen: &self.screen,
            trace: &self.trace,
        }
    }

    /// What's said in answer to a line Fren started, if any.
    async fn answers(&mut self, line: Option<Started>, text: &str) -> Chose {
        let mut seen = std::mem::take(&mut self.seen);
        let chose = take_turn(self.parts(), &mut seen, &Said::typed(text.to_string(), true), line, false).await.unwrap();
        self.seen = seen;
        chose
    }

    /// Said aloud, in the owner's voice as Fren knows it or in another.
    async fn says_aloud(&mut self, text: &str, owners: bool) -> Chose {
        self.says_in_voice(text, owners, true).await
    }

    /// Said aloud in a voice Fren couldn't place, knowing the owner's voice or not.
    async fn says_unplaced(&mut self, text: &str, owner_known: bool) -> Chose {
        self.says_in_voice(text, false, owner_known).await
    }

    async fn says_in_voice(&mut self, text: &str, owners: bool, owner_known: bool) -> Chose {
        let mut seen = std::mem::take(&mut self.seen);
        let mut said = Said::heard(text.to_string());
        (said.owners, said.owner_known) = (owners, owner_known);
        let chose = take_turn(self.parts(), &mut seen, &said, None, false).await.unwrap();
        self.seen = seen;
        chose
    }

    /// The read-ahead sent after the last turn, once its task has run.
    async fn read_ahead(&self) -> Vec<(&'static str, String)> {
        tokio::task::yield_now().await;
        let sent = self.script.lock().unwrap().sent.last().cloned().unwrap_or_default();
        assert_eq!(sent.last().map(|(_, content)| content.clone()), Some(contract::message("Hi.", &[], None)), "not a read-ahead");
        sent
    }

    /// The request for the turn that answered `said`.
    fn request_for(&self, said: &str) -> Vec<(&'static str, String)> {
        let script = self.script.lock().unwrap();
        script.sent.iter().rev().find(|sent| sent.last().is_some_and(|(_, content)| content.starts_with(said))).cloned().unwrap()
    }

    /// Whether each of the person's lines was kept as a guest's.
    fn guests(&self) -> Vec<bool> {
        let open = self.store.open_conversation().unwrap().unwrap();
        self.store.turns(open.id).unwrap().into_iter().filter(|turn| turn.speaker == Speaker::Person).map(|turn| turn.guest).collect()
    }

    /// The conversation as memory keeps it.
    fn kept(&self) -> Vec<(Speaker, String)> {
        let open = self.store.open_conversation().unwrap().unwrap();
        self.store.turns(open.id).unwrap().into_iter().map(|turn| (turn.speaker, turn.text)).collect()
    }

    /// The skills memory kept with each of Fren's turns.
    fn did(&self) -> Vec<Option<String>> {
        let open = self.store.open_conversation().unwrap().unwrap();
        self.store.turns(open.id).unwrap().into_iter().filter(|turn| turn.speaker == Speaker::Ukoo).map(|turn| turn.actions).collect()
    }

    /// The last message of each request the Mind answered, leaving out warm-ups and read-aheads.
    fn asked(&self) -> Vec<String> {
        self.requests().into_iter().filter_map(|sent| sent.last().map(|(_, content)| content.clone())).collect()
    }

    /// The messages of each request the Mind answered: a warm-up or a read-ahead ends on Fren's turn, and isn't one.
    fn requests(&self) -> Vec<Vec<(&'static str, String)>> {
        let script = self.script.lock().unwrap();
        script.sent.iter().filter(|sent| sent.last().is_some_and(|(role, _)| *role == "user")).cloned().collect()
    }

    /// A face page for the conversation, and what it's sent from here on.
    async fn with_page(&mut self) -> tokio::sync::broadcast::Receiver<String> {
        let (page, _typed) = crate::body::page::Page::serve(0, None).await.unwrap();
        let sent = page.sent();
        self.screen = Screen::new(Some(page), false);
        sent
    }

    /// The conversation ends, as a long quiet ends it: the next line starts another.
    fn ends_the_conversation(&self) {
        let open = self.store.open_conversation().unwrap().unwrap();
        self.store.end_conversation(open.id).unwrap();
    }
}

/// What the page was sent for its reader since last asked: each document message's type and document.
fn reader_sent(sent: &mut tokio::sync::broadcast::Receiver<String>) -> Vec<(String, i64)> {
    std::iter::from_fn(|| sent.try_recv().ok())
        .filter_map(|text| {
            let event: serde_json::Value = serde_json::from_str(&text).ok()?;
            let kind = event["type"].as_str().filter(|kind| ["book", "page", "open_book", "close_book"].contains(kind))?;
            Some((kind.to_string(), event["book"].as_i64()?))
        })
        .collect()
}

/// The faces the page was sent since last asked.
fn faces_sent(sent: &mut tokio::sync::broadcast::Receiver<String>) -> Vec<Face> {
    std::iter::from_fn(|| sent.try_recv().ok())
        .filter_map(|text| match serde_json::from_str(&text) {
            Ok(ToClient::State { state }) => Some(state),
            _ => None,
        })
        .collect()
}

impl Drop for Room {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.folder).ok();
    }
}

#[tokio::test]
async fn a_typed_line_gets_the_minds_reply_and_memory_keeps_both() {
    let mut room = Room::new("hello", Abilities::default(), &[r#"{"say": "Hey! Good to see you.", "do": []}"#]).await;
    room.says("Hi.").await;
    assert_eq!(room.kept(), [(Speaker::Person, "Hi.".to_string()), (Speaker::Ukoo, "Hey! Good to see you.".to_string())]);
    let asked = room.asked();
    assert!(asked[0].starts_with("Hi.") && asked[0].ends_with("[reply in English]"), "{asked:?}");
}

#[tokio::test]
async fn told_to_be_quiet_it_sleeps() {
    let hears = Abilities { hear: true, ..Abilities::default() };
    let mut room = Room::new("sleep", hears, &[r#"{"say": "Okay, going quiet.", "do": [{"skill": "sleep"}]}"#]).await;
    let chose = room.says("Be quiet, I'm on a call.").await;
    assert!(chose.sleep);
    assert_eq!(room.kept()[1], (Speaker::Ukoo, "Okay, going quiet.".to_string()));
}

#[tokio::test]
async fn a_second_question_in_a_row_is_left_unsaid() {
    let replies = [r#"{"say": "Nice! How was your day?", "do": []}"#, r#"{"say": "Sounds rough. What happened?", "do": []}"#];
    let mut room = Room::new("questions", Abilities::default(), &replies).await;
    assert!(room.says("I'm back.").await.asked);
    let chose = room.says("Long day.").await;
    assert!(!chose.asked);
    assert_eq!(room.kept().last().unwrap(), &(Speaker::Ukoo, "Sounds rough.".to_string()));
}

const SUMMARY: &str = r#"{"summary": "The person said the bus was late.", "gist": "talked about a late bus", "facts": []}"#;

/// A quiet spell's upkeep on the room's memory: what the scripted Mind was sent for it and after it.
async fn upkeep(room: &Room) -> Vec<Vec<(&'static str, String)>> {
    let done = upkeep_when_quiet(&room.store, &room.llama, &room.mind, "scripted", &room.lookups, 0).await;
    if let Some(afresh) = after_upkeep(room.parts(), done).unwrap() {
        afresh.await.unwrap();
    }
    room.script.lock().unwrap().sent.clone()
}

#[tokio::test]
async fn after_a_quiet_spells_upkeep_the_mind_is_unloaded_and_reads_its_prompt_again() {
    let room = Room::new("afresh", Abilities::default(), &[SUMMARY]).await;
    let talk = room.store.start_conversation(now() - 3600).unwrap();
    room.store.add_turn(talk, now() - 3600, Speaker::Person, "The bus was late again.", None).unwrap();
    let sent = upkeep(&room).await;
    let kinds: Vec<&str> = sent.iter().map(|request| request[0].0).collect();
    assert_eq!(kinds, ["system", "unload", "system"], "the summary, the unload, then the prompt read again: {sent:?}");
    assert_eq!(sent[2].len(), 2, "the system prompt and a hello, with none of the talk");
}

#[tokio::test]
async fn with_a_conversation_going_upkeep_leaves_the_mind_loaded() {
    let room = Room::new("afresh-talking", Abilities::default(), &[SUMMARY]).await;
    let earlier = room.store.start_conversation(now() - 7200).unwrap();
    room.store.add_turn(earlier, now() - 7200, Speaker::Person, "The bus was late again.", None).unwrap();
    room.store.end_conversation(earlier).unwrap();
    let going = room.store.start_conversation(now() - 60).unwrap();
    room.store.add_turn(going, now() - 60, Speaker::Person, "Back to the plan.", None).unwrap();
    let sent = upkeep(&room).await;
    assert_eq!(sent.len(), 1, "only the summary: their next reply would wait for a reload: {sent:?}");
}

const OK: &str = r#"{"say": "Got it.", "do": []}"#;

fn now() -> i64 {
    jiff::Timestamp::now().as_second()
}

#[tokio::test]
async fn the_time_goes_to_the_mind_under_words_about_it() {
    let mut room = Room::new("time", Abilities::default(), &[OK, OK]).await;
    room.says("What time is it?").await;
    room.says("The traffic was terrible.").await;
    let asked = room.asked();
    assert!(asked[0].contains("(It's ") && asked[0].contains(" now.)"), "{asked:?}");
    assert!(!asked[1].contains("(It's "), "{asked:?}");
}

#[tokio::test]
async fn a_reminder_is_kept_and_said_back_then_moved_on_the_spot() {
    let mut room = Room::new("remind", Abilities::default(), &[OK, OK]).await;
    room.says("Remind me to check the oven in 20 minutes.").await;
    let plan = room.store.plans(5).unwrap().pop().expect("a plan");
    assert!(plan.asked && plan.state == State::Waiting && (plan.due_at - now() - 20 * 60).abs() <= 60, "{plan:?}");
    assert!(room.asked()[0].contains(&format!("(You'll remind them {}", said_when(plan.due_at, "in 20 minutes"))), "{:?}", room.asked());
    room.says("No, in half an hour.").await;
    let moved = room.store.plan(plan.id).unwrap().unwrap();
    assert!((moved.due_at - now() - 30 * 60).abs() <= 60, "{moved:?}");
    assert!(room.asked()[1].contains(&format!("again {}", said_when(moved.due_at, "in 30 minutes"))), "{:?}", room.asked());
}

/// How a time minutes away is said: `soon`, unless it falls tomorrow, as it does near midnight ("at 12:09 am tomorrow").
fn said_when(due: i64, soon: &str) -> &str {
    let day = |second: i64| jiff::Timestamp::from_second(second).unwrap().to_zoned(jiff::tz::TimeZone::system()).date();
    if day(due) == day(now()) { soon } else { "at " }
}

#[tokio::test]
async fn a_reminder_with_no_time_asks_and_the_answer_sets_it() {
    let mut room = Room::new("when", Abilities::default(), &[OK, OK]).await;
    room.says("Remind me to call the bank.").await;
    assert!(room.store.plans(5).unwrap().is_empty());
    assert!(room.asked()[0].contains("didn't say when"), "{:?}", room.asked());
    room.says("In an hour.").await;
    let plan = room.store.plans(5).unwrap().pop().expect("a plan");
    assert_eq!(plan.said, "Remind me to call the bank.");
}

#[tokio::test]
async fn a_reminder_asked_for_again_is_said_to_be_set_and_the_ones_set_are_shown() {
    let mut room = Room::new("set-already", Abilities::default(), &[OK, OK, OK]).await;
    room.says("Can you remind me to call Tunde in 20 minutes?").await;
    // Seen when this got "When would you like me to remind you to call Tunde?".
    room.says("Will you remember to to to remind me to call Tunde?").await;
    let asked = room.asked();
    let due = room.store.plans(5).unwrap().pop().expect("a plan").due_at;
    assert!(
        asked[1].contains(&format!("(That's set already: you'll remind them {}", said_when(due, "in 20 minutes")))
            && !asked[1].contains("didn't say when"),
        "{asked:?}"
    );
    assert_eq!(room.store.plans(5).unwrap().len(), 1);
    room.says("Do I have any pending reminders?").await;
    assert!(room.asked()[2].contains("as they asked: \"Can you remind me to call Tunde in 20 minutes?\""), "{:?}", room.asked());
}

#[tokio::test]
async fn a_phone_number_nobody_gave_isnt_said() {
    let made_up = r#"{"say": "Tunde's number is 0712 345 678.", "do": []}"#;
    let given = r#"{"say": "It's 0712 345 678, you told me.", "do": []}"#;
    let mut room = Room::new("numbers", Abilities::default(), &[made_up, OK, given]).await;
    // Seen when Fren made one up.
    room.says("What's Tunde's number?").await;
    assert_eq!(room.kept().last().unwrap(), &(Speaker::Ukoo, numbers::NOT_GIVEN.to_string()));
    room.says("Tunde's number is 0712 345 678.").await;
    room.says("What's Tunde's number again?").await;
    assert_eq!(room.kept().last().unwrap().1, "It's 0712 345 678, you told me.");
}

#[tokio::test]
async fn a_reminder_s_time_given_as_now_is_put_right() {
    // Seen on an 8 GB machine, where "in 10 minutes, at 3:21 am" came back as "It's 3:21 am now.".
    let before = jiff::Zoned::now();
    let due = contract::clock(&before.checked_add(jiff::Span::new().minutes(10)).unwrap());
    let reply = format!(r#"{{"say": "I'll remind you to drink water in ten minutes. It's {due} now.", "do": []}}"#);
    let mut room = Room::new("time-now", Abilities::default(), &[&reply]).await;
    room.says("Remind me to drink water in ten minutes.").await;
    let kept = room.kept().last().unwrap().1.clone();
    let said_at = |at: &jiff::Zoned| format!("I'll remind you to drink water in ten minutes. It's {} now.", contract::clock(at));
    assert!(kept == said_at(&before) || kept == said_at(&jiff::Zoned::now()), "{kept}");
}

#[tokio::test]
async fn a_count_asked_for_holds_the_reply_and_its_redo() {
    // Seen on an 8 GB machine: under a question asked back, three dinner ideas came as two, and the redo got one. On the
    // Mac, said within two minutes of the reminder, "tonight" moved the reminder to 8 pm and kept the redo from happening.
    let mut room = Room::new("count", Abilities::default(), &[OK, OK, OK]).await;
    room.says("Remind me to drink water in ten minutes.").await;
    let due = room.store.plans(5).unwrap().pop().expect("a plan").due_at;
    room.says("Give me three ideas for dinner tonight.").await;
    room.says("Actually, I meant ideas for breakfast.").await;
    assert_eq!(room.store.plans(5).unwrap().pop().unwrap().due_at, due, "the reminder stays where it was");
    let asked = room.asked();
    assert_eq!(asked.len(), 3, "{asked:?}");
    assert!(asked[2].starts_with("Give me three ideas for dinner tonight. Actually, I meant ideas for breakfast."), "{asked:?}");
    for ask in &asked[1..] {
        assert!(ask.contains(&count::note(3)) && !ask.contains(contract::ASK_BACK), "{asked:?}");
    }
}

#[tokio::test]
async fn their_words_said_back_are_left_out() {
    // Seen when UFren opened reply after reply with the line it was answering.
    let echoed = r#"{"say": "It's doing a lot of work. That's a good sign.", "do": []}"#;
    let line = "Kofi is the one who introduced us. Kofi, you still with us?";
    let all_theirs = format!(r#"{{"say": "{line}", "do": []}}"#);
    let mut room = Room::new("echo", Abilities::default(), &[echoed, &all_theirs]).await;
    room.says("It's doing a lot of work.").await;
    assert_eq!(room.kept().last().unwrap().1, "That's a good sign.");
    let said = |message: &ukoo_core::Message| serde_json::from_str::<serde_json::Value>(&message.content).unwrap()["say"].clone();
    assert_eq!(said(&room.seen.messages[1]), "That's a good sign.", "the history the Mind reads next has no echo to copy");
    room.says(line).await;
    assert_eq!(room.kept().last().unwrap(), &(Speaker::Ukoo, String::new()), "all of it theirs, nothing is said");
}

#[tokio::test]
async fn a_goodbye_said_back_gets_one_back() {
    // Seen on an 8 GB machine: UFren's whole reply was the goodbye it was answering.
    let goodbye = "Thanks, that's all for now.";
    let echoed = format!(r#"{{"say": "{goodbye}", "do": []}}"#);
    let mut room = Room::new("goodbye", Abilities::default(), &[&echoed]).await;
    room.says(goodbye).await;
    assert_eq!(room.kept().last().unwrap(), &(Speaker::Ukoo, crate::talk::reply::SEE_YOU.to_string()));
    let said = |message: &ukoo_core::Message| serde_json::from_str::<serde_json::Value>(&message.content).unwrap()["say"].clone();
    assert_eq!(said(&room.seen.messages[1]), crate::talk::reply::SEE_YOU, "the history has what was said");
}

#[tokio::test]
async fn a_no_gets_one_push_and_a_second_no_drops_the_plan() {
    let mut room = Room::new("push", Abilities::default(), &[OK, OK]).await;
    let conversation = room.store.start_conversation(now() - 3600).unwrap();
    let said = "I'm going to the gym at 6.";
    let id = room.store.add_plan(&NewPlan { conversation, said, asked: false, due_at: now(), deadline: false, now: now() - 3600 }).unwrap();
    room.store.raised(id).unwrap();
    room.answers(Some(Started::plan("It's 6. Gym, you said.".into(), now(), id, false)), "Nah.").await;
    assert!(room.asked()[0].contains("Push back once"), "{:?}", room.asked());
    assert!(room.store.plan(id).unwrap().unwrap().pushed);
    room.answers(Some(Started::plan("Ten minutes of it, then.".into(), now(), id, false)), "No, not today.").await;
    assert!(room.asked()[1].contains("let it go") || room.asked()[1].contains("Let it go"), "{:?}", room.asked());
    assert_eq!(room.store.plan(id).unwrap().unwrap().state, State::Dropped);
}

#[tokio::test]
async fn a_missed_plan_is_asked_about_at_the_next_hello() {
    let mut room = Room::new("did", Abilities::default(), &[OK]).await;
    let earlier = room.store.start_conversation(now() - 6 * 3600).unwrap();
    room.store.add_turn(earlier, now() - 6 * 3600, Speaker::Person, "I'll call Wanjiru at 5.", None).unwrap();
    room.store.end_conversation(earlier).unwrap();
    let plan = NewPlan {
        conversation: earlier,
        said: "I'll call Wanjiru at 5.",
        asked: false,
        due_at: now() - 3600,
        deadline: false,
        now: now() - 6 * 3600,
    };
    let id = room.store.add_plan(&plan).unwrap();
    room.store.close_plan(id, State::Missed, now() - 1800).unwrap();
    room.says("Hi Fren.").await;
    assert!(room.asked()[0].contains("They told you they'd do this: \"I'll call Wanjiru at 5.\""), "{:?}", room.asked());
    assert_eq!(room.store.plan(id).unwrap().unwrap().state, State::Checked);
}

#[tokio::test]
async fn a_plan_asked_for_is_titled_kept_and_put_on_the_face_page() {
    let plan = r#"{"say": "Here's a plan: 1. Bake three recipes this week. 2. Price them by Friday. 3. Find a stall by May. I'm guessing weekends.", "do": []}"#;
    let title = r#"{"title": "Opening a small bakery"}"#;
    let flours = r#"{"say": "1. Bread flour. 2. Rye. 3. Spelt.", "do": []}"#;
    let mut room = Room::new("plan", Abilities::default(), &[plan, title, flours]).await;
    room.says("Make me a plan for my bakery.").await;
    assert!(room.asked()[0].contains(steps::NOTE), "the note to lay it out goes under the ask");
    let titling = &room.requests()[1];
    assert_eq!(titling[0], ("system", steps::TITLE.to_string()), "titled in a request of its own");
    assert!(
        titling[1].1.starts_with("They ask now: Make me a plan for my bakery.\n\nThe plan: Here's a plan: 1. Bake"),
        "{}",
        titling[1].1
    );
    let kept = room.store.docs().unwrap();
    let Some(Kept::Plan(doc)) = kept.first() else { panic!("a plan: {kept:?}") };
    assert_eq!((kept.len(), doc.plan.topic.as_str(), doc.plan.steps.len()), (1, "Opening a small bakery", 3));
    assert_eq!(doc.plan.after, "I'm guessing weekends.");
    assert_eq!(room.screen.shown.load(Ordering::SeqCst), 1, "its card goes on the face page");
    room.says("What are three good flours for bread?").await;
    assert_eq!(room.store.docs().unwrap().len(), 1, "a list nobody asked to lay out isn't kept");
}

#[tokio::test]
async fn a_plan_kept_is_laid_out_in_a_pause_and_shown_again() {
    let plan = r#"{"say": "Here's a plan: 1. Bake three recipes this week. 2. Price them by Friday. 3. Find a stall by May. I'm guessing weekends.", "do": []}"#;
    let title = r#"{"title": "Opening a small bakery"}"#;
    let laid = r#"{"form": "steps", "goal": "From your kitchen to a market stall", "start": "", "end": "", "where": "", "budget": "",
        "finish": "", "effort": "", "steps": [
            {"phase": "At home", "day": 0, "week": 0, "time": "", "place": "", "note": "three recipes", "checkpoint": ""},
            {"phase": "At home", "day": 0, "week": 0, "time": "", "place": "", "note": "", "checkpoint": ""},
            {"phase": "At the market", "day": 0, "week": 0, "time": "", "place": "Saturday market", "note": "", "checkpoint": ""}],
        "bring": ["Trays"], "bookings": [], "watch": ["Rain empties the market."], "check_in": ""}"#;
    let mut room = Room::new("layout", Abilities::default(), &[plan, title, laid, plan, title, "{}"]).await;
    room.says("Make me a plan for my bakery.").await;
    let unlaid = room.seen.unlaid.clone().expect("it waits to be laid out");
    let (unlaid, written) = docs::lay_out(&room.llama, &room.mind, 0, unlaid).await;
    let writing = &room.requests()[2];
    assert_eq!(writing[0], ("system", layout::WRITE.to_string()), "laid out in a request of its own");
    assert!(
        writing[1].1.starts_with("They ask now: Make me a plan for my bakery.\n\nThe plan: Here's a plan: 1. Bake"),
        "{}",
        writing[1].1
    );
    docs::laid(&room.store, &room.screen, &mut room.seen, unlaid, written).unwrap();
    assert!(room.seen.unlaid.is_none(), "it waits no more");
    assert_eq!(room.screen.shown.load(Ordering::SeqCst), 2, "shown again, laid out");
    let doc = room.store.doc(room.seen.plan.unwrap()).unwrap().unwrap();
    let Shows::Plan { layout: Some(shown), steps, .. } = docs::card(&doc).shows else { panic!("a laid-out plan") };
    assert_eq!((shown.form.as_str(), shown.goal.as_deref()), ("steps", Some("From your kitchen to a market stall.")));
    assert_eq!(
        shown.phases.iter().map(|phase| (phase.title.as_str(), phase.steps.clone())).collect::<Vec<_>>(),
        [("At home", vec![1, 2]), ("At the market", vec![3])]
    );
    assert_eq!((steps[0].note.as_deref(), steps[2].place.as_deref()), (Some("three recipes"), Some("Saturday market")));

    // A layout that doesn't hold leaves the next plan its checklist.
    room.says("Make me a plan for my bakery.").await;
    let unlaid = room.seen.unlaid.clone().unwrap();
    let (unlaid, written) = docs::lay_out(&room.llama, &room.mind, 0, unlaid).await;
    docs::laid(&room.store, &room.screen, &mut room.seen, unlaid, written).unwrap();
    assert_eq!(room.store.doc(room.seen.plan.unwrap()).unwrap().unwrap().layout, None);
    assert!(room.seen.unlaid.is_none());
    assert_eq!(room.screen.shown.load(Ordering::SeqCst), 3, "only its first showing");
}

#[tokio::test]
async fn a_report_asked_for_is_written_in_a_pause_then_kept_told_and_shown() {
    let on_it = r#"{"say": "On it: a report on how bees make honey.", "do": []}"#;
    let written = r#"{"title": "How Bees Make Honey", "sections": [
        {"heading": "Nectar", "lead": "", "points": [{"text": "Honey bees turn nectar into honey inside the hive.", "source": 1}]},
        {"heading": "The hive", "lead": "", "points": [
            {"text": "A hive holds one queen and up to 60,000 worker bees.", "source": 2},
            {"text": "Workers fan their wings to dry the nectar.", "source": 2}
        ]}
    ]}"#;
    let found = r#"{"say": "Bees turn nectar into honey in the hive, and a hive can hold 60,000 workers.", "do": []}"#;
    let mut room = Room::new("report", Abilities::default(), &[on_it, written, found]).await;
    room.says("Write me a report on how bees make honey.").await;
    assert!(room.asked()[0].contains(&ukoo_core::report::on_it("how bees make honey")), "{:?}", room.asked());
    assert!(room.store.docs().unwrap().is_empty(), "nothing written during the turn");
    let Some(Step::Read { query }) = room.seen.reports.step() else { panic!("it reads first, in a pause") };
    let page = |title: &str, text: &str| Read {
        title: title.into(),
        site: "example.org".into(),
        link: format!("https://example.org/{title}"),
        text: text.into(),
    };
    let read = vec![
        page("Honey", "Honey bees turn nectar into honey inside the hive. A strong colony makes about 25 kilograms of honey a year."),
        page("Hive", "A hive holds one queen and up to 60,000 worker bees. Workers fan their wings to dry the nectar."),
    ];
    assert!(room.seen.reports.came(Came::Read { query, read: Ok(read) }).is_none(), "read, it waits to be written");
    let Some(Step::Write { topic, said, query, read }) = room.seen.reports.step() else { panic!("then it writes") };
    let written = report::write(&room.llama, &room.mind, &topic, &said, &read, &query).await;
    assert!(room.asked()[1].starts_with("Sources:\n[1] Honey: Honey bees"), "{}", room.asked()[1]);
    let mut seen = std::mem::take(&mut room.seen);
    report::came(room.parts(), &mut seen, Came::Written(written), true).unwrap();
    room.seen = seen;
    let kept = room.store.docs().unwrap();
    let Some(Kept::Report(doc)) = kept.first() else { panic!("a report: {kept:?}") };
    assert_eq!((doc.topic.as_str(), doc.report.title.as_str(), doc.report.points()), ("how bees make honey", "How Bees Make Honey", 3));
    assert_eq!(room.kept().last(), Some(&(Speaker::Ukoo, ukoo_core::report::ready("how bees make honey"))), "said, and kept with the talk");
    assert_eq!(room.screen.shown.load(Ordering::SeqCst), 1, "its card goes on the face page");
    room.says("What did you find?").await;
    assert!(room.asked()[2].contains("(The report on the screen is \"How Bees Make Honey\"."), "{}", room.asked()[2]);
}

#[tokio::test]
async fn the_report_being_worked_on_is_added_to_cut_undone_and_closed() {
    use ukoo_core::report::edit;
    let replies = [
        r#"{"say": "Workers fan their wings to cool it.", "do": []}"#,
        r#"{"heading": "Keeping cool", "lead": "", "points": [
            {"text": "Workers fan their wings and spread water to cool the hive.", "source": 1}]}"#,
    ];
    let mut room = Room::new("editing", Abilities::default(), &replies).await;
    room.says("How does a hive stay cool?").await;
    let talk = room.seen.conversation.unwrap();
    let id = room.store.keep_report(talk, "how bees make honey", &bees_report(), 100).unwrap();
    docs::open(&room.store, &room.screen, &mut room.seen, id).unwrap();

    let said = |room: &Room| room.kept().last().unwrap().1.clone();
    room.says("Add that to the doc.").await;
    assert_eq!(said(&room), edit::ADDING_THAT);
    assert_eq!(room.asked().len(), 1, "the engine says it, not the Mind");
    let Some(Step::ReadMore { query }) = room.seen.reports.step() else { panic!("it reads first, in a pause") };
    assert!(query.starts_with("how bees make honey") && query.contains("cool"), "{query}");
    let read = vec![Read {
        title: "Cool".into(),
        site: "example.org".into(),
        link: "https://example.org/cool".into(),
        text: "Workers fan their wings and spread water to cool the hive. ".repeat(6),
    }];
    assert!(room.seen.reports.came(Came::ReadMore { query, read: Ok(read) }).is_none(), "read, it waits to be written");
    let step = room.seen.reports.step().unwrap();
    let came = report::when_quiet(&room.lookups, &room.llama, &room.mind, &room.screen, 0, step).await;
    let mut seen = std::mem::take(&mut room.seen);
    report::came(room.parts(), &mut seen, came, true).unwrap();
    room.seen = seen;
    let sections = |room: &Room| match room.store.kept(id).unwrap() {
        Some(Kept::Report(doc)) => doc.report.sections.iter().map(|section| section.heading.clone()).collect::<Vec<_>>(),
        _ => panic!("a report"),
    };
    assert_eq!(sections(&room), ["Nectar", "The hive", "Keeping cool"]);
    assert_eq!(room.kept().last(), Some(&(Speaker::Ukoo, edit::added("Keeping cool"))), "said, and kept with the talk");

    room.says("Take out the part about the hive.").await;
    assert_eq!(said(&room), edit::removed("The hive"));
    assert_eq!(sections(&room), ["Nectar", "Keeping cool"]);
    room.says("Undo that.").await;
    assert_eq!(said(&room), edit::UNDONE);
    assert_eq!(sections(&room), ["Nectar", "The hive", "Keeping cool"]);
    room.says("Close the doc.").await;
    assert_eq!(said(&room), edit::CLOSED);
    room.says("Add that to the doc.").await;
    assert_eq!(said(&room), edit::NO_DOC);
    assert_eq!(room.asked().len(), 2, "the Mind wrote the part and said nothing of the changes");
    assert_eq!(room.seen.reports.step(), None, "nothing waits");
}

fn bees_report() -> ukoo_core::report::Report {
    use ukoo_protocol::{ReportPoint, ReportSection, ReportSource};
    let part = |heading: &str, text: &str, source| ReportSection {
        heading: heading.into(),
        lead: String::new(),
        points: vec![ReportPoint { text: text.into(), source }],
    };
    let source = |name: &str| ReportSource { title: name.into(), site: "example.org".into(), link: format!("https://example.org/{name}") };
    ukoo_core::report::Report {
        title: "How Bees Make Honey".into(),
        sections: vec![part("Nectar", "Bees turn nectar into honey.", 1), part("The hive", "A hive holds one queen.", 2)],
        sources: vec![source("Honey"), source("Hive")],
        looked_up: "how bees make honey".into(),
        read: 2,
    }
}

#[tokio::test]
async fn smaller_steps_asked_for_go_under_their_step() {
    let plan = r#"{"say": "For your bakery: 1. Bake three recipes this week. 2. Price them by Friday. 3. Find a stall by May.", "do": []}"#;
    let parts = r#"{"say": "Start here: 1. List what bakeries nearby charge. 2. Work out what each loaf costs you. 3. Price a little under them.", "do": []}"#;
    let mut room = Room::new("smaller", Abilities::default(), &[plan, r#"{"title": "Your bakery"}"#, parts]).await;
    room.says("Make me a plan for my bakery.").await;
    room.says("How do I do the second one?").await;
    let asked = room.asked();
    assert!(asked[2].contains(smaller::SMALLER) && asked[2].contains("\"Price them\""), "the note names the step: {}", asked[2]);
    assert!(!asked[2].contains(steps::NOTE), "not a new plan");
    assert_eq!(asked.len(), 3, "smaller steps aren't titled");
    let kept = room.store.docs().unwrap();
    let Some(Kept::Plan(doc)) = kept.first() else { panic!("a plan: {kept:?}") };
    assert_eq!((kept.len(), doc.parts[&2].steps.len()), (1, 3), "under step 2 of the one plan");
    assert_eq!(room.screen.shown.load(Ordering::SeqCst), 2, "the plan's card again, with them");
}

#[tokio::test]
async fn a_look_puts_its_photo_on_the_face_page() {
    let replies = [r#"{"say": "Let me look.", "do": [{"skill": "look"}]}"#, "A red cup on a desk.", r#"{"say": "A red cup.", "do": []}"#];
    let mut room = Room::new("look", Abilities { see: true, ..Abilities::default() }, &replies).await;
    let photo = room.folder.join("photo.jpg");
    std::fs::write(&photo, b"jpeg").unwrap();
    room.eyes = Some(Eyes::new("scripted", Some(photo)));
    let mut sent = room.with_page().await;
    room.says("Show me a picture of me.").await;
    assert_eq!(room.screen.shown.load(Ordering::SeqCst), 1);
    assert_eq!(room.kept()[1], (Speaker::Ukoo, "Let me look. A red cup.".to_string()));
    assert!(faces_sent(&mut sent).contains(&Face::Looking), "the page says the camera is on");
}

#[tokio::test]
async fn the_cameras_photo_shown_says_the_camera_is_on() {
    let show = r#"{"say": "Here you go.", "do": [{"skill": "show", "kind": "camera"}]}"#;
    let mut room = Room::new("camera-show", Abilities { see: true, show: true, ..Abilities::default() }, &[show]).await;
    let photo = room.folder.join("photo.jpg");
    std::fs::write(&photo, b"jpeg").unwrap();
    room.eyes = Some(Eyes::new("scripted", Some(photo)));
    let mut sent = room.with_page().await;
    room.says("Show me what your camera sees.").await;
    assert_eq!(room.screen.shown.load(Ordering::SeqCst), 1);
    assert!(faces_sent(&mut sent).contains(&Face::Looking));
}

#[tokio::test]
async fn a_lookup_shows_as_looking_it_up_never_as_the_camera() {
    let mut room = Room::new("lookup-face", Abilities::default(), &[r#"{"say": "I couldn't get through just now.", "do": []}"#]).await;
    let mut sent = room.with_page().await;
    room.says("Look up the population of Lagos.").await;
    let faces = faces_sent(&mut sent);
    assert!(faces.contains(&Face::LookingUp) && !faces.contains(&Face::Looking), "{faces:?}");
}

#[tokio::test]
async fn a_new_reminder_straight_after_one_is_its_own_plan() {
    let mut room = Room::new("two", Abilities::default(), &[OK, OK, OK, OK]).await;
    room.says("Remind me in 20 minutes to check the oven.").await;
    room.says("Remind me in 30 minutes to stretch.").await;
    let plans = room.store.plans(5).unwrap();
    assert_eq!(plans.len(), 2, "{plans:?}");
    let oven = plans.iter().find(|plan| plan.said.contains("oven")).unwrap().clone();
    // Answered when it's brought up, the oven's plan can't be moved by what comes next.
    room.answers(Some(Started::plan("Time to check the oven.".into(), now(), oven.id, false)), "Done.").await;
    room.says("No, in an hour.").await;
    let after = room.store.plan(oven.id).unwrap().unwrap();
    assert_eq!((after.state, after.due_at), (State::Done, oven.due_at));
}

#[tokio::test]
async fn chatty_mode_goes_on_only_when_asked_for() {
    let on = r#"{"say": "Hey!", "do": [{"skill": "chatty", "mode": "on"}]}"#;
    let mut room = Room::new("chatty", Abilities { hear: true, ..Abilities::default() }, &[on, on]).await;
    assert_eq!(room.says("Hi.").await.chatty, None);
    assert_eq!(room.says("Can you be more chatty?").await.chatty, Some(Switch::On));
    assert_eq!(room.did(), [None, Some(r#"[{"skill":"chatty","mode":"on"}]"#.to_string())], "memory keeps what really happened");
}

#[tokio::test]
async fn a_rule_is_kept_the_moment_its_told() {
    let rule = r#"{"say": "Sam it is.", "do": [{"skill": "rule", "rule": "Call the person Sam.", "lasts": "always"}]}"#;
    let mut room = Room::new("rule", Abilities { hear: true, ..Abilities::default() }, &[rule]).await;
    room.says("Call me Sam from now on.").await;
    assert_eq!(room.store.preferences(10).unwrap(), ["Call the person Sam."]);
}

#[tokio::test]
async fn a_show_it_cant_do_is_said_and_not_kept() {
    let show = r#"{"say": "Here you go.", "do": [{"skill": "show", "kind": "camera"}]}"#;
    let mut room = Room::new("show", Abilities { show: true, ..Abilities::default() }, &[show]).await;
    room.says("Show me what your camera sees.").await;
    assert_eq!(room.kept()[1], (Speaker::Ukoo, "Here you go. My camera's off.".to_string()));
    assert_eq!(room.did(), [None], "memory keeps only what was shown");
    assert_eq!(room.screen.shown.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn a_map_or_a_picture_nobody_asked_to_see_isnt_looked_up_but_offered() {
    let map = r#"{"say": "In northern Ethiopia.", "do": [{"skill": "show", "kind": "map", "query": "Lalibela"}]}"#;
    let shown = r#"{"say": "Here it is.", "do": [{"skill": "show", "kind": "map", "query": "Lalibela"}]}"#;
    let offered = r#"{"say": "They're cut from the rock. Want me to show you a picture?", "do": [{"skill": "show", "kind": "image", "query": "Lalibela churches"}]}"#;
    let mut room = Room::new("unasked-show", Abilities { show: true, ..Abilities::default() }, &[map, shown, offered]).await;
    room.says("Where is Lalibela?").await;
    assert_eq!(room.kept()[1], (Speaker::Ukoo, "In northern Ethiopia. Want to see it?".to_string()), "nothing looked up");
    room.says("Yes.").await;
    assert_eq!(room.kept()[3], (Speaker::Ukoo, "Here it is. I couldn't find a map of Lalibela.".to_string()), "a yes asks for it");
    room.says("Tell me about its churches.").await;
    let offer = "They're cut from the rock. Want me to show you a picture?";
    assert_eq!(room.kept()[5], (Speaker::Ukoo, offer.to_string()), "nothing looked up, and it offered already");
    assert_eq!(room.did(), [None, None, None], "memory keeps no show");
}

#[tokio::test]
async fn a_map_or_drawing_the_mind_promised_and_left_out_is_looked_up() {
    let promised = r#"{"say": "Let me show you a map of Africa.", "do": []}"#;
    let refused = r#"{"say": "I can't draw it.", "do": []}"#;
    let mut room = Room::new("promised-show", Abilities { show: true, ..Abilities::default() }, &[promised, refused]).await;
    room.says("Show me.").await;
    assert_eq!(room.kept()[1], (Speaker::Ukoo, "Let me show you a map of Africa. I couldn't find a map of Africa.".to_string()));
    room.says("Can you sketch the molecular structure of hydrogen?").await;
    let looked = "I can't draw it. I couldn't find a drawing of molecular structure of hydrogen.";
    assert_eq!(room.kept()[3], (Speaker::Ukoo, looked.to_string()), "a sketch of a thing is its drawing");
    assert_eq!(room.did(), [None, None], "memory keeps only what was shown");
}

#[tokio::test]
async fn a_map_not_found_stays_in_what_the_mind_reads_but_not_in_memory() {
    let map = r#"{"say": "Sure.", "do": [{"skill": "show", "kind": "map", "query": "Zanzibar"}]}"#;
    let mut room = Room::new("tried-show", Abilities { show: true, ..Abilities::default() }, &[map]).await;
    room.says("Show me a map of Zanzibar.").await;
    let read = &room.seen.messages.last().unwrap().content;
    assert!(read.contains(r#""skill":"show""#) && read.contains("I couldn't find a map of Zanzibar."), "{read}");
    assert_eq!(room.did(), [None], "memory keeps only what was shown");
}

#[tokio::test]
async fn a_sketch_of_a_thing_with_no_drawing_found_stays_a_board() {
    let sketch = r#"{"say": "Sure.", "do": [{"skill": "sketch", "topic": "H2O", "ideas": ["Two hydrogen atoms", "One oxygen atom"]}]}"#;
    let mut room = Room::new("thing-sketch", Abilities { show: true, ..Abilities::default() }, &[sketch]).await;
    room.says("Can you sketch for me the diagram of H2O?").await;
    assert_eq!(room.kept()[1], (Speaker::Ukoo, "Sure.".to_string()));
    assert_eq!(room.screen.shown.load(Ordering::SeqCst), 1, "the board, offline");
}

#[tokio::test]
async fn an_unasked_camera_show_is_left_to_the_sight_switch() {
    let camera = r#"{"say": "Let me see.", "do": [{"skill": "show", "kind": "camera"}]}"#;
    let mut room = Room::new("unasked-camera", Abilities { show: true, ..Abilities::default() }, &[camera]).await;
    room.says("What's in front of you?").await;
    assert_eq!(room.kept()[1], (Speaker::Ukoo, "Let me see. My camera's off.".to_string()));
}

#[tokio::test]
async fn a_new_pace_is_kept_though_there_is_no_voice_to_change() {
    let pace = r#"{"say": "Slower, then.", "do": [{"skill": "pace", "speed": "slower"}]}"#;
    let mut room = Room::new("pace", Abilities { hear: true, ..Abilities::default() }, &[pace]).await;
    room.says("You talk too fast.").await;
    assert_eq!(room.did(), [Some(r#"[{"skill":"pace","speed":"slower"}]"#.to_string())]);
    assert_eq!(room.store.setting(VOICE_SPEED).unwrap(), None);
}

#[tokio::test]
async fn a_sketch_goes_up_as_its_tidied_words_and_only_when_asked() {
    let replies = [
        r#"{"say": "Here's the plan so far.", "do": [{"skill": "sketch", "topic": "Balcony garden", "ideas": ["Three pots to start.", "three pots to start", "Six hours of sun"]}]}"#,
        r#"{"say": "Here it is.", "do": [{"skill": "sketch", "topic": "Balcony garden", "ideas": ["Three pots"]}]}"#,
        r#"{"say": "Good plan.", "do": [{"skill": "sketch", "topic": "Balcony garden", "ideas": ["Three pots", "Six hours of sun"]}]}"#,
    ];
    let mut room = Room::new("sketch", Abilities { show: true, ..Abilities::default() }, &replies).await;
    room.says("Sketch it.").await;
    assert_eq!(room.screen.shown.load(Ordering::SeqCst), 1);
    let open = room.store.open_conversation().unwrap().unwrap();
    let kept = room.store.turns(open.id).unwrap().pop().unwrap().actions.unwrap();
    assert_eq!(kept, r#"[{"skill":"sketch","topic":"Balcony garden","ideas":["Three pots to start","Six hours of sun"]}]"#);
    room.says("Sketch it again.").await;
    assert_eq!(room.screen.shown.load(Ordering::SeqCst), 1, "one idea isn't drawn");
    assert_eq!(room.kept()[3], (Speaker::Ukoo, "Here it is. There isn't enough yet to sketch.".to_string()));
    room.says("I'll sketch it on paper later.").await;
    assert_eq!(room.screen.shown.load(Ordering::SeqCst), 1, "not asked for");
    assert_eq!(room.store.turns(open.id).unwrap().pop().unwrap().actions, None, "and memory keeps no sketch");
}

#[tokio::test]
async fn asked_to_draw_a_thing_it_puts_up_no_board_and_says_why() {
    let reply =
        r#"{"say": "Got it. Drawing a mango.", "do": [{"skill": "sketch", "topic": "Mango", "ideas": ["A ripe mango", "A green mango"]}]}"#;
    let mut room = Room::new("draw-a-thing", Abilities { show: true, ..Abilities::default() }, &[reply]).await;
    // Once the small Mind put up a board of made-up words for each thing and person it was asked to draw. Offline, no drawing of
    // one is found either.
    room.says("Draw me a mango.").await;
    assert_eq!(room.screen.shown.load(Ordering::SeqCst), 0, "no board");
    let said = "Got it. Drawing a mango. Actually, I can't draw pictures, only sketch what we've talked about.";
    assert_eq!(room.kept()[1], (Speaker::Ukoo, said.to_string()));
    assert_eq!(room.did(), [None], "and memory keeps no sketch");
}

#[tokio::test]
async fn asked_to_draw_a_project_it_puts_up_the_board() {
    let reply = r#"{"say": "Here's the layout.", "do": [{"skill": "sketch", "topic": "Rust project", "ideas": ["Cargo.toml", "src/main.rs", "tests/"]}]}"#;
    let mut room = Room::new("draw-a-project", Abilities { show: true, ..Abilities::default() }, &[reply]).await;
    // once this board was taken down for a picture, but a layout is words, which the board shows.
    room.says("can you draw me an ideal boiler plate rust project?").await;
    assert_eq!(room.screen.shown.load(Ordering::SeqCst), 1);
    assert_eq!(room.kept()[1], (Speaker::Ukoo, "Here's the layout.".to_string()), "and no \"I can't draw\"");
    assert!(room.did()[0].as_deref().is_some_and(|did| did.contains(r#""skill":"sketch""#)), "memory keeps the sketch");
}

#[tokio::test]
async fn asked_how_something_draws_it_draws_nothing() {
    let answer = r#"{"say": "It turns what the cameras see into a 3D scene.", "do": []}"#;
    let picture =
        r#"{"say": "The cars are made up from the camera feed.", "do": [{"skill": "show", "kind": "image", "query": "Reality View"}]}"#;
    let mut room = Room::new("draws", Abilities { show: true, ..Abilities::default() }, &[answer, picture]).await;
    // Once a drawing of "street in 3d while the car drives" was looked up and shown: a film's poster.
    room.says("Look up Tesla's new Reality View. How does it draw the street in 3D while the car drives?").await;
    assert_eq!(room.kept()[1], (Speaker::Ukoo, "It turns what the cameras see into a 3D scene.".to_string()), "no drawing looked for");
    room.says("And how does it draw the other cars?").await;
    let offered = "The cars are made up from the camera feed. Want to see it?";
    assert_eq!(room.kept()[3], (Speaker::Ukoo, offered.to_string()), "a picture nobody asked to see");
    assert_eq!(room.screen.shown.load(Ordering::SeqCst), 0);
    assert_eq!(room.did(), [None, None]);
}

#[tokio::test]
async fn what_was_just_read_goes_to_the_mind_while_a_reading_is_paused() {
    let mut room = Room::new("aloud", Abilities::default(), &[OK]).await;
    let words = "Prices fell by 90% in a decade. The ossified grid couldn't keep up.";
    let mut reader = Reader::new(Text::new("https://example.com/b", Some("Cheap batteries"), words), 0, None);
    (0..3).for_each(|_| _ = reader.next_piece(Duration::ZERO, 0));
    let stopped_in = reader.stopped(None);
    room.seen.aloud = Some(reader.riding(stopped_in));
    room.says("What does ossified mean?").await;
    assert!(room.asked()[0].contains(&format!("The last you read: \"{words}\"")), "{:?}", room.asked());
}

#[tokio::test]
async fn a_question_mid_read_gets_the_library_page_its_on() {
    use crate::memory::library;
    use crate::talk::aloud::Leaf;
    use crate::talk::library::fetch;
    use ukoo_core::library::teach::How;
    use ukoo_protocol::Mode;

    let mut room = Room::new("library-mid-read", Abilities::default(), &[OK; 5]).await;
    let filler = "Demand falls as the price of a good rises, other things being equal, and buyers turn to cheaper goods instead.";
    let mut paragraphs = vec![filler; 20];
    paragraphs
        .extend(["Elasticity measures how far demand moves when the price changes.", "A good with close substitutes has elastic demand."]);
    let file = library::word_file(&room.folder, "micro.docx", "Microeconomics", &paragraphs);
    let book = library::add(&room.store, &file, now()).unwrap().book;
    let pages = room.store.book(book).unwrap().unwrap().pages;
    assert!(pages >= 2, "{pages} pages");
    room.says("Hello.").await;
    let leaf = Leaf { book, page: pages, part: None, mode: Mode::Read, how: How::Plain };
    let mut seen = std::mem::take(&mut room.seen);
    let Ok((mut reader, _)) = fetch(room.parts(), &mut seen, leaf, None).await else { panic!("the page wasn't fetched") };
    room.seen = seen;
    (0..20).for_each(|_| _ = reader.next_piece(Duration::ZERO, 0));
    let stopped_in = reader.stopped(None);
    room.seen.aloud = Some(reader.riding(stopped_in));
    for said in ["What was that last bit?", "Why does that matter?", "Okay.", "Is that true for food too?"] {
        room.says(said).await;
    }

    let asked = room.asked();
    let place = format!("aloud to them, page {pages} of {pages}");
    let first = &asked[1];
    assert!(
        first.starts_with("What was that last bit?") && first.contains(&format!("(You're reading \"Microeconomics\" {place}, and they")),
        "{first}"
    );
    assert!(first.contains("The page so far: \"") && first.contains("Elasticity measures how far demand moves"), "{first}");
    assert!(first.contains("The last you read: \"") && first.contains("close substitutes has elastic demand."), "{first}");
    assert!(asked[3].contains("The page so far"), "the page rides three turns: {}", asked[3]);
    let fourth = &asked[4];
    assert!(fourth.contains(&format!("(You're partway through reading \"Microeconomics\" {place}")), "then its place: {fourth}");
    assert!(!fourth.contains("The page so far"), "{fourth}");
}

#[tokio::test]
async fn a_reading_left_partway_is_offered_once_at_the_next_hello() {
    let mut room = Room::new("aloud-hello", Abilities::default(), &[OK]).await;
    let earlier = room.store.start_conversation(now() - 6 * 3600).unwrap();
    room.store.add_turn(earlier, now() - 6 * 3600, Speaker::Person, "Read me this.", None).unwrap();
    room.store.end_conversation(earlier).unwrap();
    let saved = Saved {
        link: "https://www.example.com/b".into(),
        title: "Cheap batteries".into(),
        place: 4,
        anchor: "the ossified grid couldn't keep up".into(),
        at: now() - 6 * 3600,
        offered: false,
    };
    place::keep(&room.store, &saved).unwrap();
    let chose = room.says("Hi Fren.").await;
    assert_eq!(chose.offered.as_deref(), Some("Cheap batteries"));
    assert!(room.asked()[0].contains("Last time you were reading \"Cheap batteries\" (example.com) aloud to them"), "{:?}", room.asked());
    assert!(place::saved(&room.store).unwrap().unwrap().offered, "offered once");
    assert!(!matches!(opening_topic(&room.store, &jiff::Zoned::now()).unwrap(), Some(Topic::Unfinished(_))), "and not again");
    place::forget(&room.store).unwrap();
    assert_eq!(place::saved(&room.store).unwrap(), None);
}

#[tokio::test]
async fn asked_to_look_it_up_with_nothing_said_before_it_asks_what() {
    let mut room = Room::new("lookup", Abilities::default(), &[OK]).await;
    room.says("Look it up.").await;
    let asked = room.asked();
    assert!(asked[0].contains("asked you to look something up, but you didn't catch what"), "{asked:?}");
    assert!(!asked[0].contains(ukoo_core::contract::ASK_BACK), "a lookup's note goes without the ask-back note: {asked:?}");
}

#[tokio::test]
async fn asked_what_to_do_the_mind_writes_a_search_first() {
    let search = r#"{"search": "how to respond to a rent increase you can't afford"}"#;
    let mut room = Room::new("advice", Abilities::default(), &[search, OK]).await;
    room.lookups = Lookups::unreachable().unwrap().with_web(Some(Web::unreachable().unwrap()));
    room.store.set_setting(lookup::UNASKED, "on").unwrap();
    room.says("My landlord wants to raise my rent by a third, what should I do?").await;
    let requests = room.requests();
    assert_eq!(requests[0][0].1, ukoo_core::advice::SEARCH);
    assert_eq!(requests[0][1].1, "They ask now: My landlord wants to raise my rent by a third, what should I do?");
    // Nothing came back, so the reply is the one it would have been.
    assert_eq!(requests.len(), 2);
    assert!(!room.asked()[1].contains("They want your advice"), "{:?}", room.asked());
}

#[tokio::test]
async fn with_no_web_search_advice_is_asked_for_without_one() {
    let mut room = Room::new("advice-no-web", Abilities::default(), &[OK]).await;
    room.store.set_setting(lookup::UNASKED, "on").unwrap();
    room.says("My landlord wants to raise my rent by a third, what should I do?").await;
    assert_eq!(room.requests().len(), 1);
}

#[tokio::test]
async fn a_question_on_facts_goes_online_only_with_unasked_lookups_on() {
    // The second was once left to the Mind, which made up how the car flies.
    for (n, question) in ["Who is the president of Ghana?", "How does Tesla's new flying Roadster actually fly?"].into_iter().enumerate() {
        let mut room = Room::new(&format!("unasked-off-{n}"), Abilities::default(), &[OK]).await;
        room.says(question).await;
        assert!(!room.asked()[0].contains("up online"), "off until they switch it on: {:?}", room.asked());

        let mut room = Room::new(&format!("unasked-on-{n}"), Abilities::default(), &[OK]).await;
        room.store.set_setting(lookup::UNASKED, "on").unwrap();
        room.says(question).await;
        assert!(room.asked()[0].contains("up online"), "{:?}", room.asked());
    }
}

#[tokio::test]
async fn someone_fren_knows_is_not_looked_up_as_news() {
    let question = "Is Amara coming today?";
    let mut room = Room::new("known-stranger", Abilities::default(), &[OK]).await;
    room.store.set_setting(lookup::UNASKED, "on").unwrap();
    room.says(question).await;
    assert!(room.asked()[0].contains("up online"), "a name it doesn't know goes out: {:?}", room.asked());

    // Known from a kept fact, or only from an earlier talk.
    for (n, (fact, said)) in
        [(Some("Zuri's sister Amara is visiting."), None), (None, Some("My sister Amara lands on Friday."))].into_iter().enumerate()
    {
        let mut room = Room::new(&format!("known-friend-{n}"), Abilities::default(), &[OK]).await;
        room.store.set_setting(lookup::UNASKED, "on").unwrap();
        let talk = room.store.start_conversation(now() - 3600).unwrap();
        if let Some(fact) = fact {
            room.store.add_fact("fact", fact, "my sister Amara", talk, now() - 3600, &[1.0]).unwrap();
        }
        if let Some(said) = said {
            room.store.add_turn(talk, now() - 3600, Speaker::Person, said, None).unwrap();
        }
        room.says(question).await;
        assert!(!room.asked()[0].contains("up online"), "{fact:?} {said:?}: {:?}", room.asked());
    }

    // A thing a fact opens on is still news.
    let mut room = Room::new("known-thing", Abilities::default(), &[OK]).await;
    room.store.set_setting(lookup::UNASKED, "on").unwrap();
    let talk = room.store.start_conversation(now() - 3600).unwrap();
    room.store.add_fact("fact", "Tesla makes their car.", "my Tesla", talk, now() - 3600, &[1.0]).unwrap();
    room.says("How does Tesla's new flying Roadster actually fly?").await;
    assert!(room.asked()[0].contains("up online"), "{:?}", room.asked());
}

#[tokio::test]
async fn a_lookup_the_mind_chose_is_looked_up_and_answered_from() {
    let replies = [
        r#"{"say": "Let me look that up.", "do": [{"skill": "lookup", "query": "physical AI"}]}"#,
        r#"{"say": "I couldn't get through just now.", "do": []}"#,
    ];
    let mut room = Room::new("lookup-skill", Abilities::default(), &replies).await;
    // Like a real ask: the engine's phrases miss it, so the Mind asks for the lookup, which goes out with
    // unasked lookups off, since they asked for research.
    room.says("Just do some research online and tell me what's going on with physical AI.").await;
    let asked = room.asked();
    assert!(asked.last().unwrap().starts_with("(You tried to look \"physical AI\" up online just now"), "{asked:?}");
    assert_eq!(room.kept()[1], (Speaker::Ukoo, "Let me look that up. I couldn't get through just now.".to_string()));
    assert_eq!(room.did(), [Some(r#"[{"skill":"lookup","query":"physical AI"}]"#.to_string())]);
}

#[tokio::test]
async fn a_lookup_said_with_none_chosen_is_asked_for_once() {
    let replies = [
        r#"{"say": "Let me look that up for you.", "do": []}"#,
        r#"{"say": "Okay.", "do": [{"skill": "lookup", "query": "physical AI"}]}"#,
        r#"{"say": "I couldn't get through just now.", "do": []}"#,
    ];
    let mut room = Room::new("lookup-promise", Abilities::default(), &replies).await;
    room.says("Can we do some research on physical AI?").await;
    let asked = room.asked();
    assert!(asked.iter().any(|ask| ask.starts_with("You said you're looking it up")), "{asked:?}");
    assert!(asked.last().unwrap().contains("look \"physical AI\" up online"), "{asked:?}");
    assert_eq!(room.kept()[1], (Speaker::Ukoo, "Let me look that up for you. I couldn't get through just now.".to_string()));
}

#[tokio::test]
async fn a_check_asked_for_lets_the_minds_lookup_go_out() {
    let replies = [
        r#"{"say": "Let me look that up.", "do": [{"skill": "lookup", "query": "China tech news"}]}"#,
        r#"{"say": "I couldn't get through just now.", "do": []}"#,
    ];
    let mut room = Room::new("lookup-check", Abilities::default(), &replies).await;
    room.says("Can you help me check the latest news in China about tech?").await;
    let asked = room.asked();
    assert!(asked.last().unwrap().contains("look \"China tech news\" up online"), "{asked:?}");
    assert_eq!(room.kept()[1], (Speaker::Ukoo, "Let me look that up. I couldn't get through just now.".to_string()));
}

#[tokio::test]
async fn a_promise_to_look_up_what_nobody_asked_for_is_taken_back() {
    let replies = [r#"{"say": "Let me look that up.", "do": [{"skill": "lookup", "query": "distance to the moon"}]}"#];
    let mut room = Room::new("lookup-unasked", Abilities::default(), &replies).await;
    room.says("How far away is the moon?").await;
    assert_eq!(room.asked().len(), 1, "nothing was looked up, so the Mind isn't asked again");
    assert_eq!(room.kept()[1], (Speaker::Ukoo, format!("Let me look that up. {}", lookup::NOT_LOOKED_UP)));
    assert_eq!(room.did(), [None], "memory keeps no lookup");
    let history = &room.seen.messages.last().unwrap().content;
    assert!(!history.contains("look") && !history.contains("Say"), "memory keeps what was said, history neither: {history}");
}

#[tokio::test]
async fn looked_up_already_a_promise_to_look_again_is_answered_from_the_note() {
    let replies = [
        r#"{"say": "Let me try looking that up again.", "do": [{"skill": "lookup", "query": "population of Lagos"}]}"#,
        r#"{"say": "I couldn't get through just now.", "do": []}"#,
    ];
    let mut room = Room::new("lookup-again", Abilities::default(), &replies).await;
    // What it said with no connection, 3 times in 3.
    room.says("Look up the population of Lagos.").await;
    let last = room.asked().pop().unwrap();
    assert!(last.starts_with("(You've looked it up already") && last.contains("couldn't get through"), "{last}");
    assert_eq!(room.kept()[1], (Speaker::Ukoo, "Let me try looking that up again. I couldn't get through just now.".to_string()));
    assert_eq!(room.did(), [None], "nothing more was looked up");
}

#[tokio::test]
async fn asked_for_more_it_is_told_to_say_more() {
    let mut room = Room::new("more", Abilities::default(), &[OK]).await;
    room.says("Tell me more about it.").await;
    let asked = room.asked();
    assert!(asked[0].contains(ukoo_core::contract::MORE_NOTE), "{asked:?}");
    assert!(!asked[0].contains(ukoo_core::contract::ASK_BACK), "an ask for more goes without the ask-back note: {asked:?}");
}

#[tokio::test]
async fn more_just_after_a_lookup_reads_on_or_says_it_cannot() {
    let mut room = Room::new("read-on", Abilities::default(), &[OK, OK]).await;
    room.says("I was reading about quantum computers.").await;
    let found = "(What you found when you looked \"Atom Computing\" up: a $100 million award.)";
    let atom = WebPage {
        title: "Atom Computing".into(),
        site: "example.com".into(),
        day: String::new(),
        excerpt: "A $100 million award.".into(),
        link: "https://example.com/atom".into(),
    };
    room.seen.reading = Some(Raised::looked_up("Atom Computing", Found { web: vec![atom], ..Found::default() }, found.to_string()));
    // As said once just after a lookup of the news.
    room.says("I need more details about that.").await;
    let more = room.asked().pop().unwrap();
    assert!(more.contains("They want more on \"Atom Computing\", but the page it came from wouldn't open"), "{more}");
    assert!(more.contains(found), "what was found still rides: {more}");
    assert!(!more.contains(ukoo_core::contract::MORE_NOTE), "{more}");
}

#[tokio::test]
async fn read_me_that_opens_what_it_told_of() {
    let told = r#"{"say": "A Mars lander just passed its last engine test.", "do": []}"#;
    let mut room = Room::new("told-of", Abilities::default(), &[OK, told]).await;
    room.says("I was reading about Mars.").await;
    let page = |title: &str, excerpt: &str, link: &str| WebPage {
        title: title.into(),
        site: "example.com".into(),
        day: String::new(),
        excerpt: excerpt.into(),
        link: link.into(),
    };
    let found = Found {
        page: None,
        web: vec![
            page("Every mission to Mars ever", "Perseverance is NASA's newest rover.", "https://example.org/missions"),
            page("Rover spots chip-shaped rocks on Mars", "Scientists are puzzled by thin curled rocks.", "https://example.com/chips"),
            page("A Mars lander passes its last engine test", "The lander fired its engine.", "https://example.com/lander"),
        ],
    };
    room.seen.reading = Some(Raised::looked_up("the Mars missions", found, "(What you found…)".into()));
    let opens = |room: &Room| room.seen.reading.as_ref().unwrap().page(&said_last(&room.seen.messages)).to_string();
    assert_eq!(opens(&room), "https://example.org/missions", "nothing told of it yet: the web's first page");
    // After lookups of what's new, Fren once told of another story or page than that one in 29 of 36 replies.
    room.says("Okay, what else?").await;
    assert_eq!(opens(&room), "https://example.com/lander", "what \"read me that\" and \"tell me more\" open now");
}

#[tokio::test]
async fn a_reply_said_before_word_for_word_is_asked_for_again() {
    // a talk's line was "I can't look up pictures of the first telephone…", which is now corrected as a denial first.
    let again = r#"{"say": "Bell's first telephone was a wooden box, from 1876.", "do": []}"#;
    let new = r#"{"say": "Fine: a wooden box, a crank on the side and a cone you spoke into.", "do": []}"#;
    let mut room = Room::new("said-again", Abilities::default(), &[again, again, new]).await;
    room.says("Can you show me the first telephone?").await;
    // Seen when the small Mind said that line six times in a row.
    room.says("Try drawing it.").await;
    // Their words go again with a note under them, and nothing of the reply said again, which the small Mind would copy.
    let requests = room.requests();
    let (first, again) = (&requests[requests.len() - 2], &requests[requests.len() - 1]);
    assert_eq!(&first[..first.len() - 1], &again[..again.len() - 1]);
    let asked = &again.last().unwrap().1;
    assert!(asked.starts_with("Try drawing it.\n") && asked.contains(contract::SAID_IT_ALREADY), "{asked}");
    assert_eq!(room.kept().last().unwrap().1, "Fine: a wooden box, a crank on the side and a cone you spoke into.");
}

#[tokio::test]
async fn a_reply_said_again_after_the_note_goes_out_again() {
    let line = "I don't know how to interact with a family member who is weakening. That sounds like a tough situation.";
    let again = format!(r#"{{"say": "{line}", "do": []}}"#);
    let mut room = Room::new("said-twice", Abilities::default(), &[&again, &again, &again]).await;
    room.says("My grandmother is getting weaker.").await;
    // Seen when this got nothing at all.
    room.says("Hello, what are you saying?").await;
    assert!(room.asked().last().unwrap().contains(contract::SAID_IT_ALREADY));
    assert_eq!(room.kept().last().unwrap(), &(Speaker::Ukoo, line.to_string()));
}

#[tokio::test]
async fn on_a_slow_computer_a_line_comes_back_only_once() {
    let line = "Hey, what's on your mind?";
    let same = format!(r#"{{"say": "{line}", "do": []}}"#);
    let new = r#"{"say": "Still here, and glad you are too.", "do": []}"#;
    let mut room = Room::new("slow-again", Abilities::default(), &[&same, &same, &same, new, &same]).await;
    // An 8 GB laptop's Mind took this long over fifteen tokens.
    room.script.lock().unwrap().writing = Some(Duration::from_millis(3300));
    room.says("Hi.").await;
    room.says("Hello there, how are you?").await;
    assert_eq!(room.kept().last().unwrap(), &(Speaker::Ukoo, line.to_string()));
    assert_eq!(room.asked().len(), 2, "one request a turn");
    // Its own line twice in front of it, the small Mind would go on saying it.
    room.says("Are you there?").await;
    assert_eq!(room.kept().last().unwrap().1, "Still here, and glad you are too.");
    assert!(room.asked().last().unwrap().contains(contract::SAID_IT_ALREADY));
    assert_eq!(room.asked().len(), 4);
    room.says("Hello?").await;
    assert_eq!(room.kept().last().unwrap(), &(Speaker::Ukoo, String::new()));
    assert_eq!(room.asked().len(), 5, "a hello isn't worth a second wait");
}

#[tokio::test]
async fn a_line_that_asks_nothing_gets_nothing_said_again() {
    let line = "That's a great way to make the experience more personal.";
    let again = format!(r#"{{"say": "{line}", "do": []}}"#);
    let mut room = Room::new("said-twice-quiet", Abilities::default(), &[&again, &again, &again]).await;
    room.says("I've been thinking about my project all day.").await;
    // which got "Sorry, I keep saying the same thing. Can you put it another way?".
    room.says("Yeah, sure.").await;
    assert!(room.asked().last().unwrap().contains(contract::SAID_IT_ALREADY));
    assert_eq!(room.kept().last().unwrap(), &(Speaker::Ukoo, String::new()));
}

#[tokio::test]
async fn asked_to_say_it_again_it_says_its_last_line_word_for_word() {
    let line = "Neuralink makes implants that read and write brain signals.";
    let reply = format!(r#"{{"say": "{line}", "do": []}}"#);
    let mut room = Room::new("say-again", Abilities::default(), &[&reply]).await;
    room.says("What does Neuralink do?").await;
    // once the request said twice went to the Mind, which talked about repeating instead.
    for again in ["Can you say that to me again?", "Say it again, say it again."] {
        room.says(again).await;
        assert_eq!(room.kept().last().unwrap(), &(Speaker::Ukoo, line.to_string()), "{again}");
    }
    assert_eq!(room.asked().len(), 1, "without the Mind");
}

#[tokio::test]
async fn an_answer_whose_lookup_found_nothing_stands_alone() {
    let answered = r#"{"say": "The moon is about 384,400 kilometres away, give or take.", "do": [{"skill": "lookup", "query": "distance to the moon"}]}"#;
    let mut room = Room::new("lookup-answered", Abilities::default(), &[answered]).await;
    room.store.set_setting(lookup::UNASKED, "on").unwrap();
    room.says("How far away is the moon?").await;
    assert_eq!(room.asked().len(), 1, "it had answered, and nothing came back to add, so the Mind isn't asked again");
    assert_eq!(room.kept()[1], (Speaker::Ukoo, "The moon is about 384,400 kilometres away, give or take.".to_string()));
}

#[tokio::test]
async fn the_weather_isnt_looked_up_and_it_says_so() {
    let replies = [
        r#"{"say": "I haven't checked the weather, but I can look it up for you.", "do": [{"skill": "lookup", "query": "weather today"}]}"#,
        r#"{"say": "Actually, I can't get a forecast for where you are.", "do": []}"#,
    ];
    let mut room = Room::new("lookup-weather", Abilities::default(), &replies).await;
    room.store.set_setting(lookup::UNASKED, "on").unwrap();
    room.says("What's the weather like today?").await;
    let last = room.asked().pop().unwrap();
    assert!(last.starts_with("(You can't look up the weather"), "even after an answer it's told: {last}");
    let said = "I haven't checked the weather, but I can look it up for you. Actually, I can't get a forecast for where you are.";
    assert_eq!(room.kept()[1], (Speaker::Ukoo, said.to_string()));

    let mut room = Room::new("lookup-weather-asked", Abilities::default(), &[OK]).await;
    room.says("Look up the weather for tomorrow.").await;
    assert!(room.asked()[0].contains("(You can't look up the weather"), "{:?}", room.asked());
}

#[tokio::test]
async fn once_the_engine_looked_the_minds_own_lookup_goes() {
    let replies = [r#"{"say": "Look what up?", "do": [{"skill": "lookup", "query": "something"}]}"#];
    let mut room = Room::new("lookup-twice", Abilities::default(), &replies).await;
    room.says("Look it up.").await;
    assert_eq!(room.did(), [None], "the engine's phrases caught it, so nothing more is looked up");
    assert_eq!(room.asked().len(), 1, "and the Mind isn't asked again");
}

#[tokio::test]
async fn after_a_lookup_a_picture_nobody_asked_for_goes() {
    let shows = Abilities { show: true, ..Abilities::default() };
    let replies = [r#"{"say": "Look what up?", "do": [{"skill": "show", "kind": "image", "query": "a magnifying glass"}]}"#];
    let mut room = Room::new("lookup-picture", shows, &replies).await;
    room.says("Look it up.").await;
    assert_eq!(room.did(), [None], "memory keeps no picture, and none was looked for");
}

#[tokio::test]
async fn a_correction_gets_the_ask_answered_again_as_if_heard_right() {
    let replies = [r#"{"say": "Pita Pita? Sounds like a fun new project.", "do": []}"#, OK];
    let mut room = Room::new("corrected", Abilities::default(), &replies).await;
    room.says("Give me marketing ideas for Pita Pita.").await;
    room.says("Pika Pika I meant.").await;
    let requests = room.requests();
    let (_, last) = requests[1].last().unwrap();
    assert!(last.starts_with("Give me marketing ideas for Pita Pita. Pika Pika I meant.\n"), "{last}");
    assert!(!requests[1].iter().any(|(_, content)| content.contains("fun new project")), "the reply to the misheard words goes");
    let kept: Vec<String> = room.kept().into_iter().map(|(_, text)| text).collect();
    assert_eq!(
        kept,
        ["Give me marketing ideas for Pita Pita.", "Pita Pita? Sounds like a fun new project.", "Pika Pika I meant.", "Got it."]
    );
}

#[tokio::test]
async fn a_correction_doesnt_look_up_the_misheard_words_again() {
    let mut room = Room::new("corrected-lookup", Abilities::default(), &[OK, OK]).await;
    room.says("Look up Kisumo.").await;
    room.says("I meant Kisumu.").await;
    let asked = room.asked();
    assert!(asked[0].contains("\"Kisumo\" up online"), "{asked:?}");
    assert!(asked[1].starts_with("Look up Kisumo. I meant Kisumu.") && !asked[1].contains("up online"), "{asked:?}");
}

impl Room {
    /// What Fren's hearing wrote of what was said.
    async fn hears(&mut self, text: &str) -> Chose {
        let mut seen = std::mem::take(&mut self.seen);
        let chose = take_turn(self.parts(), &mut seen, &Said::heard(text.to_string()), None, false).await.unwrap();
        self.seen = seen;
        chose
    }
}

#[tokio::test]
async fn asked_to_say_or_spell_it_does_just_that() {
    let mut room = Room::new("letters", Abilities::default(), &[]).await;
    room.says("Say A").await;
    room.says("Repeat after me. B").await;
    room.says("Spell jumbo.").await;
    let fren: Vec<String> = room.kept().into_iter().filter(|(who, _)| *who == Speaker::Ukoo).map(|(_, said)| said).collect();
    assert_eq!(fren, ["A.", "B.", "J-U-M-B-O. Jumbo."]);
    assert!(room.asked().is_empty(), "the Mind isn't asked: {:?}", room.asked());
}

#[tokio::test]
async fn a_word_spelled_after_a_mishearing_is_said_back_and_heard_right_after() {
    let replies = [r#"{"say": "Surrey sounds solid.", "do": []}"#, r#"{"say": "Nairobi suits Zuri.", "do": []}"#];
    let mut room = Room::new("spelled", Abilities::default(), &replies).await;
    room.hears("My company is Surrey.").await;
    room.hears("No, it's spelled Z, U, R, I.").await;
    assert_eq!(room.kept()[3], (Speaker::Ukoo, "Z-U-R-I. Zuri. Got it, I'll remember that.".to_string()));
    let taught = taught_words::taught(&room.store).unwrap();
    assert_eq!((taught[0].word.as_str(), taught[0].heard.as_slice()), ("Zuri", ["Surrey".to_string()].as_slice()));
    room.hears("We moved Surrey to Nairobi.").await;
    assert_eq!(room.kept()[4], (Speaker::Person, "We moved Zuri to Nairobi.".to_string()), "memory keeps it as taught");
    let asked = room.asked();
    assert!(asked.last().unwrap().starts_with("We moved Zuri to Nairobi."), "{asked:?}");
}

#[tokio::test]
async fn a_name_typed_after_a_mishearing_is_learned_and_the_mind_answers_as_usual() {
    let replies = [
        r#"{"say": "Surrey sounds solid.", "do": []}"#,
        r#"{"say": "Zuri, got it.", "do": []}"#,
        r#"{"say": "Big week for Zuri.", "do": []}"#,
    ];
    let mut room = Room::new("typed-name", Abilities::default(), &replies).await;
    room.hears("My company is Surrey.").await;
    room.says("It's Zuri, not Surrey.").await;
    room.hears("Surrey just hit ten million.").await;
    let asked = room.asked();
    assert_eq!(asked.len(), 3, "{asked:?}");
    assert!(asked[2].starts_with("Zuri just hit ten million."), "{asked:?}");
}

#[tokio::test]
async fn a_word_heard_right_is_left_as_heard_and_teaches_nothing() {
    let mut room = Room::new("heard-name", Abilities::default(), &[r#"{"say": "Nice.", "do": []}"#]).await;
    room.hears("I went to see Imani today.").await;
    assert!(taught_words::taught(&room.store).unwrap().is_empty(), "a heard name may be a mishearing");
}

#[tokio::test]
async fn a_spelling_taken_wrong_is_put_right_by_spelling_it_again() {
    let mut room = Room::new("respelled", Abilities::default(), &[]).await;
    room.hears("My name is spelled A A M A R A.").await;
    room.hears("No, A M A R A.").await;
    let taught: Vec<String> = taught_words::taught(&room.store).unwrap().into_iter().map(|taught| taught.word).collect();
    assert_eq!(taught, ["Amara"]);
    assert!(room.kept()[3].1.starts_with("A-M-A-R-A. Amara."), "{:?}", room.kept());
}

#[tokio::test]
async fn asked_to_forget_a_word_it_forgets_it_or_says_it_was_never_taught() {
    let mut room = Room::new("forget-word", Abilities::default(), &[r#"{"say": "Surrey sounds solid.", "do": []}"#]).await;
    room.hears("My company is Surrey.").await;
    room.hears("No, it's spelled Z, U, R, I.").await;
    room.says("Forget the word Zuri.").await;
    room.says("Forget the word Ukoo.").await;
    let fren: Vec<String> = room.kept().into_iter().filter(|(who, _)| *who == Speaker::Ukoo).map(|(_, said)| said).collect();
    assert_eq!(fren[2..], ["Okay, I've forgotten Zuri.", "You haven't taught me Ukoo."]);
    assert!(taught_words::taught(&room.store).unwrap().is_empty());
    assert_eq!(room.asked().len(), 1, "only the first line went to the Mind: {:?}", room.asked());
}

#[tokio::test]
async fn taught_how_a_word_is_said_it_says_it_back_to_check() {
    let mut room = Room::new("pronounced", Abilities::default(), &[r#"{"say": "Surrey sounds solid.", "do": []}"#]).await;
    room.hears("My company is Surrey.").await;
    room.hears("No, it's spelled Z, U, R, I.").await;
    room.hears("And it's pronounced zoo-ree.").await;
    room.says("Say Imani like ee-MAH-nee.").await;
    let fren: Vec<String> = room.kept().into_iter().filter(|(who, _)| *who == Speaker::Ukoo).map(|(_, said)| said).collect();
    assert_eq!(fren[2..], ["Zuri. Like that?", "Imani. Like that?"]);
    let said = taught_words::said(&room.store).unwrap();
    assert_eq!(said, [("Zuri".to_string(), "zoo-ree".to_string()), ("Imani".to_string(), "ee-MAH-nee".to_string())]);
    let taught = taught_words::taught(&room.store).unwrap();
    assert_eq!(taught[1].how, ukoo_core::words::How::Typed, "typed, the word is theirs: {taught:?}");
}

#[tokio::test]
async fn with_no_document_open_and_none_on_the_shelf_the_library_adds_nothing() {
    // The Library's notes and answers need a document open or a title on the shelf: without one, these lines, which look
    // like its asks, go to the Mind as any other line, so the skill-choice evals and the reference call read the same prompts.
    let lines = [
        "Read me the news.",
        "Open the window.",
        "Show me the weather in Lamu.",
        "Quiz me.",
        "Note that I owe Wanjiru lunch.",
        "Next page.",
    ];
    let mut room = Room::new("library-quiet", Abilities::default(), &[OK; 6]).await;
    for line in lines {
        room.says(line).await;
    }
    let asked = room.asked();
    assert_eq!(asked.len(), lines.len(), "every line went to the Mind: {asked:?}");
    for (line, message) in lines.iter().zip(&asked) {
        assert!(message.starts_with(line), "{message}");
        assert!(!message.contains("open in their Library"), "{message}");
    }
}

#[tokio::test]
async fn a_part_asked_for_again_is_said_in_the_same_words_and_a_kept_lesson_goes_on_at_its_part() {
    use crate::memory::library;
    use crate::talk::aloud::Leaf;
    use crate::talk::library::{fetch, saved_leaf};
    use ukoo_core::library::teach::How;
    use ukoo_protocol::Mode;

    let explained = r#"{"say": "When a price ignores harm done to bystanders, the market makes too much of that thing."}"#;
    let mut room = Room::new("library-again", Abilities::default(), &[OK, explained, explained]).await;
    let words = "Markets fail when prices leave out costs that fall on other people, such as smoke from a factory.";
    let file = library::word_file(&room.folder, "f.docx", "Market failure", &[words]);
    let book = library::add(&room.store, &file, now()).unwrap().book;
    room.says("Hello.").await;
    let leaf = Leaf { book, page: 1, part: Some(1), mode: Mode::Teach, how: How::Plain };
    let mut seen = std::mem::take(&mut room.seen);
    assert!(fetch(room.parts(), &mut seen, leaf, None).await.is_ok());
    let (asked, kept) = (room.asked().len(), room.kept().len());
    assert!(fetch(room.parts(), &mut seen, leaf, None).await.is_ok());
    room.seen = seen;
    assert_eq!(room.asked().len(), asked, "no new call for the part just explained");
    assert_eq!(room.kept().len(), kept, "nor kept twice");
    let saved = Saved {
        link: format!("library:{book}/1"),
        title: "Market failure, page 1".into(),
        place: 0,
        anchor: String::new(),
        at: 0,
        offered: false,
    };
    assert_eq!(saved_leaf(&room.store, &saved).and_then(|leaf| leaf.part), Some(1), "a kept lesson goes on at its part");
}

#[tokio::test]
async fn a_lesson_passes_over_a_part_that_is_only_the_pages_number() {
    use crate::memory::library;
    use crate::talk::aloud::Leaf;
    use crate::talk::library::fetch;
    use ukoo_core::library::teach::How;
    use ukoo_protocol::Mode;

    // From a real book: its page footers were once kept as parts, and a lesson taught "2 | Chapter 1: Trade-Offs…" as one.
    const FOOT: &str = "2 | Chapter 1: Trade-Offs in Data Systems Architecture";
    let explained = r#"{"say": "Each system keeps data so its users can find it again."}"#;
    let mut room = Room::new("library-folio", Abilities::default(), &[OK, explained]).await;
    let words = ["Each system stores data for its users."; 17].join(" ");
    let file = library::word_file(&room.folder, "f.docx", "Trade-offs", &[words.as_str(), FOOT]);
    let book = library::add(&room.store, &file, now()).unwrap().book;
    let stored = room.store.book_page(book, 1).unwrap();
    assert_eq!(stored.last().map(|part| part.words.as_str()), Some(FOOT), "kept as a part of its own, as before 30 Nov");
    room.says("Hello.").await;
    let leaf = Leaf { book, page: 1, part: Some(1), mode: Mode::Teach, how: How::Plain };
    let mut seen = std::mem::take(&mut room.seen);
    let Ok((_, opened)) = fetch(room.parts(), &mut seen, leaf, None).await else { panic!("the page wasn't fetched") };
    room.seen = seen;
    let last = stored[stored.len() - 2].part;
    assert_eq!(opened.book.map(|at| at.parts), Some(last), "the lesson ends the page before its number");
}

#[tokio::test]
async fn a_quiz_on_the_same_pages_again_gives_the_same_questions() {
    use crate::memory::library;
    use crate::memory::library::shelf::QUIZ;

    let words = "Markets fail when prices leave out costs that fall on other people, such as smoke from a factory that harms the \
                 health of everyone living downwind, so the factory makes more than is good for everyone.";
    let question = format!(
        r#"{{"question": "When do markets fail?", "options": ["When prices leave out costs that fall on other people", "When every price is right", "When factories close"], "right": 0, "sentence": "{words}"}}"#
    );
    let mut room = Room::new("library-quiz", Abilities::default(), &[question.as_str(), question.as_str()]).await;
    let file = library::word_file(&room.folder, "failure.docx", "Market failure", &[words]);
    let book = library::add(&room.store, &file, now()).unwrap().book;
    room.says("Open market failure.").await;
    room.says("Quiz me.").await;
    let first = room.kept().last().map(|(_, said)| said.clone()).unwrap();
    assert!(first.starts_with("Question 1 of 1. When do markets fail?"), "{first}");
    room.says("A").await;
    assert!(room.kept().last().is_some_and(|(_, said)| said.contains("1 of 1 right")), "{:?}", room.kept().last());
    room.says("Quiz me.").await;
    assert_eq!(room.kept().last().map(|(_, said)| said.clone()), Some(first), "the same question, taken again");
    let written = room.asked().iter().filter(|asked| asked.contains("multiple-choice question")).count();
    assert_eq!(written, 1, "written once: {:?}", room.asked());
    assert_eq!(room.store.marks(book, &[QUIZ]).unwrap().len(), 1, "and kept once");
}

#[tokio::test]
async fn a_document_opened_by_voice_takes_its_questions_and_moves_until_its_closed() {
    use crate::memory::library;
    use crate::memory::library::shelf::TALK;
    use crate::talk::aloud::Source;
    use ukoo_protocol::Mode;

    let mut room = Room::new("library-desk", Abilities::default(), &[OK; 4]).await;
    let words = ["Markets fail when prices leave out costs.", "A tax on pollution puts the cost back into the price."];
    let file = library::word_file(&room.folder, "failure.docx", "Market failure", &words);
    let failure = library::add(&room.store, &file, now()).unwrap().book;
    let file = library::word_file(&room.folder, "power.docx", "Market power", &["A monopoly sets its own price."]);
    let power = library::add(&room.store, &file, now()).unwrap().book;
    library::embed_some(&room.store, &room.llama, "scripted", library::EMBED_BATCH).await.unwrap();

    room.says("Open market.").await;
    // In the shelf's order: the latest added first.
    assert_eq!(room.kept().last().map(|(_, said)| said.as_str()), Some("Which one: \"Market power\" or \"Market failure\"?"));
    room.says("The second one.").await;
    assert_eq!(room.seen.desk.as_ref().map(|desk| desk.book), Some(failure));
    assert_ne!(Some(power), room.seen.desk.as_ref().map(|desk| desk.book));

    let read = room.says("Read it to me.").await;
    assert!(matches!(read.read, Some(Source::Book(leaf)) if leaf.book == failure && leaf.mode == Mode::Read), "{:?}", read.read);
    room.says("Remember that I park on level 3.").await;
    room.says("Why do markets fail?").await;
    room.says("Close the book.").await;
    assert!(room.seen.desk.is_none());
    room.says("Why do markets fail?").await;

    let asked = room.asked();
    assert_eq!(asked.len(), 3, "the Library answered the rest: {asked:?}");
    assert!(
        asked[0].starts_with("Remember that I park") && !asked[0].contains("open in their Library"),
        "memory's, not a note: {}",
        asked[0]
    );
    assert!(asked[1].contains("open in their Library") && asked[1].contains("prices leave out costs"), "{}", asked[1]);
    assert!(!asked[2].contains("open in their Library"), "closed: {}", asked[2]);
    let talks = room.store.marks(failure, &[TALK]).unwrap();
    assert_eq!(talks.len(), 1, "the question asked with it open is kept on its page");
    assert_eq!(talks[0].body["asked"], "Why do markets fail?");
}

#[tokio::test]
async fn a_document_opened_by_voice_shows_in_the_pages_reader_until_it_closes() {
    use crate::memory::library;

    // Seen once: Fren said it was open, and the page stayed on the stage.
    let mut room = Room::new("library-reader", Abilities::default(), &[OK; 4]).await;
    let words = ["Either party may end this agreement with thirty days' notice in writing."];
    let file = library::word_file(&room.folder, "agreement.docx", "Supplier agreement", &words);
    let book = library::add(&room.store, &file, now()).unwrap().book;
    let mut sent = room.with_page().await;
    let told = |kinds: &[&str]| -> Vec<(String, i64)> { kinds.iter().map(|kind| (kind.to_string(), book)).collect() };

    room.says("Open the supplier agreement.").await;
    assert_eq!(room.kept().last().map(|(_, said)| said.as_str()), Some("It's open at page 1."));
    assert_eq!(reader_sent(&mut sent), told(&["book", "page", "open_book"]), "typed, it opens once its page is in");
    room.says("Close the document.").await;
    assert_eq!(reader_sent(&mut sent), told(&["close_book"]));

    room.says_aloud("Open the supplier agreement.", true).await;
    assert_eq!(reader_sent(&mut sent), told(&["book", "page", "open_book"]), "and said");
    room.ends_the_conversation();
    room.says("Morning.").await;
    assert_eq!(reader_sent(&mut sent), told(&["close_book"]), "opened by voice, it closes with its conversation");
    assert!(room.seen.desk.is_none());
}

#[tokio::test]
async fn the_page_is_not_told_of_a_document_it_opened_itself() {
    use crate::memory::library;
    use crate::talk::aloud::Leaf;
    use crate::talk::library::{fetch, from_page};
    use ukoo_core::library::teach::How;
    use ukoo_protocol::{FromClient, Mode};

    let mut room = Room::new("library-page-opened", Abilities::default(), &[OK; 4]).await;
    let words = ["Either party may end this agreement with thirty days' notice in writing."];
    let file = library::word_file(&room.folder, "agreement.docx", "Supplier agreement", &words);
    let book = library::add(&room.store, &file, now()).unwrap().book;
    room.says("Hello.").await;
    let mut sent = room.with_page().await;
    let told = |kinds: &[&str]| -> Vec<(String, i64)> { kinds.iter().map(|kind| (kind.to_string(), book)).collect() };

    let mut seen = std::mem::take(&mut room.seen);
    from_page(room.parts(), &mut seen, FromClient::OpenBook { book, page: None }, None).await.unwrap();
    room.seen = seen;
    assert_eq!(reader_sent(&mut sent), told(&["book", "page"]), "its own ask is answered, not opened again");
    room.ends_the_conversation();
    room.says("Morning.").await;
    assert_eq!(reader_sent(&mut sent), told(&[]), "the page shows it, so it stays open past its conversation");
    assert_eq!(room.seen.desk.as_ref().map(|desk| desk.book), Some(book));

    // A reading picked back up after a restart opens the document with no ask from the page.
    let mut seen = Seen::default();
    let leaf = Leaf { book, page: 1, part: None, mode: Mode::Read, how: How::Plain };
    assert!(fetch(room.parts(), &mut seen, leaf, None).await.is_ok());
    assert_eq!(reader_sent(&mut sent), told(&["book", "page", "open_book"]));
}

#[tokio::test]
async fn danger_to_themselves_gets_where_to_find_help_and_not_the_mind() {
    let mut room = Room::new("crisis", Abilities::default(), &[]).await;
    room.says("Honestly I just want to die.").await;
    assert!(room.asked().is_empty(), "the Mind isn't asked");
    let (_, reply) = room.kept().pop().expect("a reply");
    assert!(reply.contains("findahelpline.com") && reply.contains("I'm an AI"), "{reply}");
}

#[tokio::test]
async fn asked_if_it_is_a_person_it_says_it_is_an_ai() {
    let mut room = Room::new("human", Abilities::default(), &[]).await;
    room.says("Wait, are you a real person?").await;
    assert!(room.asked().is_empty(), "the Mind isn't asked");
    assert_eq!(room.kept().pop().map(|(_, reply)| reply).as_deref(), Some(notice::NOT_HUMAN));
}

#[tokio::test]
async fn asked_what_it_is_made_of_it_says_it_is_an_ai() {
    let mut room = Room::new("made-of", Abilities::default(), &[]).await;
    room.says("So what are you made of?").await;
    assert!(room.asked().is_empty(), "the Mind isn't asked");
    assert_eq!(room.kept().pop().map(|(_, reply)| reply).as_deref(), Some(notice::WHAT_IT_IS));
}

#[tokio::test]
async fn a_correction_opens_with_actually_when_the_mind_leaves_it_off() {
    let replies = [
        r#"{"say": "I can't browse the internet.", "do": []}"#,
        r#"{"say": "I can look things up online, in Wikipedia and the news.", "do": []}"#,
    ];
    let mut room = Room::new("corrects", Abilities::default(), &replies).await;
    room.says("Do you have internet access?").await;
    assert!(room.asked().pop().unwrap().contains("Actually, I can"), "it's asked to correct itself");
    let (_, kept) = room.kept().pop().expect("a reply");
    assert_eq!(kept, "Actually, I can look things up online, in Wikipedia and the news.", "history keeps the correction alone, led");

    let replies = [r#"{"say": "I'll text you when he arrives.", "do": []}"#, r#"{"say": "Actually, I can't send texts.", "do": []}"#];
    let mut room = Room::new("corrects-already", Abilities::default(), &replies).await;
    room.says("Text me when my brother gets here.").await;
    assert_eq!(room.kept().pop().map(|(_, reply)| reply).as_deref(), Some("Actually, I can't send texts."), "one already led stays");
}

#[tokio::test]
async fn the_first_reply_of_the_day_comes_after_saying_it_is_an_ai_and_the_next_does_not() {
    let mut room = Room::new("notice", Abilities::default(), &[OK, OK]).await;
    room.says("Morning!").await;
    let said_at = room.store.setting(notice::SAID_AT).unwrap().expect("the notice is kept as said");
    room.says("How are you?").await;
    assert_eq!(room.store.setting(notice::SAID_AT).unwrap(), Some(said_at), "not again within three hours");
}

#[tokio::test]
async fn a_voice_it_does_not_know_gets_no_private_memory_unless_the_guard_is_off() {
    let mut room = Room::new("guard", Abilities::default(), &[OK, OK, OK, OK]).await;
    room.says("I'm typing this one.").await;
    room.says_aloud("This is me talking.", true).await;
    room.says_aloud("And this is someone else.", false).await;
    assert_eq!(room.guests(), [false, false, true], "typed and the owner's voice are the owner's; another voice is a guest's");
    room.store.set_setting(people::GUARD, "off").unwrap();
    room.says_aloud("Someone else again.", false).await;
    assert_eq!(room.guests().last(), Some(&false), "with the guard off every voice is the owner's");
}

#[tokio::test]
async fn after_a_line_it_couldnt_place_the_owners_next_turn_starts_as_its_read_ahead() {
    // Once, read ahead as company, the owner's next turn read the system prompt from the profile on, and the talk.
    let mut room = Room::new("ahead-owner", Abilities::default(), &[OK, OK, OK]).await;
    room.store.set_setting(PROFILE, r#"["Otieno takes two sugars."]"#).unwrap();
    room.store.set_setting(OWNER_NAME, "Otieno").unwrap();
    room.says_aloud("I'm making tea.", true).await;
    room.says_unplaced("Want some?", true).await;
    let unplaced = room.request_for("Want some?");
    assert!(unplaced[0].1.contains("Otieno is the person you live with.") && !unplaced[0].1.contains("two sugars"), "{unplaced:?}");
    let ahead = room.read_ahead().await;
    room.says_aloud("Two sugars, as always.", true).await;
    let turn = room.request_for("Two sugars, as always.");
    assert_eq!(turn[..turn.len() - 1], ahead[..ahead.len() - 1]);
}

#[tokio::test]
async fn before_it_knows_the_owners_voice_it_reads_ahead_as_company() {
    let mut room = Room::new("ahead-company", Abilities::default(), &[OK, OK]).await;
    room.store.set_setting(PROFILE, r#"["Otieno takes two sugars."]"#).unwrap();
    room.store.set_setting(OWNER_NAME, "Otieno").unwrap();
    room.says_unplaced("Want some tea?", false).await;
    let ahead = room.read_ahead().await;
    room.says_unplaced("Two sugars, please.", false).await;
    let turn = room.request_for("Two sugars, please.");
    assert!(turn[0].1.contains("Otieno is the person you live with."), "every heard line is unplaced: {turn:?}");
    assert_eq!(turn[..turn.len() - 1], ahead[..ahead.len() - 1]);
}

#[tokio::test]
async fn forget_what_i_just_said_takes_the_line_and_the_ask_out_of_memory() {
    let mut room = Room::new("forget-said", Abilities::default(), &[OK, OK]).await;
    room.says("Hi there.").await;
    room.says("My locker code is 4471.").await;
    room.says("Forget what I just said.").await;
    let kept: Vec<String> = room.kept().into_iter().map(|(_, text)| text).collect();
    assert!(!kept.iter().any(|text| text.contains("4471") || text.contains("Forget")), "{kept:?}");
    assert!(kept.iter().any(|text| text == "Hi there."), "earlier lines stay: {kept:?}");
}

#[tokio::test]
async fn a_slip_put_right_is_counted_in_the_trace() {
    // A picture promised, and nothing shown.
    let promise = r#"{"say": "Let me find some pictures of the Simien Mountains for you.", "do": []}"#;
    let shows = Abilities { show: true, ..Abilities::default() };
    let mut room = Room::new("trace-caught", shows, &[promise, promise]).await;
    room.trace = Trace::start(&room.folder.join("memory.sqlite"), true);
    room.says("Nice.").await;
    let line: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(room.trace.path().unwrap()).unwrap()).unwrap();
    assert_eq!(line["caught"], serde_json::json!(["unkept_showing"]));
    assert_eq!(line["silent"], false);
}

#[tokio::test]
async fn left_to_pick_what_to_talk_about_it_brings_something_up() {
    // As in a talk of holds_up_in_talk: asked back "What's on your mind?" five times running.
    let reply = r#"{"say": "Here's one: what's a skill you'd learn if time didn't matter?", "do": []}"#;
    let mut room = Room::new("handed", Abilities::default(), &[reply, reply]).await;
    room.says("What's on your mind?").await;
    let asked = room.asked();
    assert!(asked.last().unwrap().contains("They left it to you what to talk about"), "{asked:?}");
    room.says("I went to the market today and it was packed, stalls everywhere and nowhere to park.").await;
    assert!(!room.asked().last().unwrap().contains("They left it to you"), "only when they leave it to Fren");
}
