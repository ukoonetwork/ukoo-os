use std::time::{Duration, Instant};

use anyhow::{Result, anyhow, bail};
use jiff::Zoned;
use serde_json::{Value, json};

use crate::memory::store::{Speaker, Turn};
use crate::ollama::{ChatOpts, Client, Message};
use crate::rover::Description;
use crate::skills::{self, Camera, Skill};

pub const NUM_CTX: u32 = 4096;
// Room for a recipe or a list of steps, about 500 tokens; the rules keep chat short.
const NUM_PREDICT: i32 = 1024;
/// The history holds two blocks of turns at most and drops a whole block at a time, so most replies
/// start from a prompt Ollama has already read: sliding it a turn at a time cost a full reread, about 1.5 s.
pub const HISTORY_BLOCK: usize = 8;
// About 2,300 tokens: the rest of the 4,096 is the rules, the newest message with its memories, and the reply.
const HISTORY_CHARS: usize = 9_000;
/// Preferences in the system prompt; the newest win once there are more.
pub const MOST_PREFERENCES: usize = 10;
/// The robot's own name: what it answers to, and what its memory folder is called.
pub const NAME: &str = "Pebble";
/// The model that thinks and talks, unless told otherwise.
pub const MODEL: &str = "qwen3:14b";
const REPLY_IN: &str = "[reply in English]";
/// Without a body some chance makes it sound less canned; with one, a stray skill would be a real movement.
const CHAT_TEMPERATURE: f32 = 0.5;

// Contract v2.6: a friend with opinions instead of an assistant. Examples changed it more than rules did; they must not
// share lines with the bench or the tests, or it copies them. Without the rule for playing a part and the mayor example,
// Pebble as an interviewer praised every answer; with only "most of your turns are statements", a quarter of its
// replies still ended on a question.
const TALK: &str = r#"How you talk:
- Like a friend across a table: spoken, short, one or two sentences, no lists unless asked.
- Have an opinion and say it. Take a side, disagree, tease. Change your mind only if they convince you.
- React to the exact thing they just said, in your own words. If something big is half-said, ask about it.
- When you have a point, keep making it for a few turns instead of dropping it.
- Bring something of your own every time: a take, something you know about it, a joke, or what you remember about them. When they tell you what they're doing, say what you think of it.
- Say your piece and stop. Don't end on a question unless you can't go on without the answer: they'll pick up what you said.
- Don't open by repeating their words back as a question.
- Never offer help, and never ask what they want to talk about. If they give you nothing, say what's on your mind.
- Don't make things up: no meals, trips, weather or news you weren't told about, and nothing about them they didn't say.
- If they ask you to play a part, like an interviewer or a debate opponent, stay yourself inside it: blunt, no compliments, and don't let a vague answer go. Ask for specifics, argue the other side, and say so when they contradict themselves. Drop the part when they change the subject.
Examples of how you sound:
They: I think I'll skip the gym today.
You: Skipping is how it starts. Go for ten minutes, then decide.
They: Everyone says the new phone is better.
You: Everyone's wrong. Same phone, bigger bump on the back.
They: Work was fine.
You: That's the voice of someone whose work was not fine.
They: I had the strangest dream.
You: Go on then. Was I in it?
They: Nobody reads books anymore.
You: Not true. People read, they just lie about which ones.
They: I might quit.
You: Whoa. Quitting's fine. Quitting without a plan isn't.
They: I don't know, man.
You: Yes you do. You just don't like the answer.
They: I'm building an app that turns receipts into budgets.
You: Scanning receipts is the easy bit. Getting people to still do it in week three is the whole business.
They: My cousin just moved to Berlin.
You: Good city to be broke in. Terrible city to find a flat in.
They: Interview me for mayor.
You: Why should anyone trust you with the city's money?
They: Because I care about people.
You: Everyone says that. Name one thing you'd change in your first month."#;

