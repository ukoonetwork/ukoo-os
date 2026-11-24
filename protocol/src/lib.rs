//! The messages between the engine and its clients, typed and numbered so each side can say which it speaks.

use serde::{Deserialize, Serialize};

/// Renaming, removing or retyping anything after fiti-v0.1 ships needs a new number; adding a message or an optional
/// field doesn't, since clients ignore what they don't know.
pub const VERSION: u32 = 1;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ToClient {
    Hello {
        protocol: u32,
    },
    State {
        state: Face,
    },
    /// What someone said to Fren, spoken or typed.
    Said {
        text: String,
    },
    /// The next piece of Fren's reply, as it's written.
    Reply {
        piece: String,
    },
    ReplyEnd,
    Note {
        text: String,
    },
    Status {
        mind: String,
        memory: String,
        body: String,
        voice: String,
        voiced: bool,
        /// The installed models the Mind can be, the one in charge among them; left out when there are none.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        minds: Vec<String>,
        /// How fast Fren speaks, in steps from its normal pace (-3 to 3, 0 normal); left out without a voice.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        speed: Option<i8>,
        /// How loud Fren speaks, 0 to 1 of its full volume; left out without a voice.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        volume: Option<f32>,
        /// The voices Fren can speak in; left out without a voice.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        voices: Vec<String>,
        /// The one among them it speaks in; left out without a voice.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        speaks_as: Option<String>,
        /// Muted: Fren neither speaks nor hears until unmuted; left out when it isn't.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        muted: bool,
    },
    Timing {
        recall_ms: u64,
        first_word_ms: Option<u64>,
        first_sound_ms: Option<u64>,
        done_ms: u64,
    },
    /// While Fren starts, about once a second: what it's doing, how long it has taken and about how long is left.
    Starting {
        step: Step,
        took_ms: u64,
        left_ms: u64,
    },
    /// Fren has started: it can hear and answer.
    Started {
        took_ms: u64,
    },
    Show(Card),
    Pose(Pose),
    Hide,
    /// The documents Fren keeps, newest first, as `docs` asked.
    Docs {
        docs: Vec<Listed>,
    },
    /// The settings as they are now: the answer to the client's `settings`, and sent again after each change.
    Settings {
        /// Whether the sound of what's said to Fren is kept.
        keep_speech: bool,
        keep_speech_for: KeepFor,
        /// The kept sound's size on disk.
        kept_speech_bytes: u64,
    },
    /// Phones on the Wi-Fi, for the Mac's own pages only: whether they may come in, the address they open, the pair code
    /// while one shows, and the phones paired.
    Phones {
        on: bool,
        /// Left out when the Mac has no Wi-Fi address.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        address: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        code: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        code_left_s: Option<u64>,
        phones: Vec<Phone>,
    },
    /// To the phone that just typed the right code: what it connects with from now on.
    Paired {
        token: String,
    },
}

/// A paired phone, as the Mac's list shows it; the times are RFC 3339, in UTC.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Phone {
    pub id: String,
    pub name: String,
    pub paired_at: String,
    pub seen_at: String,
}

