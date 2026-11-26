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
    /// Fren's guess so far at the line someone is saying, at each short pause while they talk. `said` replaces it, and an
    /// empty one clears it when the line turns out not to be for Fren.
    Hearing {
        text: String,
    },
    /// The latest `said` line with the names Fren misheard put right, once a lookup showed them: `text` replaces that
    /// line's, and `heard` has each name as it was heard.
    Meant {
        text: String,
        heard: Vec<String>,
    },
    /// The next piece of Fren's reply, as it's written.
    Reply {
        piece: String,
    },
    /// Fren has started saying its current reply up to character `upto`, counted in Unicode code points of the reply as
    /// its `reply` pieces gave it, and will take `ms` to say it.
    Saying {
        upto: usize,
        ms: u64,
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
        /// Chatty mode is on: Fren keeps the conversation going; left out when it isn't.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        chatty: bool,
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
    /// The words Fren was taught, newest first: the answer to the client's `words`, and sent again when one is learned
    /// or forgotten.
    Words {
        words: Vec<TaughtWord>,
    },
    /// The Library's shelf, newest first: the answer to the client's `library`, and sent again when it changes.
    Library {
        books: Vec<Shelved>,
        folders: Vec<Folder>,
        tags: Vec<String>,
    },
    /// One document: its contents and everything left in it, for the reader and the notebook.
    Book {
        book: i64,
        title: String,
        format: String,
        pages: usize,
        /// Where it was left, from 1.
        page: usize,
        contents: Vec<Heading>,
        marks: Vec<Mark>,
    },
    /// A page of a document, cut into the parts Fren reads or teaches, with what's left on it.
    Page {
        book: i64,
        page: usize,
        /// The heading its first words come under; empty when none.
        heading: String,
        /// The page as a picture; left out for a Word file, which has none.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        picture: Option<String>,
        parts: Vec<Part>,
        marks: Vec<Mark>,
    },
    /// Where Fren is in a document. Reading, the part's words up to character `upto` are being said and take `ms`;
    /// teaching, both are left out and the part is the one explained.
    At {
        book: i64,
        page: usize,
        part: usize,
        mode: Mode,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        upto: Option<usize>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ms: Option<u64>,
    },
    /// The parts of a document Fren's last answer came from; none when it didn't come from the document.
    FromPage {
        book: i64,
        cites: Vec<Cite>,
    },
    /// What a search found.
    Found {
        text: String,
        hits: Vec<Hit>,
    },
}

/// A document on the Library's shelf. `read_pages` is under `pages` while a scan is still being read.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Shelved {
    pub book: i64,
    pub title: String,
    pub format: String,
    pub pages: usize,
    pub page: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    pub tags: Vec<String>,
    pub notes: usize,
    pub talks: usize,
    pub caption: String,
    pub read_pages: usize,
}

/// A folder and its colour, one of five the page knows.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Folder {
    pub name: String,
    pub colour: u8,
}

/// A heading in a document's contents, 1 the highest level.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Heading {
    pub title: String,
    pub page: usize,
    pub level: u8,
}

/// Something left in a document: a note, a highlight or a talk with Fren. `page` is left out in a page's own list.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Mark {
    pub mark: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub part: Option<usize>,
    pub kind: String,
    pub text: String,
    pub caption: String,
}

/// A part of a page. `box` is where it sits on the page's picture: left, top, width and height as shares of it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Part {
    pub part: usize,
    pub kind: String,
    pub text: String,
    #[serde(rename = "box", default, skip_serializing_if = "Option::is_none")]
    pub place: Option<[f32; 4]>,
    pub unsure: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    Read,
    Teach,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Cite {
    pub page: usize,
    pub part: usize,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Hit {
    pub book: i64,
    pub page: usize,
    pub part: usize,
    pub words: String,
}

/// A word Fren was taught, as its list shows it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TaughtWord {
    pub word: String,
    /// How Fren heard it before it was taught; left out when it never misheard it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub heard: Vec<String>,
    /// How Fren says it, once taught that; left out otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub said: Option<String>,
}

