use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::text::{self, Word};

pub mod defs;
mod seeing;

pub use defs::{Can, Claim, DEFS, Def, Target};
pub use seeing::{promised_show, sketch_of_a_thing, unasked_show};

pub const MAX_ACTIONS: usize = 3;
/// The longest drive and the widest turn one skill may ask for; the Guardian holds every move to them too.
pub const MAX_METERS: f64 = 5.0;
pub const MAX_DEGREES: i64 = 180;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reply {
    pub say: String,
    #[serde(rename = "do")]
    pub actions: Vec<Skill>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(tag = "skill", rename_all = "snake_case", deny_unknown_fields)]
pub enum Skill {
    DriveTo {
        target: String,
    },
    Drive {
        direction: DriveDirection,
        meters: f64,
    },
    Turn {
        direction: TurnDirection,
        degrees: i64,
    },
    // Empty braces, not unit variants: serde skips deny_unknown_fields on tagged unit variants.
    Stop {},
    Scan {},
    Sleep {},
    Pace {
        speed: Speed,
    },
    Chatty {
        mode: Switch,
    },
    Rule {
        rule: String,
        lasts: Lasts,
    },
    Look {
        // The computer's camera can't point, so its look has no direction.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        direction: Option<LookDirection>,
    },
    Show {
        kind: ShowKind,
        #[serde(skip_serializing_if = "Option::is_none")]
        query: Option<String>,
    },
    /// The talk drawn on the face page: its topic in the middle and short ideas from it around.
    Sketch {
        topic: String,
        ideas: Vec<String>,
    },
    /// Looked up online during the turn, in Wikipedia and the news, before the Mind answers from what was found.
    Lookup {
        query: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DriveDirection {
    Forward,
    Back,
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TurnDirection {
    Left,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LookDirection {
    Up,
    Down,
    Left,
    Right,
    Ahead,
}

/// How fast Fren speaks, from now on.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Speed {
    Slower,
    Faster,
    Normal,
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Switch {
    On,
    Off,
}

/// How long a rule Fren is told to keep lasts.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Lasts {
    /// Until 04:00, so a night out counts as the day it began on.
    Today,
    Always,
}

/// A body's camera points where it's told; the computer's looks at the room as it is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Camera {
    Pointing,
    Fixed,
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ShowKind {
    Map,
    Camera,
    Image,
}

impl fmt::Display for Skill {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let Ok(Value::Object(fields)) = serde_json::to_value(self) else {
            return write!(f, "{self:?}");
        };
        let words: Vec<String> = fields.values().map(|v| v.as_str().map_or_else(|| v.to_string(), str::to_string)).collect();
        write!(f, "{}", words.join(" "))
    }
}

/// The approved JSON Schema, with only the skills the body `offers`. `places` fills the `drive_to` target list.
pub fn schema(places: &[&str], offers: &[&str], camera: Camera) -> Value {
    let offered: Vec<Value> = DEFS
        .iter()
        .filter(|def| offers.contains(&def.name))
        .map(|def| {
            let (args, required) = (def.args)(places, camera);
            skill(def.name, args, required)
        })
        .collect();
    reply_schema(json!({ "type": "array", "maxItems": MAX_ACTIONS, "items": { "oneOf": offered } }))
}

/// With no body connected, "do" can only be empty.
pub fn schema_without_body() -> Value {
    reply_schema(json!({ "type": "array", "maxItems": 0 }))
}

// Runtimes generate fields in the schema's order: "say" first lets speech start before the skills are written.
fn reply_schema(actions: Value) -> Value {
    json!({
        "type": "object",
        "properties": { "say": { "type": "string" }, "do": actions },
        "required": ["say", "do"],
        "additionalProperties": false,
    })
}

fn skill(name: &str, args: Value, required_args: &[&str]) -> Value {
    let mut properties = Map::new();
    properties.insert("skill".to_string(), json!({ "const": name }));
    if let Value::Object(args) = args {
        properties.extend(args);
    }
    let mut required = vec!["skill"];
    required.extend_from_slice(required_args);
    json!({
        "type": "object",
        "additionalProperties": false,
        "required": required,
        "properties": properties,
    })
}

/// `text` up to the end of its first JSON value. With no format guard the Mind sometimes adds more after it, such as
/// "[reply in English]".
pub fn first_value(text: &str) -> &str {
    let mut values = serde_json::Deserializer::from_str(text).into_iter::<serde::de::IgnoredAny>();
    match values.next() {
        Some(Ok(_)) => &text[..values.byte_offset()],
        _ => text,
    }
}

/// Parsing into the Rust types is the validation: anything the schema forbids fails here.
pub fn parse(text: &str, places: &[&str]) -> Result<Reply, String> {
    let reply: Reply = serde_json::from_str(first_value(strip_fence(text.trim()))).map_err(|e| e.to_string())?;
    if reply.actions.len() > MAX_ACTIONS {
        return Err(format!("{} skills, more than {MAX_ACTIONS}", reply.actions.len()));
    }
    for action in &reply.actions {
        check(action, places)?;
    }
    Ok(reply)
}

/// What the types can't say: a place the body knows, and a drive's or a turn's size.
fn check(action: &Skill, places: &[&str]) -> Result<(), String> {
    (action.def().check)(action, places)
}

/// The skills still readable in a reply `parse` refused, so a slip in the JSON doesn't lose them: each whole object in
/// "do", read and checked as `parse` would, with anything between or after them left out (`"red_tent"}"]}` had a stray
/// quote). A list cut off inside a skill, or a skill that fails, keeps none, as in `parse`.
pub fn salvage(text: &str, places: &[&str]) -> Vec<Skill> {
    let Some(objects) = do_list(text).and_then(objects) else {
        return Vec::new();
    };
    let skills: Option<Vec<Skill>> =
        objects.iter().map(|object| serde_json::from_str(object).ok().filter(|skill| check(skill, places).is_ok())).collect();
    skills.filter(|skills| skills.len() <= MAX_ACTIONS).unwrap_or_default()
}

/// What follows the last `"do": [` in `text`; quotes in the words before it are escaped, so they can't make one.
fn do_list(text: &str) -> Option<&str> {
    text.rmatch_indices("\"do\"")
        .find_map(|(at, key)| text[at + key.len()..].trim_start().strip_prefix(':')?.trim_start().strip_prefix('['))
}

/// The whole `{…}` objects at the top of a list, skipping whatever else is there, up to the list's `]`; none if it ends
/// inside one.
fn objects(list: &str) -> Option<Vec<&str>> {
    let (mut found, mut depth, mut start, mut quoted, mut escaped) = (Vec::new(), 0, 0, false, false);
    for (i, c) in list.char_indices() {
        if quoted {
            match c {
                _ if escaped => escaped = false,
                '\\' => escaped = true,
                '"' => quoted = false,
                _ => {}
            }
            continue;
        }
        match c {
            '"' if depth > 0 => quoted = true,
            '{' => {
                if depth == 0 {
                    start = i;
                }
                depth += 1;
            }
            '}' if depth > 0 => {
                depth -= 1;
                if depth == 0 {
                    found.push(&list[start..=i]);
                }
            }
            ']' if depth == 0 => break,
            _ => {}
        }
    }
    (depth == 0).then_some(found)
}

pub fn strip_fence(text: &str) -> &str {
    let Some(inner) = text.strip_prefix("```") else {
        return text;
    };
    let inner = inner.strip_prefix("json").unwrap_or(inner);
    inner.strip_suffix("```").unwrap_or(inner).trim()
}

/// Whether a skill is for the body: sleep, pace, chatty, rule, show and sketch are Fren's own, and so is a look through
/// the computer's camera.
pub fn moves(skill: &Skill, sees: bool) -> bool {
    match skill.def().target {
        Target::Body => true,
        Target::Fren => false,
        Target::Camera => !sees,
    }
}

// What, asked to show "a map", means the camp the rover drives in.
pub const THE_CAMP: &[&str] = &["here", "map", "the map", "your map", "a map", "where you are", "where we are", "this place"];
// "Look up who won the match" came out as a picture of "who won the match last night": a picture or a map is of a thing
// or a place, and a question or a whole sentence isn't one.
const NOT_A_THING: &[&str] =
    &["who", "what", "when", "why", "how", "which", "whose", "did", "does", "won", "news", "score", "latest", "result", "results"];
const MOST_WORDS: usize = 6;

pub fn asks_a_question(query: &str) -> bool {
    let words: Vec<String> = query.split_whitespace().map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase()).collect();
    words.len() > MOST_WORDS || words.iter().any(|w| NOT_A_THING.contains(&w.as_str()))
}

/// The most ideas a sketch holds: four a side still fit the board.
pub const MOST_IDEAS: usize = 8;
const TOPIC_WORDS: usize = 5;
const IDEA_WORDS: usize = 6;
// Left at the end of a cut idea, these read as unfinished.
const DANGLING: &[&str] = &["a", "an", "the", "and", "or", "but", "so", "to", "of", "in", "on", "at", "for", "with", "by", "from"];

/// A sketch's words made fit for the board: each cut to a few words, empty and repeated ideas dropped, at most
/// MOST_IDEAS of them; none when fewer than two are left, since one idea isn't a sketch.
pub fn tidy_sketch(topic: &str, ideas: &[String]) -> Option<(String, Vec<String>)> {
    let topic = few_words(topic, TOPIC_WORDS);
    let mut kept: Vec<String> = Vec::new();
    for idea in ideas.iter().map(|idea| few_words(idea, IDEA_WORDS)) {
        if !idea.is_empty() && kept.len() < MOST_IDEAS && !kept.iter().any(|k| k.eq_ignore_ascii_case(&idea)) {
            kept.push(idea);
        }
    }
    (!topic.is_empty() && kept.len() >= 2).then_some((topic, kept))
}

/// At most `most` words, without a list's bullet, the punctuation at the end, or a small word a cut leaves hanging.
fn few_words(text: &str, most: usize) -> String {
    let all: Vec<&str> = text.trim_start_matches(|c: char| matches!(c, '-' | '•' | '*') || c.is_whitespace()).split_whitespace().collect();
    let mut words = all[..all.len().min(most)].to_vec();
    if words.len() < all.len() {
        while words.last().is_some_and(|word| DANGLING.contains(&word.to_lowercase().as_str())) {
            words.pop();
        }
    }
    words.join(" ").trim_end_matches(['.', ',', ';', ':', '-', '–', '—']).to_string()
}

// Before a sketch word, these make it the speaker's own drawing: "I'll sketch it", "she will draw it", "going to draw".
const THEIR_OWN: &[&str] = &["i", "i'll", "we", "we'll", "he", "she", "they", "he'll", "she'll", "they'll", "will", "to"];

const SKETCH: [&str; 4] = ["sketch", "sketches", "sketching", "sketched"];
const DRAW: [&str; 4] = ["draw", "draws", "drawing", "drawn"];
// What a board of words can draw when asked to: "Draw me an ideal Rust project", "draw up a plan".
const STRUCTURES: &[&str] = &[
    "project",
    "projects",
    "structure",
    "layout",
    "architecture",
    "plan",
    "plans",
    "steps",
    "process",
    "flow",
    "flowchart",
    "workflow",
    "pipeline",
    "outline",
    "timeline",
    "overview",
    "breakdown",
    "hierarchy",
    "framework",
    "diagram",
];

/// Whether the words ask for a sketch, or say yes to Fren's question offering one: they name one (a sketch, drawing it
/// out or drawing a plan or layout, a whiteboard or the board, a mind map) and aren't the person drawing it themselves.
/// "I'll sketch it on paper later." got one every time.
pub fn asks_for_a_sketch(said: &str, offer: Option<&str>) -> bool {
    let words = text::words(said);
    let asked = names_a_sketch(&words).into_iter().any(|i| asked_of_fren(&words, i));
    asked || offer.is_some_and(|last| last.trim_end().ends_with('?') && !names_a_sketch(&text::words(last)).is_empty())
}

/// Whether the words ask Fren to draw what a sketch can't, a thing or a person ("Draw me a mango."), or whether it can
/// draw at all: each got a board of made-up words.
pub fn asks_for_a_drawing(said: &str) -> bool {
    let words = text::words(said);
    (0..words.len()).any(|i| DRAW.contains(&words[i].lower.as_str()) && !draws_words(&words, i) && asked_to_draw(&words, i))
}

/// Whether the sketch word at `i` is asked of Fren, not the speaker drawing it themselves.
fn asked_of_fren(words: &[Word], i: usize) -> bool {
    words.iter().any(|word| word.lower == "you") || i == 0 || !THEIR_OWN.contains(&words[i - 1].lower.as_str())
}

// Just before a drawing word, who's asked to draw: "can you draw", "Fren draw…", "let's sketch it".
const TO_FREN: &[&str] = &["you", "u", "fren", "let's", "lets"];
// Between an ask and its drawing word: "please draw", "can you just sketch", "would you mind drawing", "try drawing",
// "I want you to draw".
const LEADS: &[&str] = &["please", "pls", "just", "now", "also", "go", "quickly", "maybe", "try", "mind", "to", "um", "uh"];
// A new ask starts after these, as after a comma: "look it up and draw it", "okay draw it".
const OPENS: &[&str] = &["and", "then", "so", "okay", "ok", "yeah", "yes", "alright", "hey"];
// Just before a drawing word, these make it a thing named: "a drawing of a cat", "the sketch".
const NAMING: &[&str] = &["a", "an", "the", "this", "that", "these", "those", "one", "some", "another", "any"];

/// Whether the drawing word at `i` asks Fren to draw, which looks a drawing up online: said to Fren ("Draw me a mango",
/// "can you sketch the nucleus?"), or a drawing named ("a diagram of the heart"), as `asked_of_fren` reads it. Not
/// something else drawing: "How does it draw the street in 3D?" showed the poster of a film, StreetDance 3D.
fn asked_to_draw(words: &[Word], i: usize) -> bool {
    let word = words[i].lower.as_str();
    let named = i.checked_sub(1).is_some_and(|before| !words[before].ends_clause && NAMING.contains(&words[before].lower.as_str()))
        || (!words[i].ends_clause && words.get(i + 1).is_some_and(|next| next.lower == "of"));
    if named || !(SKETCH.contains(&word) || DRAW.contains(&word)) {
        return asked_of_fren(words, i);
    }
    // Who draws: the nearest word before it in its clause that isn't a lead.
    let who = words[..i].iter().rev().take_while(|before| !before.ends_clause).find(|before| !LEADS.contains(&before.lower.as_str()));
    // "Draws", "drawn", "sketched": said of something else, never asked.
    matches!(word, "draw" | "drawing" | "sketch" | "sketching")
        && who.is_none_or(|who| TO_FREN.contains(&who.lower.as_str()) || OPENS.contains(&who.lower.as_str()))
}

/// Whether "draw" at `i` asks for words on the board: the talk ("Draw what we've got", "draw this out"), or a structure
/// within eight words (a talk's "project" is the seventh; further on it was a later clause in the friends' corpus).
fn draws_words(words: &[Word], i: usize) -> bool {
    words.get(i + 1).is_some_and(|word| word.lower == "what")
        || words.iter().skip(i + 1).take(3).any(|word| word.lower == "out")
        || words.iter().skip(i + 1).take(8).any(|word| STRUCTURES.contains(&word.lower.as_str()))
}

/// Where the words name a sketch.
fn names_a_sketch(words: &[Word]) -> Vec<usize> {
    (0..words.len())
        .filter(|&i| {
            let (word, before, after) =
                (words[i].lower.as_str(), i.checked_sub(1).map(|b| words[b].lower.as_str()), words.get(i + 1).map(|w| w.lower.as_str()));
            SKETCH.contains(&word)
                || (DRAW.contains(&word) && draws_words(words, i))
                || matches!(word, "whiteboard" | "diagram")
                || (word == "board" && matches!(before, Some("the" | "a")))
                || (word == "map" && (after == Some("out") || before == Some("mind")))
        })
        .collect()
}

/// Whether a map query is of where Fren is, which it can't know with no body: asked about the weather, it once chose a
/// map of "current location".
pub fn nowhere(query: &str) -> bool {
    const HERE: &[&str] = &[
        "current location",
        "my location",
        "your location",
        "where i am",
        "where we are",
        "where you are",
        "near me",
        "near here",
        "around here",
        "my area",
        "nearby",
    ];
    let query = query.to_lowercase();
    query.trim() == "here" || HERE.iter().any(|here| query.contains(here))
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLACES: &[&str] = &["red_tent", "user"];
    const ALL: &[&str] = &["drive_to", "drive", "turn", "stop", "scan", "look", "show"];

    fn one(skill: &str) -> String {
        format!(r#"{{"say": "", "do": [{skill}]}}"#)
    }

    #[test]
    fn parses_the_approved_examples() {
        let reply = parse(r#"{"say": "Heading to the red tent.", "do": [{"skill": "drive_to", "target": "red_tent"}]}"#, PLACES).unwrap();
        assert!(matches!(&reply.actions[..], [Skill::DriveTo { target }] if target == "red_tent"));

        let reply = parse(r#"{"say": "I see a red tent.", "do": []}"#, PLACES).unwrap();
        assert!(reply.actions.is_empty());

        let reply = parse(r#"{"say": "Here.", "do": [{"skill": "show", "kind": "camera"}]}"#, PLACES).unwrap();
        assert!(matches!(&reply.actions[..], [Skill::Show { kind: ShowKind::Camera, query: None }]));

        let reply = parse(&one(r#"{"skill": "drive", "direction": "back", "meters": 0.5}"#), PLACES).unwrap();
        assert!(matches!(
            &reply.actions[..],
            [Skill::Drive { direction: DriveDirection::Back, meters }] if *meters == 0.5
        ));

        let reply = parse(&one(r#"{"skill": "turn", "direction": "left", "degrees": 90}"#), PLACES).unwrap();
        assert!(matches!(&reply.actions[..], [Skill::Turn { direction: TurnDirection::Left, degrees: 90 }]));

        let reply = parse(&one(r#"{"skill": "look", "direction": "up"}"#), PLACES).unwrap();
        assert!(matches!(&reply.actions[..], [Skill::Look { direction: Some(LookDirection::Up) }]));
    }

    #[test]
    fn the_computers_camera_just_looks() {
        let reply = parse(&one(r#"{"skill": "look"}"#), &[]).unwrap();
        assert!(matches!(&reply.actions[..], [Skill::Look { direction: None }]));
        assert_eq!(reply.actions[0].to_string(), "look");
        let schema = schema(&[], &["look", "sleep"], Camera::Fixed);
        let skills = schema["properties"]["do"]["items"]["oneOf"].as_array().unwrap();
        let look = skills.iter().find(|s| s["properties"]["skill"]["const"] == "look").unwrap();
        assert_eq!(look["properties"].as_object().unwrap().keys().collect::<Vec<_>>(), ["skill"]);
    }

    #[test]
    fn rejects_what_the_schema_forbids() {
        let skills = [
            ("unknown skill", r#"{"skill": "fly_to", "target": "red_tent"}"#),
            ("unknown place", r#"{"skill": "drive_to", "target": "lake"}"#),
            ("extra field on drive_to", r#"{"skill": "drive_to", "target": "red_tent", "speed": 2}"#),
            ("signed meters", r#"{"skill": "drive", "direction": "back", "meters": -1}"#),
            ("zero meters", r#"{"skill": "drive", "direction": "forward", "meters": 0}"#),
            ("drive too far", r#"{"skill": "drive", "direction": "forward", "meters": 8}"#),
            ("unknown drive direction", r#"{"skill": "drive", "direction": "backwards", "meters": 1}"#),
            ("signed degrees", r#"{"skill": "turn", "direction": "right", "degrees": -90}"#),
            ("turn out of range", r#"{"skill": "turn", "direction": "left", "degrees": 270}"#),
            ("fractional turn", r#"{"skill": "turn", "direction": "left", "degrees": 90.5}"#),
            ("turn without a direction", r#"{"skill": "turn", "degrees": 90}"#),
            ("v1 look", r#"{"skill": "look", "tilt": 30}"#),
            ("look behind", r#"{"skill": "look", "direction": "behind"}"#),
            ("extra field on stop", r#"{"skill": "stop", "speed": 0}"#),
        ];
        for (label, skill) in skills {
            assert!(parse(&one(skill), PLACES).is_err(), "accepted: {label}");
        }

        let replies = [
            ("extra top-level field", r#"{"say": "", "do": [], "mood": "happy"}"#),
            ("missing say", r#"{"do": []}"#),
            ("four skills", r#"{"say": "", "do": [{"skill": "stop"}, {"skill": "stop"}, {"skill": "stop"}, {"skill": "stop"}]}"#),
        ];
        for (label, text) in replies {
            assert!(parse(text, PLACES).is_err(), "accepted: {label}");
        }
    }

    #[test]
    fn salvages_whole_skills_from_a_slip() {
        let read = |text: &str| salvage(text, PLACES).iter().map(ToString::to_string).collect::<Vec<_>>();
        let none: Vec<String> = Vec::new();
        // As the Mind once wrote it to "Yeah, go.": a stray quote before the list closes.
        let slip = r#"{"say": "Okay, I'm heading to the red tent now.","do": [{"skill": "drive_to", "target": "red_tent"}"]}"#;
        assert!(parse(slip, PLACES).is_err());
        assert_eq!(read(slip), ["drive_to red_tent"]);
        assert_eq!(read(r#"{"say": "Okay.", "do": [{"skill": "stop"},]}"#), ["stop"], "a trailing comma");
        assert_eq!(read(r#"{"say": "Okay.", "do": [{"skill": "stop"}"#), ["stop"], "a list never closed");
        assert_eq!(
            read(r#"{"say": "Night.", "do": [{"skill": "sleep"}], "question": "Rough day?"}"#),
            ["sleep"],
            "a field the contract doesn't have"
        );
        let turn = r#"{"skill": "turn", "direction": "left", "degrees": 90}"#;
        assert_eq!(read(&format!(r#"{{"say": "On it.", "do": [{turn}, {{"skill": "dri"#)), none, "cut off inside a skill");
        assert_eq!(read(r#"{"say": "Sure.", "do": [{"skill": "drive_to", "target": "lake"}"]}"#), none, "a place it doesn't know");
        assert_eq!(read(&format!(r#"{{"say": "", "do": [{turn}, {turn}, {turn}, {turn}"]}}"#)), none, "more than three");
        assert_eq!(read(r#"{"say": "Type \"do\": [{\"skill\": \"stop\"}] here.", "do": []"]}"#), none, "words that mention do");
        assert_eq!(read(r#"{"say": "Hi."#), none, "no do at all");
    }

    #[test]
    fn a_rule_says_how_long_it_lasts() {
        let reply = parse(r#"{"say": "Deal.", "do": [{"skill": "rule", "rule": "No work talk", "lasts": "today"}]}"#, &[]).unwrap();
        assert!(matches!(&reply.actions[..], [Skill::Rule { rule, lasts: Lasts::Today }] if rule == "No work talk"));
        assert_eq!(reply.actions[0].to_string(), "rule No work talk today");
        assert!(parse(r#"{"say": "Okay.", "do": [{"skill": "rule", "rule": "Be fun", "lasts": "tonight"}]}"#, &[]).is_err());
    }

    #[test]
    fn accepts_a_markdown_fence() {
        let text = "```json\n{\"say\": \"Stopping.\", \"do\": [{\"skill\": \"stop\"}]}\n```";
        assert!(parse(text, PLACES).is_ok());
    }

    #[test]
    fn only_the_skills_offered_can_be_chosen() {
        let schema = schema(PLACES, &["drive_to", "stop"], Camera::Pointing);
        let names: Vec<&str> = schema["properties"]["do"]["items"]["oneOf"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|s| s["properties"]["skill"]["const"].as_str())
            .collect();
        assert_eq!(names, ["drive_to", "stop"]);
    }

    #[test]
    fn say_comes_first() {
        let schema = schema(PLACES, ALL, Camera::Pointing);
        let keys: Vec<&String> = schema["properties"].as_object().unwrap().keys().collect();
        assert_eq!(keys, ["say", "do"]);
    }

    #[test]
    fn direction_comes_before_the_amount() {
        let schema = schema(PLACES, ALL, Camera::Pointing);
        let keys = |name: &str| {
            let skill = schema["properties"]["do"]["items"]["oneOf"]
                .as_array()
                .unwrap()
                .iter()
                .find(|s| s["properties"]["skill"]["const"] == name)
                .unwrap();
            skill["properties"].as_object().unwrap().keys().cloned().collect::<Vec<_>>()
        };
        assert_eq!(keys("drive"), ["skill", "direction", "meters"]);
        assert_eq!(keys("turn"), ["skill", "direction", "degrees"]);
    }

    #[test]
    fn writes_skills_back_as_the_mind_wrote_them() {
        let text = r#"[{"skill":"drive_to","target":"red_tent"},{"skill":"show","kind":"camera"}]"#;
        let skills: Vec<Skill> = serde_json::from_str(text).unwrap();
        assert_eq!(serde_json::to_string(&skills).unwrap(), text);
        assert_eq!(skills[0].to_string(), "drive_to red_tent");
        assert_eq!(skills[1].to_string(), "show camera");
    }

    #[test]
    fn a_sketch_is_frens_own_and_keeps_its_words() {
        let text = r#"{"say": "Here's the plan.", "do": [{"skill": "sketch", "topic": "Balcony garden", "ideas": ["Three pots", "Six hours of sun"]}]}"#;
        let reply = parse(text, &[]).unwrap();
        assert!(matches!(&reply.actions[..], [Skill::Sketch { topic, ideas }] if topic == "Balcony garden" && ideas.len() == 2));
        assert_eq!(reply.actions[0].to_string(), r#"sketch Balcony garden ["Three pots","Six hours of sun"]"#);
        assert!(!moves(&reply.actions[0], false));
        assert!(parse(r#"{"say": "", "do": [{"skill": "sketch", "topic": "Garden"}]}"#, &[]).is_err(), "no ideas");
    }

    #[test]
    fn a_lookup_is_frens_own_and_keeps_its_query() {
        let reply = parse(r#"{"say": "Let me look that up.", "do": [{"skill": "lookup", "query": "physical AI"}]}"#, &[]).unwrap();
        assert!(matches!(&reply.actions[..], [Skill::Lookup { query }] if query == "physical AI"));
        assert_eq!(reply.actions[0].to_string(), "lookup physical AI");
        assert!(!moves(&reply.actions[0], false));
        assert!(parse(r#"{"say": "", "do": [{"skill": "lookup"}]}"#, &[]).is_err(), "no query");
    }

    #[test]
    fn a_sketch_counts_only_when_its_asked_for() {
        let asked = [
            "Sketch it.",
            "Sketch. New sketch.",
            "Can you sketch that out for me?",
            "Draw what we've got so far on the screen.",
            "Put the plan on the board.",
            "Can you draw this out as a mind map?",
            "Map out what we said.",
            "I'd love a sketch of this.",
            "can you draw me an ideal boiler plate rust project?",
            "Can you draw up a plan for the week?",
            "Draw the steps to bake bread.",
        ];
        for said in asked {
            assert!(asks_for_a_sketch(said, None), "{said}");
        }
        let not = [
            "I'll sketch it on paper later.",
            "I’ll draw it myself tonight.",
            "We're going to draw lots tomorrow.",
            "My sister drew our whole garden once.",
            "Thanks, that really helps.",
            "What should I plant first?",
            "Draw me a cat.",
            "Can you draw?",
            "Could you open the drawer?",
            "That sounds sketchy, can you check?",
            "I'm drawing a picture for my niece.",
            "The rules were drawn up last month, and the council will fold them into the selection process.",
        ];
        for said in not {
            assert!(!asks_for_a_sketch(said, None), "{said}");
        }
        assert!(asks_for_a_sketch("Yes please.", Some("Want me to sketch this out?")));
        assert!(!asks_for_a_sketch("Yes please.", Some("I sketched one earlier.")));
    }

    #[test]
    fn drawing_a_thing_is_no_sketch() {
        for said in [
            "Draw me a cat.",
            "Can you draw me a mango?",
            "Can you draw?",
            "Draw Amara.",
            "Yeah, draw draw tomatoes",
            "Try drawing the first telephone.",
            "Fren draw me a mango",
            "Could you please draw the heart?",
            "I want you to draw a zebra.",
            "Would you mind drawing a zebra?",
            "Look it up and draw it.",
            "Can you show me a drawing of a cat?",
        ] {
            assert!(asks_for_a_drawing(said) && !asks_for_a_sketch(said, None), "{said}");
        }
        for said in [
            "Draw what we've got so far.",
            "Can you draw this out?",
            "Sketch it.",
            "I'll draw it myself tonight.",
            "Could you open the drawer?",
            "can you draw me an ideal boiler plate rust project?",
            // Something else drawing: the first showed a film's poster for "street in 3d while the car drives".
            "Look up Tesla's new Reality View. How does it draw the street in 3D while the car drives?",
            "How does the car draw the road?",
            "Do you know how the screen draws the road?",
            "I'm drawing a picture for my niece.",
            "She paints and draws portraits.",
            "Do you know how to draw a cat?",
        ] {
            assert!(!asks_for_a_drawing(said), "{said}");
        }
    }

    #[test]
    fn a_sketch_is_tidied_for_the_board() {
        let ideas = |list: &[&str]| list.iter().map(ToString::to_string).collect::<Vec<_>>();
        let tidied =
            tidy_sketch(" Balcony garden. ", &ideas(&["- Three pots to start.", "three pots to start", " ", "Basil and mint first"]));
        assert_eq!(tidied, Some(("Balcony garden".to_string(), ideas(&["Three pots to start", "Basil and mint first"]))));
        let (_, cut) =
            tidy_sketch("Garden", &ideas(&["Water every plant in the morning before work", "Keep basil and mint away from the tomatoes"]))
                .unwrap();
        assert_eq!(cut, ["Water every plant in the morning", "Keep basil and mint away"], "cut to six words, then a hanging \"from\"");
        assert_eq!(tidy_sketch("Garden", &ideas(&["One idea", "one idea."])), None, "one idea isn't a sketch");
        assert_eq!(tidy_sketch(" ", &ideas(&["One", "Two"])), None);
        let many: Vec<String> = (1..=12).map(|i| format!("Idea {i}")).collect();
        assert_eq!(tidy_sketch("Lots", &many).unwrap().1.len(), MOST_IDEAS);
    }

    #[test]
    fn shows_things_not_answers() {
        assert!(asks_a_question("who won the match last night") && asks_a_question("What time is it?"));
        assert!(asks_a_question("the tallest building in the whole wide world today"));
        assert!(!asks_a_question("Eiffel Tower") && !asks_a_question("a lion") && !asks_a_question("Mombasa, Kenya"));
        assert!(nowhere("current location") && nowhere("Here") && nowhere("restaurants near me"));
        assert!(!nowhere("Mombasa, Kenya") && !nowhere("Hereford"));
    }
}