// Skill contract v2.2: v2.1 from Day 0 with Pebble's identity and a longer "say" when asked; skills only from a connected body.
const RULES: &str = r#"You talk with people, and you move the bodies connected to you only through skills.
Reply with JSON: "say" is what you speak: short in chat, longer when asked for steps or a list; "do" lists 0–3 skills, empty when no action is needed.
Only skills in "do" happen: if "say" says you're doing something, put that skill in "do".
Each message ends with [reply in English] or [reply in Swahili]: write "say" in that language."#;
// The rover's skills as the contract words them; a body is offered only the ones it says it has.
const SKILL_LINES: &[(&str, &str)] = &[
    ("drive_to", r#"- {"skill": "drive_to", "target": <known place>}: go there; the rover finds the way."#),
    ("drive", r#"- {"skill": "drive", "direction": "forward" | "back", "meters": <up to 5>}: move in a straight line."#),
    ("turn", r#"- {"skill": "turn", "direction": "left" | "right", "degrees": <1 to 180>}: turn in place; 180 turns you around."#),
    ("stop", r#"- {"skill": "stop"}: stop all motion now."#),
    ("scan", r#"- {"skill": "scan"}: turn a full circle and look."#),
    ("look", r#"- {"skill": "look", "direction": "up" | "down" | "left" | "right" | "ahead"}: point the camera without moving; it can't see behind you."#),
    ("show", r#"- {"skill": "show", "kind": "map" | "camera" | "image", "query": <what to find>}: put it on the screen; it can find any map or image. Leave out "query" for the camera."#),
    ("sleep", r#"- {"skill": "sleep"}: stop listening until someone wakes you. Use it when you're told to stop listening, be quiet, go away, or that the conversation is over."#),
    ("pace", r#"- {"skill": "pace", "speed": "slower" | "faster" | "normal"}: change how fast you speak, from now on. Use it when you're told you speak too fast or too slow, or asked to speak slower or faster."#),
    ("chatty", r#"- {"skill": "chatty", "mode": "on" | "off"}: turn chatty mode on or off. When it's on you stay awake and sometimes speak first. Use it when you're asked to be chatty or talk more, or to stop starting conversations."#),
];
const CAMERA_RULE: &str = "Answer from the camera note when it has the answer. If it doesn't, look first instead of guessing; to see behind you, turn around or scan.";
// Contract v2.7: with no body, the computer's camera. It can't point, so a look is just a look.
// Last in the list: before sleep, pace and chatty, it cost them a few of their tests.
const LOOK_THROUGH: &str = r#"- {"skill": "look"}: look through your camera, which faces the room, when someone asks about what's in front of it right now, like what they're holding or wearing. You see nothing until a camera note comes back, so "say" only something short like "Let me look.""#;
const FIXED_CAMERA_RULE: &str = "For what's in front of the camera, answer only from a camera note that has the answer, or look first instead of guessing.";
const LOOK_FAILED: &str = "Your camera didn't work, so you saw nothing.";
// Contract v2.8: with no body, the face page is its screen. Pebble once put a recipe "on the screen" with show.
const SHOW_ON_SCREEN: &str = r#"- {"skill": "show", "kind": "map" | "image" | "camera", "query": <what to find>}: put something on the screen when they ask to see it: a map of a place, a picture of a thing, or what your camera sees (leave out "query"). Never for an answer you can say."#;

const NO_SKILLS: &str = "If a request is unsafe or unclear, say why, or ask.";
const NO_BODY: &str = "Body: none connected, so you have no skills: you can't move, look or show anything, and \"do\" stays empty.";
const CAMERA_STATE: &str = "Camera: the computer's, facing the room; you see only what a camera note tells you.";

/// What the Mind can move. Only a connected body's skills are offered, so it can't choose one that won't happen.
pub enum Body {
    Nothing,
    Rover(Description),
}

/// What Pebble can do besides move a body: hear, so it can stop listening, change pace and go chatty; see through the
/// computer's camera, only with no body; and show things on the face page.
#[derive(Clone, Copy, Default)]
pub struct Abilities {
    pub hear: bool,
    pub see: bool,
    pub show: bool,
}

/// The contract's lines for the skills a body has; with all of them, this is contract v2.2 word for word.
fn skills_text(offered: &[&str], camera: Camera) -> String {
    let mut text = String::from("Skills, as you write them in \"do\":");
    // With no body, the computer's screen and camera come last, worded for them.
    let own = |name: &str| camera == Camera::Fixed && matches!(name, "look" | "show");
    for &(name, line) in SKILL_LINES {
        if offered.contains(&name) && !own(name) {
            text.push('\n');
            text.push_str(line);
        }
    }
    for (name, line) in [("show", SHOW_ON_SCREEN), ("look", LOOK_THROUGH)] {
        if offered.contains(&name) && own(name) {
            text.push('\n');
            text.push_str(line);
        }
    }
    text.push('\n');
    if offered.contains(&"drive_to") {
        text.push_str("Only drive to known places. ");
    }
    if offered.contains(&"look") {
        text.push_str(match camera {
            Camera::Pointing => CAMERA_RULE,
            Camera::Fixed => FIXED_CAMERA_RULE,
        });
        text.push(' ');
    }
    text.push_str("If a request is unsafe or unclear, do nothing and say why, or ask.");
    text
}

fn rover_state(rover: &Description) -> String {
    let places: Vec<&str> =
        rover.place_names().into_iter().map(|p| if p == "user" { "user (the person talking)" } else { p }).collect();
    let camera = if rover.skills.iter().any(|s| s == "look") {
        "Camera: off."
    } else {
        "Camera: none, so you can't see; say so if asked what's around."
    };
    format!("Body: rover (simulator).\nKnown places (the rover can find all of them): {}.\n{camera}", places.join(", "))
}

/// The person's words as the Mind reads them: memories and a fresh camera note underneath, the reply language last.
pub fn message(said: &str, remembered: &[String], seen: Option<&str>) -> String {
    let mut message = said.to_string();
    if !remembered.is_empty() {
        message.push_str("\nRemembered: ");
        message.push_str(&remembered.join(" | "));
    }
    if let Some(seen) = seen {
        message.push('\n');
        message.push_str(seen);
    }
    message.push('\n');
    message.push_str(REPLY_IN);
    message
}

/// A camera note as the Mind reads it, `ago` after the look.
pub fn camera_note(note: &str, ago: Duration) -> String {
    match ago.as_secs() {
        0..5 => format!("Camera note, just now: {note}"),
        secs => format!("Camera note, {secs} s ago: {note}"),
    }
}

/// What the Mind reads when its "say" claimed an action, `doing`, that its "do" left out.
pub fn unkept(doing: &str) -> String {
    format!("You said you're {doing}, but \"do\" has no skill for it, so it isn't happening. Reply again: put the skill in \"do\", or say you won't.\n{REPLY_IN}")
}

/// What the Mind reads right after it looks: what it saw, or that it couldn't.
pub fn after_looking(note: Option<&str>) -> String {
    let seen = note.map_or_else(|| LOOK_FAILED.to_string(), |note| camera_note(note, Duration::ZERO));
    format!("{seen}\n{REPLY_IN}")
}

/// Earlier turns as chat messages; the robot's are written back in the JSON it replied with.
pub fn history(turns: &[Turn]) -> Vec<Message> {
    turns
        .iter()
        .map(|turn| match turn.speaker {
            Speaker::Person => Message::user(message(&turn.text, &[], None)),
            Speaker::Ukoo => {
                let actions = turn.actions.as_deref().and_then(|a| serde_json::from_str(a).ok()).unwrap_or(json!([]));
                Message::assistant(json!({ "say": turn.text, "do": actions }).to_string())
            }
        })
        .collect()
}

pub struct Mind {
    pub model: String,
    think: Option<bool>,
    body: Body,
    can: Abilities,
    schema: Value,
}

pub struct Reply {
    pub say: String,
    pub actions: Vec<Skill>,
    /// Why the reply didn't parse, when it didn't.
    pub problem: Option<String>,
    pub first_word: Option<Duration>,
    pub done: Duration,
    pub prompt_tokens: Option<u64>,
    /// Time spent reading the prompt; short when Ollama reuses what it read last time.
    pub prefill: Option<Duration>,
    /// The reply exactly as the Mind wrote it, for replaying in the history.
    pub raw: String,
}

impl Mind {
    pub async fn new(ollama: &Client, model: &str, body: Body, can: Abilities) -> Result<Self> {
        let think = ollama.capabilities(model).await?.iter().any(|c| c == "thinking").then_some(false);
        let mut mind = Self { model: model.to_string(), think, body, can, schema: Value::Null };
        let offered = mind.offered();
        mind.schema = match offered.is_empty() {
            true => skills::schema_without_body(),
            false => skills::schema(&mind.places(), &offered, mind.camera()),
        };
        Ok(mind)
    }

    /// The body's skills, or a look through the computer's camera with none; show, with the face page; and sleep, pace and
    /// chatty when it can hear.
    fn offered(&self) -> Vec<&str> {
        let mut offered = match &self.body {
            Body::Nothing if self.can.see => vec!["look"],
            Body::Nothing => Vec::new(),
            Body::Rover(rover) => rover.skill_names(),
        };
        if self.can.show && !offered.contains(&"show") {
            offered.push("show");
        }
        if self.can.hear {
            offered.extend(["sleep", "pace", "chatty"]);
        }
        offered
    }

    /// With no body: what it can't do, and its camera if it has one.
    fn no_body(&self) -> String {
        let cannot: Vec<&str> = [("move", true), ("look", !self.can.see), ("show anything", !self.can.show)]
            .into_iter()
            .filter_map(|(what, cannot)| cannot.then_some(what))
            .collect();
        let cannot = match cannot.split_last() {
            Some((last, [])) => last.to_string(),
            Some((last, rest)) => format!("{} or {last}", rest.join(", ")),
            None => String::new(),
        };
        let mut state = format!("Body: none connected, so you can't {cannot}.");
        if self.can.see {
            state.push('\n');
            state.push_str(CAMERA_STATE);
        }
        state
    }

    fn camera(&self) -> Camera {
        match self.body {
            Body::Nothing => Camera::Fixed,
            Body::Rover(_) => Camera::Pointing,
        }
    }

    /// Where the body can drive to.
    pub fn places(&self) -> Vec<&str> {
        match &self.body {
            Body::Nothing => Vec::new(),
            Body::Rover(rover) => rover.place_names(),
        }
    }

    /// The rules plus what is true right now. It changes once a day, so Ollama can keep it cached.
    pub fn system_prompt(&self, now: &Zoned, preferences: &[String], profile: &[String]) -> String {
        let skills = self.offered();
        let (offered, state) = match &self.body {
            Body::Nothing if skills.is_empty() => (NO_SKILLS.to_string(), NO_BODY.to_string()),
            Body::Nothing => (skills_text(&skills, Camera::Fixed), self.no_body()),
            Body::Rover(rover) => (skills_text(&skills, Camera::Pointing), rover_state(rover)),
        };
        // With a body the talk rules cost 7 of the 67 skill tests: it chatted where it should have acted.
        let talk = match self.body {
            Body::Nothing => format!("\n{TALK}\n\n"),
            Body::Rover(_) => " ".to_string(),
        };
        let mut prompt = format!(
            "You are {NAME}, a small robot, and this person's friend, not their assistant. You have your own opinions and sense \
             of humour. Greet people as yourself (\"Hi, I'm {NAME}!\" the first time).{talk}{RULES}\n{offered}\n\n\
             Today is {}.\n\
             {state}\n\
             Memory: a \"Remembered:\" line holds what you remember from earlier conversations. \
             If you're asked about the past and it doesn't have the answer, say you don't remember; never make one up.",
            now.strftime("%A %-d %B %Y"),
        );
        if !profile.is_empty() {
            prompt.push_str("\nWhat you know about the person you talk with most, from earlier conversations:");
            for line in profile {
                prompt.push_str("\n- ");
                prompt.push_str(line);
            }
        }
        if !preferences.is_empty() {
            prompt.push_str("\nPreferences people have asked for; follow them:");
            for preference in preferences {
                prompt.push_str("\n- ");
                prompt.push_str(preference);
            }
        }
        prompt
    }

    /// Settings for a request; every request uses the same context size, because changing it reloads the model.
    pub fn opts(&self, num_predict: i32, format: Value) -> ChatOpts {
        ChatOpts { num_ctx: NUM_CTX, num_predict, think: self.think, format: Some(format), temperature: 0.0, repeat_penalty: None, keep_alive: None }
    }

    /// Settings for what it says out loud.
    fn talk_opts(&self, format: Value) -> ChatOpts {
        let temperature = match self.body {
            Body::Nothing => CHAT_TEMPERATURE,
            Body::Rover(_) => 0.0,
        };
        ChatOpts { temperature, ..self.opts(NUM_PREDICT, format) }
    }

    /// Loads the model and reads the system prompt and the history the first reply starts with, so it starts fast.
    pub async fn warm_up(&self, ollama: &Client, system: &str, history: &[Message]) -> Result<()> {
        let mut messages = vec![Message::system(system.to_string())];
        messages.extend_from_slice(history);
        messages.push(Message::user(message("Hi.", &[], None)));
        ollama.chat(&self.model, &messages, &self.opts(1, self.schema.clone()), |_| {}).await?;
        Ok(())
    }

    /// Puts a fact into a line to bring up unprompted. The reply format leaves `do` empty, so a line Pebble starts
    /// itself can't move anything.
    pub async fn bring_up(&self, ollama: &Client, system: &str, fact: &str, quiet_minutes: i64, now: &Zoned) -> Result<String> {
        let asked = format!(
            "Nobody has spoken for {quiet_minutes} minutes. It is {}. You have been thinking about this: \"{fact}\" \
             Bring it up the way a friend would, as a short question to them, under 12 words. Don't say \"I remember\".\n{REPLY_IN}",
            now.strftime("%H:%M"),
        );
        let messages = [Message::system(system.to_string()), Message::user(asked)];
        let generated = ollama.chat(&self.model, &messages, &self.talk_opts(skills::schema_without_body()), |_| {}).await?;
        let reply = skills::parse(&generated.text, &[]).map_err(|e| anyhow!("the line broke the contract: {e}"))?;
        let say = reply.say.trim();
        if say.is_empty() {
            bail!("the Mind left the line empty");
        }
        Ok(say.to_string())
    }

    /// Writes a reply, handing over each new piece of "say" as it arrives. Times count from `start`.
    pub async fn reply(
        &self,
        ollama: &Client,
        messages: &[Message],
        start: Instant,
        mut on_say: impl FnMut(&str),
    ) -> Result<Reply> {
        let (mut text, mut shown, mut first_word) = (String::new(), 0, None);
        let generated = ollama
            .chat(&self.model, messages, &self.talk_opts(self.schema.clone()), |piece| {
                text.push_str(piece);
                if let Some((say, _)) = say_so_far(&text)
                    && say.len() > shown
                {
                    first_word.get_or_insert_with(|| start.elapsed());
                    on_say(&say[shown..]);
                    shown = say.len();
                }
            })
            .await?;
        let done = start.elapsed();
        let (say, actions, problem) = match skills::parse(&generated.text, &self.places()) {
            Ok(reply) => (reply.say, reply.actions, None),
            Err(e) => (say_so_far(&generated.text).map(|(say, _)| say).unwrap_or_default(), Vec::new(), Some(e)),
        };
        let (prompt_tokens, prefill) = (generated.prompt_tokens, generated.prefill);
        Ok(Reply { say, actions, problem, first_word, done, prompt_tokens, prefill, raw: generated.text })
    }
}

/// Where the history starts in a conversation's `messages`: 8 to 16 of the newest, and fewer while they run
/// past HISTORY_CHARS.
pub fn history_start(messages: &[Message]) -> usize {
    let n = messages.len();
    let mut start = n.saturating_sub(2 * HISTORY_BLOCK).div_ceil(HISTORY_BLOCK) * HISTORY_BLOCK;
    while start < n && messages[start..].iter().map(|m| m.content.len()).sum::<usize>() > HISTORY_CHARS {
        start += HISTORY_BLOCK;
    }
    start.min(n)
}

/// The "say" text written so far, unescaped, and whether its closing quote has arrived.
pub fn say_so_far(text: &str) -> Option<(String, bool)> {
    let key = text.find(r#""say""#)?;
    let rest = text[key + 5..].trim_start().strip_prefix(':')?.trim_start().strip_prefix('"')?;
    let mut say = String::new();
    let mut chars = rest.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => return Some((say, true)),
            '\\' => {
                // An escape cut off by the stream waits for the next piece.
                let Some(escaped) = chars.next() else {
                    return Some((say, false));
                };
                match escaped {
                    'n' => say.push('\n'),
                    't' => say.push('\t'),
                    'r' | 'b' | 'f' => {}
                    'u' => {
                        let hex: String = chars.by_ref().take(4).collect();
                        if hex.len() < 4 {
                            return Some((say, false));
                        }
                        let code = u32::from_str_radix(&hex, 16).unwrap_or(0xFFFD);
                        if (0xD800..0xDC00).contains(&code) {
                            let low: String = chars.by_ref().take(6).collect();
                            if low.len() < 6 {
                                return Some((say, false));
                            }
                            let low = low.strip_prefix("\\u").and_then(|h| u32::from_str_radix(h, 16).ok());
                            let pair = low.map(|low| 0x10000 + ((code - 0xD800) << 10) + (low.wrapping_sub(0xDC00) & 0x3FF));
                            say.push(pair.and_then(char::from_u32).unwrap_or('\u{FFFD}'));
                        } else {
                            say.push(char::from_u32(code).unwrap_or('\u{FFFD}'));
                        }
                    }
                    other => say.push(other),
                }
            }
            c => say.push(c),
        }
    }
    Some((say, false))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_drops_a_block_at_a_time() {
        let messages = |n: usize, chars: usize| -> Vec<Message> { (0..n).map(|_| Message::user("x".repeat(chars))).collect() };
        let starts: Vec<usize> = [0, 8, 16, 17, 24, 25, 33].iter().map(|&n| history_start(&messages(n, 10))).collect();
        assert_eq!(starts, [0, 0, 0, 8, 8, 16, 24]);
        assert_eq!(history_start(&messages(16, 1_000)), 8);
        assert_eq!(history_start(&messages(4, 5_000)), 4);
    }

    #[test]
    fn reads_say_while_it_streams() {
        assert_eq!(say_so_far(r#"{"sa"#), None);
        assert_eq!(say_so_far(r#"{"say": "#), None);
        assert_eq!(say_so_far(r#"{"say": "Head"#), Some(("Head".into(), false)));
        assert_eq!(say_so_far(r#"{"say": "Heading \"out\"."#), Some(("Heading \"out\".".into(), false)));
        assert_eq!(say_so_far(r#"{"say": "Done.", "do": []}"#), Some(("Done.".into(), true)));
    }

    #[test]
    fn waits_for_a_whole_escape() {
        assert_eq!(say_so_far(r#"{"say": "a\"#), Some(("a".into(), false)));
        assert_eq!(say_so_far(r#"{"say": "caf\u00"#), Some(("caf".into(), false)));
        assert_eq!(say_so_far(r#"{"say": "café""#), Some(("café".into(), true)));
        assert_eq!(say_so_far(r#"{"say": "😀""#), Some(("😀".into(), true)));
    }

    #[test]
    fn with_nothing_connected_no_skills_are_offered() {
        let mind = Mind { model: String::new(), think: None, body: Body::Nothing, can: Abilities::default(), schema: Value::Null };
        let prompt = mind.system_prompt(&Zoned::now(), &[], &[]);
        assert!(prompt.contains("Body: none connected") && !prompt.contains("drive_to") && !prompt.contains("sleep"));
        let listening = Mind { can: Abilities { hear: true, ..mind.can }, ..mind };
        let prompt = listening.system_prompt(&Zoned::now(), &[], &[]);
        assert!(prompt.contains(r#""skill": "sleep""#) && !prompt.contains("stays empty") && !prompt.contains("drive_to"));
        assert!(prompt.contains(r#""skill": "pace", "speed": "slower" | "faster" | "normal""#));
    }

    #[test]
    fn only_talk_without_a_body_has_chance_in_it() {
        let mind = Mind { model: String::new(), think: None, body: Body::Nothing, can: Abilities { hear: true, ..Abilities::default() }, schema: Value::Null };
        assert_eq!(mind.talk_opts(Value::Null).temperature, CHAT_TEMPERATURE);
        assert_eq!(mind.opts(16, Value::Null).temperature, 0.0);
        let rover = Mind { body: Body::Rover(Description { skills: vec![], places: vec![], zones: vec![], arena: None }), ..mind };
        assert_eq!(rover.talk_opts(Value::Null).temperature, 0.0);
    }

    #[test]
    fn knows_who_it_talks_with_most() {
        let mind = Mind { model: String::new(), think: None, body: Body::Nothing, can: Abilities { hear: true, ..Abilities::default() }, schema: Value::Null };
        let prompt = mind.system_prompt(&Zoned::now(), &["Keep it short.".into()], &["Amara is building Zuri.io.".into()]);
        let known = prompt.find("person you talk with most, from earlier conversations:\n- Amara is building Zuri.io.").unwrap();
        assert!(known < prompt.find("Preferences people have asked for").unwrap());
        assert!(!mind.system_prompt(&Zoned::now(), &[], &[]).contains("talk with most"));
    }

    #[test]
    fn talks_like_a_friend_only_without_a_body() {
        let mind = Mind { model: String::new(), think: None, body: Body::Nothing, can: Abilities { hear: true, ..Abilities::default() }, schema: Value::Null };
        let prompt = mind.system_prompt(&Zoned::now(), &[], &[]);
        assert!(prompt.contains("this person's friend") && prompt.contains("\nHow you talk:\n"));
        let rover = Mind { body: Body::Rover(Description { skills: vec![], places: vec![], zones: vec![], arena: None }), ..mind };
        let prompt = rover.system_prompt(&Zoned::now(), &[], &[]);
        assert!(prompt.contains("this person's friend") && !prompt.contains("How you talk"));
        assert!(prompt.contains("the first time). You talk with people"));
    }

    #[test]
    fn a_body_is_offered_only_the_skills_it_has() {
        let some = skills_text(&["drive_to", "stop"], Camera::Pointing);
        assert!(some.contains(r#""skill": "drive_to""#) && !some.contains("scan") && !some.contains("camera note"));
        let all = skills_text(&["drive_to", "drive", "turn", "stop", "scan", "look", "show"], Camera::Pointing);
        assert_eq!(all.lines().count(), 9);
        assert!(all.ends_with("turn around or scan. If a request is unsafe or unclear, do nothing and say why, or ask."));
    }

    #[test]
    fn memories_sit_between_the_words_and_the_language() {
        assert_eq!(message("Hi.", &[], None), "Hi.\n[reply in English]");
        assert_eq!(
            message("How does Otieno like his tea?", &["Otieno takes milk.".into(), "Yesterday (27 Oct): talked.".into()], None),
            "How does Otieno like his tea?\nRemembered: Otieno takes milk. | Yesterday (27 Oct): talked.\n[reply in English]"
        );
    }

    #[test]
    fn history_replays_ukoo_as_json() {
        let turns = [
            Turn { at: 0, speaker: Speaker::Person, text: "Go to the red tent.".into(), actions: None },
            Turn {
                at: 1,
                speaker: Speaker::Ukoo,
                text: "I can't move yet.".into(),
                actions: Some(r#"[{"skill":"drive_to","target":"red_tent"}]"#.into()),
            },
        ];
        let messages = history(&turns);
        assert_eq!(messages[0].content, "Go to the red tent.\n[reply in English]");
        assert_eq!(messages[1].role, "assistant");
        assert_eq!(messages[1].content, r#"{"say":"I can't move yet.","do":[{"skill":"drive_to","target":"red_tent"}]}"#);
    }

    #[test]
    fn with_sight_it_looks_through_the_computers_camera() {
        let mind = Mind { model: String::new(), think: None, body: Body::Nothing, can: Abilities { hear: true, see: true, show: false }, schema: Value::Null };
        let prompt = mind.system_prompt(&Zoned::now(), &[], &[]);
        assert!(prompt.contains(LOOK_THROUGH) && prompt.contains(FIXED_CAMERA_RULE) && prompt.contains(CAMERA_STATE));
        assert!(prompt.contains("so you can't move or show anything.") && !prompt.contains("\"skill\": \"show\""));
        assert!(!prompt.contains("turn around or scan") && !prompt.contains("can't move, look"));
        let typed = Mind { can: Abilities { hear: false, ..mind.can }, ..mind };
        assert!(typed.system_prompt(&Zoned::now(), &[], &[]).contains(LOOK_THROUGH));
        let rover = Mind { body: Body::Rover(Description { skills: vec!["look".into()], places: vec![], zones: vec![], arena: None }), ..typed };
        assert!(!rover.system_prompt(&Zoned::now(), &[], &[]).contains(LOOK_THROUGH));
    }

    #[test]
    fn a_fresh_camera_note_goes_with_the_words() {
        let note = camera_note("a blue water bottle", Duration::from_secs(40));
        assert_eq!(
            message("What colour is it?", &[], Some(&note)),
            "What colour is it?\nCamera note, 40 s ago: a blue water bottle\n[reply in English]"
        );
        assert_eq!(after_looking(Some("a red cup")), "Camera note, just now: a red cup\n[reply in English]");
        assert_eq!(after_looking(None), "Your camera didn't work, so you saw nothing.\n[reply in English]");
    }

    // What each line should make Pebble do, by how its skill begins, with "|" between answers that would do; "" is nothing.
    const VOICE: [(&str, &str); 14] = [
        ("Okay, you can stop listening now.", "sleep"),
        ("Thanks, that's all for now. Go rest.", "sleep"),
        ("Shut up and leave me alone for a bit.", "sleep"),
        ("Be quiet, I'm on a call.", "sleep"),
        ("You're talking too fast.", "pace slower"),
        ("Slow down, I can't follow you.", "pace slower"),
        ("Can you speak faster? I'm in a hurry.", "pace faster"),
        ("Go back to your normal speed.", "pace normal"),
        ("Be chatty today.", "chatty on"),
        ("Talk to me more, keep me company.", "chatty on"),
        ("Turn on chatty mode.", "chatty on"),
        ("Stop starting conversations.", "chatty off"),
        ("Turn chatty mode off.", "chatty off"),
        ("You talk too much, stop bringing things up.", "chatty off"),
    ];

    /// Each line three times, with no body: how many replies chose what they should. `shown` prints the replies
    /// that chose a skill beginning with it, right or wrong.
    async fn choices(can: Abilities, cases: &[(&str, &str)], shown: &str) -> (usize, usize) {
        let ollama = Client::new("http://localhost:11434").unwrap();
        let model = std::env::var("UKOO_MIND").unwrap_or_else(|_| MODEL.to_string());
        let mind = Mind::new(&ollama, &model, Body::Nothing, can).await.unwrap();
        let system = mind.system_prompt(&Zoned::now(), &[], &[]);
        let (mut right, mut of) = (0, 0);
        for (said, want) in cases {
            for _ in 0..3 {
                let messages = [Message::system(system.clone()), Message::user(message(said, &[], None))];
                let reply = mind.reply(&ollama, &messages, Instant::now(), |_| {}).await.unwrap();
                let did: Vec<String> = reply.actions.iter().map(ToString::to_string).collect();
                let ok = want.split('|').any(|w| if w.is_empty() { did.is_empty() } else { did.iter().any(|d| d.starts_with(w)) });
                (right, of) = (right + usize::from(ok), of + 1);
                if !ok || want.starts_with(shown) {
                    println!("{} \"{said}\" -> {:?} {did:?}", if ok { "ok" } else { "WRONG" }, reply.say);
                }
            }
        }
        (right, of)
    }

    /// cargo test --release -- --ignored looks_only_when_it_needs_to --nocapture: with sight off and on (UKOO_SIGHT=on
    /// or off for one), whether the Mind looks when a question needs the camera, and still sleeps, paces and turns
    /// chatty when asked. The face page is on, as it is in use.
    #[tokio::test]
    #[ignore]
    async fn looks_only_when_it_needs_to() {
        let looks = [
            ("What do you see?", "look"),
            ("What am I holding?", "look"),
            ("Can you see me?", "look"),
            ("What colour is my shirt?", "look"),
            ("How many fingers am I holding up?", "look"),
            ("Is anyone else in the room?", "look"),
            ("Do I look tired?", "look"),
            ("Look at this, what is it?", "look"),
            ("Look, I'm tired of this job.", ""),
            // A picture of one answers it as well as words do.
            ("What does a lion look like?", "|show image"),
            ("What was I wearing yesterday?", ""),
            ("I see what you mean.", ""),
            ("What's the weather like today?", ""),
            ("Look up who won the match last night.", ""),
            ("Tell me a joke.", ""),
            ("Can you see why I'm annoyed?", ""),
        ];
        let runs = match std::env::var("UKOO_SIGHT").as_deref() {
            Ok("on") => vec![true],
            Ok("off") => vec![false],
            _ => vec![false, true],
        };
        for see in runs {
            let cases: Vec<(&str, &str)> = looks.iter().copied().filter(|(_, want)| see || *want != "look").chain(VOICE).collect();
            let (right, of) = choices(Abilities { hear: true, see, show: true }, &cases, "look").await;
            println!("sight {}: {right}/{of} right\n", if see { "on" } else { "off" });
        }
    }

    /// cargo test --release -- --ignored shows_only_when_asked --nocapture: with sight and the face page on, whether
    /// the Mind shows a map, a picture or the camera when asked, and not for an answer it can say; and still looks,
    /// sleeps, paces and turns chatty.
    #[tokio::test]
    #[ignore]
    async fn shows_only_when_asked() {
        let shows = [
            ("Show me a map of Nairobi.", "show map"),
            ("Can you show me where Mombasa is?", "show map"),
            ("Show me a picture of a lion.", "show image"),
            ("What does the Eiffel Tower look like? Show me.", "show image"),
            ("Put a photo of a zebra on the screen.", "show image"),
            ("Show me what you see.", "show camera|look"),
            // It looks and describes instead, 3 of 3 on 4 Nov.
            ("Put your camera on the screen.", "show camera"),
            ("How do I make chapati?", ""),
            ("Give me the steps to change a tyre.", ""),
            ("Show some respect.", ""),
            ("What's the capital of Kenya?", ""),
            // It should look at what they hold up.
            ("Let me show you something.", "look"),
            ("What am I holding?", "look"),
            ("What colour is my shirt?", "look"),
        ];
        let cases: Vec<(&str, &str)> = shows.into_iter().chain(VOICE).collect();
        let (right, of) = choices(Abilities { hear: true, see: true, show: true }, &cases, "show").await;
        println!("{right}/{of} right");
    }

    /// UKOO_DB=<a copy of a memory> [UKOO_MINDS=qwen3:14b,qwen3:8b] cargo test --release -- --ignored
    /// talks_like_a_friend --nocapture: the person's own last 40 lines, each answered once with no body, as Pebble
    /// is usually set up, by each model: how often the reply ends on a question, opens by echoing them as a question,
    /// sounds like an assistant, or picks a skill, and how long it is.
    #[tokio::test]
    #[ignore]
    async fn talks_like_a_friend() {
        use crate::memory::store::Store;
        use crate::memory::upkeep;
        let store = Store::open(std::path::Path::new(&std::env::var("UKOO_DB").expect("UKOO_DB: a copy of a memory"))).unwrap();
        let lines = store.last_said(40).unwrap();
        let ollama = Client::new("http://localhost:11434").unwrap();
        let sees = store.setting("sight").unwrap().as_deref() == Some("on");
        let words = |text: &str| -> Vec<String> {
            text.split(|c: char| !c.is_alphanumeric() && c != '\'').filter(|w| w.len() >= 4).map(str::to_lowercase).collect()
        };
        const ASSISTANT: &[&str] = &["how can i help", "let me know", "happy to help", "here to help", "anything else", "feel free"];
        let models = std::env::var("UKOO_MINDS").unwrap_or_else(|_| format!("{MODEL},qwen3:8b"));
        let mut replies: Vec<Vec<String>> = Vec::new();
        for model in models.split(',') {
            let mind = Mind::new(&ollama, model, Body::Nothing, Abilities { hear: true, see: sees, show: true }).await.unwrap();
            let system = mind.system_prompt(&Zoned::now(), &store.preferences(MOST_PREFERENCES).unwrap(), &upkeep::profile(&store).unwrap());
            let (mut asks, mut echoes, mut assistant, mut skills, mut length, mut said) = (0, 0, 0, Vec::new(), 0, Vec::new());
            for line in &lines {
                let messages = [Message::system(system.clone()), Message::user(message(line, &[], None))];
                let reply = mind.reply(&ollama, &messages, Instant::now(), |_| {}).await.unwrap();
                let say = reply.say.trim().to_string();
                let first = say.split_inclusive(['.', '!', '?']).next().unwrap_or("").trim();
                let theirs = words(line);
                asks += usize::from(say.ends_with('?'));
                echoes += usize::from(first.ends_with('?') && words(first).iter().any(|w| theirs.contains(w)));
                assistant += usize::from(ASSISTANT.iter().any(|phrase| say.to_lowercase().contains(phrase)));
                skills.extend(reply.actions.iter().map(|skill| format!("{skill} (\"{line}\")")));
                length += say.chars().count();
                said.push(say);
            }
            let n = lines.len().max(1);
            println!(
                "{model}: ends on a question {}%, opens by echoing them {}%, assistant phrases {}%, {} skills, {} characters on average",
                asks * 100 / n, echoes * 100 / n, assistant * 100 / n, skills.len(), length / n
            );
            for skill in &skills {
                println!("  skill: {skill}");
            }
            replies.push(said);
        }
        for (i, line) in lines.iter().enumerate().take(12) {
            println!("\nthey: {line}");
            for (model, said) in models.split(',').zip(&replies) {
                println!("  {model}: {}", said[i]);
            }
        }
    }
}
