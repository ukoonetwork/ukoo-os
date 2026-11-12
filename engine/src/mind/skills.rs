use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::body::guardian::{MAX_DEGREES, MAX_METERS};

pub const MAX_ACTIONS: usize = 3;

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
    DriveTo { target: String },
    Drive { direction: DriveDirection, meters: f64 },
    Turn { direction: TurnDirection, degrees: i64 },
    // Empty braces, not unit variants: serde skips deny_unknown_fields on tagged unit variants.
    Stop {},
    Scan {},
    Sleep {},
    Pace { speed: Speed },
    Chatty { mode: Switch },
    Rule { rule: String, lasts: Lasts },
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

/// How fast Pebble speaks, from now on.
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

/// How long a rule Pebble is told to keep lasts.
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
        let words: Vec<String> =
            fields.values().map(|v| v.as_str().map_or_else(|| v.to_string(), str::to_string)).collect();
        write!(f, "{}", words.join(" "))
    }
}

/// The approved JSON Schema, with only the skills the body `offers`. `places` fills the `drive_to` target list.
pub fn schema(places: &[&str], offers: &[&str], camera: Camera) -> Value {
    let skills = [
        skill("drive_to", json!({ "target": { "enum": places } }), &["target"]),
        skill(
            "drive",
            json!({
                "direction": { "enum": ["forward", "back"] },
                "meters": { "type": "number", "exclusiveMinimum": 0, "maximum": MAX_METERS },
            }),
            &["direction", "meters"],
        ),
        skill(
            "turn",
            json!({
                "direction": { "enum": ["left", "right"] },
                "degrees": { "type": "integer", "minimum": 1, "maximum": MAX_DEGREES },
            }),
            &["direction", "degrees"],
        ),
        skill("stop", json!({}), &[]),
        skill("scan", json!({}), &[]),
        skill("sleep", json!({}), &[]),
        skill("pace", json!({ "speed": { "enum": ["slower", "faster", "normal"] } }), &["speed"]),
        skill("chatty", json!({ "mode": { "enum": ["on", "off"] } }), &["mode"]),
        skill("rule", json!({ "rule": { "type": "string" }, "lasts": { "enum": ["today", "always"] } }), &["rule", "lasts"]),
        match camera {
            Camera::Pointing => skill(
                "look",
                json!({ "direction": { "enum": ["up", "down", "left", "right", "ahead"] } }),
                &["direction"],
            ),
            Camera::Fixed => skill("look", json!({}), &[]),
        },
        skill(
            "show",
            json!({ "kind": { "enum": ["map", "camera", "image"] }, "query": { "type": "string" } }),
            &["kind"],
        ),
    ];
    let offered: Vec<Value> = skills
        .into_iter()
        .filter(|s| s["properties"]["skill"]["const"].as_str().is_some_and(|name| offers.contains(&name)))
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
    match action {
        Skill::DriveTo { target } if !places.contains(&target.as_str()) => Err(format!("unknown place {target}")),
        // Ollama's grammar ignores ranges on decimals, so this check is the only one.
        Skill::Drive { meters, .. } if *meters <= 0.0 || *meters > MAX_METERS => Err(format!("drive {meters} m is out of range")),
        Skill::Turn { degrees, .. } if !(1..=MAX_DEGREES).contains(degrees) => Err(format!("turn {degrees} degrees is out of range")),
        _ => Ok(()),
    }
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
    text.rmatch_indices("\"do\"").find_map(|(at, key)| text[at + key.len()..].trim_start().strip_prefix(':')?.trim_start().strip_prefix('['))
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

fn strip_fence(text: &str) -> &str {
    let Some(inner) = text.strip_prefix("```") else {
        return text;
    };
    let inner = inner.strip_prefix("json").unwrap_or(inner);
    inner.strip_suffix("```").unwrap_or(inner).trim()
}

/// Whether a skill is for the body: sleep, pace, chatty, rule and show are Pebble's own, and so is a look through the
/// computer's camera.
pub(crate) fn moves(skill: &Skill, sees: bool) -> bool {
    !matches!(skill, Skill::Sleep {} | Skill::Pace { .. } | Skill::Chatty { .. } | Skill::Rule { .. } | Skill::Show { .. })
        && !(sees && matches!(skill, Skill::Look { .. }))
}

// What, asked to show "a map", means the camp the rover drives in.
pub(crate) const THE_CAMP: &[&str] = &["here", "map", "the map", "your map", "a map", "where you are", "where we are", "this place"];
// "Look up who won the match" came out as a picture of "who won the match last night": a picture or a map is of a thing
// or a place, and a question or a whole sentence isn't one.
const NOT_A_THING: &[&str] = &["who", "what", "when", "why", "how", "which", "whose", "did", "does", "won", "news", "score", "latest", "result", "results"];
const MOST_WORDS: usize = 6;

pub(crate) fn asks_a_question(query: &str) -> bool {
    let words: Vec<String> = query.split_whitespace().map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase()).collect();
    words.len() > MOST_WORDS || words.iter().any(|w| NOT_A_THING.contains(&w.as_str()))
}

/// Whether a map query is of where Pebble is, which it can't know with no body: asked about the weather, it once chose a
/// map of "current location".
pub(crate) fn nowhere(query: &str) -> bool {
    const HERE: &[&str] = &["current location", "my location", "your location", "where i am", "where we are", "where you are", "near me", "near here", "around here", "my area", "nearby"];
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
        let reply = parse(
            r#"{"say": "Heading to the red tent.", "do": [{"skill": "drive_to", "target": "red_tent"}]}"#,
            PLACES,
        )
        .unwrap();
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
            (
                "four skills",
                r#"{"say": "", "do": [{"skill": "stop"}, {"skill": "stop"}, {"skill": "stop"}, {"skill": "stop"}]}"#,
            ),
        ];
        for (label, text) in replies {
            assert!(parse(text, PLACES).is_err(), "accepted: {label}");
        }
    }

    #[test]
    fn salvages_whole_skills_from_a_slip() {
        let read = |text: &str| salvage(text, PLACES).iter().map(ToString::to_string).collect::<Vec<_>>();
        let none: Vec<String> = Vec::new();
        // As the Mind wrote it on 11 Nov to "Yeah, go.": a stray quote before the list closes.
        let slip = r#"{"say": "Okay, I'm heading to the red tent now.","do": [{"skill": "drive_to", "target": "red_tent"}"]}"#;
        assert!(parse(slip, PLACES).is_err());
        assert_eq!(read(slip), ["drive_to red_tent"]);
        assert_eq!(read(r#"{"say": "Okay.", "do": [{"skill": "stop"},]}"#), ["stop"], "a trailing comma");
        assert_eq!(read(r#"{"say": "Okay.", "do": [{"skill": "stop"}"#), ["stop"], "a list never closed");
        assert_eq!(read(r#"{"say": "Night.", "do": [{"skill": "sleep"}], "question": "Rough day?"}"#), ["sleep"], "a field the contract doesn't have");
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
    fn shows_things_not_answers() {
        assert!(asks_a_question("who won the match last night") && asks_a_question("What time is it?"));
        assert!(asks_a_question("the tallest building in the whole wide world today"));
        assert!(!asks_a_question("Eiffel Tower") && !asks_a_question("a lion") && !asks_a_question("Mombasa, Kenya"));
        assert!(nowhere("current location") && nowhere("Here") && nowhere("restaurants near me"));
        assert!(!nowhere("Mombasa, Kenya") && !nowhere("Hereford"));
    }
}