/// A document Fren keeps, as its list shows it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Listed {
    pub doc: i64,
    /// What it is: "plan" for now.
    pub kind: String,
    pub topic: String,
    pub caption: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum FromClient {
    Hello {
        protocol: u32,
    },
    Say {
        text: String,
    },
    /// Someone is typing, so Fren keeps listening.
    Typing,
    Wake,
    Hush,
    Hide,
    /// Another Mind picked, by name.
    Mind {
        name: String,
    },
    /// How fast Fren speaks from now on, in steps as `status` gives them; the engine keeps it in range.
    Speed {
        value: i8,
    },
    /// How loud Fren speaks from now on, as `status` gives it; the engine keeps it in range.
    Volume {
        value: f32,
    },
    /// Another voice picked, by a name `status` gives.
    Voice {
        name: String,
    },
    /// Go to sleep, as if told to: Fren stops what it's saying and listens only for its name.
    Sleep,
    /// Fren stops what it's saying and neither speaks nor hears, its name included, until `unmute`.
    Mute,
    Unmute,
    /// The documents Fren keeps, for a list: the engine answers with `docs`.
    Docs,
    /// One of them shown again: the engine answers with its card.
    Open {
        doc: i64,
    },
    /// A plan's step, numbered from 1, or its smaller step `part`, ticked off: the engine answers with the plan's card.
    Done {
        doc: i64,
        step: usize,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        part: Option<usize>,
    },
    /// Ticked back on.
    Undone {
        doc: i64,
        step: usize,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        part: Option<usize>,
    },
    /// A plan's step, numbered from 1, opened for smaller steps: the engine asks for them as if it had been said.
    Expand {
        doc: i64,
        step: usize,
    },
    /// Asks for the settings as they are now; `settings` answers.
    Settings,
    /// One setting changed, by its name in `settings`; `settings` answers.
    Set(Setting),
    /// Deletes what's named for good; `settings` answers.
    Forget {
        what: Forgets,
    },
    /// From the Mac's own pages only: phones on the Wi-Fi let in, with a pair code shown, or shut out.
    Phones {
        on: bool,
    },
    /// A new pair code, from the Mac's own pages only.
    PairCode,
    /// A phone forgotten and disconnected, from the Mac's own pages only.
    Unpair {
        id: String,
    },
}

/// How long kept speech stays.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeepFor {
    /// Everything goes a month after it was said.
    Month,
    /// The owner's stays to learn from; guests' still goes after a month.
    MyVoice,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "name", content = "value", rename_all = "snake_case")]
