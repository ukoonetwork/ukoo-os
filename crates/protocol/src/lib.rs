//! The messages between the engine and its clients, typed and numbered so each side can say which it speaks.

use serde::{Deserialize, Serialize};

/// Renaming, removing or retyping anything after v0.1 ships needs a new number; adding a message or an optional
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
        /// The Minds' files on this computer, for Settings to switch to or delete; left out when there are none.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        mind_files: Vec<MindFile>,
        /// The Minds this Ukoo can download that aren't on this computer, each by its download's size; left out when
        /// there are none.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        mind_offers: Vec<MindFile>,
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
        /// Only the microphone is off: Fren hears nothing, its name included, but still speaks; left out when it isn't.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        mic_off: bool,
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
        /// Whether only the owner's voice, or typing, reaches what Fren remembers of them.
        voice_guard: bool,
        /// Whether Fren answers only the owner's voice and typing.
        #[serde(default)]
        only_me: bool,
        /// Whether Fren looks things up on the web without being asked.
        look_up_unasked: bool,
        /// Whether Fren may use the camera, from its next start.
        sight: bool,
        /// Whether a reading or a lesson goes on to the next page without asking first (named when only lessons asked).
        #[serde(default)]
        teach_turns_pages: bool,
        /// Whether Fren keeps a rule to be sarcastic, from Settings or asked for.
        #[serde(default)]
        sarcasm: bool,
        /// Whose web search lookups ask first.
        #[serde(default)]
        web_search: WebSearch,
    },
    /// How the key sent in `web_key` did, or a removal that failed.
    WebKey {
        result: KeyResult,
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
    /// Fren opened a document because of words said or typed, not the page's ask: the reader shows it. Its `book` and
    /// `page` come first.
    OpenBook {
        book: i64,
    },
    /// The document Fren had open closed without the page asking: told to, or it was opened by voice and its
    /// conversation ended.
    CloseBook {
        book: i64,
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
    /// How a quiz or a deck of cards went, once it's over, sent just before the `hide` that ends it: how many were right,
    /// or known, the first time, of how many, and the ones worth going over again.
    Studied {
        book: i64,
        /// "quiz" or "cards", as the client's `study` names them.
        kind: String,
        /// The first and last pages it was made from.
        pages: [usize; 2],
        right: usize,
        of: usize,
        /// Questions answered wrong, and cards still not known when they came round again.
        missed: Vec<Missed>,
    },
    /// Everything Fren remembers, for the page's Memory view: the answer to the client's `memory`, and sent again after
    /// each forget.
    Memory {
        /// How Fren sees the person it talks with most, a line at a time; left out until it's written.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        profile: Vec<String>,
        /// When the profile was written, in unix seconds; left out when that isn't known.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        profile_at: Option<i64>,
        /// The name the person is called by; left out when there's none.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        called: Option<String>,
        /// The facts and rules nothing has replaced, newest first.
        facts: Vec<Remembered>,
        /// The latest due first.
        reminders: Vec<Reminder>,
        /// Newest first.
        conversations: Vec<Talk>,
    },
    /// The facts `memory` lists, each linked to those closest to it, for the Memory view's graph: the answer to the
    /// client's `memory_links`.
    MemoryLinks {
        links: Vec<Link>,
    },
    /// One conversation, as `open_conversation` asked: its lines, and everything learned in it, which goes with it.
    Conversation {
        conversation: i64,
        lines: Vec<Line>,
        /// Older versions included, with `replaced_by`.
        facts: Vec<Remembered>,
        reminders: Vec<Reminder>,
        docs: Vec<Listed>,
    },
    /// What recall brings back for `text`, best first: facts by number, conversations with the piece of their summary that
    /// matched, and the documents whose titles have every word.
    Recalled {
        text: String,
        facts: Vec<i64>,
        conversations: Vec<Matched>,
        docs: Vec<Listed>,
    },
    /// What setup gets for Fren and how each part stands: sent as setup starts, and again as each part is in. `stops`
    /// says why this computer can't run Fren, when it can't; `ready` comes once everything is downloaded and checked.
    Setup {
        parts: Vec<Needed>,
        download_bytes: u64,
        disk_bytes: u64,
        free_bytes: u64,
        stops: Vec<String>,
        ready: bool,
        /// The name a kept memory already calls its person, so setup doesn't ask again; left out for a new one.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        /// The voice a kept memory already speaks in, so setup doesn't ask again; left out for a new one.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        voice: Option<String>,
        /// The Minds to pick from before anything downloads; left out once one is picked or is on this computer.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        minds: Vec<MindChoice>,
        /// The file of the one picked unless the person picks another; `parts` and the sizes are with it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mind: Option<String>,
    },
    /// How setup's download stands, about twice a second while it runs: the part coming down, and all of them.
    Downloading {
        part: Need,
        done_bytes: u64,
        total_bytes: u64,
        all_done_bytes: u64,
        all_bytes: u64,
        bytes_per_s: u64,
        left_ms: u64,
    },
    /// Why setup's download stopped, and how long until it tries again: none when it won't by itself.
    SetupTrouble {
        text: String,
        retry_ms: Option<u64>,
    },
    /// What the microphone hears while setup checks it, a dozen times a second: how loud, 0 to 1, which microphone, and
    /// `silent` once it has given nothing at all for a while, as a microphone the system refuses does.
    Heard {
        level: f32,
        microphone: String,
        silent: bool,
    },
    /// How the first conversation stands, at connect and as it changes: `step` of `steps` are behind it.
    FirstTalk {
        state: FirstTalk,
        step: u8,
        steps: u8,
    },
    /// Once, as the first conversation ends: what the page's welcome card says Fren remembers, the name left out when
    /// Fren doesn't know it.
    Welcome {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        keeps_speech: bool,
    },
    /// A newer UFren than the one Fren runs on: this Ukoo knows it, but it isn't downloaded. It's fetched only on
    /// `get_mind`.
    MindNew {
        name: String,
        file: String,
        bytes: u64,
        using: String,
    },
    /// How far `get_mind`'s download is.
    MindDownload {
        file: String,
        percent: u8,
    },
    /// The new Mind is downloaded and checked: `use_mind` switches to it.
    MindReady {
        file: String,
    },
}

/// A Mind's file on this computer: its name without `.gguf`, the name it's shown by, and its size.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MindFile {
    pub file: String,
    pub name: String,
    pub bytes: u64,
}

/// A Mind setup can get, with what setup downloads and the disk it needs if it's picked.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MindChoice {
    pub file: String,
    pub name: String,
    pub bytes: u64,
    pub download_bytes: u64,
    pub disk_bytes: u64,
    /// The one that suits this computer's memory.
    pub suggested: bool,
}

/// A part of what setup downloads, as the page names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Need {
    /// How Fren speaks.
    Voice,
    /// How it hears, tells voices apart and knows when someone has finished.
    Hearing,
    /// How it thinks: the Mind, and what runs it.
    Mind,
    /// How it finds what it remembers.
    Memory,
}

