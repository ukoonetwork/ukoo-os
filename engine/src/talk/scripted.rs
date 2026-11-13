//! Whole turns against a scripted Mind: the engine's real path from what's said to what's kept, with replies written
//! beforehand in place of a model's, so they run on every build.

use std::path::PathBuf;
use std::sync::atomic::Ordering;

use ukoo_core::contract::{Abilities, Body};
use ukoo_core::skills::Switch;

use crate::body::eyes::Eyes;
use crate::body::show::Lookups;
use crate::memory::plans::{NewPlan, State};
use crate::memory::store::{Speaker, Store};
use crate::mind::Mind;
use crate::mind::ollama::Client;
use crate::talk::chat::{Chose, Parts, Said, Seen, Started, VOICE_SPEED};
use crate::talk::reply::take_turn;
use crate::talk::screen::Screen;
use crate::talk::trace::Trace;

struct Room {
    folder: PathBuf,
    store: Store,
    ollama: Client,
    script: std::sync::Arc<std::sync::Mutex<crate::mind::ollama::Script>>,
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
        let (ollama, script) = Client::scripted(replies);
        let mind = Mind::new(&ollama, "scripted", Body::Nothing, can).await.unwrap();
        let (screen, lookups, trace) = (Screen::new(None, false), Lookups::new().unwrap(), Trace::start(&db, false));
        Room { store: Store::open(&db).unwrap(), folder, ollama, script, mind, screen, lookups, trace, seen: Seen::default(), eyes: None }
    }

    async fn says(&mut self, text: &str) -> Chose {
        self.answers(None, text).await
    }

    /// What's said in answer to a line Fren started, if any.
    async fn answers(&mut self, line: Option<Started>, text: &str) -> Chose {
        let parts = Parts {
            store: &self.store,
            ollama: &self.ollama,
            mind: &self.mind,
            rover: None,
            eyes: self.eyes.as_ref(),
            lookups: &self.lookups,
            mouth: None,
            embedder: "scripted",
            screen: &self.screen,
            trace: &self.trace,
        };
        take_turn(parts, &mut self.seen, &Said::typed(text.to_string(), true), line, false).await.unwrap()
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
        let script = self.script.lock().unwrap();
        script.sent.iter().filter_map(|sent| sent.last().filter(|(role, _)| *role == "user").map(|(_, content)| content.clone())).collect()
    }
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
    assert!(room.asked()[0].contains("(You'll remind them in 20 minutes"), "{:?}", room.asked());
    room.says("No, in half an hour.").await;
    let moved = room.store.plan(plan.id).unwrap().unwrap();
    assert!((moved.due_at - now() - 30 * 60).abs() <= 60, "{moved:?}");
    assert!(room.asked()[1].contains("again in 30 minutes"), "{:?}", room.asked());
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
async fn a_look_puts_its_photo_on_the_face_page() {
    let replies = [r#"{"say": "Let me look.", "do": [{"skill": "look"}]}"#, "A red cup on a desk.", r#"{"say": "A red cup.", "do": []}"#];
    let mut room = Room::new("look", Abilities { see: true, ..Abilities::default() }, &replies).await;
    let photo = room.folder.join("photo.jpg");
    std::fs::write(&photo, b"jpeg").unwrap();
    room.eyes = Some(Eyes::new("scripted", Some(photo)));
    room.says("Show me a picture of me.").await;
    assert_eq!(room.screen.shown.load(Ordering::SeqCst), 1);
    assert_eq!(room.kept()[1], (Speaker::Ukoo, "Let me look. A red cup.".to_string()));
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