pub enum Setting {
    KeepSpeech(bool),
    KeepSpeechFor(KeepFor),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Forgets {
    /// The kept sound of what was said; the words stay.
    Speech,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Face {
    Idle,
    Listening,
    Thinking,
    Looking,
    Speaking,
    Asleep,
    Calling,
}

/// What a starting Fren is doing; the client words it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Step {
    /// Opening the memory, the face page and a body.
    Memory,
    /// Loading the voice and hearing.
    Voice,
    /// Summarizing conversations that ended while Fren was off.
    Summaries,
    /// Loading the Mind and having it read the conversation so far.
    Mind,
}

/// `title` and `caption` are empty when unknown.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Card {
    #[serde(flatten)]
    pub shows: Shows,
    pub title: String,
    pub caption: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Shows {
    Image {
        src: String,
    },
    Camera {
        src: String,
    },
    Map {
        lat: f64,
        lon: f64,
        zoom: u8,
    },
    /// In metres and radians; `arena` is the square's side.
    Places {
        places: Vec<Place>,
        zones: Vec<Zone>,
        arena: Option<f64>,
        pose: Option<Pose>,
    },
    /// A sketch of the talk, which the client lays out and draws. `topic` rather than `title`: the card's own fields share
    /// the JSON object, and `title` is the card's.
    Sketch {
        topic: String,
        ideas: Vec<String>,
    },
    /// A plan Fren laid out and keeps as `doc`: what it's for, its steps as a checklist, the line after them, and the whole
    /// as Markdown for a file of its own.
    Plan {
        doc: i64,
        topic: String,
        steps: Vec<PlanStep>,
        after: String,
        markdown: String,
    },
}

/// A step of a plan: what to do, when as the plan said it (empty when it said none), whether it's been ticked off, and the
/// smaller steps written for it once they wanted more guidance with it, in the same shape; left out while there are none.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlanStep {
    pub text: String,
    pub when: String,
    pub done: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parts: Vec<PlanStep>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Pose {
    pub x: f64,
    pub y: f64,
    pub yaw: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Place {
    pub name: String,
    pub x: f64,
    pub y: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Zone {
    pub name: String,
    pub x: f64,
    pub y: f64,
    pub radius: f64,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(shows: Shows, title: &str, caption: &str, source: Option<&str>, link: Option<&str>) -> ToClient {
        ToClient::Show(Card {
            shows,
            title: title.into(),
            caption: caption.into(),
            source: source.map(Into::into),
            link: link.map(Into::into),
        })
    }

    #[test]
    fn every_message_has_its_exact_json() {
        let pose = Pose { x: 0.5, y: 1.25, yaw: 1.5 };
        let to_client = [
            (ToClient::Hello { protocol: 1 }, r#"{"type":"hello","protocol":1}"#),
            (ToClient::State { state: Face::Listening }, r#"{"type":"state","state":"listening"}"#),
            (ToClient::Said { text: "Go to the tent.".into() }, r#"{"type":"said","text":"Go to the tent."}"#),
            (ToClient::Reply { piece: "On my ".into() }, r#"{"type":"reply","piece":"On my "}"#),
            (ToClient::ReplyEnd, r#"{"type":"reply_end"}"#),
            (ToClient::Note { text: "Sight: off.".into() }, r#"{"type":"note","text":"Sight: off."}"#),
            (
                ToClient::Status {
                    mind: "qwen3:14b".into(),
                    memory: "2 conversations · 5 facts".into(),
                    body: "none".into(),
                    voice: "off".into(),
                    voiced: false,
                    minds: Vec::new(),
                    speed: None,
                    volume: None,
                    voices: Vec::new(),
                    speaks_as: None,
                    muted: false,
                },
                r#"{"type":"status","mind":"qwen3:14b","memory":"2 conversations · 5 facts","body":"none","voice":"off","voiced":false}"#,
            ),
            (
                ToClient::Status {
                    mind: "qwen3:8b".into(),
                    memory: "2 conversations · 5 facts".into(),
                    body: "none".into(),
                    voice: "on".into(),
                    voiced: true,
                    minds: vec!["qwen3:14b".into(), "qwen3:8b".into()],
                    speed: Some(-1),
                    volume: Some(0.5),
                    voices: vec!["robot".into(), "man".into()],
                    speaks_as: Some("man".into()),
                    muted: true,
                },
                r#"{"type":"status","mind":"qwen3:8b","memory":"2 conversations · 5 facts","body":"none","voice":"on","voiced":true,"minds":["qwen3:14b","qwen3:8b"],"speed":-1,"volume":0.5,"voices":["robot","man"],"speaks_as":"man","muted":true}"#,
            ),
            (
                ToClient::Timing { recall_ms: 41, first_word_ms: Some(820), first_sound_ms: None, done_ms: 2400 },
                r#"{"type":"timing","recall_ms":41,"first_word_ms":820,"first_sound_ms":null,"done_ms":2400}"#,
            ),
            (
                card(Shows::Image { src: "https://a/lion.jpg".into() }, "Lion", "Large cat", Some("Wikipedia"), Some("https://a/Lion")),
                r#"{"type":"show","kind":"image","src":"https://a/lion.jpg","title":"Lion","caption":"Large cat","source":"Wikipedia","link":"https://a/Lion"}"#,
            ),
            (
                card(
                    Shows::Map { lat: -1.25, lon: 36.75, zoom: 10 },
                    "Nairobi",
                    "Nairobi, Kenya",
                    Some("© OpenStreetMap contributors"),
                    None,
                ),
                r#"{"type":"show","kind":"map","lat":-1.25,"lon":36.75,"zoom":10,"title":"Nairobi","caption":"Nairobi, Kenya","source":"© OpenStreetMap contributors"}"#,
            ),
            (
                card(Shows::Camera { src: "data:image/jpeg;base64,AA==".into() }, "What I see", "14:05", None, None),
                r#"{"type":"show","kind":"camera","src":"data:image/jpeg;base64,AA==","title":"What I see","caption":"14:05"}"#,
            ),
            (
                card(
                    Shows::Places {
                        places: vec![Place { name: "red_tent".into(), x: 2.0, y: 1.5 }],
                        zones: vec![Zone { name: "fire_pit".into(), x: -1.0, y: 0.5, radius: 1.25 }],
                        arena: None,
                        pose: Some(pose),
                    },
                    "The camp",
                    "Where I can drive, and where I am",
                    None,
                    None,
                ),
                r#"{"type":"show","kind":"places","places":[{"name":"red_tent","x":2.0,"y":1.5}],"zones":[{"name":"fire_pit","x":-1.0,"y":0.5,"radius":1.25}],"arena":null,"pose":{"x":0.5,"y":1.25,"yaw":1.5},"title":"The camp","caption":"Where I can drive, and where I am"}"#,
            ),
            (
                card(
                    Shows::Sketch { topic: "Balcony garden".into(), ideas: vec!["Three pots to start".into(), "Six hours of sun".into()] },
                    "Sketch",
                    "2 ideas from this talk",
                    None,
                    None,
                ),
                r#"{"type":"show","kind":"sketch","topic":"Balcony garden","ideas":["Three pots to start","Six hours of sun"],"title":"Sketch","caption":"2 ideas from this talk"}"#,
            ),
            (
                ToClient::Starting { step: Step::Summaries, took_ms: 6100, left_ms: 14000 },
                r#"{"type":"starting","step":"summaries","took_ms":6100,"left_ms":14000}"#,
            ),
            (ToClient::Started { took_ms: 21400 }, r#"{"type":"started","took_ms":21400}"#),
            (ToClient::Pose(pose), r#"{"type":"pose","x":0.5,"y":1.25,"yaw":1.5}"#),
            (ToClient::Hide, r#"{"type":"hide"}"#),
            (
                card(
                    Shows::Plan {
                        doc: 7,
                        topic: "Your bakery".into(),
                        steps: vec![
                            PlanStep {
                                text: "Define your concept and menu".into(),
                                when: "This week".into(),
                                done: true,
                                parts: Vec::new(),
                            },
                            PlanStep {
                                text: "Find a stall or a small shop".into(),
                                when: String::new(),
                                done: false,
                                parts: vec![PlanStep {
                                    text: "Walk the market on Saturday".into(),
                                    when: String::new(),
                                    done: false,
                                    parts: Vec::new(),
                                }],
                            },
                        ],
                        after: "I'm guessing you'll start at a market stall.".into(),
                        markdown: "# Your bakery\n\n1. [x] …".into(),
                    },
                    "Plan",
                    "24 Nov, 14:20 · 1 of 2 done",
                    None,
                    None,
                ),
                r##"{"type":"show","kind":"plan","doc":7,"topic":"Your bakery","steps":[{"text":"Define your concept and menu","when":"This week","done":true},{"text":"Find a stall or a small shop","when":"","done":false,"parts":[{"text":"Walk the market on Saturday","when":"","done":false}]}],"after":"I'm guessing you'll start at a market stall.","markdown":"# Your bakery\n\n1. [x] …","title":"Plan","caption":"24 Nov, 14:20 · 1 of 2 done"}"##,
            ),
            (
                ToClient::Docs {
                    docs: vec![Listed { doc: 7, kind: "plan".into(), topic: "Your bakery".into(), caption: "24 Nov · 6 steps".into() }],
                },
                r#"{"type":"docs","docs":[{"doc":7,"kind":"plan","topic":"Your bakery","caption":"24 Nov · 6 steps"}]}"#,
            ),
            (
                ToClient::Settings { keep_speech: true, keep_speech_for: KeepFor::Month, kept_speech_bytes: 133_169_152 },
                r#"{"type":"settings","keep_speech":true,"keep_speech_for":"month","kept_speech_bytes":133169152}"#,
            ),
            (
                ToClient::Phones {
                    on: true,
                    address: Some("http://192.168.1.20:7700".into()),
                    code: Some("482913".into()),
                    code_left_s: Some(104),
                    phones: vec![Phone {
                        id: "a1b2c3".into(),
                        name: "iPhone".into(),
                        paired_at: "2026-11-24T10:02:00Z".into(),
                        seen_at: "2026-11-24T10:40:12Z".into(),
                    }],
                },
                r#"{"type":"phones","on":true,"address":"http://192.168.1.20:7700","code":"482913","code_left_s":104,"phones":[{"id":"a1b2c3","name":"iPhone","paired_at":"2026-11-24T10:02:00Z","seen_at":"2026-11-24T10:40:12Z"}]}"#,
            ),
            (
                ToClient::Phones { on: false, address: None, code: None, code_left_s: None, phones: Vec::new() },
                r#"{"type":"phones","on":false,"phones":[]}"#,
            ),
            (ToClient::Paired { token: "9f3e".into() }, r#"{"type":"paired","token":"9f3e"}"#),
        ];
        for (message, json) in to_client {
            assert_eq!(serde_json::to_string(&message).unwrap(), json);
            assert_eq!(serde_json::from_str::<ToClient>(json).unwrap(), message, "a client in Rust reads it back");
        }
    }

    #[test]
    fn reads_what_a_page_sends() {
        let from_client = [
            (r#"{"type":"hello","protocol":1}"#, FromClient::Hello { protocol: 1 }),
            (r#"{"type":"say","text":"Hi."}"#, FromClient::Say { text: "Hi.".into() }),
            (r#"{"type":"typing"}"#, FromClient::Typing),
            (r#"{"type":"wake"}"#, FromClient::Wake),
            (r#"{"type":"hush"}"#, FromClient::Hush),
            (r#"{"type":"hide"}"#, FromClient::Hide),
            (r#"{"type":"docs"}"#, FromClient::Docs),
            (r#"{"type":"open","doc":7}"#, FromClient::Open { doc: 7 }),
            (r#"{"type":"done","doc":7,"step":2}"#, FromClient::Done { doc: 7, step: 2, part: None }),
            (r#"{"type":"undone","doc":7,"step":2}"#, FromClient::Undone { doc: 7, step: 2, part: None }),
            (r#"{"type":"done","doc":7,"step":2,"part":1}"#, FromClient::Done { doc: 7, step: 2, part: Some(1) }),
            (r#"{"type":"undone","doc":7,"step":2,"part":1}"#, FromClient::Undone { doc: 7, step: 2, part: Some(1) }),
            (r#"{"type":"expand","doc":7,"step":2}"#, FromClient::Expand { doc: 7, step: 2 }),
            (r#"{"type":"mind","name":"qwen3:8b"}"#, FromClient::Mind { name: "qwen3:8b".into() }),
            (r#"{"type":"speed","value":1}"#, FromClient::Speed { value: 1 }),
            (r#"{"type":"volume","value":0.5}"#, FromClient::Volume { value: 0.5 }),
            (r#"{"type":"voice","name":"woman"}"#, FromClient::Voice { name: "woman".into() }),
            (r#"{"type":"sleep"}"#, FromClient::Sleep),
            (r#"{"type":"mute"}"#, FromClient::Mute),
            (r#"{"type":"unmute"}"#, FromClient::Unmute),
            (r#"{"type":"settings"}"#, FromClient::Settings),
            (r#"{"type":"set","name":"keep_speech","value":false}"#, FromClient::Set(Setting::KeepSpeech(false))),
            (r#"{"type":"set","name":"keep_speech_for","value":"my_voice"}"#, FromClient::Set(Setting::KeepSpeechFor(KeepFor::MyVoice))),
            (r#"{"type":"forget","what":"speech"}"#, FromClient::Forget { what: Forgets::Speech }),
            (r#"{"type":"phones","on":true}"#, FromClient::Phones { on: true }),
            (r#"{"type":"pair_code"}"#, FromClient::PairCode),
            (r#"{"type":"unpair","id":"a1b2c3"}"#, FromClient::Unpair { id: "a1b2c3".into() }),
        ];
        for (json, message) in from_client {
            assert_eq!(serde_json::from_str::<FromClient>(json).unwrap(), message);
            assert_eq!(serde_json::to_string(&message).unwrap(), json);
        }
    }

    #[test]
    fn a_newer_client_still_gets_through() {
        assert_eq!(
            serde_json::from_str::<FromClient>(r#"{"type":"say","text":"Hi.","who":"guest"}"#).unwrap(),
            FromClient::Say { text: "Hi.".into() }
        );
        assert!(serde_json::from_str::<FromClient>(r#"{"type":"dance"}"#).is_err(), "a message it doesn't know is left out");
        for unknown in [
            r#"{"type":"set","name":"wallpaper","value":"stars"}"#,
            r#"{"type":"set","name":"keep_speech_for","value":"forever"}"#,
            r#"{"type":"set","name":"keep_speech","value":"on"}"#,
            r#"{"type":"forget","what":"everything"}"#,
        ] {
            assert!(serde_json::from_str::<FromClient>(unknown).is_err(), "{unknown}");
        }
    }
}