/// A document Fren keeps, as its list shows it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Listed {
    pub doc: i64,
    /// What it is: "plan" or "report".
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
    /// Chatty mode switched on or off, as if asked for: `status` says which it is.
    Chatty {
        on: bool,
    },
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
    /// The words Fren was taught, for a list: the engine answers with `words`.
    Words,
    /// One of them forgotten, by the word as `words` gives it: the engine answers with `words`.
    ForgetWord {
        word: String,
    },
    /// The Library's shelf: the engine answers with `library`.
    Library,
    /// A file added to the Library, by its path on this computer: `library` answers once it's on the shelf.
    Add {
        path: String,
    },
    /// A document opened at `page`, or where it was left: the engine answers with `book` and `page`.
    OpenBook {
        book: i64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        page: Option<usize>,
    },
    /// Fren reads or teaches a document, from `page` and `part` or where it was left.
    Read {
        book: i64,
        mode: Mode,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        page: Option<usize>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        part: Option<usize>,
    },
    /// A note or a highlight left on a page: a highlight from character `from` to `to` of the part, a note its `text`.
    Mark {
        book: i64,
        page: usize,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        part: Option<usize>,
        kind: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from: Option<usize>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        to: Option<usize>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
    },
    Unmark {
        mark: i64,
    },
    /// A document put in a folder, or none, with its tags.
    File {
        book: i64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        folder: Option<String>,
        tags: Vec<String>,
    },
    /// A document taken off the shelf, with everything left in it.
    RemoveBook {
        book: i64,
    },
    /// A quiz or cards from a document's pages `from` to `to`, or the pages gone through.
    Study {
        book: i64,
        kind: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from: Option<usize>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        to: Option<usize>,
    },
    /// A quiz question answered with option `choice`, from 0; a card with 1 for "Got it" and 0 for "Again".
    Answer {
        item: i64,
        choice: usize,
    },
    /// A search of every page, or of one document's.
    Find {
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        book: Option<i64>,
    },
    /// They left the document: the reader went back to the shelf, or the Library view closed.
    CloseBook {
        book: i64,
    },
    /// A talk's answer, said again.
    Hear {
        mark: i64,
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
    /// A question of a quiz on a document, `n` of `of`; once answered, which option was right and the part it rests on.
    Quiz {
        book: i64,
        item: i64,
        question: String,
        options: Vec<String>,
        n: usize,
        of: usize,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        right: Option<usize>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        page: Option<usize>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        part: Option<usize>,
    },
    /// A card for a term in a document, `n` of `of`, with the page it's on.
    Flashcard {
        book: i64,
        item: i64,
        front: String,
        back: String,
        n: usize,
        of: usize,
        page: usize,
    },
    /// A report Fren wrote from pages it read and keeps as `doc`, its title the card's: its sections, the pages each point
    /// came from, the words that were searched for, and the whole as Markdown for a file of its own.
    Report {
        doc: i64,
        sections: Vec<ReportSection>,
        sources: Vec<ReportSource>,
        looked_up: String,
        markdown: String,
    },
}

/// A section of a report: its heading, the sentence that says what it's about (empty when a check took it out), and its
/// points.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ReportSection {
    pub heading: String,
    pub lead: String,
    pub points: Vec<ReportPoint>,
}

/// One sentence of a report and the page it came from, counted from 1 into the report's `sources`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ReportPoint {
    pub text: String,
    pub source: usize,
}