/// One of setup's parts: its size, and whether it's in.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Needed {
    pub part: Need,
    pub bytes: u64,
    pub done: bool,
}

/// A quiz question or a card worth going over again: the question or the card's term, and the page it rests on.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Missed {
    pub item: i64,
    pub text: String,
    pub page: usize,
}

/// A fact or a rule Fren keeps, with the words it was learned from.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Remembered {
    pub fact: i64,
    /// "fact", or "preference" for a rule.
    pub kind: String,
    pub text: String,
    /// The words a person said that show it.
    pub evidence: String,
    /// When those words were said, in unix seconds.
    pub at: i64,
    /// The conversation it was learned in; left out when that's unknown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conversation: Option<i64>,
    /// When a rule told for the day ends, in unix seconds; left out otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ends_at: Option<i64>,
    /// The older versions it replaced, newest first, which forgetting it takes too; left out when there are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub replaced: Vec<Older>,
    /// The fact that replaced it; left out while nothing has.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replaced_by: Option<i64>,
}

/// Two facts `memory` lists, by number with `a` below `b`, and how close they are: the cosine of the vectors recall keeps
/// for them, at most 1.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Link {
    pub a: i64,
    pub b: i64,
    pub close: f32,
}

/// An older version of a fact, and when its words were said.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Older {
    pub text: String,
    pub at: i64,
}

/// Something a person said they'd do: a reminder they asked for, or a plan said in passing.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Reminder {
    pub reminder: i64,
    /// What they said, as heard.
    pub said: String,
    /// When it's for, in unix seconds.
    pub due_at: i64,
    /// A time to be done by, rather than to start at.
    pub deadline: bool,
    /// Asked to be reminded, rather than said in passing.
    pub asked: bool,
    /// Where it stands: "waiting", "raised", "done", "dropped", "missed" or "checked".
    pub state: String,
    /// When it was said, in unix seconds.
    pub at: i64,
    pub conversation: i64,
}

/// A conversation, as the Memory view lists it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Talk {
    pub conversation: i64,
    /// What it was about: left out until it's summarized, and empty when nothing in it was worth keeping.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gist: Option<String>,
    /// Still going; left out once it has ended.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub going: bool,
    pub started_at: i64,
    /// When its last turn was.
    pub last_at: i64,
    pub turns: usize,
    /// How many facts, reminders and documents came from it.
    pub facts: usize,
    pub reminders: usize,
    pub docs: usize,
}

/// A line of a conversation, said by a person or Fren's reply.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Line {
    pub kind: Spoke,
    pub text: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Spoke {
    Said,
    Reply,
}

/// A conversation recall brought back, and the piece of its summary that matched.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Matched {
    pub conversation: i64,
    pub line: String,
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
    /// When it was last opened, in unix seconds; left out when it never was.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opened: Option<i64>,
    /// The heading of the section its page is in; left out when it has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub heading: Option<String>,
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

/// A document Fren keeps, as its list shows it. What only one kind has is left out for the other.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Listed {
    pub doc: i64,
    /// What it is: "plan" or "report".
    pub kind: String,
    pub topic: String,
    pub caption: String,
    /// When it was made, in unix seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub made_at: Option<i64>,
    /// The conversation it was made in; left out when that's unknown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conversation: Option<i64>,
    /// A plan's steps, their smaller steps not counted, and how many of them are done.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub steps: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub done: Option<usize>,
    /// A plan's first step not done; left out once every step is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next: Option<NextStep>,
    /// A report's sections, and the pages its points came from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sections: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sources: Option<usize>,
}

/// A plan's next step: its number, from 1 as `done` takes it, what to do, and when, left out when the plan said no time.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NextStep {
    pub step: usize,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub when: Option<String>,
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
    /// The first conversation started or carried on (`go`), or left for later.
    FirstTalk {
        go: bool,
    },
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
    /// Another voice picked, by a name `status` gives. During setup it also says a line in that voice, once the voice is in.
    Voice {
        name: String,
    },
    /// Go to sleep, as if told to: Fren stops what it's saying and listens only for its name.
    Sleep,
    /// Fren stops what it's saying and neither speaks nor hears, its name included, until `unmute`.
    Mute,
    /// Fren hears and speaks again, and listens as if Talk were pressed.
    Unmute,
    /// The microphone alone, off or on: off, Fren hears nothing, its name included, but still speaks and reads aloud; on,
    /// it listens as if Talk were pressed. `status` says which it is. During setup, the microphone's check: `heard` says
    /// what it hears until it's off.
    Mic {
        on: bool,
    },
    /// Chatty mode switched on or off, as if asked for: `status` says which it is.
    Chatty {
        on: bool,
    },
    /// Sarcasm switched on or off, as if asked for: `settings` says which it is.
    Sarcasm {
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
    /// An item of a plan's list ticked off, or back on when not `done`, each numbered from 1 as the card's `lists` give
    /// them: the engine answers with the plan's card.
    Tick {
        doc: i64,
        list: usize,
        item: usize,
        done: bool,
    },
    /// Asks for the settings as they are now; `settings` answers.
    Settings,
    /// One setting changed, by its name in `settings`; `settings` answers.
    Set(Setting),
    /// A key of the person's own for Exa's web search: tried, then kept if it works. `web_key` answers, then `settings`.
    WebKey {
        key: Secret,
    },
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
    /// A document given a new title.
    RenameBook {
        book: i64,
        title: String,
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
    /// Everything Fren remembers, for the Memory view: the engine answers with `memory`.
    Memory,
    /// How the facts `memory` lists link up, for the Memory view's graph: the engine answers with `memory_links`.
    MemoryLinks,
    /// One conversation's lines and what was learned in it: the engine answers with `conversation`.
    OpenConversation {
        conversation: i64,
    },
    /// What recall brings back for some words: the engine answers with `recalled`.
    Recall {
        text: String,
    },
    /// A fact or a rule forgotten for good, with the older versions it replaced: the engine answers with `memory`.
    ForgetFact {
        fact: i64,
    },
    /// A conversation forgotten for good, with its words, its sound and everything learned in it, unless it's still going:
    /// the engine answers with `memory`.
    ForgetConversation {
        conversation: i64,
    },
    /// A reminder forgotten for good: the engine answers with `memory`.
    ForgetReminder {
        reminder: i64,
    },
    /// Setup may download what Fren needs: the person agreed. `mind` is the file of the Mind picked from `setup`'s.
    Download {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mind: Option<String>,
    },
    /// What Fren calls the person, typed during setup.
    Name {
        name: String,
    },
    /// The system's privacy settings, opened at one pane.
    OpenSettings {
        #[serde(rename = "for")]
        pane: Pane,
    },
    /// The person has been through setup's screens: setup ends once everything is downloaded.
    Finish,
    /// Download a Mind `mind_new` or the status's `mind_offers` offered.
    GetMind {
        file: String,
    },
    /// Think with this Mind from now on, at every start, keeping or deleting the one in charge until now. The one in
    /// charge itself keeps it ("Not now").
    UseMind {
        file: String,
        old: OldMind,
    },
    /// Delete a Mind's file; never the one in charge.
    DeleteMind {
        file: String,
    },
}

/// What `use_mind` does with the Mind it switches from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OldMind {
    Keep,
    Delete,
}

