//! Each skill in one place: its name, its arguments as the reply's schema has them, what the types can't check, what it
//! moves, when it's offered, and its line in the contract. The lines are contract text: whatever of this the Mind reads
//! is kept in tests/contract.txt, so a change there is a contract change.

use serde_json::{Value, json};

use super::{Camera, MAX_DEGREES, MAX_METERS, MOST_IDEAS, Skill};
use crate::contract::{Abilities, Body};

/// What a skill moves: the body, nothing but Fren itself, or the camera, Fren's own when it looks through the computer's.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Target {
    Body,
    Fren,
    Camera,
}

/// Its arguments in the reply's schema and the ones it needs; `places` fills drive_to's targets.
pub type Args = fn(places: &[&str], camera: Camera) -> (Value, &'static [&'static str]);
/// What the types can't say, such as a place the body knows or a drive's size.
pub type Check = fn(skill: &Skill, places: &[&str]) -> Result<(), String>;
/// Whether it's offered besides a body listing it.
pub type Own = fn(body: &Body, can: Abilities) -> bool;
/// Its line in the contract, worded for a camera that points or the computer's.
pub type Lines = fn(camera: Camera) -> Line;
/// What the contract says of it after the lines, if anything.
pub type Rule = fn(camera: Camera) -> Option<&'static str>;

/// An action a reply's "say" claims, so the Guardian can hold it to doing it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Claim {
    Moving,
    Stopping,
    Looking,
    LookingUp,
    Showing,
}

impl Claim {
    pub fn kept_by(self, skill: &Skill) -> bool {
        let claim = skill.def().claim;
        // A look or a lookup puts its picture on the screen too.
        claim == Some(self) || (self == Claim::Showing && matches!(claim, Some(Claim::Looking | Claim::LookingUp)))
    }

    /// As the Mind is told it: "You said you're …".
    pub fn doing(self) -> &'static str {
        match self {
            Claim::Moving => "moving",
            Claim::Stopping => "stopping",
            Claim::Looking => "looking",
            Claim::LookingUp => "looking it up",
            Claim::Showing => "showing it",
        }
    }
}

/// What a skill lets Fren do, in plain words, and the words that, after "I can't" in the same sentence, deny it: a reply
/// that says it can't do what it can is asked again.
pub struct Can {
    pub plainly: &'static str,
    pub denied_by: &'static [&'static str],
}

/// A skill's line in the contract, and where it goes: the contract lists skills in its own order, not the schema's, and
/// in tens, so a new one fits between two.
pub struct Line {
    pub at: u8,
    pub text: &'static str,
}

pub struct Def {
    pub name: &'static str,
    pub args: Args,
    pub check: Check,
    pub target: Target,
    pub own: Own,
    pub line: Lines,
    pub rule: Rule,
    /// What a "say" that claims it is held to.
    pub claim: Option<Claim>,
    pub can: Option<Can>,
}

const BASE: Def = Def {
    name: "",
    args: |_, _| (json!({}), &[]),
    check: |_, _| Ok(()),
    target: Target::Body,
    own: |_, _| false,
    line: |_| Line { at: 0, text: "" },
    rule: |_| None,
    claim: None,
    can: None,
};