/// A page a report was written from: its title, the site it's on, and its address.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ReportSource {
    pub title: String,
    pub site: String,
    pub link: String,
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
            (
                ToClient::Hearing { text: "what's the weather in lamu in".into() },
                r#"{"type":"hearing","text":"what's the weather in lamu in"}"#,
            ),
            (ToClient::Hearing { text: String::new() }, r#"{"type":"hearing","text":""}"#),
            (
                ToClient::Meant { text: "What's new with Elon Musk?".into(), heard: vec!["Elon Mox".into()] },
                r#"{"type":"meant","text":"What's new with Elon Musk?","heard":["Elon Mox"]}"#,
            ),
            (ToClient::Reply { piece: "On my ".into() }, r#"{"type":"reply","piece":"On my "}"#),
            (ToClient::Saying { upto: 52, ms: 2100 }, r#"{"type":"saying","upto":52,"ms":2100}"#),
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
                    chatty: false,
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
                    chatty: true,
                },
                r#"{"type":"status","mind":"qwen3:8b","memory":"2 conversations · 5 facts","body":"none","voice":"on","voiced":true,"minds":["qwen3:14b","qwen3:8b"],"speed":-1,"volume":0.5,"voices":["robot","man"],"speaks_as":"man","muted":true,"chatty":true}"#,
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
                card(
                    Shows::Report {
                        doc: 8,
                        sections: vec![ReportSection {
                            heading: "What a home system is".into(),
                            lead: "A home system turns sunlight into the current a house uses.".into(),
                            points: vec![
                                ReportPoint { text: "A rooftop system has panels, an inverter and mounting.".into(), source: 1 },
                                ReportPoint { text: "The inverter turns direct current into alternating current.".into(), source: 2 },
                            ],
                        }],
                        sources: vec![
                            ReportSource {
                                title: "Rooftop solar power".into(),
                                site: "en.wikipedia.org".into(),
                                link: "https://en.wikipedia.org/wiki/Rooftop_solar_power".into(),
                            },
                            ReportSource {
                                title: "Solar inverter".into(),
                                site: "en.wikipedia.org".into(),
                                link: "https://en.wikipedia.org/wiki/Solar_inverter".into(),
                            },
                        ],
                        looked_up: "solar power for a home".into(),
                        markdown: "# Solar power for a home\n\n…".into(),
                    },
                    "Solar power for a home",
                    "Written 22 Nov, 14:05 · 5 pages read",
                    None,
                    None,
                ),
                r##"{"type":"show","kind":"report","doc":8,"sections":[{"heading":"What a home system is","lead":"A home system turns sunlight into the current a house uses.","points":[{"text":"A rooftop system has panels, an inverter and mounting.","source":1},{"text":"The inverter turns direct current into alternating current.","source":2}]}],"sources":[{"title":"Rooftop solar power","site":"en.wikipedia.org","link":"https://en.wikipedia.org/wiki/Rooftop_solar_power"},{"title":"Solar inverter","site":"en.wikipedia.org","link":"https://en.wikipedia.org/wiki/Solar_inverter"}],"looked_up":"solar power for a home","markdown":"# Solar power for a home\n\n…","title":"Solar power for a home","caption":"Written 22 Nov, 14:05 · 5 pages read"}"##,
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
                ToClient::Words {
                    words: vec![
                        TaughtWord { word: "Zuri".into(), heard: vec!["Surrey".into()], said: Some("Zoo-ree".into()) },
                        TaughtWord { word: "Imani".into(), heard: Vec::new(), said: None },
                    ],
                },
                r#"{"type":"words","words":[{"word":"Zuri","heard":["Surrey"],"said":"Zoo-ree"},{"word":"Imani"}]}"#,
            ),
            (
                ToClient::Library {
                    books: vec![Shelved {
                        book: 3,
                        title: "Demand and supply, lecture 4".into(),
                        format: "pdf".into(),
                        pages: 48,
                        page: 12,
                        folder: Some("Microeconomics".into()),
                        tags: vec!["exam in June".into()],
                        notes: 8,
                        talks: 6,
                        caption: "Page 12 of 48".into(),
                        read_pages: 48,
                    }],
                    folders: vec![Folder { name: "Microeconomics".into(), colour: 1 }],
                    tags: vec!["exam in June".into(), "week 4".into()],
                },
                r#"{"type":"library","books":[{"book":3,"title":"Demand and supply, lecture 4","format":"pdf","pages":48,"page":12,"folder":"Microeconomics","tags":["exam in June"],"notes":8,"talks":6,"caption":"Page 12 of 48","read_pages":48}],"folders":[{"name":"Microeconomics","colour":1}],"tags":["exam in June","week 4"]}"#,
            ),
            (
                ToClient::Book {
                    book: 3,
                    title: "Demand and supply, lecture 4".into(),
                    format: "pdf".into(),
                    pages: 48,
                    page: 12,
                    contents: vec![Heading { title: "4 Elasticity".into(), page: 11, level: 1 }],
                    marks: vec![Mark {
                        mark: 21,
                        page: Some(12),
                        part: Some(2),
                        kind: "note".into(),
                        text: "% change in quantity ÷ % change in price".into(),
                        caption: "24 Nov".into(),
                    }],
                },
                r#"{"type":"book","book":3,"title":"Demand and supply, lecture 4","format":"pdf","pages":48,"page":12,"contents":[{"title":"4 Elasticity","page":11,"level":1}],"marks":[{"mark":21,"page":12,"part":2,"kind":"note","text":"% change in quantity ÷ % change in price","caption":"24 Nov"}]}"#,
            ),
            (
                ToClient::Page {
                    book: 3,
                    page: 12,
                    heading: "Price elasticity of demand".into(),
                    picture: Some("data:image/png;base64,AA==".into()),
                    parts: vec![Part {
                        part: 1,
                        kind: "text".into(),
                        text: "When the price of a good rises…".into(),
                        place: Some([0.09, 0.14, 0.82, 0.11]),
                        unsure: false,
                    }],
                    marks: vec![Mark {
                        mark: 21,
                        page: None,
                        part: Some(2),
                        kind: "note".into(),
                        text: "…".into(),
                        caption: "24 Nov".into(),
                    }],
                },
                r#"{"type":"page","book":3,"page":12,"heading":"Price elasticity of demand","picture":"data:image/png;base64,AA==","parts":[{"part":1,"kind":"text","text":"When the price of a good rises…","box":[0.09,0.14,0.82,0.11],"unsure":false}],"marks":[{"mark":21,"part":2,"kind":"note","text":"…","caption":"24 Nov"}]}"#,
            ),
            (
                ToClient::At { book: 3, page: 12, part: 2, mode: Mode::Read, upto: Some(61), ms: Some(2400) },
                r#"{"type":"at","book":3,"page":12,"part":2,"mode":"read","upto":61,"ms":2400}"#,
            ),
            (
                ToClient::At { book: 3, page: 14, part: 2, mode: Mode::Teach, upto: None, ms: None },
                r#"{"type":"at","book":3,"page":14,"part":2,"mode":"teach"}"#,
            ),
            (
                ToClient::FromPage { book: 3, cites: vec![Cite { page: 14, part: 2 }] },
                r#"{"type":"from_page","book":3,"cites":[{"page":14,"part":2}]}"#,
            ),
            (
                ToClient::Found {
                    text: "elasticity".into(),
                    hits: vec![Hit { book: 3, page: 12, part: 2, words: "…the measure of that response…".into() }],
                },
                r#"{"type":"found","text":"elasticity","hits":[{"book":3,"page":12,"part":2,"words":"…the measure of that response…"}]}"#,
            ),
            (
                card(
                    Shows::Quiz {
                        book: 3,
                        item: 40,
                        question: "A 10% price rise cuts sales by 5%. What is the elasticity?".into(),
                        options: vec!["2".into(), "0.5".into(), "5".into()],
                        n: 3,
                        of: 5,
                        right: Some(1),
                        page: Some(12),
                        part: Some(3),
                    },
                    "Quiz",
                    "Pages 9 to 14",
                    None,
                    None,
                ),
                r#"{"type":"show","kind":"quiz","book":3,"item":40,"question":"A 10% price rise cuts sales by 5%. What is the elasticity?","options":["2","0.5","5"],"n":3,"of":5,"right":1,"page":12,"part":3,"title":"Quiz","caption":"Pages 9 to 14"}"#,
            ),
            (
                card(
                    Shows::Flashcard {
                        book: 3,
                        item: 41,
                        front: "Inelastic demand".into(),
                        back: "Buyers hardly respond to a change in price.".into(),
                        n: 4,
                        of: 18,
                        page: 12,
                    },
                    "Cards",
                    "",
                    None,
                    None,
                ),
                r#"{"type":"show","kind":"flashcard","book":3,"item":41,"front":"Inelastic demand","back":"Buyers hardly respond to a change in price.","n":4,"of":18,"page":12,"title":"Cards","caption":""}"#,
            ),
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
            (r#"{"type":"chatty","on":true}"#, FromClient::Chatty { on: true }),
            (r#"{"type":"chatty","on":false}"#, FromClient::Chatty { on: false }),
            (r#"{"type":"settings"}"#, FromClient::Settings),
            (r#"{"type":"set","name":"keep_speech","value":false}"#, FromClient::Set(Setting::KeepSpeech(false))),
            (r#"{"type":"set","name":"keep_speech_for","value":"my_voice"}"#, FromClient::Set(Setting::KeepSpeechFor(KeepFor::MyVoice))),
            (r#"{"type":"forget","what":"speech"}"#, FromClient::Forget { what: Forgets::Speech }),
            (r#"{"type":"words"}"#, FromClient::Words),
            (r#"{"type":"forget_word","word":"Zuri"}"#, FromClient::ForgetWord { word: "Zuri".into() }),
            (r#"{"type":"library"}"#, FromClient::Library),
            (r#"{"type":"add","path":"/Users/a/lecture4.pdf"}"#, FromClient::Add { path: "/Users/a/lecture4.pdf".into() }),
            (r#"{"type":"open_book","book":3,"page":12}"#, FromClient::OpenBook { book: 3, page: Some(12) }),
            (r#"{"type":"open_book","book":3}"#, FromClient::OpenBook { book: 3, page: None }),
            (
                r#"{"type":"read","book":3,"mode":"teach","page":14,"part":2}"#,
                FromClient::Read { book: 3, mode: Mode::Teach, page: Some(14), part: Some(2) },
            ),
            (
                r#"{"type":"mark","book":3,"page":12,"part":2,"kind":"highlight","from":0,"to":74}"#,
                FromClient::Mark { book: 3, page: 12, part: Some(2), kind: "highlight".into(), from: Some(0), to: Some(74), text: None },
            ),
            (
                r#"{"type":"mark","book":3,"page":12,"part":2,"kind":"note","text":"learn the formula"}"#,
                FromClient::Mark {
                    book: 3,
                    page: 12,
                    part: Some(2),
                    kind: "note".into(),
                    from: None,
                    to: None,
                    text: Some("learn the formula".into()),
                },
            ),
            (r#"{"type":"unmark","mark":21}"#, FromClient::Unmark { mark: 21 }),
            (
                r#"{"type":"file","book":3,"folder":"Microeconomics","tags":["exam in June"]}"#,
                FromClient::File { book: 3, folder: Some("Microeconomics".into()), tags: vec!["exam in June".into()] },
            ),
            (r#"{"type":"remove_book","book":3}"#, FromClient::RemoveBook { book: 3 }),
            (
                r#"{"type":"study","book":3,"kind":"quiz","from":9,"to":14}"#,
                FromClient::Study { book: 3, kind: "quiz".into(), from: Some(9), to: Some(14) },
            ),
            (r#"{"type":"answer","item":40,"choice":1}"#, FromClient::Answer { item: 40, choice: 1 }),
            (r#"{"type":"find","text":"elasticity","book":3}"#, FromClient::Find { text: "elasticity".into(), book: Some(3) }),
            (r#"{"type":"close_book","book":3}"#, FromClient::CloseBook { book: 3 }),
            (r#"{"type":"hear","mark":21}"#, FromClient::Hear { mark: 21 }),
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