/// A pane of the system's privacy settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Pane {
    Microphone,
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
    VoiceGuard(bool),
    OnlyMe(bool),
    LookUpUnasked(bool),
    Sight(bool),
    TeachTurnsPages(bool),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Forgets {
    /// The kept sound of what was said; the words stay.
    Speech,
    /// The key for Exa's web search.
    WebKey,
}

/// Whose web search lookups ask first; with none, they read Wikipedia.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WebSearch {
    #[default]
    None,
    Exa,
    Brave,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeyResult {
    Saved,
    /// Saved, though its credit is spent.
    NoCredit,
    /// The search turned the key down.
    Refused,
    /// The search didn't answer.
    Unreachable,
    /// This computer didn't keep or remove it.
    Failed,
}

/// Something never to print: its Debug leaves it out.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Secret(pub String);

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secret(…)")
    }
}

/// Where the first conversation is: not started, under way, left for later, or through.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FirstTalk {
    Ready,
    On,
    Paused,
    Done,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Face {
    Idle,
    Listening,
    Thinking,
    /// The camera is on.
    Looking,
    /// Online, looking something up.
    LookingUp,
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
    /// as Markdown for a file of its own; and once the Mind has laid it out as a trip, a goal or steps, that layout, its
    /// fields beside these. Without one the client shows the steps as a checklist.
    Plan {
        doc: i64,
        topic: String,
        steps: Vec<PlanStep>,
        after: String,
        markdown: String,
        #[serde(flatten, default, skip_serializing_if = "Option::is_none")]
        layout: Option<PlanLayout>,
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
/// A laid-out plan's step may have a time of day, a place and a short note.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlanStep {
    pub text: String,
    pub when: String,
    pub done: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parts: Vec<PlanStep>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub place: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// A plan laid out as a document. `form` is "trip", "goal" or "steps"; `goal` the sentence under its title; `span` the
/// time it covers, worded ("10 to 14 March", "8 weeks · to 10 Jan"); `facts` what's known of it; `phases` its steps in
/// groups, in order; `week` a goal's week now, from 1, of its phases' last; `lists` what goes beside the steps; and
/// `check_in` when Fren should ask how it's going. Empty parts are left out.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlanLayout {
    pub form: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub goal: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub span: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub facts: Vec<PlanFact>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub phases: Vec<PlanPhase>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub week: Option<u32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lists: Vec<PlanList>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub check_in: Option<String>,
}

/// Something known of a plan, worded: "When", "Wed 10 – Sun 14 Mar".
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlanFact {
    pub label: String,
    pub value: String,
}

/// A group of a plan's steps: its title ("Day 1 · Wed 10 Mar", "Weeks 3–5 · Go longer"), what it's for when the title
/// doesn't say, whether it's done, the one to do now or for later, its steps by number from 1 as `done` takes them, a
/// goal's weeks, first and last, and what it should reach by its end.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlanPhase {
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    pub state: PhaseState,
    pub steps: Vec<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weeks: Option<[u32; 2]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checkpoint: Option<Checkpoint>,
}

/// Done when all its steps are; the first not done is the one for now.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PhaseState {
    Done,
    Now,
    Later,
}

/// What a phase should reach, the day it should by and the day it did, in unix seconds; it's reached when all the
/// phase's steps are done.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Checkpoint {
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reached: Option<i64>,
}

/// A list beside a plan's steps: its kind, its title and its items. A `check` list's items tick off, as a `book` list's
/// do, shown booked or to book; `note` and `watch` are things to keep in mind, and don't.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlanList {
    pub kind: ListKind,
    pub title: String,
    pub items: Vec<PlanItem>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ListKind {
    Check,
    Book,
    Note,
    Watch,
}