pub static DRIVE_TO: Def = Def {
    name: "drive_to",
    args: |places, _| (json!({ "target": { "enum": places } }), &["target"]),
    check: |skill, places| match skill {
        Skill::DriveTo { target } if !places.contains(&target.as_str()) => Err(format!("unknown place {target}")),
        _ => Ok(()),
    },
    line: |_| Line { at: 10, text: r#"- {"skill": "drive_to", "target": <known place>}: go there; the rover finds the way."# },
    rule: |_| Some("Only drive to known places."),
    claim: Some(Claim::Moving),
    ..BASE
};

pub static DRIVE: Def = Def {
    name: "drive",
    args: |_, _| {
        let args = json!({
            "direction": { "enum": ["forward", "back"] },
            "meters": { "type": "number", "exclusiveMinimum": 0, "maximum": MAX_METERS },
        });
        (args, &["direction", "meters"])
    },
    check: |skill, _| match skill {
        // The JSON grammar ignores ranges on decimals, so this check is the only one.
        Skill::Drive { meters, .. } if *meters <= 0.0 || *meters > MAX_METERS => Err(format!("drive {meters} m is out of range")),
        _ => Ok(()),
    },
    line: |_| Line {
        at: 20,
        text: r#"- {"skill": "drive", "direction": "forward" | "back", "meters": <up to 5>}: move in a straight line."#,
    },
    claim: Some(Claim::Moving),
    ..BASE
};

pub static TURN: Def = Def {
    name: "turn",
    args: |_, _| {
        let args = json!({
            "direction": { "enum": ["left", "right"] },
            "degrees": { "type": "integer", "minimum": 1, "maximum": MAX_DEGREES },
        });
        (args, &["direction", "degrees"])
    },
    check: |skill, _| match skill {
        Skill::Turn { degrees, .. } if !(1..=MAX_DEGREES).contains(degrees) => Err(format!("turn {degrees} degrees is out of range")),
        _ => Ok(()),
    },
    line: |_| Line {
        at: 30,
        text: r#"- {"skill": "turn", "direction": "left" | "right", "degrees": <1 to 180>}: turn in place; 180 turns you around."#,
    },
    claim: Some(Claim::Moving),
    ..BASE
};

pub static STOP: Def = Def {
    name: "stop",
    line: |_| Line { at: 40, text: r#"- {"skill": "stop"}: stop all motion now."# },
    claim: Some(Claim::Stopping),
    ..BASE
};

pub static SCAN: Def = Def {
    name: "scan",
    line: |_| Line { at: 50, text: r#"- {"skill": "scan"}: turn a full circle and look."# },
    claim: Some(Claim::Moving),
    ..BASE
};

pub static SLEEP: Def = Def {
    name: "sleep",
    target: Target::Fren,
    own: |_, can| can.hear,
    line: |_| Line {
        at: 80,
        text: r#"- {"skill": "sleep"}: stop listening until someone wakes you. Use it when you're told to stop listening, be quiet, go away, or that the conversation is over."#,
    },
    ..BASE
};

pub static PACE: Def = Def {
    name: "pace",
    args: |_, _| (json!({ "speed": { "enum": ["slower", "faster", "normal"] } }), &["speed"]),
    target: Target::Fren,
    own: |_, can| can.hear,
    line: |_| Line {
        at: 90,
        text: r#"- {"skill": "pace", "speed": "slower" | "faster" | "normal"}: change how fast you speak, from now on. Use it when you're told you speak too fast or too slow, or asked to speak slower or faster."#,
    },
    ..BASE
};

pub static CHATTY: Def = Def {
    name: "chatty",
    args: |_, _| (json!({ "mode": { "enum": ["on", "off"] } }), &["mode"]),
    target: Target::Fren,
    own: |_, can| can.hear,
    line: |_| Line {
        at: 100,
        text: r#"- {"skill": "chatty", "mode": "on" | "off"}: turn chatty mode on or off. When it's on you stay awake and sometimes speak first. Use it when you're asked to be chatty or talk more, or to stop starting conversations."#,
    },
    ..BASE
};

pub static RULE: Def = Def {
    name: "rule",
    args: |_, _| (json!({ "rule": { "type": "string" }, "lasts": { "enum": ["today", "always"] } }), &["rule", "lasts"]),
    target: Target::Fren,
    own: |_, can| can.hear,
    // Contract v2.14: a rule is kept the moment it's told, with how long it lasts.
    line: |_| Line {
        at: 110,
        text: r#"- {"skill": "rule", "rule": <what to keep to, in a few words>, "lasts": "always" | "today"}: remember how you're told to talk or behave, so you keep to it after this conversation too; saying yes isn't enough. Use it when you're told how to talk, what to avoid or what to call someone from now on: "today" if it's only for today, tonight or an occasion, otherwise "always". Not for what another skill does."#,
    },
    ..BASE
};

pub static LOOK: Def = Def {
    name: "look",
    args: |_, camera| match camera {
        Camera::Pointing => (json!({ "direction": { "enum": ["up", "down", "left", "right", "ahead"] } }), &["direction"]),
        Camera::Fixed => (json!({}), &[]),
    },
    target: Target::Camera,
    // With no body, a look through the computer's camera, which can't point (contract v2.7). Last in the list: before
    // sleep, pace and chatty, it cost them a few of their tests.
    own: |body, can| matches!(body, Body::Nothing) && can.see,
    line: |camera| match camera {
        Camera::Pointing => Line {
            at: 60,
            text: r#"- {"skill": "look", "direction": "up" | "down" | "left" | "right" | "ahead"}: point the camera without moving; it can't see behind you."#,
        },
        Camera::Fixed => Line {
            at: 130,
            text: r#"- {"skill": "look"}: look through your camera, which faces the room, when someone asks about what's in front of it right now, like what they're holding or wearing. You see nothing until a camera note comes back, so "say" only something short like "Let me look.""#,
        },
    },
    rule: |camera| {
        Some(match camera {
            Camera::Pointing => {
                "Answer from the camera note when it has the answer. If it doesn't, look first instead of guessing; to see behind you, turn around or scan."
            }
            Camera::Fixed => {
                "For what's in front of the camera, answer only from a camera note that has the answer, or look first instead of guessing."
            }
        })
    },
    claim: Some(Claim::Looking),
    can: Some(Can {
        plainly: "look through the camera and say what's in front of it",
        denied_by: &["camera", "photo", "selfie", "see you", "see what", "see anything", "see around", "see the room"],
    }),
    ..BASE
};

pub static SHOW: Def = Def {
    name: "show",
    args: |_, _| (json!({ "kind": { "enum": ["map", "camera", "image"] }, "query": { "type": "string" } }), &["kind"]),
    target: Target::Fren,
    // With no body, the face page is its screen (contract v2.8): Fren once put a recipe "on the screen" with show.
    own: |_, can| can.show,
    line: |camera| match camera {
        Camera::Pointing => Line {
            at: 70,
            text: r#"- {"skill": "show", "kind": "map" | "camera" | "image", "query": <what to find>}: put it on the screen; it can find any map or image. Leave out "query" for the camera."#,
        },
        Camera::Fixed => Line {
            at: 120,
            text: r#"- {"skill": "show", "kind": "map" | "image" | "camera", "query": <what to find>}: put something on the screen when they ask to see it: a map of a place, a picture of a thing, or what your camera sees (leave out "query"). Never for an answer you can say."#,
        },
    },
    claim: Some(Claim::Showing),
    can: Some(Can {
        plainly: "put a map or a picture of anything on the screen",
        denied_by: &[
            "show pictures",
            "show you pictures",
            "show a picture",
            "show you a picture",
            "show images",
            "show photos",
            "show a map",
            "show you a map",
            "show maps",
            "share pictures",
            "share a picture",
            "share photos",
            "share images",
            "send pictures",
            "send you pictures",
            "send a picture",
            "send photos",
            "display pictures",
            "display a picture",
            "display images",
        ],
    }),
    ..BASE
};

// Contract v2.22: the talk as a whiteboard sketch on the face page, only when asked; the page draws the words.
const SKETCH_LINE: &str = r#"- {"skill": "sketch", "topic": <what the talk is about, in a few words>, "ideas": [<3 to 8 ideas from the talk, a few words each>]}: draw the talk on the screen as a whiteboard sketch when they ask you to sketch it, draw it out or put it on the board. The ideas are what was said, not new ones; to add to a sketch, write it all again with the new idea. "say" stays short, like "Here's what we have.""#;

pub static SKETCH: Def = Def {
    name: "sketch",
    args: |_, _| {
        (
            json!({
                "topic": { "type": "string" },
                "ideas": { "type": "array", "items": { "type": "string" }, "minItems": 2, "maxItems": MOST_IDEAS },
            }),
            &["topic", "ideas"],
        )
    },
    target: Target::Fren,
    own: |_, can| can.show,
    // After rule with a body; with none, between the screen's show and look, which stays last.
    line: |camera| Line {
        at: match camera {
            Camera::Pointing => 115,
            Camera::Fixed => 125,
        },
        text: SKETCH_LINE,
    },
    ..BASE
};

// Contract v2.28: asked in words the engine's phrases miss ("do some research on…"), the Mind promised a lookup that
// never came, or put a question into show; now it asks for one, and answers again from what the engine found.
const LOOKUP_LINE: &str = r#"- {"skill": "lookup", "query": <the subject, in a few words>}: look it up online, in Wikipedia and the news, when they ask you to find out, check, search or research something, or for news or anything recent. You know nothing of it until a note comes back, so "say" only something short like "Let me look that up." Not for what you already know, and nothing about them in "query"."#;

pub static LOOKUP: Def = Def {
    name: "lookup",
    args: |_, _| (json!({ "query": { "type": "string" } }), &["query"]),
    target: Target::Fren,
    // With no body only, as the Internet line: on a rover, "look up" is a move.
    own: |body, _| matches!(body, Body::Nothing),
    // Before show, so the line for answers comes before the one for pictures.
    line: |_| Line { at: 118, text: LOOKUP_LINE },
    claim: Some(Claim::LookingUp),
    // Live it said it couldn't browse or reach websites, then looked something up the next turn. "check"
    // and "access" catch "I can't check Hakan News"; what's theirs ("I can't check your email") is left alone.
    can: Some(Can {
        plainly: "look things up online, in Wikipedia and the news",
        denied_by: &[
            "check",
            "access",
            "look up",
            "look things up",
            "look it up",
            "look that up",
            "search",
            "browse",
            "browser",
            "internet",
            "online",
            "website",
            "the web",
            "the news",
        ],
    }),
    ..BASE
};

/// In the order the reply's schema lists them.
pub static DEFS: [&Def; 13] = [&DRIVE_TO, &DRIVE, &TURN, &STOP, &SCAN, &SLEEP, &PACE, &CHATTY, &RULE, &LOOK, &SHOW, &SKETCH, &LOOKUP];

impl Skill {
    /// Its definition: the match names every skill, so a new one can't be left without.
    pub fn def(&self) -> &'static Def {
        match self {
            Skill::DriveTo { .. } => &DRIVE_TO,
            Skill::Drive { .. } => &DRIVE,
            Skill::Turn { .. } => &TURN,
            Skill::Stop {} => &STOP,
            Skill::Scan {} => &SCAN,
            Skill::Sleep {} => &SLEEP,
            Skill::Pace { .. } => &PACE,
            Skill::Chatty { .. } => &CHATTY,
            Skill::Rule { .. } => &RULE,
            Skill::Look { .. } => &LOOK,
            Skill::Show { .. } => &SHOW,
            Skill::Sketch { .. } => &SKETCH,
            Skill::Lookup { .. } => &LOOKUP,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::skills::{DriveDirection, Lasts, ShowKind, Speed, Switch, TurnDirection};

    #[test]
    fn every_skill_has_its_own_definition() {
        let skills = [
            Skill::DriveTo { target: "red_tent".into() },
            Skill::Drive { direction: DriveDirection::Back, meters: 1.0 },
            Skill::Turn { direction: TurnDirection::Right, degrees: 45 },
            Skill::Stop {},
            Skill::Scan {},
            Skill::Sleep {},
            Skill::Pace { speed: Speed::Normal },
            Skill::Chatty { mode: Switch::Off },
            Skill::Rule { rule: "Call me Sam.".into(), lasts: Lasts::Today },
            Skill::Look { direction: None },
            Skill::Show { kind: ShowKind::Image, query: Some("a giraffe".into()) },
            Skill::Sketch { topic: "Balcony garden".into(), ideas: vec!["Three pots".into(), "Six hours of sun".into()] },
            Skill::Lookup { query: "physical AI".into() },
        ];
        assert_eq!(skills.len(), DEFS.len());
        for camera in [Camera::Pointing, Camera::Fixed] {
            let mut at: Vec<u8> = DEFS.iter().map(|def| (def.line)(camera).at).collect();
            assert!(DEFS.iter().all(|def| !(def.line)(camera).text.is_empty()), "every skill has a line");
            at.sort_unstable();
            at.dedup();
            assert_eq!(at.len(), DEFS.len(), "two skills share a place in the contract's list");
        }
        for skill in &skills {
            assert_eq!(serde_json::to_value(skill).unwrap()["skill"], skill.def().name, "{skill:?}");
            assert!(DEFS.iter().any(|def| std::ptr::eq(*def, skill.def())), "{skill:?} isn't in DEFS");
        }
    }
}
