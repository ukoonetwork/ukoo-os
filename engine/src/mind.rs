use std::time::{Duration, Instant};

use anyhow::Result;
use jiff::Zoned;
use serde_json::{Value, json};

use crate::memory::store::{Speaker, Turn};
use crate::ollama::{ChatOpts, Client, Message};
use crate::rover::Description;
use crate::skills::{self, Skill};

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
const REPLY_IN: &str = "[reply in English]";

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
];
const CAMERA_RULE: &str = "Answer from the camera note when it has the answer. If it doesn't, look first instead of guessing; to see behind you, turn around or scan.";

const NO_SKILLS: &str = "If a request is unsafe or unclear, say why, or ask.";
const NO_BODY: &str = "Body: none connected, so you have no skills: you can't move, look or show anything, and \"do\" stays empty.";

/// What the Mind can move. Only a connected body's skills are offered, so it can't choose one that won't happen.
pub enum Body {
    Nothing,
    Rover(Description),
}

/// The contract's lines for the skills a body has; with all of them, this is contract v2.2 word for word.
fn skills_text(offered: &[&str]) -> String {
    let mut text = String::from("Skills, as you write them in \"do\":");
    for &(name, line) in SKILL_LINES {
        if offered.contains(&name) {
            text.push('\n');
            text.push_str(line);
        }
    }
    text.push('\n');
    if offered.contains(&"drive_to") {
        text.push_str("Only drive to known places. ");
    }
    if offered.contains(&"look") {
        text.push_str(CAMERA_RULE);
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

/// The person's words as the Mind reads them: memories underneath, the reply language last.
pub fn message(said: &str, remembered: &[String]) -> String {
    let mut message = said.to_string();
    if !remembered.is_empty() {
        message.push_str("\nRemembered: ");
        message.push_str(&remembered.join(" | "));
    }
    message.push('\n');
    message.push_str(REPLY_IN);
    message
}

/// Earlier turns as chat messages; the robot's are written back in the JSON it replied with.
pub fn history(turns: &[Turn]) -> Vec<Message> {
    turns
        .iter()
        .map(|turn| match turn.speaker {
            Speaker::Person => Message::user(message(&turn.text, &[])),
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
    pub async fn new(ollama: &Client, model: &str, body: Body) -> Result<Self> {
        let think = ollama.capabilities(model).await?.iter().any(|c| c == "thinking").then_some(false);
        let schema = match &body {
            Body::Nothing => skills::schema_without_body(),
            Body::Rover(rover) => skills::schema(&rover.place_names(), &rover.skill_names()),
        };
        Ok(Self { model: model.to_string(), think, body, schema })
    }

    /// Where the body can drive to.
    fn places(&self) -> Vec<&str> {
        match &self.body {
            Body::Nothing => Vec::new(),
            Body::Rover(rover) => rover.place_names(),
        }
    }

    /// The rules plus what is true right now. It changes once a day, so Ollama can keep it cached.
    pub fn system_prompt(&self, now: &Zoned, preferences: &[String]) -> String {
        let (offered, state) = match &self.body {
            Body::Nothing => (NO_SKILLS.to_string(), NO_BODY.to_string()),
            Body::Rover(rover) => (skills_text(&rover.skill_names()), rover_state(rover)),
        };
        let mut prompt = format!(
            "You are {NAME}, a personal assistant and robot mind. Greet people as yourself (\"Hi, I'm {NAME}!\" the first time), \
             never with \"How can I assist you today?\". {RULES}\n{offered}\n\n\
             Today is {}.\n\
             {state}\n\
             Memory: a \"Remembered:\" line holds what you remember from earlier conversations. \
             If you're asked about the past and it doesn't have the answer, say you don't remember; never make one up.",
            now.strftime("%A %-d %B %Y"),
        );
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
        ChatOpts { num_ctx: NUM_CTX, num_predict, think: self.think, format: Some(format) }
    }

    /// Loads the model and reads the system prompt, so the first real reply starts fast.
    pub async fn warm_up(&self, ollama: &Client, system: &str) -> Result<()> {
        let messages = [Message::system(system.to_string()), Message::user(message("Hi.", &[]))];
        ollama.chat(&self.model, &messages, &self.opts(1, self.schema.clone()), |_| {}).await?;
        Ok(())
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
            .chat(&self.model, messages, &self.opts(NUM_PREDICT, self.schema.clone()), |piece| {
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
        let mind = Mind { model: String::new(), think: None, body: Body::Nothing, schema: Value::Null };
        let prompt = mind.system_prompt(&Zoned::now(), &[]);
        assert!(prompt.contains("Body: none connected") && !prompt.contains("drive_to"));
    }

    #[test]
    fn a_body_is_offered_only_the_skills_it_has() {
        let some = skills_text(&["drive_to", "stop"]);
        assert!(some.contains(r#""skill": "drive_to""#) && !some.contains("scan") && !some.contains("camera note"));
        let all = skills_text(&["drive_to", "drive", "turn", "stop", "scan", "look", "show"]);
        assert_eq!(all.lines().count(), 9);
        assert!(all.ends_with("turn around or scan. If a request is unsafe or unclear, do nothing and say why, or ask."));
    }

    #[test]
    fn memories_sit_between_the_words_and_the_language() {
        assert_eq!(message("Hi.", &[]), "Hi.\n[reply in English]");
        assert_eq!(
            message("How does Otieno like his tea?", &["Otieno takes milk.".into(), "Yesterday (27 Oct): talked.".into()]),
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
}