/// One thing on a plan's list, a few words of it under it, and whether it's ticked off.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlanItem {
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    pub done: bool,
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

    /// A fact that replaced an older one, as the Memory view gets it.
    fn lamu() -> Remembered {
        Remembered {
            fact: 41,
            kind: "fact".into(),
            text: "Amara is planning four days on Lamu in March.".into(),
            evidence: "I want to go to Lamu in March, four days or so.".into(),
            at: 1_796_020_980,
            conversation: Some(12),
            ends_at: None,
            replaced: vec![Older { text: "Amara is thinking of a trip to the coast.".into(), at: 1_795_650_000 }],
            replaced_by: None,
        }
    }

    /// A rule told for the day.
    fn rule() -> Remembered {
        Remembered {
            fact: 40,
            kind: "preference".into(),
            text: "Fren keeps answers short before ten.".into(),
            evidence: "keep it short before ten".into(),
            at: 1_796_001_000,
            conversation: Some(11),
            ends_at: Some(1_796_043_600),
            replaced: Vec::new(),
            replaced_by: None,
        }
    }

    /// A plan as the list showed it before it said more, as an older engine still sends it.
    fn trip() -> Listed {
        Listed {
            doc: 1,
            kind: "plan".into(),
            topic: "Trip to Lamu in March".into(),
            caption: "24 Nov · 2 of 7 done".into(),
            made_at: None,
            conversation: None,
            steps: None,
            done: None,
            next: None,
            sections: None,
            sources: None,
        }
    }

    fn plumber() -> Reminder {
        Reminder {
            reminder: 7,
            said: "call the plumber".into(),
            due_at: 1_796_022_000,
            deadline: false,
            asked: true,
            state: "waiting".into(),
            at: 1_796_020_900,
            conversation: 12,
        }
    }

    fn step(text: &str, when: &str, done: bool) -> PlanStep {
        PlanStep { text: text.into(), when: when.into(), done, parts: Vec::new(), time: None, place: None, note: None }
    }

    /// A step of a laid-out plan, with its time, place and note.
    fn detailed(text: &str, time: Option<&str>, place: Option<&str>, note: Option<&str>) -> PlanStep {
        PlanStep { time: time.map(Into::into), place: place.map(Into::into), note: note.map(Into::into), ..step(text, "", false) }
    }

    fn fact(label: &str, value: &str) -> PlanFact {
        PlanFact { label: label.into(), value: value.into() }
    }

    fn item(text: &str, note: Option<&str>, done: bool) -> PlanItem {
        PlanItem { text: text.into(), note: note.map(Into::into), done }
    }

    fn phase(title: &str, note: Option<&str>, state: PhaseState, steps: &[usize]) -> PlanPhase {
        PlanPhase { title: title.into(), note: note.map(Into::into), state, steps: steps.to_vec(), weeks: None, checkpoint: None }
    }

    /// A trip laid out as the plans design's screen B draws it.
    fn lamu_trip() -> Shows {
        Shows::Plan {
            doc: 12,
            topic: "Lamu in March".into(),
            steps: vec![
                step("Book the flight to Manda", "This week", true),
                PlanStep { note: Some("one small bag".into()), ..step("Pack light: sandals, hat, sunscreen", "This week", false) },
                detailed("Land at Manda and take the boat to Shela", Some("09:40"), Some("Manda jetty"), Some("10 min")),
                detailed("Walk the old town before the heat", Some("07:30"), Some("Lamu Fort"), Some("3 h")),
                detailed("Take a dhow at sunset", Some("17:30"), None, Some("book a day ahead")),
            ],
            after: "I guessed you'll fly from Nairobi.".into(),
            markdown: "# Lamu in March\n\n…".into(),
            layout: Some(PlanLayout {
                form: "trip".into(),
                goal: Some("Four easy days: the beach at Shela, the old town on foot, and a dhow at sunset.".into()),
                span: Some("10 to 14 March".into()),
                facts: vec![fact("When", "Wed 10 – Sun 14 Mar"), fact("Where", "Lamu, Kenya"), fact("Budget you gave", "KSh 80,000")],
                phases: vec![
                    phase("Before you go", None, PhaseState::Now, &[1, 2]),
                    phase("Day 1 · Wed 10 Mar", Some("Arrive"), PhaseState::Later, &[3]),
                    phase("Day 2 · Thu 11 Mar", Some("The old town"), PhaseState::Later, &[4, 5]),
                ],
                week: None,
                lists: vec![
                    PlanList {
                        kind: ListKind::Book,
                        title: "Bookings".into(),
                        items: vec![item("Flight to Manda", Some("Wed 10 March, 08:30"), true), item("Room in Shela", None, false)],
                    },
                    PlanList {
                        kind: ListKind::Check,
                        title: "What to bring".into(),
                        items: vec![
                            item("Passport or ID", None, true),
                            item("Sandals", None, false),
                            item("Hat and sunscreen", None, false),
                        ],
                    },
                    PlanList {
                        kind: ListKind::Watch,
                        title: "Watch out for".into(),
                        items: vec![item("Sunset dhows fill up in March: book the day before.", None, false)],
                    },
                ],
                check_in: None,
            }),
        }
    }

    /// A goal laid out as the plans design's screen C draws it, in its third week.
    fn ten_k() -> Shows {
        let checkpoint = |text: &str, by: i64, reached: Option<i64>| Some(Checkpoint { text: text.into(), by: Some(by), reached });
        Shows::Plan {
            doc: 15,
            topic: "Run 10 km in eight weeks".into(),
            steps: vec![
                step("Run 2 km, three times a week", "", true),
                step("Run 3 km without stopping", "", true),
                detailed("Run 4 km easy, walk breaks allowed", Some("Mornings"), None, None),
                step("Run 5 km on Saturdays", "", false),
                step("Add a kilometre each week", "", false),
                step("Run 10 km without stopping", "", false),
            ],
            after: String::new(),
            markdown: "# Run 10 km in eight weeks\n\n…".into(),
            layout: Some(PlanLayout {
                form: "goal".into(),
                goal: Some("From running 2 km now to 10 km without stopping, three runs a week.".into()),
                span: Some("8 weeks · to 10 Jan".into()),
                facts: vec![
                    fact("Finish line", "10 km, no walking"),
                    fact("Time it takes", "About 3 h a week"),
                    fact("This is", "Week 3 of 8"),
                ],
                phases: vec![
                    PlanPhase {
                        weeks: Some([1, 2]),
                        checkpoint: checkpoint("3 km without stopping", 1_795_953_600, Some(1_795_891_200)),
                        ..phase("Weeks 1–2 · Build the habit", None, PhaseState::Done, &[1, 2])
                    },
                    PlanPhase {
                        weeks: Some([3, 5]),
                        checkpoint: checkpoint("6 km without stopping", 1_797_768_000, None),
                        ..phase("Weeks 3–5 · Go longer", None, PhaseState::Now, &[3, 4])
                    },
                    PlanPhase {
                        weeks: Some([6, 8]),
                        checkpoint: checkpoint("10 km without stopping", 1_799_582_400, None),
                        ..phase("Weeks 6–8 · Reach 10 km", None, PhaseState::Later, &[5, 6])
                    },
                ],
                week: Some(3),
                lists: vec![
                    PlanList { kind: ListKind::Note, title: "What helps".into(), items: vec![item("Running shoes that fit", None, false)] },
                    PlanList {
                        kind: ListKind::Watch,
                        title: "Watch out for".into(),
                        items: vec![item("Missed a week? Repeat it rather than skip ahead.", None, false)],
                    },
                ],
                check_in: Some("Sundays at 6 pm: how the week went, and the next week's runs".into()),
            }),
        }
    }

    #[test]
    fn every_message_has_its_exact_json() {
        let pose = Pose { x: 0.5, y: 1.25, yaw: 1.5 };
        let to_client = [
            (ToClient::Hello { protocol: 1 }, r#"{"type":"hello","protocol":1}"#),
            (
                ToClient::Studied {
                    book: 1,
                    kind: "quiz".into(),
                    pages: [1, 34],
                    right: 7,
                    of: 10,
                    missed: vec![Missed { item: 40, text: "What does a price elasticity above one mean?".into(), page: 31 }],
                },
                r#"{"type":"studied","book":1,"kind":"quiz","pages":[1,34],"right":7,"of":10,"missed":[{"item":40,"text":"What does a price elasticity above one mean?","page":31}]}"#,
            ),
            (ToClient::State { state: Face::Listening }, r#"{"type":"state","state":"listening"}"#),
            (ToClient::State { state: Face::LookingUp }, r#"{"type":"state","state":"looking_up"}"#),
            (
                ToClient::MindNew {
                    name: "UFren 0.4".into(),
                    file: "ufren-0.4-4b".into(),
                    bytes: 2_497_278_944,
                    using: "ufren-0.3-4b".into(),
                },
                r#"{"type":"mind_new","name":"UFren 0.4","file":"ufren-0.4-4b","bytes":2497278944,"using":"ufren-0.3-4b"}"#,
            ),
            (
                ToClient::MindDownload { file: "ufren-0.4-4b".into(), percent: 62 },
                r#"{"type":"mind_download","file":"ufren-0.4-4b","percent":62}"#,
            ),
            (ToClient::MindReady { file: "ufren-0.4-4b".into() }, r#"{"type":"mind_ready","file":"ufren-0.4-4b"}"#),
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
                    mind_files: Vec::new(),
                    mind_offers: Vec::new(),
                    speed: None,
                    volume: None,
                    voices: Vec::new(),
                    speaks_as: None,
                    muted: false,
                    mic_off: false,
                    chatty: false,
                },
                r#"{"type":"status","mind":"qwen3:14b","memory":"2 conversations · 5 facts","body":"none","voice":"off","voiced":false}"#,
            ),
            (
                ToClient::Status {
                    mind: "qwen3:14b".into(),
                    memory: "2 conversations · 5 facts".into(),
                    body: "none".into(),
                    voice: "on".into(),
                    voiced: true,
                    minds: Vec::new(),
                    mind_files: Vec::new(),
                    mind_offers: Vec::new(),
                    speed: None,
                    volume: None,
                    voices: Vec::new(),
                    speaks_as: None,
                    muted: false,
                    mic_off: true,
                    chatty: false,
                },
                r#"{"type":"status","mind":"qwen3:14b","memory":"2 conversations · 5 facts","body":"none","voice":"on","voiced":true,"mic_off":true}"#,
            ),
            (
                ToClient::Status {
                    mind: "qwen3:8b".into(),
                    memory: "2 conversations · 5 facts".into(),
                    body: "none".into(),
                    voice: "on".into(),
                    voiced: true,
                    minds: vec!["qwen3:14b".into(), "qwen3:8b".into()],
                    mind_files: Vec::new(),
                    mind_offers: Vec::new(),
                    speed: Some(-1),
                    volume: Some(0.5),
                    voices: vec!["robot".into(), "man".into()],
                    speaks_as: Some("man".into()),
                    muted: true,
                    mic_off: false,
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
                            step("Define your concept and menu", "This week", true),
                            PlanStep {
                                parts: vec![step("Walk the market on Saturday", "", false)],
                                ..step("Find a stall or a small shop", "", false)
                            },
                        ],
                        after: "I'm guessing you'll start at a market stall.".into(),
                        markdown: "# Your bakery\n\n1. [x] …".into(),
                        layout: None,
                    },
                    "Plan",
                    "24 Nov, 14:20 · 1 of 2 done",
                    None,
                    None,
                ),
                r##"{"type":"show","kind":"plan","doc":7,"topic":"Your bakery","steps":[{"text":"Define your concept and menu","when":"This week","done":true},{"text":"Find a stall or a small shop","when":"","done":false,"parts":[{"text":"Walk the market on Saturday","when":"","done":false}]}],"after":"I'm guessing you'll start at a market stall.","markdown":"# Your bakery\n\n1. [x] …","title":"Plan","caption":"24 Nov, 14:20 · 1 of 2 done"}"##,
            ),
            (
                card(lamu_trip(), "Plan", "24 Nov, 14:20 · 1 of 5 done", None, None),
                r##"{"type":"show","kind":"plan","doc":12,"topic":"Lamu in March","steps":[{"text":"Book the flight to Manda","when":"This week","done":true},{"text":"Pack light: sandals, hat, sunscreen","when":"This week","done":false,"note":"one small bag"},{"text":"Land at Manda and take the boat to Shela","when":"","done":false,"time":"09:40","place":"Manda jetty","note":"10 min"},{"text":"Walk the old town before the heat","when":"","done":false,"time":"07:30","place":"Lamu Fort","note":"3 h"},{"text":"Take a dhow at sunset","when":"","done":false,"time":"17:30","note":"book a day ahead"}],"after":"I guessed you'll fly from Nairobi.","markdown":"# Lamu in March\n\n…","form":"trip","goal":"Four easy days: the beach at Shela, the old town on foot, and a dhow at sunset.","span":"10 to 14 March","facts":[{"label":"When","value":"Wed 10 – Sun 14 Mar"},{"label":"Where","value":"Lamu, Kenya"},{"label":"Budget you gave","value":"KSh 80,000"}],"phases":[{"title":"Before you go","state":"now","steps":[1,2]},{"title":"Day 1 · Wed 10 Mar","note":"Arrive","state":"later","steps":[3]},{"title":"Day 2 · Thu 11 Mar","note":"The old town","state":"later","steps":[4,5]}],"lists":[{"kind":"book","title":"Bookings","items":[{"text":"Flight to Manda","note":"Wed 10 March, 08:30","done":true},{"text":"Room in Shela","done":false}]},{"kind":"check","title":"What to bring","items":[{"text":"Passport or ID","done":true},{"text":"Sandals","done":false},{"text":"Hat and sunscreen","done":false}]},{"kind":"watch","title":"Watch out for","items":[{"text":"Sunset dhows fill up in March: book the day before.","done":false}]}],"title":"Plan","caption":"24 Nov, 14:20 · 1 of 5 done"}"##,
            ),
            (
                card(ten_k(), "Plan", "15 Nov, 10:05 · 2 of 6 done", None, None),
                r##"{"type":"show","kind":"plan","doc":15,"topic":"Run 10 km in eight weeks","steps":[{"text":"Run 2 km, three times a week","when":"","done":true},{"text":"Run 3 km without stopping","when":"","done":true},{"text":"Run 4 km easy, walk breaks allowed","when":"","done":false,"time":"Mornings"},{"text":"Run 5 km on Saturdays","when":"","done":false},{"text":"Add a kilometre each week","when":"","done":false},{"text":"Run 10 km without stopping","when":"","done":false}],"after":"","markdown":"# Run 10 km in eight weeks\n\n…","form":"goal","goal":"From running 2 km now to 10 km without stopping, three runs a week.","span":"8 weeks · to 10 Jan","facts":[{"label":"Finish line","value":"10 km, no walking"},{"label":"Time it takes","value":"About 3 h a week"},{"label":"This is","value":"Week 3 of 8"}],"phases":[{"title":"Weeks 1–2 · Build the habit","state":"done","steps":[1,2],"weeks":[1,2],"checkpoint":{"text":"3 km without stopping","by":1795953600,"reached":1795891200}},{"title":"Weeks 3–5 · Go longer","state":"now","steps":[3,4],"weeks":[3,5],"checkpoint":{"text":"6 km without stopping","by":1797768000}},{"title":"Weeks 6–8 · Reach 10 km","state":"later","steps":[5,6],"weeks":[6,8],"checkpoint":{"text":"10 km without stopping","by":1799582400}}],"week":3,"lists":[{"kind":"note","title":"What helps","items":[{"text":"Running shoes that fit","done":false}]},{"kind":"watch","title":"Watch out for","items":[{"text":"Missed a week? Repeat it rather than skip ahead.","done":false}]}],"check_in":"Sundays at 6 pm: how the week went, and the next week's runs","title":"Plan","caption":"15 Nov, 10:05 · 2 of 6 done"}"##,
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
                    docs: vec![
                        Listed {
                            doc: 12,
                            kind: "plan".into(),
                            topic: "Trip to Lamu in March".into(),
                            caption: "24 Nov · 7 steps".into(),
                            made_at: Some(1_763_971_200),
                            conversation: Some(41),
                            steps: Some(7),
                            done: Some(2),
                            next: Some(NextStep {
                                step: 3,
                                text: "Pack light: sandals, hat, sunscreen".into(),
                                when: Some("This week".into()),
                            }),
                            sections: None,
                            sources: None,
                        },
                        Listed {
                            doc: 9,
                            kind: "report".into(),
                            topic: "Housing prices in Nairobi".into(),
                            caption: "22 Nov · 2 sections".into(),
                            made_at: Some(1_763_798_400),
                            conversation: Some(37),
                            steps: None,
                            done: None,
                            next: None,
                            sections: Some(2),
                            sources: Some(2),
                        },
                    ],
                },
                r#"{"type":"docs","docs":[{"doc":12,"kind":"plan","topic":"Trip to Lamu in March","caption":"24 Nov · 7 steps","made_at":1763971200,"conversation":41,"steps":7,"done":2,"next":{"step":3,"text":"Pack light: sandals, hat, sunscreen","when":"This week"}},{"doc":9,"kind":"report","topic":"Housing prices in Nairobi","caption":"22 Nov · 2 sections","made_at":1763798400,"conversation":37,"sections":2,"sources":2}]}"#,
            ),
            (
                ToClient::Docs {
                    docs: vec![
                        Listed {
                            doc: 14,
                            kind: "plan".into(),
                            topic: "Learn the guitar".into(),
                            caption: "26 Nov · 1 of 4 done".into(),
                            made_at: Some(1_764_144_000),
                            conversation: Some(44),
                            steps: Some(4),
                            done: Some(1),
                            next: Some(NextStep { step: 2, text: "Practise the chords".into(), when: None }),
                            sections: None,
                            sources: None,
                        },
                        Listed {
                            doc: 7,
                            kind: "plan".into(),
                            topic: "Your bakery".into(),
                            caption: "24 Nov · 6 of 6 done".into(),
                            made_at: Some(1_763_985_600),
                            conversation: None,
                            steps: Some(6),
                            done: Some(6),
                            next: None,
                            sections: None,
                            sources: None,
                        },
                    ],
                },
                r#"{"type":"docs","docs":[{"doc":14,"kind":"plan","topic":"Learn the guitar","caption":"26 Nov · 1 of 4 done","made_at":1764144000,"conversation":44,"steps":4,"done":1,"next":{"step":2,"text":"Practise the chords"}},{"doc":7,"kind":"plan","topic":"Your bakery","caption":"24 Nov · 6 of 6 done","made_at":1763985600,"steps":6,"done":6}]}"#,
            ),
            (
                ToClient::Settings {
                    keep_speech: true,
                    keep_speech_for: KeepFor::Month,
                    kept_speech_bytes: 133_169_152,
                    voice_guard: true,
                    only_me: false,
                    look_up_unasked: false,
                    sight: false,
                    teach_turns_pages: true,
                    sarcasm: true,
                    web_search: WebSearch::Exa,
                },
                r#"{"type":"settings","keep_speech":true,"keep_speech_for":"month","kept_speech_bytes":133169152,"voice_guard":true,"only_me":false,"look_up_unasked":false,"sight":false,"teach_turns_pages":true,"sarcasm":true,"web_search":"exa"}"#,
            ),
            (ToClient::WebKey { result: KeyResult::NoCredit }, r#"{"type":"web_key","result":"no_credit"}"#),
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
                        opened: Some(1_795_970_000),
                        heading: Some("4.1 Price elasticity of demand".into()),
                    }],
                    folders: vec![Folder { name: "Microeconomics".into(), colour: 1 }],
                    tags: vec!["exam in June".into(), "week 4".into()],
                },
                r#"{"type":"library","books":[{"book":3,"title":"Demand and supply, lecture 4","format":"pdf","pages":48,"page":12,"folder":"Microeconomics","tags":["exam in June"],"notes":8,"talks":6,"caption":"Page 12 of 48","read_pages":48,"opened":1795970000,"heading":"4.1 Price elasticity of demand"}],"folders":[{"name":"Microeconomics","colour":1}],"tags":["exam in June","week 4"]}"#,
            ),
            (
                ToClient::Library {
                    books: vec![Shelved {
                        book: 4,
                        title: "Introductory Statistics".into(),
                        format: "pdf".into(),
                        pages: 913,
                        page: 1,
                        folder: None,
                        tags: Vec::new(),
                        notes: 0,
                        talks: 0,
                        caption: "Not started".into(),
                        read_pages: 913,
                        opened: None,
                        heading: None,
                    }],
                    folders: Vec::new(),
                    tags: Vec::new(),
                },
                r#"{"type":"library","books":[{"book":4,"title":"Introductory Statistics","format":"pdf","pages":913,"page":1,"tags":[],"notes":0,"talks":0,"caption":"Not started","read_pages":913}],"folders":[],"tags":[]}"#,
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
            (ToClient::OpenBook { book: 3 }, r#"{"type":"open_book","book":3}"#),
            (ToClient::CloseBook { book: 3 }, r#"{"type":"close_book","book":3}"#),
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
            (
                ToClient::Memory {
                    profile: vec!["Amara lives in Nairobi and runs a small company.".into()],
                    profile_at: Some(1_796_022_720),
                    called: Some("Amara".into()),
                    facts: vec![lamu(), rule()],
                    reminders: vec![plumber()],
                    conversations: vec![
                        Talk {
                            conversation: 13,
                            gist: None,
                            going: true,
                            started_at: 1_796_030_000,
                            last_at: 1_796_030_400,
                            turns: 4,
                            facts: 0,
                            reminders: 0,
                            docs: 0,
                        },
                        Talk {
                            conversation: 12,
                            gist: Some("talked about a trip to Lamu and the plumber".into()),
                            going: false,
                            started_at: 1_796_020_800,
                            last_at: 1_796_021_520,
                            turns: 14,
                            facts: 2,
                            reminders: 1,
                            docs: 1,
                        },
                    ],
                },
                r#"{"type":"memory","profile":["Amara lives in Nairobi and runs a small company."],"profile_at":1796022720,"called":"Amara","facts":[{"fact":41,"kind":"fact","text":"Amara is planning four days on Lamu in March.","evidence":"I want to go to Lamu in March, four days or so.","at":1796020980,"conversation":12,"replaced":[{"text":"Amara is thinking of a trip to the coast.","at":1795650000}]},{"fact":40,"kind":"preference","text":"Fren keeps answers short before ten.","evidence":"keep it short before ten","at":1796001000,"conversation":11,"ends_at":1796043600}],"reminders":[{"reminder":7,"said":"call the plumber","due_at":1796022000,"deadline":false,"asked":true,"state":"waiting","at":1796020900,"conversation":12}],"conversations":[{"conversation":13,"going":true,"started_at":1796030000,"last_at":1796030400,"turns":4,"facts":0,"reminders":0,"docs":0},{"conversation":12,"gist":"talked about a trip to Lamu and the plumber","started_at":1796020800,"last_at":1796021520,"turns":14,"facts":2,"reminders":1,"docs":1}]}"#,
            ),
            (
                ToClient::Memory {
                    profile: Vec::new(),
                    profile_at: None,
                    called: None,
                    facts: Vec::new(),
                    reminders: Vec::new(),
                    conversations: Vec::new(),
                },
                r#"{"type":"memory","facts":[],"reminders":[],"conversations":[]}"#,
            ),
            (
                ToClient::MemoryLinks { links: vec![Link { a: 12, b: 31, close: 0.82 }, Link { a: 12, b: 40, close: 0.71 }] },
                r#"{"type":"memory_links","links":[{"a":12,"b":31,"close":0.82},{"a":12,"b":40,"close":0.71}]}"#,
            ),
            (ToClient::MemoryLinks { links: Vec::new() }, r#"{"type":"memory_links","links":[]}"#),
            (
                ToClient::Conversation {
                    conversation: 12,
                    lines: vec![
                        Line { kind: Spoke::Said, text: "Remind me to call the plumber at nine.".into() },
                        Line { kind: Spoke::Reply, text: "Done: nine o'clock. I'll nudge you then.".into() },
                    ],
                    facts: vec![
                        lamu(),
                        Remembered {
                            fact: 30,
                            kind: "fact".into(),
                            text: "Amara is thinking of a trip to the coast.".into(),
                            evidence: "a trip to the coast".into(),
                            at: 1_796_020_900,
                            conversation: Some(12),
                            ends_at: None,
                            replaced: Vec::new(),
                            replaced_by: Some(41),
                        },
                    ],
                    reminders: vec![plumber()],
                    docs: vec![trip()],
                },
                r#"{"type":"conversation","conversation":12,"lines":[{"kind":"said","text":"Remind me to call the plumber at nine."},{"kind":"reply","text":"Done: nine o'clock. I'll nudge you then."}],"facts":[{"fact":41,"kind":"fact","text":"Amara is planning four days on Lamu in March.","evidence":"I want to go to Lamu in March, four days or so.","at":1796020980,"conversation":12,"replaced":[{"text":"Amara is thinking of a trip to the coast.","at":1795650000}]},{"fact":30,"kind":"fact","text":"Amara is thinking of a trip to the coast.","evidence":"a trip to the coast","at":1796020900,"conversation":12,"replaced_by":41}],"reminders":[{"reminder":7,"said":"call the plumber","due_at":1796022000,"deadline":false,"asked":true,"state":"waiting","at":1796020900,"conversation":12}],"docs":[{"doc":1,"kind":"plan","topic":"Trip to Lamu in March","caption":"24 Nov · 2 of 7 done"}]}"#,
            ),
            (
                ToClient::Recalled {
                    text: "Lamu".into(),
                    facts: vec![41, 17],
                    conversations: vec![Matched { conversation: 12, line: "Amara wants four days on Lamu in March.".into() }],
                    docs: vec![trip()],
                },
                r#"{"type":"recalled","text":"Lamu","facts":[41,17],"conversations":[{"conversation":12,"line":"Amara wants four days on Lamu in March."}],"docs":[{"doc":1,"kind":"plan","topic":"Trip to Lamu in March","caption":"24 Nov · 2 of 7 done"}]}"#,
            ),
            (
                ToClient::Setup {
                    parts: vec![
                        Needed { part: Need::Voice, bytes: 362_651_235, done: true },
                        Needed { part: Need::Hearing, bytes: 717_000_000, done: false },
                        Needed { part: Need::Mind, bytes: 2_517_000_000, done: false },
                        Needed { part: Need::Memory, bytes: 333_600_000, done: false },
                    ],
                    download_bytes: 3_930_000_000,
                    disk_bytes: 4_940_000_000,
                    free_bytes: 87_480_000_000,
                    stops: Vec::new(),
                    ready: false,
                    name: None,
                    voice: None,
                    minds: Vec::new(),
                    mind: None,
                },
                r#"{"type":"setup","parts":[{"part":"voice","bytes":362651235,"done":true},{"part":"hearing","bytes":717000000,"done":false},{"part":"mind","bytes":2517000000,"done":false},{"part":"memory","bytes":333600000,"done":false}],"download_bytes":3930000000,"disk_bytes":4940000000,"free_bytes":87480000000,"stops":[],"ready":false}"#,
            ),
            (
                ToClient::Setup {
                    parts: Vec::new(),
                    download_bytes: 0,
                    disk_bytes: 0,
                    free_bytes: 0,
                    stops: Vec::new(),
                    ready: false,
                    name: Some("Amara".into()),
                    voice: Some("woman".into()),
                    minds: vec![MindChoice {
                        file: "ufren-0.3-1.7b".into(),
                        name: "UFren 0.3 · 1.7B".into(),
                        bytes: 1_107_408_736,
                        download_bytes: 2_540_000_000,
                        disk_bytes: 3_550_000_000,
                        suggested: true,
                    }],
                    mind: Some("ufren-0.3-1.7b".into()),
                },
                r#"{"type":"setup","parts":[],"download_bytes":0,"disk_bytes":0,"free_bytes":0,"stops":[],"ready":false,"name":"Amara","voice":"woman","minds":[{"file":"ufren-0.3-1.7b","name":"UFren 0.3 · 1.7B","bytes":1107408736,"download_bytes":2540000000,"disk_bytes":3550000000,"suggested":true}],"mind":"ufren-0.3-1.7b"}"#,
            ),
            (
                ToClient::Downloading {
                    part: Need::Mind,
                    done_bytes: 1_400_000_000,
                    total_bytes: 2_517_000_000,
                    all_done_bytes: 2_480_000_000,
                    all_bytes: 3_930_000_000,
                    bytes_per_s: 4_600_000,
                    left_ms: 240_000,
                },
                r#"{"type":"downloading","part":"mind","done_bytes":1400000000,"total_bytes":2517000000,"all_done_bytes":2480000000,"all_bytes":3930000000,"bytes_per_s":4600000,"left_ms":240000}"#,
            ),
            (
                ToClient::SetupTrouble { text: "No internet connection.".into(), retry_ms: Some(20_000) },
                r#"{"type":"setup_trouble","text":"No internet connection.","retry_ms":20000}"#,
            ),
            (
                ToClient::SetupTrouble { text: "Fren's mind came with the wrong fingerprint.".into(), retry_ms: None },
                r#"{"type":"setup_trouble","text":"Fren's mind came with the wrong fingerprint.","retry_ms":null}"#,
            ),
            (
                ToClient::Heard { level: 0.5, microphone: "MacBook Pro Microphone".into(), silent: false },
                r#"{"type":"heard","level":0.5,"microphone":"MacBook Pro Microphone","silent":false}"#,
            ),
            (
                ToClient::Welcome { name: Some("Amara".into()), keeps_speech: true },
                r#"{"type":"welcome","name":"Amara","keeps_speech":true}"#,
            ),
            (ToClient::Welcome { name: None, keeps_speech: false }, r#"{"type":"welcome","keeps_speech":false}"#),
            (
                ToClient::FirstTalk { state: FirstTalk::Paused, step: 2, steps: 4 },
                r#"{"type":"first_talk","state":"paused","step":2,"steps":4}"#,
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
            (r#"{"type":"first_talk","go":true}"#, FromClient::FirstTalk { go: true }),
            (r#"{"type":"first_talk","go":false}"#, FromClient::FirstTalk { go: false }),
            (r#"{"type":"docs"}"#, FromClient::Docs),
            (r#"{"type":"open","doc":7}"#, FromClient::Open { doc: 7 }),
            (r#"{"type":"done","doc":7,"step":2}"#, FromClient::Done { doc: 7, step: 2, part: None }),
            (r#"{"type":"undone","doc":7,"step":2}"#, FromClient::Undone { doc: 7, step: 2, part: None }),
            (r#"{"type":"done","doc":7,"step":2,"part":1}"#, FromClient::Done { doc: 7, step: 2, part: Some(1) }),
            (r#"{"type":"undone","doc":7,"step":2,"part":1}"#, FromClient::Undone { doc: 7, step: 2, part: Some(1) }),
            (r#"{"type":"expand","doc":7,"step":2}"#, FromClient::Expand { doc: 7, step: 2 }),
            (r#"{"type":"tick","doc":12,"list":2,"item":3,"done":true}"#, FromClient::Tick { doc: 12, list: 2, item: 3, done: true }),
            (r#"{"type":"mind","name":"qwen3:8b"}"#, FromClient::Mind { name: "qwen3:8b".into() }),
            (r#"{"type":"speed","value":1}"#, FromClient::Speed { value: 1 }),
            (r#"{"type":"volume","value":0.5}"#, FromClient::Volume { value: 0.5 }),
            (r#"{"type":"voice","name":"woman"}"#, FromClient::Voice { name: "woman".into() }),
            (r#"{"type":"sleep"}"#, FromClient::Sleep),
            (r#"{"type":"mute"}"#, FromClient::Mute),
            (r#"{"type":"unmute"}"#, FromClient::Unmute),
            (r#"{"type":"mic","on":false}"#, FromClient::Mic { on: false }),
            (r#"{"type":"mic","on":true}"#, FromClient::Mic { on: true }),
            (r#"{"type":"chatty","on":true}"#, FromClient::Chatty { on: true }),
            (r#"{"type":"chatty","on":false}"#, FromClient::Chatty { on: false }),
            (r#"{"type":"sarcasm","on":true}"#, FromClient::Sarcasm { on: true }),
            (r#"{"type":"settings"}"#, FromClient::Settings),
            (r#"{"type":"get_mind","file":"ufren-0.4-4b"}"#, FromClient::GetMind { file: "ufren-0.4-4b".into() }),
            (
                r#"{"type":"use_mind","file":"ufren-0.4-4b","old":"keep"}"#,
                FromClient::UseMind { file: "ufren-0.4-4b".into(), old: OldMind::Keep },
            ),
            (
                r#"{"type":"use_mind","file":"ufren-0.4-4b","old":"delete"}"#,
                FromClient::UseMind { file: "ufren-0.4-4b".into(), old: OldMind::Delete },
            ),
            (r#"{"type":"delete_mind","file":"ufren-0.2-4b"}"#, FromClient::DeleteMind { file: "ufren-0.2-4b".into() }),
            (r#"{"type":"set","name":"keep_speech","value":false}"#, FromClient::Set(Setting::KeepSpeech(false))),
            (r#"{"type":"set","name":"keep_speech_for","value":"my_voice"}"#, FromClient::Set(Setting::KeepSpeechFor(KeepFor::MyVoice))),
            (r#"{"type":"set","name":"voice_guard","value":false}"#, FromClient::Set(Setting::VoiceGuard(false))),
            (r#"{"type":"set","name":"only_me","value":true}"#, FromClient::Set(Setting::OnlyMe(true))),
            (r#"{"type":"set","name":"look_up_unasked","value":true}"#, FromClient::Set(Setting::LookUpUnasked(true))),
            (r#"{"type":"set","name":"sight","value":true}"#, FromClient::Set(Setting::Sight(true))),
            (r#"{"type":"set","name":"teach_turns_pages","value":true}"#, FromClient::Set(Setting::TeachTurnsPages(true))),
            (r#"{"type":"forget","what":"speech"}"#, FromClient::Forget { what: Forgets::Speech }),
            (r#"{"type":"forget","what":"web_key"}"#, FromClient::Forget { what: Forgets::WebKey }),
            (r#"{"type":"web_key","key":"a-1"}"#, FromClient::WebKey { key: Secret("a-1".into()) }),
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
            (r#"{"type":"rename_book","book":3,"title":"Lecture 4"}"#, FromClient::RenameBook { book: 3, title: "Lecture 4".into() }),
            (r#"{"type":"remove_book","book":3}"#, FromClient::RemoveBook { book: 3 }),
            (
                r#"{"type":"study","book":3,"kind":"quiz","from":9,"to":14}"#,
                FromClient::Study { book: 3, kind: "quiz".into(), from: Some(9), to: Some(14) },
            ),
            (r#"{"type":"answer","item":40,"choice":1}"#, FromClient::Answer { item: 40, choice: 1 }),
            (r#"{"type":"find","text":"elasticity","book":3}"#, FromClient::Find { text: "elasticity".into(), book: Some(3) }),
            (r#"{"type":"close_book","book":3}"#, FromClient::CloseBook { book: 3 }),
            (r#"{"type":"hear","mark":21}"#, FromClient::Hear { mark: 21 }),
            (r#"{"type":"memory"}"#, FromClient::Memory),
            (r#"{"type":"memory_links"}"#, FromClient::MemoryLinks),
            (r#"{"type":"open_conversation","conversation":12}"#, FromClient::OpenConversation { conversation: 12 }),
            (r#"{"type":"recall","text":"Lamu"}"#, FromClient::Recall { text: "Lamu".into() }),
            (r#"{"type":"forget_fact","fact":41}"#, FromClient::ForgetFact { fact: 41 }),
            (r#"{"type":"forget_conversation","conversation":12}"#, FromClient::ForgetConversation { conversation: 12 }),
            (r#"{"type":"forget_reminder","reminder":7}"#, FromClient::ForgetReminder { reminder: 7 }),
            (r#"{"type":"download"}"#, FromClient::Download { mind: None }),
            (r#"{"type":"download","mind":"ufren-0.3-1.7b"}"#, FromClient::Download { mind: Some("ufren-0.3-1.7b".into()) }),
            (r#"{"type":"name","name":"Amara"}"#, FromClient::Name { name: "Amara".into() }),
            (r#"{"type":"open_settings","for":"microphone"}"#, FromClient::OpenSettings { pane: Pane::Microphone }),
            (r#"{"type":"finish"}"#, FromClient::Finish),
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

    #[test]
    fn a_key_never_prints() {
        let message = FromClient::WebKey { key: Secret("abc-123".into()) };
        assert!(!format!("{message:?}").contains("abc-123"));
    }
}
